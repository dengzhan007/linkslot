//! Dynamic boot font subsetting and background full-face loader.
//!
//! Dynamic boot font subsetting and background full-face loader.
//!
//! Strategy A:
//! - On boot, `install_cached_boot_font` checks whether
//!   `linkSlot/Metadata/font-boot.ttf` matches the active full font (either the
//!   active theme pack's `font.{otf,ttf,ttc}` or the card's default
//!   `System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf`). When it matches,
//!   the tiny (~300-500 KB) cached subset is parsed in ~120-150 ms instead of
//!   the embedded subset (~600 ms) or a multi-MB theme font.
//! - The frontend boots with the narrow embedded subset (printable ASCII,
//!   punctuation and every non-ASCII character in the translations and Rust
//!   sources).  The full 7.4 MB face ships on the card and is parsed on a
//!   low-priority worker once the first frame is up; every face rebuilt
//!   afterwards uses it, so rare titles keep their glyphs without paying the
//!   parse on the boot path.  The worker reports a terminal Ready/Failed state so
//!   the UI can fall back to the embedded face when the file is missing, broken
//!   or stalls instead of hiding dynamic titles forever.
//! - After the first frame settles, `FullFace::spawn` loads the active full
//!   font on a low-priority worker so rare glyphs are always available, and
//!   regenerates `font-boot.ttf` whenever the active font or the card's game
//!   titles change.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use allsorts::binary::read::ReadScope;
use allsorts::font::{Font, MatchingPresentation};
use allsorts::font_data::FontData;
use allsorts::subset::{subset, CmapTarget, SubsetProfile};
use sha2::{Digest, Sha256};

const CARD_FACE: &str = "System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf";
const BOOT_SUBSET_FILE: &str = "linkSlot/Metadata/font-boot.ttf";
const BOOT_SUBSET_SIG: &str = "linkSlot/Metadata/font-boot.sig";
const SIG_VERSION: &str = "v2";

#[derive(Debug, Clone)]
struct ActiveSource {
    tag: String,
    path: PathBuf,
    len: u64,
    mtime_secs: u64,
    is_theme_pack: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SubsetSig {
    tag: String,
    len: u64,
    mtime_secs: u64,
    chars_hash: String,
}

impl SubsetSig {
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()?.trim() != SIG_VERSION {
            return None;
        }
        let tag = lines.next()?.trim().to_string();
        let len = lines.next()?.trim().parse::<u64>().ok()?;
        let mtime_secs = lines.next()?.trim().parse::<u64>().ok()?;
        let chars_hash = lines.next()?.trim().to_string();
        if tag.is_empty() || chars_hash.is_empty() {
            return None;
        }
        Some(Self {
            tag,
            len,
            mtime_secs,
            chars_hash,
        })
    }

    fn format(&self) -> String {
        format!(
            "{SIG_VERSION}\n{}\n{}\n{}\n{}\n",
            self.tag, self.len, self.mtime_secs, self.chars_hash
        )
    }

    fn matches_source(&self, source: &ActiveSource) -> bool {
        self.tag == source.tag && self.len == source.len && self.mtime_secs == source.mtime_secs
    }
}

fn active_source(root: &Path) -> Option<ActiveSource> {
    let (tag, path, is_theme_pack) = if let Some(pack) = crate::theme_pack::active(root) {
        if let Some(font) = pack.font() {
            (format!("mod:{}", pack.id), font, true)
        } else {
            let default_path = root.join(CARD_FACE);
            if !default_path.is_file() {
                return None;
            }
            ("card:default".to_string(), default_path, false)
        }
    } else {
        let default_path = root.join(CARD_FACE);
        if !default_path.is_file() {
            return None;
        }
        ("card:default".to_string(), default_path, false)
    };
    let meta = std::fs::metadata(&path).ok()?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(ActiveSource {
        tag,
        path,
        len: meta.len(),
        mtime_secs,
        is_theme_pack,
    })
}

fn read_sig(root: &Path) -> Option<SubsetSig> {
    let text = std::fs::read_to_string(root.join(BOOT_SUBSET_SIG)).ok()?;
    SubsetSig::parse(&text)
}

