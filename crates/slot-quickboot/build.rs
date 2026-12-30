//! Bake the existing 640x480 boot logo at native resolution into a compact
//! RGB565 RLE asset (no 320x240 downsample / nearest-neighbour upscale blur).
//! The device helper only decodes bytes already in its binary: no PNG/BMP
//! decoder, font engine or card read is put in front of its first frame.
//!
//! It also bakes the tiny integer lookup tables for the optional OS-badge
//! liquid-wave animation (`wave_tables.rs`): 16 phases x 100 source columns of
//! waterline heights (Q3 fixed point), a 1/8 px-shaded RGB565 ramp table and
//! the alpha of the white `OS` glyph pixels lifted from the same BMP.  All of
//! these live in a separate `.rodata` block that the first static frame never
//! touches, so the time-to-first-splash stays unchanged.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

const SRC_W: usize = 640;
const SRC_H: usize = 480;

// --- OS badge wave geometry (source pixel coordinates, top-left origin) ----
const PHASES: usize = 16;
const COL_X0: i32 = 270;
const COL_COUNT: usize = 100;
const PATCH_X0: i32 = 266;
const PATCH_Y0: i32 = 347;
const PATCH_W: usize = 108;
const PATCH_H: usize = 49;
// Ramp table spans dy = -28 px .. +24 px in 1/8 px steps.
const DY_EIGHTH_MIN: i32 = -224;
const DY_EIGHTH_MAX: i32 = 192;
const SHADE_LEN: usize = (DY_EIGHTH_MAX - DY_EIGHTH_MIN + 1) as usize;

fn read_bmp(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 54 || &data[0..2] != b"BM" {
        return Err("not a BMP".into());
    }
    let pixel_offset = u32::from_le_bytes(data[10..14].try_into().unwrap()) as usize;
    let header = u32::from_le_bytes(data[14..18].try_into().unwrap()) as usize;
    if header < 40 {
        return Err("unsupported BMP header".into());
    }
    let width = i32::from_le_bytes(data[18..22].try_into().unwrap());
    let height = i32::from_le_bytes(data[22..26].try_into().unwrap());
    let planes = u16::from_le_bytes(data[26..28].try_into().unwrap());
    let bpp = u16::from_le_bytes(data[28..30].try_into().unwrap());
    let compression = u32::from_le_bytes(data[30..34].try_into().unwrap());
    if width != SRC_W as i32
        || height.unsigned_abs() as usize != SRC_H
        || planes != 1
        || bpp != 24
        || compression != 0
    {
        return Err(format!(
            "boot logo must be uncompressed 640x480x24 BMP (got {width}x{height} bpp={bpp} compression={compression})"
        ));
    }
    let top_down = height < 0;
    let stride = (SRC_W * 3 + 3) & !3;
    let end = pixel_offset
        .checked_add(stride * SRC_H)
        .ok_or("BMP size overflow")?;
    if end > data.len() {
        return Err("truncated BMP pixels".into());
    }
    let mut rgb = vec![0u8; SRC_W * SRC_H * 3];
    for y in 0..SRC_H {
        let sy = if top_down { y } else { SRC_H - 1 - y };
        let src = &data[pixel_offset + sy * stride..pixel_offset + sy * stride + SRC_W * 3];
        let dst = &mut rgb[y * SRC_W * 3..(y + 1) * SRC_W * 3];
        for x in 0..SRC_W {
            // BMP stores B, G, R; pack RGB888 for the next stage.
            dst[x * 3] = src[x * 3 + 2];
            dst[x * 3 + 1] = src[x * 3 + 1];
            dst[x * 3 + 2] = src[x * 3];
        }
    }
    Ok(rgb)
}

fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r5 = ((u32::from(r) * 31 + 127) / 255) as u16;
    let g6 = ((u32::from(g) * 63 + 127) / 255) as u16;
    let b5 = ((u32::from(b) * 31 + 127) / 255) as u16;
    (r5 << 11) | (g6 << 5) | b5
}

