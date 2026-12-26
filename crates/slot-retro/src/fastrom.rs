//! One-slot sparse ROM image cache for Fast-Resume.
//!
//! Flash-cartridge ROMs are frequently zero-padded (the test ROM is 32 MiB
//! with 4,146 whole 4 KiB zero pages). Store a small header, a page bitmap and
//! only the non-zero pages, with zero runs inside those pages encoded as
//! `00 + LEB128 length`; loading rebuilds the exact original byte image. This
//! is deliberately not a general compressor: building costs one scan and one
//! sequential write, and reconstruction is zero-fill, run expansion and copies.

use std::fs::{self, File};
use std::io::{self, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Instant, UNIX_EPOCH};

const MAGIC_V1: &[u8; 8] = b"LSFRZ001";
const MAGIC: &[u8; 8] = b"LSFRZ002";
const PAGE_SIZE: usize = 4096;
const MAX_ROM_BYTES: u64 = 32 * 1024 * 1024;
const FIXED_HEADER_BYTES: usize = 48;
const CACHE_ENV: &str = "SLOT_FASTROM_CACHE";
const PRELOAD_ENV: &str = "SLOT_FASTROM_PRELOAD";
const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;

static CACHE_PATH: OnceLock<PathBuf> = OnceLock::new();
static RUNTIME_ENABLED: AtomicBool = AtomicBool::new(true);

struct PreloadState {
    active: bool,
    path: Option<PathBuf>,
    bytes: Option<(PathBuf, Vec<u8>)>,
}

static PRELOADED: OnceLock<(Mutex<PreloadState>, Condvar)> = OnceLock::new();

fn preload_container() -> &'static (Mutex<PreloadState>, Condvar) {
    PRELOADED.get_or_init(|| {
        (
            Mutex::new(PreloadState {
                active: false,
                path: None,
                bytes: None,
            }),
            Condvar::new(),
        )
    })
}

fn preload_enabled() -> bool {
    !std::env::var(PRELOAD_ENV)
        .ok()
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        })
}

/// Reserve the preload slot before core startup. The emulator's cache reader
/// will wait for this reservation; the device calls `launch_armed_preload`
/// once the small critical reads (resume state/save/core open) are complete.
pub fn arm_preload() {
    if !preload_enabled() || !cache_enabled() {
        return;
    }
    let Some(cache) = cache_path().map(Path::to_path_buf) else {
        return;
    };
    let Ok(meta) = fs::metadata(&cache) else {
        return;
    };
    if !meta.is_file() || meta.len() < FIXED_HEADER_BYTES as u64 || meta.len() > MAX_CACHE_BYTES {
        return;
    }
    let (lock, _) = preload_container();
    {
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if state.active || state.bytes.as_ref().is_some_and(|(p, _)| p == &cache) {
            return;
        }
        state.active = true;
        state.path = Some(cache.clone());
    }
}

/// Start the worker armed by `arm_preload`. Called just after the core worker
/// has been spawned so reading overlaps EGL/compositor setup rather than the
/// latency-sensitive resume-state and core-open reads.
pub fn launch_armed_preload() {
    let (lock, wake) = preload_container();
    let worker_cache = {
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !state.active || state.bytes.is_some() {
            return;
        }
        if !preload_enabled()
            || !cache_enabled()
            || state.path.as_deref().and_then(|path| fs::metadata(path).ok()).is_none()
        {
            state.active = false;
            state.path = None;
            wake.notify_all();
            return;
        }
        state.path.clone().unwrap_or_default()
    };
    let spawned = std::thread::Builder::new()
        .name("slot-fastrom-preload".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            }
            let started = Instant::now();
            let bytes = fs::read(&worker_cache).ok();
            let ok = bytes.is_some();
            {
                let (lock, wake) = preload_container();
                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                state.active = false;
                state.bytes = bytes.map(|bytes| (worker_cache, bytes));
                wake.notify_all();
            }
            eprintln!(
                "slot: fastrom: preload done ok={ok} in {:.1} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        });
    if spawned.is_err() {
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.active = false;
        state.path = None;
        wake.notify_all();
    }
}

fn take_preloaded(cache: &Path) -> Option<Vec<u8>> {
    let Some((lock, wake)) = PRELOADED.get() else {
        return None;
    };
    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if state.active && state.path.as_deref() == Some(cache) {
            state = wake.wait(state).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        if state.bytes.as_ref().is_some_and(|(path, _)| path == cache) {
            return state.bytes.take().map(|(_, bytes)| bytes);
        }
        return None;
    }
}

fn env_disabled() -> bool {
    std::env::var(CACHE_ENV)
        .ok()
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no"
            )
        })
}

