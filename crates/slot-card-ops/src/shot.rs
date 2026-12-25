//! 整屏截图：把合成后的画面存成卡上的 PNG。
//!
//! 像素来自 `Compositor::read_default_frame`：`compose()` 已经画完边框、遮罩
//! 和游戏画面，`end_frame()` 已经把结果 blit 到默认帧缓冲，所以读到的就是面板
//! 上那一帧。读必须在渲染线程（GL 上下文在那儿），PNG 编码与写卡交给短命的
//! `slot-shot` 线程，一次按键的代价只有一次读回。
//!
//! 目录布局（公共区是用户资产，私有区是可随时删的缩略图缓存）：
//!
//! ```text
//! Screenshots/<机种>/<stem>/<stamp>.png              整屏原图
//! linkSlot/Metadata/shots/<机种>/<stem>/<stamp>.png  半尺寸缩略图
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use slot_store::Platform;

/// 卡上的截图目录（公共区，见 `doc/slot目录规范.md`）。
pub const DIR: &str = "Screenshots";
/// 缩略图缓存（私有区，删了只影响网页预览）。
pub const THUMB_DIR: &str = "linkSlot/Metadata/shots";
/// 同一秒内最多试几个文件名。
const MAX_TRIES: u32 = 10;
/// 缩略图相对原图缩小几倍（2 = 半尺寸）。
const THUMB_DIVISOR: u32 = 2;

/// 一次截图的两个落点。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub path: PathBuf,
    pub thumb: PathBuf,
    /// 相对卡根的路径，日志和页面都用它。
    pub rel: String,
}

/// 给这次截图挑一个还没被占用的文件名。
///
/// `stamp` 是本地时间（和存档 state 的命名同一套格式），同一秒的第二张追加
/// `-2`、`-3`。调用方保证同一时刻只有一张截图在飞，所以「文件存在」就是唯一
/// 的竞争条件。
pub fn target(root: &Path, platform: Platform, stem: &str, stamp: &str) -> Option<Job> {
    let platform = platform.dir_name();
    let dir = format!("{DIR}/{platform}/{stem}");
    for try_no in 1..=MAX_TRIES {
        let name = if try_no == 1 {
            format!("{stamp}.png")
        } else {
            format!("{stamp}-{try_no}.png")
        };
        let rel = format!("{dir}/{name}");
        let path = root.join(&rel);
        if path.exists() {
            continue;
        }
        let thumb = root
            .join(THUMB_DIR)
            .join(platform)
            .join(stem)
            .join(&name);
        return Some(Job { path, thumb, rel });
    }
    None
}

/// RGBA → RGB PNG。屏幕是不透明的，alpha 直接丢掉。
pub fn encode(rgba: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let n = (w as usize).checked_mul(h as usize)?;
    if n == 0 || rgba.len() < n * 4 {
        return None;
    }
    let mut rgb = Vec::with_capacity(n * 3);
    for px in rgba[..n * 4].chunks_exact(4) {
        rgb.extend_from_slice(&px[..3]);
    }

    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    // 720×480 的一帧在 H700 上按默认压缩要几百毫秒；截图是随手拍，快比小重要。
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().ok()?;
    writer.write_image_data(&rgb).ok()?;
    writer.finish().ok()?;
    Some(out)
}

/// 2×2 盒式平均，得到半尺寸的缩略图（奇数边裁掉最后一行/列）。
pub fn halve(rgba: &[u8], w: u32, h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (sw, sh) = (w / THUMB_DIVISOR, h / THUMB_DIVISOR);
    if sw == 0 || sh == 0 {
        return None;
    }
    let stride = w as usize * 4;
    if rgba.len() < stride * h as usize {
        return None;
    }
    let mut out = Vec::with_capacity(sw as usize * sh as usize * 4);
    for y in 0..sh as usize {
        for x in 0..sw as usize {
            let mut sum = [0u32; 4];
            for dy in 0..2 {
                let row = (y * 2 + dy) * stride;
                for dx in 0..2 {
                    let at = row + (x * 2 + dx) * 4;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u32::from(rgba[at + channel]);
                    }
                }
            }
            for total in sum {
                out.push((total / 4) as u8);
            }
        }
    }
    Some((sw, sh, out))
}

/// 同步写一张截图（原图 + 缩略图）。返回原图是否写成。
pub fn save(job: &Job, rgba: &[u8], size: (u32, u32)) -> bool {
    let Some(png) = encode(rgba, size.0, size.1) else {
        return false;
    };
    if slot_store::atomic_write(&job.path, &png).is_err() {
        return false;
    }
    if let Some((w, h, small)) = halve(rgba, size.0, size.1) {
        if let Some(thumb) = encode(&small, w, h) {
            // 缩略图只是缓存：写不进去不算截图失败，网页会回退到大图。
            let _ = slot_store::atomic_write(&job.thumb, &thumb);
        }
    }
    true
}