/// True when `linkSlot/Metadata/font-boot.ttf` exists and its source signature
/// matches the currently active full font (default card font or active theme
/// pack font). Used by `App::boot` to avoid synchronously parsing a multi-MB
/// theme pack font when the cached boot subset already matches it.
pub fn boot_subset_matches_active(root: &Path) -> bool {
    let Some(source) = active_source(root) else {
        return false;
    };
    let Some(sig) = read_sig(root) else {
        return false;
    };
    if !sig.matches_source(&source) {
        return false;
    }
    std::fs::metadata(root.join(BOOT_SUBSET_FILE))
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// Install the cached dynamic boot subset if it matches the active full font.
/// Returns `true` when installed; otherwise callers fall back to the embedded
/// subset or synchronous theme-pack load.
pub fn install_cached_boot_font(root: &Path) -> bool {
    let Some(source) = active_source(root) else {
        return false;
    };
    let Some(sig) = read_sig(root) else {
        return false;
    };
    if !sig.matches_source(&source) {
        return false;
    }
    let path = root.join(BOOT_SUBSET_FILE);
    match std::fs::read(&path) {
        Ok(bytes) if !bytes.is_empty() => slot_ui::install_boot_font(bytes),
        _ => false,
    }
}

fn insert_char_and_upper(set: &mut BTreeSet<char>, ch: char) {
    if ch.is_control() {
        return;
    }
    set.insert(ch);
    for up in ch.to_uppercase() {
        if !up.is_control() {
            set.insert(up);
        }
    }
}

/// Collect the minimal character set needed to draw the entire UI and every
/// game/folder name on the card without any missing glyphs.
pub fn collect_required_chars(extra_texts: &[String]) -> BTreeSet<char> {
    let mut chars = BTreeSet::new();
    // Printable ASCII
    for cp in 0x20u32..=0x7E {
        if let Some(ch) = char::from_u32(cp) {
            chars.insert(ch);
        }
    }
    // Common Latin-1 symbols (×, ·, ©, °, etc.)
    for cp in 0x00A0u32..=0x00FF {
        if let Some(ch) = char::from_u32(cp) {
            chars.insert(ch);
        }
    }
    // General punctuation (—, …, “, ”, •, etc.)
    for cp in 0x2000u32..=0x206F {
        if let Some(ch) = char::from_u32(cp) {
            chars.insert(ch);
        }
    }
    // Arrows (← ↑ → ↓)
    for cp in 0x2190u32..=0x2199 {
        if let Some(ch) = char::from_u32(cp) {
            chars.insert(ch);
        }
    }
    // CJK symbols & punctuation (、。〈〉《》「」『』【】)
    for cp in 0x3000u32..=0x303F {
        if let Some(ch) = char::from_u32(cp) {
            chars.insert(ch);
        }
    }
    // Fullwidth ASCII & punctuation
    for cp in 0xFF00u32..=0xFFEF {
        if let Some(ch) = char::from_u32(cp) {
            chars.insert(ch);
        }
    }
    // All embedded UI translations (both zh-CN and en-US)
    for (_, _, json) in slot_i18n::domains() {
        for ch in json.chars() {
            insert_char_and_upper(&mut chars, ch);
        }
    }
    // UI literals outside i18n JSON (playtime, clock, shelf headers, about credits, etc.)
    for ch in concat!(
        "中文切换脚本编码成就解锁开关无默认街机卡带正在载入已插卡自由游玩投币游玩",
        "不足分钟小时年月日天前刚刚昨天秒次未知设备游戏库最近文件夹模式",
        "泡面仲冬临沧的十一月林中一滴水无聊的乌贼免费使用本软件完全禁止倒卖如为付费购买请立即退款",
    )
    .chars()
    {
        insert_char_and_upper(&mut chars, ch);
    }
    // All game titles, stems, and folder names on the card
    for text in extra_texts {
        for ch in text.chars() {
            insert_char_and_upper(&mut chars, ch);
        }
    }
    chars
}

fn chars_hash(chars: &BTreeSet<char>) -> String {
    let mut hasher = Sha256::new();
    for &ch in chars {
        hasher.update((ch as u32).to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Subset a TrueType/OpenType/TTC font buffer to only the glyphs required by
/// `chars`, preserving a Unicode `cmap` table for `fontdue`.
pub fn subset_font_bytes(bytes: &[u8], chars: &BTreeSet<char>) -> Result<Vec<u8>, String> {
    let scope = ReadScope::new(bytes);
    let font_file = scope
        .read::<FontData<'_>>()
        .map_err(|e| format!("parse font data: {e}"))?;
    let provider = font_file
        .table_provider(0)
        .map_err(|e| format!("read font table provider: {e}"))?;
    let mut font = Font::new(provider).map_err(|e| format!("load font tables: {e}"))?;

    let mut gid_set = BTreeSet::new();
    gid_set.insert(0u16); // .notdef MUST be present and first
    for &ch in chars {
        let (gid, _) = font.lookup_glyph_index(ch, MatchingPresentation::NotRequired, None);
        if gid != 0 {
            gid_set.insert(gid);
        }
    }
    if gid_set.len() <= 1 {
        return Err("no matching glyphs found in source font".into());
    }
    let glyph_ids: Vec<u16> = gid_set.into_iter().collect();
    let out = subset(
        &font.font_table_provider,
        &glyph_ids,
        &SubsetProfile::Minimal,
        CmapTarget::Unicode,
    )
    .map_err(|e| format!("subset font: {e:?}"))?;
    if out.is_empty() {
        return Err("subsetter produced empty output".into());
    }
    Ok(out)
}

fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// How long the UI waits after the full-face worker starts before revealing
/// titles with the embedded face instead of keeping the skeleton/placeholder.
/// The historical parse on the H700 is ~1.7 s; 4 s leaves room for SD reads
/// while still bounding a stuck/missing worker.
pub const FULL_FACE_UI_TIMEOUT: Duration = Duration::from_secs(4);

const STATE_LOADING: u8 = 0;
const STATE_READY: u8 = 1;
const STATE_FAILED: u8 = 2;

/// Watches a worker that parses the active full face from the card and keeps
/// `linkSlot/Metadata/font-boot.ttf` up to date for subsequent boots.
pub struct FullFace {
    done: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    started: Instant,
}

impl FullFace {
    /// Start parsing the active full face (theme pack font if enabled, else
    /// `<root>/System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf`) on a
    /// low-priority worker, and regenerate the dynamic boot subset cache when
    /// needed.  Never blocks; a missing or bad file marks the worker Failed so
    /// the UI can fall back to the embedded subset.
    pub fn spawn(root: &Path, extra_texts: Vec<String>) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(STATE_LOADING));
        let started = Instant::now();
        let flag = done.clone();
        let status = state.clone();
        let root_buf = root.to_path_buf();
        let debug = crate::diag::enabled(root, crate::linkcfg::LogLevel::Debug);
        let spawned = std::thread::Builder::new()
            .name("slot-full-font".into())
            .spawn(move || {
                let worker_started = Instant::now();
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                }
                let Some(source) = active_source(&root_buf) else {
                    status.store(STATE_FAILED, Ordering::Release);
                    if debug {
                        crate::diag::write(
                            &root_buf,
                            crate::linkcfg::LogLevel::Debug,
                            "font",
                            format!(
                                "full face not present: {}",
                                root_buf.join(CARD_FACE).display()
                            ),
                        );
                    }
                    return;
                };
                let bytes = match std::fs::read(&source.path) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        status.store(STATE_FAILED, Ordering::Release);
                        eprintln!(
                            "slot: font: full face: {}: {error}",
                            source.path.display()
                        );
                        return;
                    }
                };
                // If a theme pack's full face was already installed synchronously
                // on first boot (before the cache existed), skip re-parsing it
                // into FULL_FONT; otherwise install it so rare glyphs take over.
                if source.is_theme_pack && slot_ui::pack_face_loaded() {
                    status.store(STATE_READY, Ordering::Release);
                    flag.store(true, Ordering::Release);
                } else if slot_ui::install_full_font(bytes.clone()) {
                    status.store(STATE_READY, Ordering::Release);
                    flag.store(true, Ordering::Release);
                    eprintln!(
                        "slot: font: full face installed in {:.1} ms",
                        worker_started.elapsed().as_secs_f64() * 1000.0
                    );
                } else {
                    // Rejection is logged by slot-ui; mark the worker so the boot
                    // UI does not wait for a result that will never arrive.
                    status.store(STATE_FAILED, Ordering::Release);
                }
                // Keep `linkSlot/Metadata/font-boot.ttf` in sync with the active
                // font and the card's current game/folder names.
                let chars = collect_required_chars(&extra_texts);
                let wanted_sig = SubsetSig {
                    tag: source.tag.clone(),
                    len: source.len,
                    mtime_secs: source.mtime_secs,
                    chars_hash: chars_hash(&chars),
                };
                let subset_path = root_buf.join(BOOT_SUBSET_FILE);
                let up_to_date = read_sig(&root_buf).as_ref() == Some(&wanted_sig)
                    && std::fs::metadata(&subset_path)
                        .map(|m| m.is_file() && m.len() > 0)
                        .unwrap_or(false);
                if up_to_date {
                    return;
                }
                let t0 = Instant::now();
                match subset_font_bytes(&bytes, &chars) {
                    Ok(subset_bytes) => {
                        let out_len = subset_bytes.len();
                        if let Err(err) = atomic_write(&subset_path, &subset_bytes) {
                            eprintln!("slot: font: write boot subset failed: {err}");
                            return;
                        }
                        if let Err(err) = atomic_write(
                            &root_buf.join(BOOT_SUBSET_SIG),
                            wanted_sig.format().as_bytes(),
                        ) {
                            eprintln!("slot: font: write boot subset sig failed: {err}");
                            return;
                        }
                        eprintln!(
                            "slot: font: boot subset updated ({} -> {} bytes, {} chars, {} ms)",
                            bytes.len(),
                            out_len,
                            chars.len(),
                            t0.elapsed().as_millis()
                        );
                    }
                    Err(err) => {
                        eprintln!("slot: font: boot subset build failed: {err}");
                    }
                }
            });
        if spawned.is_err() {
            state.store(STATE_FAILED, Ordering::Release);
            eprintln!("slot: font: full face: could not start the loader");
        }
        Self {
            done,
            state,
            started,
        }
    }

    /// True once, when the worker installed the full face; call once a frame
    /// and rebuild the text faces when it returns true.
    pub fn take_done(&self) -> bool {
        self.done.swap(false, Ordering::AcqRel)
    }

    /// True when the worker finished without installing the full face (missing
    /// file, read error, rejected font or failed thread start).
    pub fn failed(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_FAILED
    }

    /// True once the worker successfully installed the full face.
    pub fn ready(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_READY
    }

    /// When the worker was started; UI fallback timeouts count from here.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// Whether this worker has been running longer than `timeout` at `now`.
    pub fn timed_out_at(&self, timeout: Duration, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= timeout
    }

    /// Whether this worker has been running longer than `timeout`.
    pub fn timed_out(&self, timeout: Duration) -> bool {
        self.started.elapsed() >= timeout
    }
}