pub fn cache_enabled() -> bool {
    RUNTIME_ENABLED.load(Ordering::Relaxed) && !env_disabled()
}

/// Live device policy from the Web setting. Environment override still wins
/// for A/B debugging; the frontend watcher updates this at most once a second.
pub fn set_runtime_enabled(enabled: bool) {
    RUNTIME_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Installed once by the device frontend before any core loads a ROM.
pub fn set_cache_path(path: PathBuf) {
    let _ = CACHE_PATH.set(path);
}

pub fn cache_path() -> Option<&'static Path> {
    CACHE_PATH.get().map(PathBuf::as_path)
}

struct SourceIdentity {
    len: u64,
    secs: i64,
    nanos: u32,
    path: Vec<u8>,
}

fn source_identity(rom: &Path) -> Option<SourceIdentity> {
    let meta = fs::metadata(rom).ok()?;
    let seconds = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(SourceIdentity {
        len: meta.len(),
        secs: i64::try_from(seconds.as_secs()).ok()?,
        nanos: seconds.subsec_nanos(),
        path: rom.to_string_lossy().as_bytes().to_vec(),
    })
}

fn eligible(rom: &Path, id: &SourceIdentity) -> bool {
    let zip = rom
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    !zip
        && id.len > 0
        && id.len <= MAX_ROM_BYTES
        && id.len % PAGE_SIZE as u64 == 0
        && !id.path.is_empty()
        && id.path.len() <= 4096
}

struct CacheHeader {
    id: SourceIdentity,
    page_count: usize,
    payload_crc: u32,
    bitmap_bytes: usize,
    /// 1 = raw non-zero pages, 2 = zero-run encoded non-zero pages.
    format: u8,
}

