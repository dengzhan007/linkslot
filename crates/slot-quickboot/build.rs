//! Bake the existing 640x480 boot logo into a compact RGB565 RLE asset.
//! The device helper only decodes bytes already in its binary: no PNG/BMP
//! decoder, font engine or card read is put in front of its first frame.

use std::env;
use std::fs;
use std::path::PathBuf;

const SRC_W: usize = 640;
const SRC_H: usize = 480;
const OUT_W: usize = 320;
const OUT_H: usize = 240;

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

fn downsample_rgb565(rgb: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(OUT_W * OUT_H);
    for y in 0..OUT_H {
        for x in 0..OUT_W {
            let mut sum = [0u32; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let at = ((y * 2 + dy) * SRC_W + x * 2 + dx) * 3;
                    for c in 0..3 {
                        sum[c] += u32::from(rgb[at + c]);
                    }
                }
            }
            out.push(rgb565(
                (sum[0] / 4) as u8,
                (sum[1] / 4) as u8,
                (sum[2] / 4) as u8,
            ));
        }
    }
    out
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

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let source = manifest.join("../../card/System/linkSlot/assets/bootlogo.bmp");
    println!("cargo:rerun-if-changed={}", source.display());
    let data = fs::read(&source).unwrap_or_else(|e| panic!("read {}: {e}", source.display()));
    let rgb = read_bmp(&data).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
    let pixels = downsample_rgb565(&rgb);
    let rle = rle_encode(&pixels);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("boot_frame.rle"), &rle).expect("write baked boot frame");
    println!("cargo:rustc-env=SLOT_QUICKBOOT_FRAME_RLE_LEN={}", rle.len());
}