/// One-shot decision produced by [`BootReveal::poll`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FullFaceUpdate {
    /// Still waiting, or the transition was already requested.
    None,
    /// The full face just became available (once per worker).
    Ready,
    /// The worker failed or timed out; reveal the embedded fallback (once).
    Fallback,
}

/// Shared boot-loop state for the full-face worker.  Keeps the Ready/Fallback
/// decisions idempotent so repeated frames never re-trigger a fade or log, and
/// still reports a late Ready after a timeout fallback so the UI can upgrade
/// from the embedded face to the full one.
pub struct BootReveal {
    timeout: Duration,
    full_font_ready: bool,
    fallback_started: bool,
}

impl BootReveal {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            full_font_ready: false,
            fallback_started: false,
        }
    }

    pub fn full_font_ready(&self) -> bool {
        self.full_font_ready
    }

    pub fn fallback_started(&self) -> bool {
        self.fallback_started
    }

    /// Poll the worker once per frame.  `face` is `None` until the boot loop
    /// satisfies its spawn condition (first UI frame + boost/settle guards):
    /// that is still Waiting, never a timeout.
    pub fn poll(&mut self, face: Option<&FullFace>, now: Instant) -> FullFaceUpdate {
        let Some(face) = face else {
            return FullFaceUpdate::None;
        };
        if !self.full_font_ready && face.take_done() {
            self.full_font_ready = true;
            return FullFaceUpdate::Ready;
        }
        if !self.full_font_ready
            && !self.fallback_started
            && (face.failed() || face.timed_out_at(self.timeout, now))
        {
            self.fallback_started = true;
            return FullFaceUpdate::Fallback;
        }
        FullFaceUpdate::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn wait_until(mut check: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn fake_face(started: Instant) -> (FullFace, Arc<AtomicBool>, Arc<AtomicU8>) {
        let done = Arc::new(AtomicBool::new(false));
        let state = Arc::new(AtomicU8::new(STATE_LOADING));
        (
            FullFace {
                done: done.clone(),
                state: state.clone(),
                started,
            },
            done,
            state,
        )
    }

    #[test]
    fn a_missing_full_face_reports_failed_instead_of_loading_forever() {
        let dir = tempfile::tempdir().expect("tempdir");
        let face = FullFace::spawn(dir.path(), Vec::new());
        assert!(
            wait_until(|| face.failed()),
            "missing file must settle as Failed"
        );
        assert!(!face.ready());
        assert!(!face.take_done());
    }

    #[test]
    fn a_bad_full_face_file_reports_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(CARD_FACE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0u8; 64]).unwrap();
        let face = FullFace::spawn(dir.path(), Vec::new());
        assert!(wait_until(|| face.failed()), "garbage font must fail");
        assert!(!face.take_done());
    }

    #[test]
    fn boot_reveal_reports_fallback_once_for_failure_and_repeated_polls() {
        let dir = tempfile::tempdir().expect("tempdir");
        let face = FullFace::spawn(dir.path(), Vec::new());
        let mut reveal = BootReveal::new(Duration::from_secs(4));
        assert_eq!(reveal.poll(None, Instant::now()), FullFaceUpdate::None);
        assert!(!reveal.fallback_started());
        assert!(wait_until(|| reveal.poll(Some(&face), Instant::now()) == FullFaceUpdate::Fallback));
        assert!(reveal.fallback_started());
        for _ in 0..5 {
            assert_eq!(reveal.poll(Some(&face), Instant::now()), FullFaceUpdate::None);
        }
    }

    #[test]
    fn boot_reveal_falls_back_on_timeout_then_upgrades_on_late_ready() {
        let now = Instant::now();
        let started = now - Duration::from_secs(5);
        let (face, done, state) = fake_face(started);
        let mut reveal = BootReveal::new(Duration::from_secs(4));
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::Fallback);
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::None);

        // The worker finishes after the fallback already started.
        state.store(STATE_READY, Ordering::Release);
        done.store(true, Ordering::Release);
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::Ready);
        assert!(reveal.full_font_ready());
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::None);
        assert_eq!(reveal.poll(Some(&face), now), FullFaceUpdate::None);
    }

    #[test]
    fn boot_reveal_does_not_timeout_before_the_worker_is_spawned() {
        let mut reveal = BootReveal::new(Duration::from_secs(4));
        let later = Instant::now() + Duration::from_secs(30);
        assert_eq!(reveal.poll(None, later), FullFaceUpdate::None);
        assert!(!reveal.fallback_started());
    }
}