fn read_u32<R: Read>(file: &mut R) -> Option<u32> {
    let mut bytes = [0u8; 4];
    file.read_exact(&mut bytes).ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64<R: Read>(file: &mut R) -> Option<u64> {
    let mut bytes = [0u8; 8];
    file.read_exact(&mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn read_header<R: Read>(file: &mut R) -> Option<CacheHeader> {
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).ok()?;
    let format = if &magic == MAGIC {
        2
    } else if &magic == MAGIC_V1 {
        1
    } else {
        return None;
    };
    let page_size = read_u32(file)? as usize;
    let len = read_u64(file)?;
    let page_count = usize::try_from(read_u64(file)?).ok()?;
    let secs = read_u64(file)? as i64;
    let nanos = read_u32(file)?;
    let path_len = read_u32(file)? as usize;
    let payload_crc = read_u32(file)?;
    if page_size != PAGE_SIZE
        || page_count != usize::try_from(len).ok()? / PAGE_SIZE
        || path_len == 0
        || path_len > 4096
    {
        return None;
    }
    let mut path = vec![0u8; path_len];
    file.read_exact(&mut path).ok()?;
    let bitmap_bytes = page_count.checked_add(7)? / 8;
    Some(CacheHeader {
        id: SourceIdentity {
            len,
            secs,
            nanos,
            path,
        },
        page_count,
        payload_crc,
        bitmap_bytes,
        format,
    })
}

fn header_matches(header: &CacheHeader, source: &SourceIdentity) -> bool {
    header.id.len == source.len
        && header.id.secs == source.secs
        && header.id.nanos == source.nanos
        && header.id.path == source.path
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(buffer: &mut Vec<u8>, value: u64) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn encode_header(id: &SourceIdentity, page_count: usize, payload_crc: u32) -> Vec<u8> {
    let mut header = Vec::with_capacity(FIXED_HEADER_BYTES + id.path.len());
    header.extend_from_slice(MAGIC);
    push_u32(&mut header, PAGE_SIZE as u32);
    push_u64(&mut header, id.len);
    push_u64(&mut header, page_count as u64);
    push_u64(&mut header, id.secs as u64);
    push_u32(&mut header, id.nanos);
    push_u32(&mut header, id.path.len() as u32);
    push_u32(&mut header, payload_crc);
    header.extend_from_slice(&id.path);
    header
}

/// Fill one zero-initialised sparse page directly from its zero-run stream.
/// Literal runs are copied in slices instead of byte-by-byte; zero runs only
/// advance the write cursor because the destination was already zero-filled.
fn fill_zeroed_page(encoded: &[u8], cursor: &mut usize, output: &mut [u8]) -> Option<()> {
    let mut written = 0usize;
    while written < output.len() {
        if *cursor >= encoded.len() {
            return None;
        }
        let byte = encoded[*cursor];
        if byte != 0 {
            let start = *cursor;
            let max_take = (output.len() - written).min(encoded.len() - start);
            let mut end = start;
            while end - start < max_take && encoded[end] != 0 {
                end += 1;
            }
            let count = end - start;
            output[written..written + count].copy_from_slice(&encoded[start..end]);
            written += count;
            *cursor = end;
            continue;
        }
        *cursor += 1;
        let mut run = 0usize;
        let mut shift = 0u32;
        loop {
            if *cursor >= encoded.len() || shift >= usize::BITS {
                return None;
            }
            let part = encoded[*cursor];
            *cursor += 1;
            run |= ((part & 0x7F) as usize).checked_shl(shift)?;
            if part & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        if run == 0 || run > output.len() - written {
            return None;
        }
        written += run;
    }
    Some(())
}

fn write_zero_runs<W: Write>(writer: &mut W, data: &[u8]) -> io::Result<usize> {
    let mut cursor = 0usize;
    let mut written = 0usize;
    while cursor < data.len() {
        let literal_start = cursor;
        while cursor < data.len() && data[cursor] != 0 {
            cursor += 1;
        }
        if cursor > literal_start {
            let literals = &data[literal_start..cursor];
            writer.write_all(literals)?;
            written += literals.len();
        }
        if cursor == data.len() {
            break;
        }
        let zero_start = cursor;
        while cursor < data.len() && data[cursor] == 0 {
            cursor += 1;
        }
        let mut run = cursor - zero_start;
        let mut encoded = [0u8; 10];
        // Zero is the run marker; the bytes after it are an unsigned LEB128
        // length. Literal non-zero bytes are emitted as themselves.
        let mut used = 1usize;
        loop {
            let mut byte = (run & 0x7F) as u8;
            run >>= 7;
            if run != 0 {
                byte |= 0x80;
            }
            encoded[used] = byte;
            used += 1;
            if run == 0 {
                break;
            }
        }
        writer.write_all(&encoded[..used])?;
        written += used;
    }
    Ok(written)
}

fn decode_cache_body(
    header: &CacheHeader,
    bitmap: &[u8],
    encoded: &[u8],
    source: &SourceIdentity,
    rom: &Path,
    started: Instant,
) -> Option<Vec<u8>> {
    let encoded_len = encoded.len();
    let stored_pages: usize = bitmap.iter().map(|byte| byte.count_ones() as usize).sum();
    let raw_payload_len = stored_pages.checked_mul(PAGE_SIZE)?;
    if header.format == 2 {
        // A zero-run representation is never useful if it exceeds twice the
        // raw size; bounding it also prevents corrupt lengths allocating huge.
        if encoded_len == 0
            || encoded_len > raw_payload_len.checked_mul(2)?
            || header.bitmap_bytes == 0
        {
            return None;
        }
        // Decode each encoded non-zero page straight into its final position
        // in the reconstructed ROM and hash that same slice. This removes the
        // 16.6 MB intermediate payload and a second 16.6 MB copy from v2.
        let mut output = vec![0u8; source.len as usize];
        let mut cursor = 0usize;
        let mut hasher = crc32fast::Hasher::new();
        for page in 0..header.page_count {
            if bitmap[page / 8] & (1 << (page % 8)) != 0 {
                let destination = page * PAGE_SIZE;
                let slice = &mut output[destination..destination + PAGE_SIZE];
                fill_zeroed_page(encoded, &mut cursor, slice)?;
                hasher.update(slice);
            }
        }
        if cursor != encoded_len || hasher.finalize() != header.payload_crc {
            return None;
        }
        eprintln!(
            "slot: fastrom: sparse cache hit {} stored={} bytes reconstructed={} bytes in {:.1} ms",
            rom.display(),
            encoded_len,
            output.len(),
            started.elapsed().as_secs_f64() * 1e3
        );
        return Some(output);
    }
    if encoded_len != raw_payload_len {
        return None;
    }
    if crc32fast::hash(encoded) != header.payload_crc {
        return None;
    }
    let mut output = vec![0u8; source.len as usize];
    let mut source_offset = 0usize;
    for page in 0..header.page_count {
        if bitmap[page / 8] & (1 << (page % 8)) != 0 {
            let destination = page * PAGE_SIZE;
            output[destination..destination + PAGE_SIZE]
                .copy_from_slice(&encoded[source_offset..source_offset + PAGE_SIZE]);
            source_offset += PAGE_SIZE;
        }
    }
    eprintln!(
        "slot: fastrom: sparse cache hit {} stored={} bytes reconstructed={} bytes in {:.1} ms",
        rom.display(),
        raw_payload_len,
        output.len(),
        started.elapsed().as_secs_f64() * 1e3
    );
    Some(output)
}

fn read_cache_at(cache: &Path, rom: &Path) -> Option<Vec<u8>> {
    let started = Instant::now();
    let source = source_identity(rom)?;
    if !eligible(rom, &source) {
        return None;
    }
    if let Some(prepared) = take_preloaded(cache) {
        let mut cursor = Cursor::new(prepared.as_slice());
        let header = read_header(&mut cursor)?;
        if !header_matches(&header, &source) {
            return None;
        }
        let bitmap_start = usize::try_from(cursor.position()).ok()?;
        let body_start = bitmap_start.checked_add(header.bitmap_bytes)?;
        let bitmap = prepared.get(bitmap_start..body_start)?;
        let encoded = prepared.get(body_start..)?;
        return decode_cache_body(&header, bitmap, encoded, &source, rom, started);
    }
    let mut file = File::open(cache).ok()?;
    let cache_len = file.metadata().ok()?.len();
    let header = read_header(&mut file)?;
    if !header_matches(&header, &source) {
        return None;
    }
    let mut bitmap = vec![0u8; header.bitmap_bytes];
    file.read_exact(&mut bitmap).ok()?;
    let body_start = FIXED_HEADER_BYTES
        .checked_add(header.id.path.len())?
        .checked_add(header.bitmap_bytes)?;
    let encoded_len = usize::try_from(cache_len).ok()?.checked_sub(body_start)?;
    let mut encoded = vec![0u8; encoded_len];
    file.read_exact(&mut encoded).ok()?;
    decode_cache_body(&header, &bitmap, &encoded, &source, rom, started)
}

/// Called by the libretro ROM loader for raw (non-ZIP) files.
pub(crate) fn read_cached_if_available(rom: &Path) -> Option<Vec<u8>> {
    if !cache_enabled() {
        return None;
    }
    let cache = cache_path()?;
    match read_cache_at(cache, rom) {
        Some(bytes) => Some(bytes),
        None => {
            // A cache file that exists but did not validate is stale/corrupt.
            // Remove it so the post-launch builder can replace it; absence on
            // first boot is normal and cheap.
            if cache.exists() {
                let _ = fs::remove_file(cache);
            }
            None
        }
    }
}

#[derive(Debug)]
pub enum BuildOutcome {
    AlreadyCached,
    Skipped,
    Built(BuildStats),
}

#[derive(Debug)]
pub struct BuildStats {
    pub original_bytes: u64,
    pub stored_bytes: usize,
    pub nonzero_pages: usize,
    pub total_pages: usize,
    pub elapsed_ms: f64,
}

fn build_error(cache: &Path, temp: &Path, error: io::Error) -> io::Error {
    let _ = fs::remove_file(temp);
    if error.kind() != io::ErrorKind::Interrupted {
        eprintln!(
            "slot: fastrom: cache build failed for {} -> {}: {error}",
            cache.display(),
            temp.display()
        );
    }
    error
}

fn build_cache_at(cache: &Path, rom: &Path) -> io::Result<BuildOutcome> {
    let started = Instant::now();
    if !cache_enabled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Fast-Resume cache disabled",
        ));
    }
    let Some(source) = source_identity(rom) else {
        return Ok(BuildOutcome::Skipped);
    };
    if !eligible(rom, &source) {
        return Ok(BuildOutcome::Skipped);
    }
    if let Ok(mut existing) = File::open(cache) {
        if let Some(header) = read_header(&mut existing) {
            if header.format == 2 && header_matches(&header, &source) {
                return Ok(BuildOutcome::AlreadyCached);
            }
        }
    }
    let bytes = fs::read(rom)?;
    if bytes.len() as u64 != source.len {
        return Ok(BuildOutcome::Skipped);
    }
    let page_count = bytes.len() / PAGE_SIZE;
    let mut bitmap = vec![0u8; page_count.div_ceil(8)];
    let mut nonzero_pages = 0usize;
    let mut hasher = crc32fast::Hasher::new();
    for (index, page) in bytes.chunks_exact(PAGE_SIZE).enumerate() {
        if index % 256 == 0 && !cache_enabled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Fast-Resume cache disabled during scan",
            ));
        }
        if page.iter().any(|byte| *byte != 0) {
            bitmap[index / 8] |= 1 << (index % 8);
            nonzero_pages += 1;
            hasher.update(page);
        }
    }
    let payload_len = nonzero_pages * PAGE_SIZE;
    // No zero-page benefit: do not spend card space/writes on a near-raw copy.
    if (payload_len as u64) * 3 > source.len * 2 {
        return Ok(BuildOutcome::Skipped);
    }
    let Some(parent) = cache.parent() else {
        return Ok(BuildOutcome::Skipped);
    };
    fs::create_dir_all(parent)?;
    let temp = cache.with_extension("tmp");
    let result = (|| -> io::Result<BuildStats> {
        let file = File::create(&temp)?;
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        writer.write_all(&encode_header(&source, page_count, hasher.finalize()))?;
        writer.write_all(&bitmap)?;
        let mut encoded_payload_bytes = 0usize;
        for (index, page) in bytes.chunks_exact(PAGE_SIZE).enumerate() {
            if index % 64 == 0 && !cache_enabled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Fast-Resume cache disabled during write",
                ));
            }
            if page.iter().any(|byte| *byte != 0) {
                encoded_payload_bytes += write_zero_runs(&mut writer, page)?;
            }
        }
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        #[cfg(windows)]
        if cache.exists() {
            fs::remove_file(cache)?;
        }
        fs::rename(&temp, cache)?;
        Ok(BuildStats {
            original_bytes: source.len,
            stored_bytes: encoded_payload_bytes + bitmap.len(),
            nonzero_pages,
            total_pages: page_count,
            elapsed_ms: started.elapsed().as_secs_f64() * 1e3,
        })
    })();
    result.map(BuildOutcome::Built).map_err(|error| build_error(cache, &temp, error))
}