/// 把编码 + 写卡丢到后台线程，返回时卡上还没有这张图。
pub fn spawn(job: Job, rgba: Vec<u8>, size: (u32, u32), status: Arc<Status>) {
    let _ = std::thread::Builder::new()
        .name("slot-shot".into())
        .spawn(move || {
            let ok = save(&job, &rgba, size);
            if !ok {
                eprintln!("slot: shot: 写不进 {}", job.rel);
            }
            status.finish(ok);
        });
}

/// 截图的状态：在飞一张，成功/失败各计数。
///
/// 主循环每帧比一下计数就知道该不该弹 toast；成功的提示只在真正落盘之后才
/// 出现，所以它不会骗人。
#[derive(Default, Debug)]
pub struct Status {
    pending: AtomicUsize,
    saved: AtomicU64,
    failed: AtomicU64,
}

impl Status {
    /// 抢占唯一的一张名额；已经有一张在飞时返回 `false`。
    pub fn begin(&self) -> bool {
        self.pending
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn finish(&self, ok: bool) {
        if ok {
            self.saved.fetch_add(1, Ordering::Relaxed);
        } else {
            self.failed.fetch_add(1, Ordering::Relaxed);
        }
        self.pending.store(0, Ordering::Release);
    }

    /// 放掉一个名额但不记成绩：请求没等到渲染就作废了（比如正在关机）。
    pub fn cancel(&self) {
        self.pending.store(0, Ordering::Release);
    }

    /// `(已存, 失败)` 累计计数。
    pub fn counts(&self) -> (u64, u64) {
        (
            self.saved.load(Ordering::Relaxed),
            self.failed.load(Ordering::Relaxed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder.read_info().expect("png header");
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).expect("png data");
        buf.truncate(info.buffer_size());
        (info.width, info.height, buf)
    }

    #[test]
    fn encodes_the_pixels_it_was_given() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0];
        let png = encode(&rgba, 2, 1).expect("encode");
        let (w, h, rgb) = decode(&png);
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgb, vec![255, 0, 0, 0, 255, 0]);
    }

    #[test]
    fn a_short_buffer_is_refused() {
        assert!(encode(&[0; 8], 2, 2).is_none());
        assert!(halve(&[0; 8], 2, 2).is_none());
    }

    #[test]
    fn halving_averages_each_two_by_two_block() {
        // 4×4，左上 2×2 全红，其余全蓝。
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for y in 0..2 {
            for x in 0..2 {
                let at = (y * 4 + x) * 4;
                rgba[at..at + 4].copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        for y in 0..4 {
            for x in 0..4 {
                if x >= 2 || y >= 2 {
                    let at = (y * 4 + x) * 4;
                    rgba[at..at + 4].copy_from_slice(&[0, 0, 255, 255]);
                }
            }
        }
        let (w, h, small) = halve(&rgba, 4, 4).expect("halve");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&small[0..4], &[255, 0, 0, 255]);
        assert_eq!(&small[4..8], &[0, 0, 255, 255]);
    }

    #[test]
    fn the_same_second_gets_a_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let first = target(dir.path(), Platform::Gba, "Emerald", "2026-12-13_22-31-05")
            .expect("first target");
        assert!(first.rel.ends_with("Screenshots/GBA/Emerald/2026-12-13_22-31-05.png"));
        std::fs::create_dir_all(first.path.parent().expect("parent")).unwrap();
        std::fs::write(&first.path, b"x").unwrap();

        let second = target(dir.path(), Platform::Gba, "Emerald", "2026-12-13_22-31-05")
            .expect("second target");
        assert!(second.rel.ends_with("2026-12-13_22-31-05-2.png"));
        assert_ne!(first.path, second.path);
    }

    #[test]
    fn a_shot_writes_both_the_picture_and_its_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let job = target(dir.path(), Platform::Fc, "Contra", "2026-12-13_22-31-05")
            .expect("target");
        let rgba = vec![0x40u8; 4 * 4 * 4];
        assert!(save(&job, &rgba, (4, 4)));
        assert!(job.path.is_file(), "原图没写出来");
        assert!(job.thumb.is_file(), "缩略图没写出来");

        let (w, h, _) = decode(&std::fs::read(&job.path).unwrap());
        assert_eq!((w, h), (4, 4));
        let (tw, th, _) = decode(&std::fs::read(&job.thumb).unwrap());
        assert_eq!((tw, th), (2, 2));
    }

    #[test]
    fn only_one_shot_flies_at_a_time() {
        let status = Status::default();
        assert!(status.begin());
        assert!(!status.begin(), "第二张不该同时起飞");
        status.finish(true);
        assert_eq!(status.counts(), (1, 0));
        assert!(status.begin(), "落盘之后应该能再截");
        status.finish(false);
        assert_eq!(status.counts(), (1, 1));
    }
}
