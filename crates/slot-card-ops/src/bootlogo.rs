use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CARD_LOGO: &str = "System/linkSlot/assets/bootlogo.bmp";
pub const USER_LOGO: &str = "linkSlot/Config/bootlogo.bmp";
const LOGO: &str = "bootlogo.bmp";
const ORIGINAL: &str = "bootlogo.baseos.bmp";
const PARTITION: &str = "boot-resource";
const MOUNT: &str = "/tmp/slot-boot-resource";

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    Same,
    Installed,
    Invalid,
}

pub struct Bmp {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<[u8; 3]>,
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

pub fn size(bmp: &[u8]) -> Option<(usize, usize)> {
    if bmp.get(0..2)? != b"BM" || u32_at(bmp, 14)? < 40 {
        return None;
    }
    let w = u32_at(bmp, 18)? as i32;
    let h = u32_at(bmp, 22)? as i32;
    let (w, h) = (w.unsigned_abs() as usize, h.unsigned_abs() as usize);
    ((1..=4096).contains(&w) && (1..=4096).contains(&h)).then_some((w, h))
}

pub fn decode(bmp: &[u8]) -> Option<Bmp> {
    let (width, height) = size(bmp)?;
    if u16_at(bmp, 28)? != 24 || u32_at(bmp, 30)? != 0 {
        return None;
    }
    let top_down = (u32_at(bmp, 22)? as i32) < 0;
    let offset = u32_at(bmp, 10)? as usize;
    let stride = (width * 3 + 3) & !3;
    let data = bmp.get(offset..offset + stride * height)?;
    let mut rgb = Vec::with_capacity(width * height);
    for y in 0..height {
        let row = if top_down { y } else { height - 1 - y };
        for px in data[row * stride..].chunks_exact(3).take(width) {
            rgb.push([px[2], px[1], px[0]]);
        }
    }
    Some(Bmp { width, height, rgb })
}

pub fn encode(img: &Bmp) -> Vec<u8> {
    let stride = (img.width * 3 + 3) & !3;
    let data = stride * img.height;
    let mut out = Vec::with_capacity(54 + data);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + data) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(img.width as i32).to_le_bytes());
    out.extend_from_slice(&(img.height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(data as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..img.height).rev() {
        for c in &img.rgb[y * img.width..(y + 1) * img.width] {
            out.extend_from_slice(&[c[2], c[1], c[0]]);
        }
        out.resize(out.len() + stride - img.width * 3, 0);
    }
    out
}

fn turned(img: &Bmp) -> Bmp {
    let (w, h) = (img.height, img.width);
    let mut rgb = vec![[0; 3]; w * h];
    for y in 0..img.height {
        for x in 0..img.width {
            rgb[(img.width - 1 - x) * w + y] = img.rgb[y * img.width + x];
        }
    }
    Bmp {
        width: w,
        height: h,
        rgb,
    }
}

pub fn compose(wordmark: &Bmp, (width, height): (usize, usize)) -> Option<Bmp> {
    let turned_mark;
    let mark = if height > width {
        turned_mark = turned(wordmark);
        &turned_mark
    } else {
        wordmark
    };
    if mark.width == 0 || mark.height == 0 || width == 0 || height == 0 {
        return None;
    }
    // Fill the panel with the picture: scaling up and cropping the overflow is
    // what the boot screen shows (a centred wordmark would leave a black frame
    // on panels whose aspect differs from the bitmap's).
    Some(cover(mark, (width, height)))
}

/// Scale `img` to cover `(width, height)` without stretching, cropping the
/// overflow and keeping the centre.  Nearest neighbour is enough for a boot
/// picture.
pub fn cover(img: &Bmp, (width, height): (usize, usize)) -> Bmp {
    let mut rgb = Vec::with_capacity(width * height);
    if img.width == 0 || img.height == 0 || width == 0 || height == 0 {
        return Bmp {
            width,
            height,
            rgb,
        };
    }
    let source = img.width as f64 / img.height as f64;
    let target = width as f64 / height as f64;
    let (crop_w, crop_h) = if source > target {
        (((img.height as f64 * target).round() as usize).max(1), img.height)
    } else {
        (img.width, ((img.width as f64 / target).round() as usize).max(1))
    };
    let crop_w = crop_w.min(img.width);
    let crop_h = crop_h.min(img.height);
    let x0 = (img.width - crop_w) / 2;
    let y0 = (img.height - crop_h) / 2;
    for y in 0..height {
        let source_y = y0 + (y * crop_h / height).min(crop_h - 1);
        for x in 0..width {
            let source_x = x0 + (x * crop_w / width).min(crop_w - 1);
            rgb.push(img.rgb[source_y * img.width + source_x]);
        }
    }
    Bmp {
        width,
        height,
        rgb,
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Logo {
    Exact(Vec<u8>),
    Wordmark(Vec<u8>),
}

struct Plan {
    logo: Vec<u8>,
    current: Option<Vec<u8>>,
    original: Option<Vec<u8>>,
}

fn built(logo: &Logo, current: Option<&[u8]>, original: Option<&[u8]>) -> Option<Vec<u8>> {
    match logo {
        Logo::Exact(bytes) => Some(bytes.clone()),
        Logo::Wordmark(bytes) => {
            let mark = decode(bytes)?;
            let panel = original.or(current).and_then(size)?;
            compose(&mark, panel).map(|b| encode(&b))
        }
    }
}

fn plan(logo: &Logo, dir: &Path) -> Result<Plan, Outcome> {
    let current = fs::read(dir.join(LOGO)).ok();
    let original = fs::read(dir.join(ORIGINAL)).ok();
    let logo = built(logo, current.as_deref(), original.as_deref()).ok_or(Outcome::Invalid)?;
    if current.as_deref() == Some(&logo[..]) {
        return Err(Outcome::Same);
    }
    Ok(Plan {
        logo,
        current,
        original,
    })
}

pub fn pending(logo: &Logo, dir: &Path) -> Option<Outcome> {
    plan(logo, dir).err()
}

pub fn install(logo: &Logo, dir: &Path) -> io::Result<Outcome> {
    let Plan {
        logo,
        current,
        original,
    } = match plan(logo, dir) {
        Ok(plan) => plan,
        Err(outcome) => return Ok(outcome),
    };
    if let Some(current) = &current {
        if original.is_none() {
            replace(dir, ORIGINAL, current)?;
        }
        if current.len() == logo.len() {
            overwrite(dir, LOGO, &logo)?;
            return Ok(Outcome::Installed);
        }
    }
    replace(dir, LOGO, &logo)?;
    Ok(Outcome::Installed)
}

fn overwrite(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).open(dir.join(name))?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn replace(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join("bootlogo.tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, dir.join(name))?;
    if cfg!(unix) {
        File::open(dir)?.sync_all()
    } else {
        Ok(())
    }
}

fn solid_black_bmp() -> Vec<u8> {
    encode(&Bmp {
        width: 1,
        height: 1,
        rgb: vec![[0, 0, 0]],
    })
}

pub fn chosen(card: &Path) -> Option<Logo> {
    chosen_with_availability(card, crate::boot_intro::baseos_boot_anim_available())
}

fn chosen_with_availability(card: &Path, animation_available: bool) -> Option<Logo> {
    let intro =
        crate::boot_intro::effective_config_with_availability(card, animation_available);
    if intro.mode == crate::boot_intro::BootIntroMode::GbaBios
        && crate::boot_intro::cache_ready(card)
        && (!intro.fast_resume_only || crate::boot_intro::fast_resume_wanted(card))
    {
        return Some(Logo::Wordmark(solid_black_bmp()));
    }
    if let Ok(logo) = fs::read(card.join(USER_LOGO)) {
        return Some(Logo::Exact(logo));
    }
    let shipped = fs::read(card.join(CARD_LOGO)).ok()?;
    if decode(&shipped).is_none() {
        eprintln!("slot: bootlogo: {CARD_LOGO} is not a 24-bit bmp, skipping it");
        return None;
    }
    Some(Logo::Wordmark(shipped))
}

pub fn refresh(card: &Path) {
    if slot_device::paperplane::is_paperplane() {
        // PaperPlane has no vendor `boot-resource` partition: its boot logo is
        // baked into the kernel image (fbcon logo), so nothing to write here.
        return;
    }
    let Some(logo) = chosen(card) else {
        return;
    };
    let Some(device) = partition(PARTITION) else {
        eprintln!("slot: bootlogo: no {PARTITION} partition");
        return;
    };
    if fs::create_dir_all(MOUNT).is_err()
        || !run("mount", &["-t", "vfat", "-o", "rw,noatime", &device, MOUNT])
    {
        eprintln!("slot: bootlogo: could not mount {device}");
        return;
    }
    match install(&logo, Path::new(MOUNT)) {
        Ok(Outcome::Installed) => eprintln!("slot: bootlogo: installed"),
        Ok(Outcome::Invalid) => eprintln!("slot: bootlogo: no logo fits this panel, left alone"),
        Ok(_) => {}
        Err(e) => eprintln!("slot: bootlogo: {e}"),
    }
    if !run("umount", &[MOUNT]) {
        eprintln!("slot: bootlogo: could not unmount {MOUNT}");
    }
}

fn partition(name: &str) -> Option<String> {
    for entry in fs::read_dir("/sys/class/block").ok()?.flatten() {
        let uevent = fs::read_to_string(entry.path().join("uevent")).unwrap_or_default();
        if uevent.lines().any(|l| l == format!("PARTNAME={name}")) {
            return Some(
                PathBuf::from("/dev")
                    .join(entry.file_name())
                    .display()
                    .to_string(),
            );
        }
    }
    None
}

fn run(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: usize, height: usize, colour: [u8; 3]) -> Bmp {
        Bmp {
            width,
            height,
            rgb: vec![colour; width * height],
        }
    }

    #[test]
    fn compose_fills_the_panel_instead_of_centring_a_smaller_picture() {
        let mark = image(2, 2, [200, 10, 10]);
        let out = compose(&mark, (4, 4)).expect("a 2x2 mark fits a 4x4 panel");
        assert_eq!((out.width, out.height), (4, 4));
        assert!(
            out.rgb.iter().all(|pixel| *pixel == [200, 10, 10]),
            "the panel must be all picture, no background fill"
        );
    }

    #[test]
    fn cover_crops_the_overflow_instead_of_letterboxing() {
        // 4x2: columns 0-1 blue, 2-3 red.  A 2x2 panel keeps the centre two
        // columns (1 and 2), so the black frame never appears.
        let mut img = image(4, 2, [0, 0, 255]);
        for y in 0..2 {
            for x in 2..4 {
                img.rgb[y * 4 + x] = [255, 0, 0];
            }
        }
        let out = cover(&img, (2, 2));
        assert_eq!(out.rgb[0], [0, 0, 255]);
        assert_eq!(out.rgb[1], [255, 0, 0]);
    }

    #[test]
    fn cover_upscales_a_one_pixel_picture_to_fill_the_panel() {
        let out = cover(&image(1, 1, [1, 2, 3]), (3, 2));
        assert_eq!((out.width, out.height), (3, 2));
        assert!(out.rgb.iter().all(|pixel| *pixel == [1, 2, 3]));
    }

    #[test]
    fn stale_gba_animation_does_not_black_out_the_bootlogo_on_stock_baseos() {
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let card = dir.path();
        let cfg = crate::boot_intro::BootIntroConfig {
            mode: crate::boot_intro::BootIntroMode::GbaBios,
            ..Default::default()
        };
        crate::boot_intro::write_config(card, &cfg).unwrap();
        let metadata = card.join("linkSlot/Metadata");
        fs::create_dir_all(&metadata).unwrap();
        let mut anim = vec![0u8; 20];
        anim[0..4].copy_from_slice(b"SBAN");
        anim[4..6].copy_from_slice(&1u16.to_le_bytes());
        anim[12..14].copy_from_slice(&180u16.to_le_bytes());
        anim[16..20].copy_from_slice(&2u32.to_le_bytes());
        fs::write(metadata.join("gba_boot.anim"), anim).unwrap();
        let mut wav = vec![0u8; 28];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        wav[24..28].copy_from_slice(&48_000u32.to_le_bytes());
        fs::write(metadata.join("gba_boot.wav"), wav).unwrap();
        let user_logo = card.join(USER_LOGO);
        fs::create_dir_all(user_logo.parent().unwrap()).unwrap();
        let normal_logo = b"normal-user-logo".to_vec();
        let mut file = File::create(&user_logo).unwrap();
        file.write_all(&normal_logo).unwrap();
        drop(file);

        assert!(
            matches!(chosen_with_availability(card, true), Some(Logo::Wordmark(_))),
            "modified BaseOS should still use the black logo behind the BIOS animation"
        );
        match chosen_with_availability(card, false) {
            Some(Logo::Exact(bytes)) => assert_eq!(bytes, normal_logo),
            _ => panic!("stock BaseOS reused the stale animation's black bootlogo"),
        }
    }
}