fn to_rgb565_native(rgb: &[u8]) -> Vec<u16> {
    assert_eq!(rgb.len(), SRC_W * SRC_H * 3, "unexpected source BMP size");
    rgb.chunks_exact(3)
        .map(|px| rgb565(px[0], px[1], px[2]))
        .collect()
}

/// Same byte-oriented RLE as SBAN: high bit = run of `(ctrl&0x7f)+1` copies
/// of the next u16; otherwise a literal run of `ctrl+1` u16 pixels.
fn rle_encode(pixels: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < pixels.len() {
        let px = pixels[i];
        let mut run = 1;
        while i + run < pixels.len() && run < 128 && pixels[i + run] == px {
            run += 1;
        }
        if run >= 3 {
            out.push(0x80 | (run - 1) as u8);
            out.extend_from_slice(&px.to_le_bytes());
            i += run;
            continue;
        }
        let start = i;
        let mut lit = 0;
        while i < pixels.len() && lit < 128 {
            let mut next_run = 1;
            while i + next_run < pixels.len() && next_run < 3 && pixels[i + next_run] == pixels[i] {
                next_run += 1;
            }
            if next_run >= 3 && lit > 0 {
                break;
            }
            i += 1;
            lit += 1;
        }
        out.push((lit - 1) as u8);
        for &p in &pixels[start..start + lit] {
            out.extend_from_slice(&p.to_le_bytes());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// OS badge liquid-wave bake (must stay in sync with src/wave.rs and with the
// approved design doc/boot-wave-anim-design.md).
// ---------------------------------------------------------------------------

/// Periodic waterline inside the OS capsule for phase `phase` (0..15), source
/// column centre `x` (pixels).  Pure 16-phase loop: phase 16 would equal
/// phase 0, so the helper loops P15 -> P00 with zero seam.  The start-up
/// ramp from the flat rest line is applied at runtime (see `wave_ramp_q8`).
fn surface_y(x: f64, phase: usize) -> f64 {
    let tau = 2.0 * std::f64::consts::PI;
    let u = phase as f64 / PHASES as f64;
    let phase1 = tau * (x - 319.5) / 124.0 - tau * u;
    let phase2 = tau * (x - 319.5) / 58.0 + tau * u + 1.1;
    let tilt = (tau * u).sin();
    373.85 + 3.3 * phase1.sin() + 1.0 * phase2.sin() + 1.15 * ((x - 319.5) / 48.0) * tilt
}

fn lerp3(a: (f64, f64, f64), b: (f64, f64, f64), t: f64) -> (f64, f64, f64) {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

/// Colour of an interior capsule pixel at `dy` pixels below the waterline
/// (before the white `OS` glyph is re-stamped on top).  Matches the approved
/// preview: dark compartment `#14090D`, liquid column `#EF141F -> #D60812`,
/// 1.1 px meniscus highlight `#FF6A6B`.
fn shade_rgb565(dy: f64) -> u16 {
    let dark = (20.0, 9.0, 13.0);
    let cov = ((dy + 0.75) / 1.5).clamp(0.0, 1.0);
    let lt = ((dy - 4.15) / 13.0).clamp(0.0, 1.0);
    let liquid = lerp3((239.0, 20.0, 31.0), (214.0, 8.0, 18.0), lt);
    let c0 = lerp3(dark, liquid, cov);
    let hi = (-((dy - 0.15) / 0.52).powi(2)).exp();
    let ha = (hi * 1.05).min(0.88);
    let c1 = lerp3(c0, (255.0, 106.0, 107.0), ha);
    rgb565(
        c1.0.round().clamp(0.0, 255.0) as u8,
        c1.1.round().clamp(0.0, 255.0) as u8,
        c1.2.round().clamp(0.0, 255.0) as u8,
    )
}

/// Per-pixel alpha (0..=255) of the white `OS` glyph, unmixed from the BMP:
/// glyph pixels mix white over either the dark compartment or red liquid, so
/// the green channel relative to the 14..255 range recovers coverage.
fn extract_glyph_alpha(rgb: &[u8]) -> Vec<(u16, u8)> {
    let mut out = Vec::new();
    for y in 358..386 {
        for x in 297..343 {
            let o = (y * SRC_W + x) * 3;
            let (r, g, b) = (rgb[o], rgb[o + 1], rgb[o + 2]);
            if r > 100 && g > 85 && b > 85 && (r as i32 - g as i32) < 110 {
                let mut a = ((f64::from(g) - 14.0) / (255.0 - 14.0)).clamp(0.0, 1.0);
                if g > 200 && (r as i32 - g as i32) < 40 {
                    a = a.max(0.98);
                }
                let au = (a * 255.0).round() as u8;
                if au > 0 {
                    let idx = ((y - PATCH_Y0) as usize) * PATCH_W + ((x - PATCH_X0) as usize);
                    out.push((idx as u16, au));
                }
            }
        }
    }
    out
}

fn write_wave_tables(out: &PathBuf, rgb: &[u8]) {
    let mut s = String::new();
    writeln!(
        s,
        "// @generated by slot-quickboot/build.rs from card/System/linkSlot/assets/bootlogo.bmp"
    )
    .unwrap();
    writeln!(s, "// Do not edit by hand; edit build.rs instead.").unwrap();
    writeln!(s, "pub const PHASES: usize = {PHASES};").unwrap();
    writeln!(s, "pub const COL_X0: i32 = {COL_X0};").unwrap();
    writeln!(s, "pub const COL_COUNT: usize = {COL_COUNT};").unwrap();
    writeln!(s, "pub const DY_EIGHTH_MIN: i32 = {DY_EIGHTH_MIN};").unwrap();
    writeln!(s, "pub const SHADE_LEN: usize = {SHADE_LEN};").unwrap();

    // Surface waterline table, Q3 fixed point (1/8 source pixel).
    write!(s, "pub const SURFACE_Q3: [i16; {}] = [", PHASES * COL_COUNT).unwrap();
    for phase in 0..PHASES {
        s.push_str("\n    ");
        for col in 0..COL_COUNT {
            let x = f64::from(COL_X0) + col as f64;
            let q3 = (surface_y(x, phase) * 8.0).round() as i16;
            write!(s, "{q3}, ").unwrap();
        }
    }
    s.push_str("\n];\n");

    // Shaded colour ramp keyed by dy in 1/8 px.
    write!(s, "pub const SHADE_RGB565: [u16; {SHADE_LEN}] = [").unwrap();
    for k in 0..SHADE_LEN {
        let dy = (DY_EIGHTH_MIN + k as i32) as f64 / 8.0;
        if k % 12 == 0 {
            s.push_str("\n    ");
        }
        write!(s, "0x{:04x}, ", shade_rgb565(dy)).unwrap();
    }
    s.push_str("\n];\n");

    let glyph = extract_glyph_alpha(rgb);
    writeln!(
        s,
        "pub const GLYPH_ALPHA: &[(u16, u8)] = &[ // {} pixels",
        glyph.len()
    )
    .unwrap();
    for chunk in glyph.chunks(8) {
        s.push_str("    ");
        for (idx, a) in chunk {
            write!(s, "({idx}, {a}), ").unwrap();
        }
        s.push('\n');
    }
    s.push_str("];\n");

    fs::write(out.join("wave_tables.rs"), s).expect("write baked wave tables");
}

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let source = manifest.join("../../card/System/linkSlot/assets/bootlogo.bmp");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed=build.rs");
    let data = fs::read(&source).unwrap_or_else(|e| panic!("read {}: {e}", source.display()));
    let rgb = read_bmp(&data).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
    let pixels = to_rgb565_native(&rgb);
    let rle = rle_encode(&pixels);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("boot_frame.rle"), &rle).expect("write baked boot frame");
    write_wave_tables(&out, &rgb);
    println!("cargo:rustc-env=SLOT_QUICKBOOT_FRAME_RLE_LEN={}", rle.len());
}