/// Build the sparse image if `rom` is a suitable raw ROM and the one-slot
/// cache is absent or belongs to another file. Safe for a low-priority worker.
pub fn build_cache(cache: &Path, rom: &Path) -> io::Result<BuildOutcome> {
    build_cache_at(cache, rom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_case(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "linkslot-fastrom-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("cart.gba");
        let cache = dir.join("fastrom.cache");
        (dir, rom, cache)
    }

    #[test]
    fn sparse_cache_roundtrips_zero_pages_and_nonzero_payload() {
        let (dir, rom, cache) = temp_case("roundtrip");
        let mut original = vec![0u8; PAGE_SIZE * 12];
        for (offset, byte) in original[PAGE_SIZE * 2..PAGE_SIZE * 3]
            .iter_mut()
            .enumerate()
        {
            *byte = (offset % 251) as u8 | 1;
        }
        original[PAGE_SIZE * 9] = 0x5A;
        original[PAGE_SIZE * 11 + 7] = 0xA5;
        fs::write(&rom, &original).unwrap();
        let outcome = build_cache_at(&cache, &rom).unwrap();
        let BuildOutcome::Built(stats) = outcome else {
            panic!("expected build");
        };
        assert_eq!(stats.total_pages, 12);
        assert_eq!(stats.nonzero_pages, 3);
        // Page 2 is dense (4096 bytes); the sparse pages encode to 4 and 6
        // bytes respectively, plus the 2-byte page bitmap.
        assert_eq!(stats.stored_bytes, 4096 + 4 + 6 + 2);
        let restored = read_cache_at(&cache, &rom).expect("cache hit");
        assert_eq!(restored, original);
        assert!(matches!(
            build_cache_at(&cache, &rom).unwrap(),
            BuildOutcome::AlreadyCached
        ));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn zero_run_codec_roundtrips_long_and_short_runs_and_rejects_malformed_input() {
        let mut data = Vec::new();
        data.extend_from_slice(&[0; 1]);
        data.extend_from_slice(&[1, 2, 3]);
        data.extend_from_slice(&vec![0; 127]);
        data.extend_from_slice(&[0xFF]);
        data.extend_from_slice(&vec![0; 128]);
        data.extend_from_slice(&[0x80, 0x7F]);
        data.extend_from_slice(&vec![0; PAGE_SIZE - data.len()]);
        assert_eq!(data.len(), PAGE_SIZE);
        let mut encoded = Vec::new();
        let written = write_zero_runs(&mut encoded, &data).unwrap();
        assert_eq!(written, encoded.len());
        assert!(encoded.len() < data.len() / 2);
        let decode = |input: &[u8], length: usize| {
            let mut output = vec![0u8; length];
            let mut cursor = 0usize;
            fill_zeroed_page(input, &mut cursor, &mut output)?;
            (cursor == input.len()).then_some(output)
        };
        assert_eq!(decode(&encoded, data.len()).unwrap(), data);
        assert!(decode(&[0], 1).is_none(), "missing run length");
        assert!(decode(&[0, 0], 1).is_none(), "zero-length run");
        assert!(decode(&[0, 0x80], 256).is_none(), "truncated varint");
        assert!(decode(&[0, 0x85, 1], 4).is_none(), "run exceeds output");
        assert!(decode(&[1, 1], 1).is_none(), "literal exceeds output");
    }

    #[test]
    fn corrupt_or_stale_cache_is_rejected_and_high_entropy_rom_is_skipped() {
        let (dir, rom, cache) = temp_case("reject");
        let mut original = vec![0u8; PAGE_SIZE * 4];
        original[..PAGE_SIZE].fill(0x11);
        original[PAGE_SIZE * 3] = 0x22;
        fs::write(&rom, &original).unwrap();
        assert!(matches!(build_cache_at(&cache, &rom).unwrap(), BuildOutcome::Built(_)));
        let mut damaged = fs::read(&cache).unwrap();
        let last = damaged.len() - 1;
        damaged[last] ^= 0xFF;
        fs::write(&cache, damaged).unwrap();
        assert!(read_cache_at(&cache, &rom).is_none());
        // Change source bytes and timestamp: old header no longer matches.
        original[0] = 0x33;
        fs::write(&rom, &original).unwrap();
        assert!(read_cache_at(&cache, &rom).is_none());
        let dense = vec![0xA5u8; PAGE_SIZE * 4];
        fs::write(&rom, &dense).unwrap();
        assert!(matches!(build_cache_at(&cache, &rom).unwrap(), BuildOutcome::Skipped));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn preloaded_cache_bytes_are_consumed_once_and_decode_identically() {
        let (dir, rom, cache) = temp_case("preloaded");
        let mut original = vec![0u8; PAGE_SIZE * 8];
        original[PAGE_SIZE * 2..PAGE_SIZE * 4].fill(0x5A);
        original[PAGE_SIZE * 2 + 17] = 0;
        original[PAGE_SIZE * 6 + 5] = 0xA5;
        fs::write(&rom, &original).unwrap();
        assert!(matches!(
            build_cache_at(&cache, &rom).unwrap(),
            BuildOutcome::Built(_)
        ));
        let bytes = fs::read(&cache).unwrap();
        {
            let (lock, _) = preload_container();
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.active = false;
            state.bytes = Some((cache.clone(), bytes));
        }
        let restored = read_cache_at(&cache, &rom).expect("preloaded cache hit");
        assert_eq!(restored, original);
        let (lock, _) = preload_container();
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        assert!(state.bytes.is_none(), "preloaded bytes must be moved out once");
        drop(state);
        // The regular file-reading path still works after the handoff.
        let restored_again = read_cache_at(&cache, &rom).expect("file cache hit");
        assert_eq!(restored_again, original);
        let _ = fs::remove_dir_all(dir);
    }
}