#[cfg(test)]
mod subset_tests {
    use super::*;

    #[test]
    fn subset_font_parses_and_rasterises_with_fontdue() {
        let font_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../slot-ui/assets/SlotSimplifiedChinese.ttf");
        // Production subsets the card's full 7.4 MB face; the merged branch's
        // embedded narrow UI font is already a subset and cannot shrink the
        // same way.
        let full = std::fs::read(&font_path).expect("read full ui font");
        let chars = collect_required_chars(&[
            "超级马里奥兄弟".to_string(),
            "口袋妖怪 绿宝石".to_string(),
        ]);
        let sub = subset_font_bytes(&full, &chars).expect("subset font");
        assert!(
            sub.len() < full.len() / 2,
            "expected subset ({} B) to be less than half of source ({} B)",
            sub.len(),
            full.len()
        );
        let parsed = fontdue::Font::from_bytes(
            sub,
            fontdue::FontSettings {
                load_substitutions: false,
                ..fontdue::FontSettings::default()
            },
        )
        .expect("fontdue parses subset");
        for ch in ['A', '9', '超', '级', '宝', '石', '中', '文', '足', '分', '钟', '小', '时'] {
            assert_ne!(
                parsed.lookup_glyph_index(ch),
                0,
                "missing glyph for '{ch}' in subset"
            );
            let (metrics, cov) = parsed.rasterize(ch, 16.0);
            assert!(metrics.width > 0 && !cov.is_empty(), "empty bitmap for '{ch}'");
        }
    }

    #[test]
    fn subset_sig_round_trip() {
        let sig = SubsetSig {
            tag: "mod:retro-pixel".into(),
            len: 7_412_345,
            mtime_secs: 1_765_000_000,
            chars_hash: "0123456789abcdef".into(),
        };
        assert_eq!(SubsetSig::parse(&sig.format()), Some(sig));
    }
}
