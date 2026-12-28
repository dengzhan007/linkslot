use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use libloading::Library;

use crate::core::{
    AvInfo, ButtonMask, CoreError, MemoryRegion, RetroCore, Stick, GBA_H, GBA_W, MAX_FRAME_H,
    MAX_FRAME_W,
};
use crate::ffi::*;
use crate::link::Link;
use crate::rumble::Rumble;

/// The buffer is sized for the largest canvas any core may ask for, so a
/// session never has to reallocate it when a different console is inserted.
const VIDEO_BYTES: usize = (MAX_FRAME_W * MAX_FRAME_H * 4) as usize;

static LIVE: AtomicBool = AtomicBool::new(false);

#[derive(Copy, Clone, PartialEq, Eq)]
enum PixelFormat {
    Xrgb8888,
    Rgb565,
}

/// Owns the C strings a `retro_game_info_ext` view points at.
///
/// The view holds raw pointers into the `CString`s beside it, so the state is
/// boxed first and the pointers are taken from its final heap address.  It is
/// published only while `retro_load_game()` runs (`persistent_data = false`).
struct GameInfoExtState {
    full_path: CString,
    archive_path: Option<CString>,
    archive_file: Option<CString>,
    dir: CString,
    name: CString,
    ext: CString,
    view: GameInfoExt,
}

// SAFETY: the raw pointers in `view` either point at this state's own
// `CString` buffers or at the owning `LibretroCore::rom`, which the core is
// not allowed to keep past `retro_load_game()` (`persistent_data = false`).
// The state is only read from `environment()` while the host is active on the
// thread that called `load()`.
unsafe impl Send for GameInfoExtState {}

impl GameInfoExtState {
    #[allow(clippy::too_many_arguments)]
    fn new(
        full_path: CString,
        archive_path: Option<CString>,
        archive_file: Option<CString>,
        dir: CString,
        name: CString,
        ext: CString,
        data: *const c_void,
        size: usize,
    ) -> Box<Self> {
        let file_in_archive = archive_path.is_some();
        let mut state = Box::new(Self {
            full_path,
            archive_path,
            archive_file,
            dir,
            name,
            ext,
            view: GameInfoExt {
                full_path: ptr::null(),
                archive_path: ptr::null(),
                archive_file: ptr::null(),
                dir: ptr::null(),
                name: ptr::null(),
                ext: ptr::null(),
                meta: ptr::null(),
                data: ptr::null(),
                size: 0,
                file_in_archive: false,
                persistent_data: false,
            },
        });
        let view = GameInfoExt {
            full_path: state.full_path.as_ptr(),
            archive_path: state
                .archive_path
                .as_ref()
                .map_or(ptr::null(), |s| s.as_ptr()),
            archive_file: state
                .archive_file
                .as_ref()
                .map_or(ptr::null(), |s| s.as_ptr()),
            dir: state.dir.as_ptr(),
            name: state.name.as_ptr(),
            ext: state.ext.as_ptr(),
            meta: ptr::null(),
            data,
            size,
            file_in_archive,
            persistent_data: false,
        };
        state.view = view;
        state
    }
}

/// Split `foo.nes` into `("foo", "nes")`; the extension is lower-cased the way
/// `retro_game_info_ext` documents it.  A file with no extension keeps its
/// whole name and gets an empty extension.
fn split_stem_ext(file_name: &str) -> (String, String) {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), ext.to_ascii_lowercase()),
        _ => (file_name.to_string(), String::new()),
    }
}

/// Describe one content file for `RETRO_ENVIRONMENT_GET_GAME_INFO_EXT`.
///
/// `archive_entry` is the entry inside the zip when `read_rom_bytes` unpacked
/// the ROM from one.  Cores rebuild `<dir>/<name>.<ext>` from those three
/// fields when `file_in_archive` is true (FCEUmm uses it as the content name
/// and for region hints), while the actual bytes travel in `data`.
fn game_info_ext(
    rom: &Path,
    archive_entry: Option<&str>,
    data: *const c_void,
    size: usize,
) -> Option<Box<GameInfoExtState>> {
    let full_path = CString::new(rom.as_os_str().as_encoded_bytes()).ok()?;
    let dir_bytes = rom
        .parent()
        .map(|p| p.as_os_str().as_encoded_bytes())
        .unwrap_or(b"");
    let dir = CString::new(dir_bytes).ok()?;
    match archive_entry {
        Some(entry) => {
            let base = entry.rsplit(['/', '\\']).next().unwrap_or(entry);
            let (stem, ext) = split_stem_ext(base);
            let archive_file = CString::new(entry).ok()?;
            let name = CString::new(stem).ok()?;
            let ext = CString::new(ext).ok()?;
            Some(GameInfoExtState::new(
                full_path.clone(),
                Some(full_path),
                Some(archive_file),
                dir,
                name,
                ext,
                data,
                size,
            ))
        }
        None => {
            let file_name = rom
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (stem, ext) = split_stem_ext(&file_name);
            let name = CString::new(stem).ok()?;
            let ext = CString::new(ext).ok()?;
            Some(GameInfoExtState::new(
                full_path, None, None, dir, name, ext, data, size,
            ))
        }
    }
}

struct Host {
    video: Vec<u8>,
    /// Fixed surface the current machine's frames are centred in. Sized by the
    /// frontend before `load`; the buffer above is always `MAX_FRAME_*`.
    canvas_w: u32,
    canvas_h: u32,
    format: PixelFormat,
    audio: Vec<i16>,
    /// One mask per libretro controller port.  The Famicom can be four pads
    /// (Four Score / Famicom 4-player adapter), so ports 2 and 3 are real.
    inputs: [u16; 4],
    /// One analog stick per libretro port, in `-32768..=32767` units.
    sticks: [Stick; 4],
    /// Bit `n` is set once the core has asked for port `n`; a diagnostic for
    /// "did the Four Score ports actually get polled?".
    polled_ports: u8,
    system_dir: CString,
    save_dir: CString,
    /// Answer for `RETRO_ENVIRONMENT_GET_GAME_INFO_EXT`, set right before
    /// `retro_load_game()` and cleared once it returns.
    game_info_ext: Option<Box<GameInfoExtState>>,
    rumble: Rumble,
    asked_for_rumble: bool,
    netpacket: Option<NetpacketCallback>,
    net: Link,
    net_peer: Option<u16>,
    audio_status: Option<AudioBufferStatusFn>,
    options: std::collections::HashMap<String, std::ffi::CString>,
    options_dirty: bool,
    declared: std::collections::HashMap<String, Vec<String>>,
    /// libretro DIP switch value to hand back at load (`"0|1"`).
    dips: Option<CString>,
    /// The layout the core asked about (its own defaults), so the UI can list
    /// the same switches next time.
    dip_layout: Option<String>,
    /// The rotation the core asked the frontend for (libretro 0..=3), if it
    /// asked at all.  FBNeo uses 1/3 for TATE boards; either way linkSlot does
    /// its own turn, so this is captured for the picture geometry only.
    rotation: Option<u32>,
    memory_regions: Vec<MemoryRegion>,
    /// A frame bigger than the canvas has been clipped and reported once.
    video_clamped: bool,
    /// How many times the core has handed us a picture.  Compared with the
    /// frame counter it tells "the core stopped presenting" apart from "the
    /// picture went somewhere else".
    video_epoch: u64,
    /// Geometry of the last picture the core handed over.
    video_geom: (u32, u32, usize),
}

impl Host {
    /// Pick the fixed canvas for this session.
    ///
    /// Frames larger than the canvas are cropped by `video_refresh`, so it is
    /// clamped to the shared buffer instead of being trusted blindly.
    fn set_canvas(&mut self, width: u32, height: u32) {
        self.canvas_w = width.clamp(1, MAX_FRAME_W);
        self.canvas_h = height.clamp(1, MAX_FRAME_H);
        self.video.fill(0);
    }
}

thread_local! {
    static ACTIVE: Cell<*mut Host> = const { Cell::new(ptr::null_mut()) };
}

struct Active<'a>(PhantomData<&'a mut Host>);

impl Active<'_> {
    fn bind(host: &mut Host) -> Active<'_> {
        ACTIVE.with(|a| a.set(host as *mut Host));
        Active(PhantomData)
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        ACTIVE.with(|a| a.set(ptr::null_mut()));
    }
}

unsafe fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    let p = ACTIVE.with(|a| a.get());
    if p.is_null() {
        return None;
    }
    Some(f(&mut *p))
}

unsafe extern "C" fn log_noop(_level: c_uint, _fmt: *const c_char) {}

unsafe extern "C" fn set_rumble_state(port: c_uint, effect: c_uint, strength: u16) -> bool {
    with_host(|h| h.rumble.set(port, effect, strength)).unwrap_or(false)
}

unsafe extern "C" fn environment(cmd: c_uint, data: *mut c_void) -> bool {
    match cmd {
        SET_ROTATION => {
            if data.is_null() {
                return false;
            }
            let wanted = *(data as *const c_uint);
            // Answer `false`: linkSlot turns the picture itself (TATE) and keeps
            // the core's geometry unrotated, so the core must not believe the
            // frontend already applied the libretro rotation.  The value is
            // still recorded — it is the only per-board orientation signal the
            // frontend gets, and the DAT cannot supply it.
            with_host(|h| h.rotation = Some(wanted));
            false
        }
        GET_CAN_DUPE => {
            if data.is_null() {
                return false;
            }
            *(data as *mut bool) = true;
            true
        }
        SET_PIXEL_FORMAT => {
            if data.is_null() {
                return false;
            }
            let want = match *(data as *const c_uint) {
                PIXEL_FORMAT_XRGB8888 => PixelFormat::Xrgb8888,
                PIXEL_FORMAT_RGB565 => PixelFormat::Rgb565,
                _ => return false,
            };
            with_host(|h| h.format = want).is_some()
        }
        GET_SYSTEM_DIRECTORY | GET_SAVE_DIRECTORY => {
            if data.is_null() {
                return false;
            }
            with_host(|h| {
                let dir = if cmd == GET_SYSTEM_DIRECTORY {
                    &h.system_dir
                } else {
                    &h.save_dir
                };
                *(data as *mut *const c_char) = dir.as_ptr();
                true
            })
            .unwrap_or(false)
        }
        GET_DIP_SWITCH_VALUES => {
            if data.is_null() {
                return false;
            }
            with_host(|h| {
                let var = &mut *(data as *mut Variable);
                // The core fills `value` with the layout it would use; remember
                // it even when we answer with our own value.
                if !var.value.is_null() {
                    if let Ok(text) = std::ffi::CStr::from_ptr(var.value).to_str() {
                        h.dip_layout = Some(text.to_string());
                    }
                }
                match &h.dips {
                    Some(value) => {
                        var.key = ptr::null();
                        var.value = value.as_ptr();
                        true
                    }
                    None => false,
                }
            })
            .unwrap_or(false)
        }
        GET_VARIABLE => {
            if data.is_null() {
                return false;
            }
            let var = &mut *(data as *mut Variable);
            if var.key.is_null() {
                return false;
            }
            let Ok(key) = std::ffi::CStr::from_ptr(var.key).to_str() else {
                return false;
            };
            with_host(|h| match h.options.get(key) {
                Some(value) => {
                    var.value = value.as_ptr();
                    true
                }
                None => {
                    var.value = ptr::null();
                    false
                }
            })
            .unwrap_or(false)
        }
        GET_VARIABLE_UPDATE => {
            if data.is_null() {
                return false;
            }
            with_host(|h| {
                *(data as *mut bool) = h.options_dirty;
                h.options_dirty = false;
                true
            })
            .unwrap_or(false)
        }
        SET_VARIABLES => {
            if data.is_null() {
                return with_host(|h| h.declared.clear()).is_some();
            }
            let mut list = std::collections::HashMap::new();
            let mut p = data as *const Variable;
            for _ in 0..4096 {
                let var = &*p;
                if var.key.is_null() {
                    break;
                }
                let Ok(key) = std::ffi::CStr::from_ptr(var.key).to_str() else {
                    break;
                };
                let values = if var.value.is_null() {
                    Vec::new()
                } else {
                    std::ffi::CStr::from_ptr(var.value)
                        .to_str()
                        .ok()
                        .and_then(|v| v.split_once(';'))
                        .map(|(_, values)| {
                            values
                                .trim()
                                .split('|')
                                .map(|s| s.trim().to_string())
                                .collect()
                        })
                        .unwrap_or_default()
                };
                list.insert(key.to_string(), values);
                p = p.add(1);
            }
            with_host(|h| h.declared = list).is_some()
        }
        GET_RUMBLE_INTERFACE => {
            if data.is_null() {
                return false;
            }
            with_host(|h| {
                h.asked_for_rumble = true;
                (*(data as *mut RumbleInterface)).set_rumble_state = set_rumble_state;
            })
            .is_some()
        }
        GET_LOG_INTERFACE => {
            if data.is_null() {
                return false;
            }
            (*(data as *mut LogCallback)).log = log_noop as *const c_void;
            true
        }
        SET_AUDIO_BUFFER_STATUS_CALLBACK => {
            if data.is_null() {
                return with_host(|h| h.audio_status = None).is_some();
            }
            let cb = std::ptr::read(data as *const AudioBufferStatusCallback);
            with_host(|h| h.audio_status = cb.callback).is_some()
        }
        SET_MEMORY_MAPS => {
            if data.is_null() {
                return false;
            }
            let map = &*(data as *const MemoryMap);
            if map.descriptors.is_null() || map.num_descriptors == 0 {
                return with_host(|h| h.memory_regions.clear()).is_some();
            }
            let descriptors =
                std::slice::from_raw_parts(map.descriptors, map.num_descriptors as usize);
            let mut regions = Vec::with_capacity(descriptors.len());
            for descriptor in descriptors {
                if descriptor.ptr.is_null() || descriptor.len == 0 {
                    continue;
                }
                regions.push(MemoryRegion {
                    ptr: descriptor.ptr as usize,
                    offset: descriptor.offset,
                    start: descriptor.start,
                    select: descriptor.select,
                    disconnect: descriptor.disconnect,
                    len: descriptor.len,
                });
            }
            with_host(|h| h.memory_regions = regions).is_some()
        }
        GET_GAME_INFO_EXT => {
            if data.is_null() {
                return false;
            }
            // Cores that declare `need_fullpath = true` (FCEUmm) never look at
            // `GameInfo::data`: they ask here instead and expect the unpacked
            // ROM bytes plus the split path fields.  We keep the view alive on
            // the host for the duration of `retro_load_game()`.
            with_host(|h| match h.game_info_ext.as_deref() {
                Some(state) => {
                    *(data as *mut *const GameInfoExt) = &state.view;
                    true
                }
                None => false,
            })
            .unwrap_or(false)
        }
        SET_NETPACKET_INTERFACE => {
            if data.is_null() {
                return with_host(|h| h.netpacket = None).is_some();
            }
            eprintln!("slot: core: netpacket interface offered");
            with_host(|h| {
                h.netpacket = Some(std::ptr::read(data as *const NetpacketCallback));
            })
            .is_some()
        }
        _ => false,
    }
}

unsafe extern "C" fn netpacket_send(
    _flags: c_int,
    buf: *const c_void,
    len: usize,
    _client_id: u16,
) {
    if buf.is_null() || len == 0 {
        return;
    }
    let bytes = std::slice::from_raw_parts(buf as *const u8, len).to_vec();
    with_host(|h| h.net.push_outbound(bytes));
}

unsafe extern "C" fn netpacket_poll_receive() {
    let Some((receive, net, client_id)) = with_host(|h| {
        let receive = h.netpacket.as_ref().and_then(|cb| cb.receive)?;
        let client_id = h.net_peer?;
        Some((receive, h.net.clone(), client_id))
    })
    .flatten() else {
        return;
    };
    if !net.is_active() {
        return;
    }
    while let Some(packet) = net.take_inbound() {
        receive(packet.as_ptr() as *const c_void, packet.len(), client_id);
    }
}

unsafe fn begin_link(client_id: u16) {
    let Some(start) = with_host(|h| h.netpacket.as_ref().and_then(|cb| cb.start)).flatten() else {
        eprintln!("slot: link: the core offered no netpacket interface");
        return;
    };
    start(client_id, netpacket_send, netpacket_poll_receive);

    let peer = 1u16.wrapping_sub(client_id);
    let connected = with_host(|h| {
        h.net.set_active(true);
        h.net_peer = Some(peer);
        h.netpacket.as_ref().and_then(|cb| cb.connected)
    })
    .flatten();
    if let Some(connected) = connected {
        connected(peer);
    }
}

unsafe fn halt_link() {
    let Some((stop, peer, disconnected)) = with_host(|h| {
        let stop = h.netpacket.as_ref().and_then(|cb| cb.stop);
        let peer = h.net_peer.take();
        let disconnected = h.netpacket.as_ref().and_then(|cb| cb.disconnected);
        (stop, peer, disconnected)
    }) else {
        return;
    };
    if let (Some(peer), Some(disconnected)) = (peer, disconnected) {
        disconnected(peer);
    }
    if let Some(stop) = stop {
        stop();
    }
}

unsafe fn drain_link() {
    let Some((receive, poll, net, client_id)) = with_host(|h| {
        let cb = h.netpacket.as_ref()?;
        let client_id = h.net_peer?;
        Some((cb.receive, cb.poll, h.net.clone(), client_id))
    })
    .flatten() else {
        return;
    };
    if !net.is_active() {
        return;
    }
    if let Some(receive) = receive {
        while let Some(packet) = net.take_inbound() {
            receive(packet.as_ptr() as *const c_void, packet.len(), client_id);
        }
    }
    if let Some(poll) = poll {
        poll();
    }
}

unsafe fn report_audio_status(skip: bool) {
    let Some(status) = with_host(|h| h.audio_status).flatten() else {
        return;
    };
    status(true, if skip { 0 } else { 100 }, skip);
}

unsafe extern "C" fn video_refresh(
    data: *const c_void,
    width: c_uint,
    height: c_uint,
    pitch: usize,
) {
    if data.is_null() {
        return;
    }
    with_host(|h| {
        h.video_epoch = h.video_epoch.wrapping_add(1);
        h.video_geom = (width, height, pitch);
        let canvas_w = h.canvas_w as usize;
        let canvas_h = h.canvas_h as usize;
        let cols = width.min(h.canvas_w) as usize;
        let rows = height.min(h.canvas_h) as usize;
        // 板子比机种画布还大的时候，下面只能按画布切：右边/下边会被切掉。
        // 记一行日志（每局一次），下次遇到"画面缺一截"能直接从 slot.log 看出来
        // 是哪块板子超宽了，而不是又去翻代码。
        if (width > h.canvas_w || height > h.canvas_h) && !h.video_clamped {
            h.video_clamped = true;
            eprintln!(
                "slot: video: core frame {width}x{height} exceeds the {canvas_w}x{canvas_h} canvas; the picture is clipped",
                canvas_w = h.canvas_w,
                canvas_h = h.canvas_h
            );
        }
        // A core may not promise a smaller stride than the row it hands over.
        // If `pitch` says it can, copying would read past the caller's buffer:
        // keep the recorded geometry for diagnostics, present nothing.
        let row_bytes = match h.format {
            PixelFormat::Xrgb8888 => cols * 4,
            PixelFormat::Rgb565 => cols * 2,
        };
        if pitch < row_bytes {
            return;
        }
        let ox = (canvas_w - cols) / 2;
        let oy = (canvas_h - rows) / 2;
        if cols != canvas_w || rows != canvas_h {
            h.video.fill(0);
        }
        for y in 0..rows {
            let src = (data as *const u8).add(y * pitch);
            let row = ((y + oy) * canvas_w + ox) * 4;
            match h.format {
                PixelFormat::Xrgb8888 => {
                    ptr::copy_nonoverlapping(src, h.video.as_mut_ptr().add(row), cols * 4);
                }
                PixelFormat::Rgb565 => {
                    for x in 0..cols {
                        let p = ptr::read_unaligned((src as *const u16).add(x));
                        let r = ((p >> 11) & 0x1f) as u8;
                        let g = ((p >> 5) & 0x3f) as u8;
                        let b = (p & 0x1f) as u8;
                        let o = row + x * 4;
                        h.video[o] = (b << 3) | (b >> 2);
                        h.video[o + 1] = (g << 2) | (g >> 4);
                        h.video[o + 2] = (r << 3) | (r >> 2);
                        h.video[o + 3] = 0;
                    }
                }
            }
        }
    });
}

/// The frame's audio staging is drained by the frontend every present.  This
/// cap (~20 s of stereo at any rate the cores use) only exists so a core that
/// samples while nobody drains cannot grow the buffer without bound; frames
/// past it are dropped, matching what a muted output would have done.
const AUDIO_CAP: usize = 48_000 * 2 * 20;

unsafe extern "C" fn audio_sample(left: i16, right: i16) {
    with_host(|h| {
        if h.audio.len() < AUDIO_CAP {
            h.audio.extend_from_slice(&[left, right]);
        }
    });
}

unsafe extern "C" fn audio_batch(data: *const i16, frames: usize) -> usize {
    if !data.is_null() {
        with_host(|h| {
            if h.audio.len() < AUDIO_CAP {
                h.audio
                    .extend_from_slice(std::slice::from_raw_parts(data, frames * 2))
            }
        });
    }
    // Always report the batch as consumed: a core that honours back-pressure
    // must not spin against a buffer nobody is draining.
    frames
}

unsafe extern "C" fn input_poll() {}

unsafe extern "C" fn input_state(port: c_uint, device: c_uint, index: c_uint, id: c_uint) -> i16 {
    with_host(|h| {
        if (port as usize) < 4 {
            h.polled_ports |= 1 << port;
        }
        if device == DEVICE_ANALOG {
            let Some(stick) = h.sticks.get(port as usize) else {
                return 0;
            };
            return match (index, id) {
                (0, ANALOG_X) => stick.x,
                (0, ANALOG_Y) => stick.y,
                (1, ANALOG_X) => stick.rx,
                (1, ANALOG_Y) => stick.ry,
                _ => 0,
            };
        }
        if device != DEVICE_JOYPAD {
            return 0;
        }
        let Some(&input) = h.inputs.get(port as usize) else {
            return 0;
        };
        match id {
            JOYPAD_MASK => input as i16,
            _ if id < 16 => ((input >> id) & 1) as i16,
            _ => 0,
        }
    })
    .unwrap_or(0)
}

pub struct LibretroCore {
    api: Api,
    host: Box<Host>,
    rom: Vec<u8>,
    rom_path: Option<CString>,
    av: AvInfo,
    loaded: bool,
    /// Ask for the six-button pad on both ports (Mega Drive).
    six_button: bool,
    /// Turn the Famicom's third and fourth pads on after `load`.
    four_player: bool,
    /// ONS style path-only loading: hand the core the path in `GameInfo.path`
    /// without slurping the file/archive into memory.
    path_only: bool,
    /// Whether the core declared `retro_system_info.need_fullpath = true`
    /// (e.g. Genesis Plus GX, gpSP, FBNeo), meaning it reads `GameInfo.path`
    /// directly from disk instead of consuming `GameInfo.data`.
    need_fullpath: bool,
    /// Temporary extracted ROM materialized in `/tmp/linkslot-rom` for
    /// non-arcade `.zip` archives (cleaned up on unload/drop).
    extracted_temp: Option<PathBuf>,
    /// A core whose `retro_serialize_size()` is 0 (ONS): report it once instead
    /// of printing a line for every snapshot request.
    no_state_warned: bool,
    _lib: Library,
}

/// Options used before `retro_init()`.  Most cores do not read options until
/// after `load`, but ONScripterYuri reads `onsyuri_script_encoding` inside
/// `retro_init` and requires it to exist there.
#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    pub system_dir: Option<PathBuf>,
    pub save_dir: Option<PathBuf>,
    pub initial_options: Vec<(String, String)>,
    pub path_only: bool,
}

fn cdir(path: &Path) -> Result<CString, CoreError> {
    CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| CoreError::Load(format!("{} contains a nul", path.display())))
}

/// Tell the core, in the copy of the ROM it is handed, that the cartridge
/// carries a six-button pad.
///
/// Genesis Plus GX picks the default Mega Drive pad from the ROM header's
/// peripherals list (offset `0x190`, codes `"J"` = 3-button, `"6"` = six-button)
/// whenever the frontend did not force a device.  A header that only advertises
/// `"J"` therefore leaves the game on a three-button pad and X/Y/Z never reach
/// it, no matter what `set_controller_port_device` asked for.  The code is added
/// to the in-memory copy only; the file on disk is untouched.
fn advertise_md_six_button(rom: &mut [u8]) {
    const CONSOLE: usize = 0x100;
    const PERIPHERALS: usize = 0x190;
    const PERIPHERALS_LEN: usize = 14;
    if rom.len() < PERIPHERALS + PERIPHERALS_LEN {
        return;
    }
    if &rom[CONSOLE..CONSOLE + 4] != b"SEGA" {
        return;
    }
    let field = &mut rom[PERIPHERALS..PERIPHERALS + PERIPHERALS_LEN];
    if field.contains(&b'6') {
        return;
    }
    if let Some(slot) = field.iter_mut().find(|byte| **byte == b' ' || **byte == 0) {
        *slot = b'6';
    }
}

impl LibretroCore {
    pub fn open(dylib: &Path) -> Result<Self, CoreError> {
        let dir = dylib.parent().unwrap_or(Path::new(".")).to_path_buf();
        Self::open_with(dylib, &dir, &dir)
    }

    pub fn open_with(dylib: &Path, system_dir: &Path, save_dir: &Path) -> Result<Self, CoreError> {
        Self::open_with_options(
            dylib,
            OpenOptions {
                system_dir: Some(system_dir.to_path_buf()),
                save_dir: Some(save_dir.to_path_buf()),
                initial_options: Vec::new(),
                path_only: false,
            },
        )
    }

    pub fn open_with_options(dylib: &Path, options: OpenOptions) -> Result<Self, CoreError> {
        if LIVE.swap(true, Ordering::SeqCst) {
            return Err(CoreError::Unsupported("a core is already open".into()));
        }
        let dir = dylib.parent().unwrap_or(Path::new(".")).to_path_buf();
        let system_dir = options.system_dir.unwrap_or_else(|| dir.clone());
        let save_dir = options.save_dir.unwrap_or_else(|| dir.clone());
        Self::open_inner(
            dylib,
            &system_dir,
            &save_dir,
            &options.initial_options,
            options.path_only,
        )
        .inspect_err(|_| LIVE.store(false, Ordering::SeqCst))
    }

    pub fn reported_system_dir(&self) -> String {
        self.host.system_dir.to_string_lossy().into_owned()
    }

    /// Choose the canvas the frontend will draw this core's frames into.
    ///
    /// Call it before [`RetroCore::load`]: the core names its geometry while
    /// loading and the frontend must not change size in the middle of a
    /// session. Anything past `MAX_FRAME_*` is clamped to the shared buffer.
    pub fn set_canvas(&mut self, width: u32, height: u32) {
        self.host.set_canvas(width, height);
    }

    pub fn reported_save_dir(&self) -> String {
        self.host.save_dir.to_string_lossy().into_owned()
    }

    /// Ask the core for six-button pads on both ports (the Mega Drive).
    ///
    /// Call it before [`RetroCore::load`].  Genesis Plus GX takes the pad from
    /// the ROM header ("J" = 3-button, "6" = six-button), and its
    /// `retro_set_controller_port_device` path is unreliable with this build:
    /// asking for the six-button device actually made the core present a
    /// three-button pad and X/Y/Z stopped reaching the game, while the same ROM
    /// with no call kept working six-button pad.  So this flag only makes
    /// [`load`] rewrite the in-memory ROM header to advertise the six-button
    /// pad; no controller-port device is forced.
    pub fn set_six_button_pads(&mut self, on: bool) {
        self.six_button = on;
        if on {
            eprintln!("slot: input: six-button pad (ROM header)");
        }
    }

    /// Open the Famicom for a Four Score / 4-player session.
    ///
    /// Call it before [`RetroCore::load`].  The core only polls players 3 and
    /// 4 after its ports 2/3 are told the fceumm gamepad subclass, which is
    /// also the call that enables the Four Score adapter.  A Famicom
    /// 4-player adapter game uses port 4 instead; that path is verified
    /// separately and is not forced here.
    pub fn set_four_player(&mut self, on: bool) {
        self.enable_four_player(on);
        if on {
            eprintln!("slot: input: Famicom four-player pads (Four Score)");
        }
    }

    fn apply_four_player_ports(&mut self) {
        self.set_port_device(2, DEVICE_FC_GAMEPAD);
        self.set_port_device(3, DEVICE_FC_GAMEPAD);
    }

    /// Whether this core was opened for four Famicom pads.
    pub fn four_player(&self) -> bool {
        self.four_player
    }

    /// Ports the core has asked for since the last `load`, as a bitmask.
    ///
    /// Ports 2 and 3 only appear when the Four Score / 4-player path is
    /// active; the link page and the smoke tests use this to tell "the core
    /// loaded" apart from "players 3 and 4 are actually wired".
    pub fn polled_ports(&self) -> u8 {
        self.host.polled_ports
    }

    pub fn asked_for_rumble(&self) -> bool {
        self.host.asked_for_rumble
    }

    pub fn set_option(&mut self, key: &str, value: &str) {
        if !self.host.declared.is_empty() {
            match self.host.declared.get(key) {
                None => eprintln!("slot-retro: core declares no option {key:?}, setting it anyway"),
                Some(values) if !values.is_empty() && !values.iter().any(|v| v == value) => {
                    eprintln!("slot-retro: core declares {key:?} as {values:?}, not {value:?}")
                }
                Some(_) => {}
            }
        }
        let Ok(value) = CString::new(value) else {
            return;
        };
        self.host.options.insert(key.to_string(), value);
        self.host.options_dirty = true;
    }

    pub fn options(&self) -> Vec<(String, String)> {
        self.host
            .options
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.to_str().ok()?.to_string())))
            .collect()
    }

    pub fn declared_options(&self) -> &std::collections::HashMap<String, Vec<String>> {
        &self.host.declared
    }

    pub fn option(&self, key: &str) -> Option<String> {
        self.host
            .options
            .get(key)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
    }

    fn open_inner(
        dylib: &Path,
        system_dir: &Path,
        save_dir: &Path,
        initial_options: &[(String, String)],
        path_only: bool,
    ) -> Result<Self, CoreError> {
        let lib = unsafe { Library::new(dylib) }.map_err(|e| CoreError::Load(e.to_string()))?;
        let api = unsafe { Api::load(&lib) }?;
        let version = unsafe { (api.api_version)() };
        if version != API_VERSION {
            return Err(CoreError::Unsupported(format!("libretro api {version}")));
        }
        let mut host = Box::new(Host {
            video: vec![0; VIDEO_BYTES],
            canvas_w: GBA_W,
            canvas_h: GBA_H,
            format: PixelFormat::Xrgb8888,
            audio: Vec::new(),
            inputs: [0; 4],
            sticks: [Stick::ZERO; 4],
            polled_ports: 0,
            system_dir: cdir(system_dir)?,
            save_dir: cdir(save_dir)?,
            game_info_ext: None,
            rumble: Rumble::default(),
            asked_for_rumble: false,
            netpacket: None,
            net: Link::default(),
            net_peer: None,
            audio_status: None,
            options: initial_options
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), CString::new(v.as_str()).ok()?)))
                .collect(),
            options_dirty: false,
            declared: std::collections::HashMap::new(),
            dips: None,
            dip_layout: None,
            rotation: None,
            memory_regions: Vec::new(),
            video_clamped: false,
            video_epoch: 0,
            video_geom: (0, 0, 0),
        });
        unsafe {
            let _a = Active::bind(&mut host);
            (api.set_environment)(environment);
            (api.set_video_refresh)(video_refresh);
            (api.set_audio_sample)(audio_sample);
            (api.set_audio_sample_batch)(audio_batch);
            (api.set_input_poll)(input_poll);
            (api.set_input_state)(input_state);
            (api.init)();
        }
        let need_fullpath = api.get_system_info.is_some_and(|get_info| {
            let mut sys = SystemInfo {
                library_name: ptr::null(),
                library_version: ptr::null(),
                valid_extensions: ptr::null(),
                need_fullpath: false,
                block_extract: false,
            };
            unsafe { get_info(&mut sys) };
            sys.need_fullpath
        });
        Ok(LibretroCore {
            api,
            host,
            rom: Vec::new(),
            rom_path: None,
            av: AvInfo {
                fps: 0.0,
                sample_rate: 0.0,
            },
            loaded: false,
            six_button: false,
            four_player: false,
            path_only,
            need_fullpath,
            extracted_temp: None,
            no_state_warned: false,
            _lib: lib,
        })
    }

    fn unload(&mut self) {
        if let Some(temp) = self.extracted_temp.take() {
            let _ = std::fs::remove_file(temp);
        }
        if !self.loaded {
            return;
        }
        {
            let _a = Active::bind(&mut self.host);
            unsafe { (self.api.unload_game)() };
        }
        self.loaded = false;
        // `retro_unload_game` frees the buffers the memory maps pointed at.
        // `load` clears these too, but waiting for the *next* game leaves a
        // dangling window on `self.host`; anything that reads them before then
        // would copy from freed memory.
        self.host.memory_regions.clear();
        self.host.polled_ports = 0;
        self.host.game_info_ext = None;
    }

    /// Tell the core which device sits on a controller port.
    ///
    /// Optional on purpose: a core that does not export the entry point keeps
    /// its default two pads, which is exactly what a non-FC machine wants.
    fn set_port_device(&mut self, port: c_uint, device: c_uint) {
        let Some(set) = self.api.set_controller_port_device else {
            return;
        };
        let _a = Active::bind(&mut self.host);
        unsafe { set(port, device) };
    }

    fn serialize_at(&mut self, size: usize) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; size];
        let ok = {
            let _a = Active::bind(&mut self.host);
            unsafe { (self.api.serialize)(buf.as_mut_ptr() as *mut c_void, size) }
        };
        ok.then_some(buf)
    }

    fn memory(&self, id: c_uint) -> Option<&[u8]> {
        let data = unsafe { (self.api.get_memory_data)(id) };
        let len = unsafe { (self.api.get_memory_size)(id) };
        if data.is_null() || len == 0 {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(data as *const u8, len) })
    }

    fn memory_mut(&mut self, id: c_uint) -> Option<&mut [u8]> {
        let data = unsafe { (self.api.get_memory_data)(id) };
        let len = unsafe { (self.api.get_memory_size)(id) };
        if data.is_null() || len == 0 {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts_mut(data as *mut u8, len) })
    }
}

impl Drop for LibretroCore {
    fn drop(&mut self) {
        self.unload();
        unsafe {
            let _a = Active::bind(&mut self.host);
            (self.api.deinit)();
        }
        LIVE.store(false, Ordering::SeqCst);
    }
}

impl LibretroCore {
    /// Hand the core a DIP switch value at the next load (before `retro_load_game`).
    pub fn set_dips(&mut self, value: &str) {
        if let Ok(text) = CString::new(value) {
            self.host.dips = Some(text);
        }
    }

    /// The DIP layout the core reported while loading, if it asked at all.
    pub fn dip_layout(&self) -> Option<String> {
        self.host.dip_layout.clone()
    }

    /// The rotation the core asked the frontend for while loading (libretro
    /// 0..=3), if it asked at all.  1 and 3 are the TATE turns FBNeo requests
    /// for vertical boards; the app decides how to show them.
    pub fn rotation(&self) -> Option<u32> {
        self.host.rotation
    }
}

impl RetroCore for LibretroCore {
    fn set_cheats(&mut self, codes: &[String]) {
        let (Some(reset), Some(set)) = (self.api.cheat_reset, self.api.cheat_set) else { return; };
        unsafe { reset(); }
        for (i, code) in codes.iter().enumerate() {
            if let Ok(code) = std::ffi::CString::new(code.as_str()) { unsafe { set(i as u32, true, code.as_ptr()); } }
        }
    }

    fn set_dips(&mut self, value: &str) {
        LibretroCore::set_dips(self, value);
    }

    fn dip_layout(&self) -> Option<String> {
        LibretroCore::dip_layout(self)
    }

    fn rotation(&self) -> Option<u32> {
        LibretroCore::rotation(self)
    }

    fn set_option(&mut self, key: &str, value: &str) {
        LibretroCore::set_option(self, key, value);
    }

    fn load(&mut self, rom: &Path) -> Result<(), CoreError> {
        self.host.memory_regions.clear();
        self.host.polled_ports = 0;
        self.unload();
        // The pad comes from the ROM header: advertise the six-button code in
        // the copy the core reads (the file on disk is untouched).  Forcing the
        // device through `retro_set_controller_port_device` is deliberately
        // avoided — on this core it turned a working six-button pad into a
        // three-button one, so X/Y/Z went dead.
        let non_arcade_zip = is_zip_path(rom) && !is_arcade_path(rom);
        let (bytes, effective_path, pass_data, archive_entry) =
            if self.path_only || (self.need_fullpath && !non_arcade_zip && !self.six_button) {
                (Vec::new(), rom.to_path_buf(), false, None)
            } else if non_arcade_zip {
                match extract_console_zip_entry(rom)? {
                    Some((mut extracted, entry_name)) => {
                        if self.six_button && !extracted.is_empty() {
                            advertise_md_six_button(&mut extracted);
                        }
                        let temp = write_extracted_rom_temp(
                            &extracted_rom_dir(),
                            rom,
                            &entry_name,
                            &extracted,
                        )?;
                        self.extracted_temp = Some(temp.clone());
                        if self.need_fullpath {
                            // `need_fullpath` cores get the extracted temp path in
                            // `GameInfo::path`, while `GET_GAME_INFO_EXT` still points
                            // at the unpacked bytes and the archive entry name.
                            (extracted, temp, false, Some(entry_name))
                        } else {
                            (extracted, temp, true, Some(entry_name))
                        }
                    }
                    None => {
                        if self.need_fullpath {
                            (Vec::new(), rom.to_path_buf(), false, None)
                        } else {
                            let mut raw = std::fs::read(rom)?;
                            if self.six_button && !raw.is_empty() {
                                advertise_md_six_button(&mut raw);
                            }
                            (raw, rom.to_path_buf(), true, None)
                        }
                    }
                }
            } else {
                let mut raw = read_rom_file(rom)?;
                if self.six_button && !raw.is_empty() {
                    advertise_md_six_button(&mut raw);
                    if self.need_fullpath {
                        let name = rom
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("rom.md");
                        if let Ok(temp) =
                            write_extracted_rom_temp(&extracted_rom_dir(), rom, name, &raw)
                        {
                            self.extracted_temp = Some(temp.clone());
                            raw.clear();
                            (raw, temp, false, None)
                        } else {
                            (Vec::new(), rom.to_path_buf(), false, None)
                        }
                    } else {
                        (raw, rom.to_path_buf(), true, None)
                    }
                } else if self.need_fullpath {
                    (Vec::new(), rom.to_path_buf(), false, None)
                } else {
                    (raw, rom.to_path_buf(), true, None)
                }
            };
        self.rom = bytes;
        self.rom_path = Some(
            CString::new(effective_path.as_os_str().as_encoded_bytes())
                .map_err(|_| CoreError::Load("rom path contains a nul".into()))?,
        );
        let (ext_data, ext_size) = if self.rom.is_empty() {
            (ptr::null(), 0)
        } else {
            (self.rom.as_ptr() as *const c_void, self.rom.len())
        };
        // Publish the extended view (split path fields + unpacked ROM bytes)
        // for cores that declare `need_fullpath = true` and only take the ROM
        // from `RETRO_ENVIRONMENT_GET_GAME_INFO_EXT`: FCEUmm ignores
        // `GameInfo::data` and would otherwise open the `.zip` path itself,
        // where it has no ZIP decoder and rejects the archive.
        self.host.game_info_ext = game_info_ext(rom, archive_entry.as_deref(), ext_data, ext_size);
        let info = GameInfo {
            path: self.rom_path.as_ref().map_or(ptr::null(), |p| p.as_ptr()),
            data: if pass_data { ext_data } else { ptr::null() },
            size: if pass_data { ext_size } else { 0 },
            meta: ptr::null(),
        };
        let ok = {
            let _a = Active::bind(&mut self.host);
            unsafe { (self.api.load_game)(&info) }
        };
        // `persistent_data` is false: the view is only valid inside the call,
        // and the failure path below releases the buffer it points at.
        self.host.game_info_ext = None;
        if !ok {
            self.rom = Vec::new();
            self.rom_path = None;
            if let Some(temp) = self.extracted_temp.take() {
                let _ = std::fs::remove_file(temp);
            }
            return Err(CoreError::Load(format!("core refused {}", rom.display())));
        }
        self.loaded = true;
        if self.four_player {
            // fceumm reads the four-player list at load; the ports have to be
            // told afterwards, or players 3 and 4 stay disconnected.  Ports 2
            // and 3 on the fceumm gamepad subclass are the Four Score path.
            self.apply_four_player_ports();
        }
        let mut av = SystemAvInfo::default();
        unsafe { (self.api.get_system_av_info)(&mut av) };
        self.av = AvInfo {
            fps: av.timing.fps,
            sample_rate: av.timing.sample_rate,
        };
        Ok(())
    }

    fn run_frame(&mut self, input: ButtonMask) {
        self.run_frame_pads([
            input,
            ButtonMask::default(),
            ButtonMask::default(),
            ButtonMask::default(),
        ]);
    }

    fn run_frame_linked(&mut self, p1: ButtonMask, p2: ButtonMask) {
        self.run_frame_pads([p1, p2, ButtonMask::default(), ButtonMask::default()]);
    }

    fn run_frame_pads(&mut self, pads: [ButtonMask; 4]) {
        self.run_frame_analog(pads, [Stick::ZERO; 4]);
    }

    fn run_frame_analog(&mut self, pads: [ButtonMask; 4], sticks: [Stick; 4]) {
        if !self.loaded {
            return;
        }
        self.host.inputs = pads.map(|pad| pad.0);
        self.host.sticks = sticks;
        let _a = Active::bind(&mut self.host);
        unsafe { (self.api.run)() };
    }

    fn enable_four_player(&mut self, on: bool) {
        self.four_player = on;
        if on && self.loaded {
            self.apply_four_player_ports();
        }
    }

    fn set_frame_skip(&mut self, skip: bool) {
        let _a = Active::bind(&mut self.host);
        unsafe { report_audio_status(skip) };
    }

    fn video_xrgb8888(&self) -> &[u8] {
        let bytes = (self.host.canvas_w * self.host.canvas_h * 4) as usize;
        &self.host.video[..bytes]
    }

    fn video_epoch(&self) -> u64 {
        self.host.video_epoch
    }

    fn video_ptr(&self) -> usize {
        self.host.video.as_ptr() as usize
    }

    fn video_geom(&self) -> (u32, u32, usize) {
        self.host.video_geom
    }

    fn frame_size(&self) -> (u32, u32) {
        (self.host.canvas_w, self.host.canvas_h)
    }

    fn take_audio(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.host.audio)
    }

    fn serialize(&mut self) -> Result<Vec<u8>, CoreError> {
        // Ask the core for the size every time. The old cache keyed on the
        // SAVE_RAM chip size: a core that re-configures itself mid-session
        // (the `GET_VARIABLE_UPDATE` path) can change its serialize size
        // while the SRAM stays put, and a stale size means either the core
        // writing past the buffer or a zero-padded state that later refuses
        // to load.
        let size = {
            let _a = Active::bind(&mut self.host);
            unsafe { (self.api.serialize_size)() }
        };
        if size == 0 {
            if !self.no_state_warned {
                self.no_state_warned = true;
                eprintln!(
                    "slot: core: serialize_size=0 (no save state; reported once) loaded={} rom={:?} geom={:?}",
                    self.loaded,
                    self.rom_path.is_some(),
                    self.host.video_geom
                );
            }
            return Err(CoreError::State("core reports no state".into()));
        }
        self.serialize_at(size)
            .ok_or_else(|| CoreError::State("serialize refused".into()))
    }

    fn unserialize(&mut self, data: &[u8]) -> Result<(), CoreError> {
        if data.is_empty() {
            return Err(CoreError::State("empty state".into()));
        }
        let ok = {
            let _a = Active::bind(&mut self.host);
            unsafe { (self.api.unserialize)(data.as_ptr() as *const c_void, data.len()) }
        };
        if ok {
            Ok(())
        } else {
            Err(CoreError::State("unserialize refused".into()))
        }
    }

    fn system_ram(&self) -> Option<&[u8]> {
        self.memory(crate::ffi::MEMORY_SYSTEM_RAM)
    }

    fn memory_regions(&self) -> Option<&[MemoryRegion]> {
        (!self.host.memory_regions.is_empty()).then_some(self.host.memory_regions.as_slice())
    }

    fn read_memory(&self, address: u32, out: &mut [u8]) -> usize {
        for region in &self.host.memory_regions {
            let Some(start) = region_mapped_address(region, address as usize) else {
                continue;
            };
            let available = region.len.saturating_sub(start);
            let count = available.min(out.len());
            if count == 0 {
                continue;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    (region.ptr + region.offset + start) as *const u8,
                    out.as_mut_ptr(),
                    count,
                );
            }
            return count;
        }
        // snes9x does not publish SET_MEMORY_MAPS, but SYSTEM_RAM is the
        // 128 KiB WRAM starting at the SNES 0x7E0000 window.
        let ram = self.memory(crate::ffi::MEMORY_SYSTEM_RAM);
        if self.host.memory_regions.is_empty() {
            if let Some(ram) = ram {
                let base = match ram.len() {
                    0x2_0000 => Some(0x7E_0000usize),
                    0x1_0000 => Some(0xFF_0000usize),
                    _ => None,
                };
                if let Some(base) = base {
                    let offset = (address as usize).wrapping_sub(base);
                    if offset < ram.len() {
                        let count = (ram.len() - offset).min(out.len());
                        out[..count].copy_from_slice(&ram[offset..offset + count]);
                        return count;
                    }
                }
            }
        }
        ram.and_then(|ram| {
            let mut written = 0;
            for (offset, slot) in out.iter_mut().enumerate() {
                let address = address as usize + offset;
                let mapped = match address {
                    0x0000..=0x07FF => address,
                    0x0800..=0x1FFF => address & 0x07FF,
                    _ => break,
                };
                let Some(byte) = ram.get(mapped) else {
                    break;
                };
                *slot = *byte;
                written += 1;
            }
            (written > 0).then_some(written)
        })
        .unwrap_or(0)
    }

    fn save_ram(&self) -> Option<Vec<u8>> {
        let mut sav = self.memory(MEMORY_SAVE_RAM)?.to_vec();
        if let Some(rtc) = self.memory(MEMORY_RTC) {
            sav.extend_from_slice(rtc);
        }
        Some(sav)
    }

    fn load_save_ram(&mut self, data: &[u8]) -> Result<(), CoreError> {
        let Some(ram) = self.memory_mut(MEMORY_SAVE_RAM) else {
            return Err(CoreError::Unsupported("core exposes no save ram".into()));
        };
        let n = ram.len().min(data.len());
        ram[..n].copy_from_slice(&data[..n]);
        let rest = &data[n..];
        if let Some(rtc) = self.memory_mut(MEMORY_RTC) {
            let m = rtc.len().min(rest.len());
            rtc[..m].copy_from_slice(&rest[..m]);
        }
        Ok(())
    }

    fn av_info(&self) -> AvInfo {
        self.av
    }

    fn rumble(&self) -> Rumble {
        self.host.rumble.clone()
    }

    fn net(&self) -> Link {
        self.host.net.clone()
    }

    fn start_link(&mut self, client_id: u16) {
        let _a = Active::bind(&mut self.host);
        unsafe { begin_link(client_id) };
    }

    fn pump_link(&mut self) {
        let _a = Active::bind(&mut self.host);
        unsafe { drain_link() };
    }

    fn stop_link(&mut self) {
        let _a = Active::bind(&mut self.host);
        unsafe { halt_link() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::CStr;

    fn host_with(options: HashMap<String, CString>, options_dirty: bool) -> Box<Host> {
        Box::new(Host {
            video: vec![0; VIDEO_BYTES],
            canvas_w: GBA_W,
            canvas_h: GBA_H,
            format: PixelFormat::Xrgb8888,
            audio: Vec::new(),
            inputs: [0; 4],
            sticks: [Stick::ZERO; 4],
            polled_ports: 0,
            system_dir: CString::new(".").unwrap(),
            save_dir: CString::new(".").unwrap(),
            game_info_ext: None,
            rumble: Rumble::default(),
            asked_for_rumble: false,
            netpacket: None,
            net: Link::default(),
            net_peer: None,
            audio_status: None,
            options,
            options_dirty,
            declared: HashMap::new(),
            dips: None,
            dip_layout: None,
            rotation: None,
            memory_regions: Vec::new(),
            video_clamped: false,
            video_epoch: 0,
            video_geom: (0, 0, 0),
        })
    }

    fn declaration(key: &str, value: &str) -> (Variable, CString, CString) {
        let key = CString::new(key).unwrap();
        let value = CString::new(value).unwrap();
        let var = Variable {
            key: key.as_ptr(),
            value: value.as_ptr(),
        };
        (var, key, value)
    }

    fn end_of_list() -> Variable {
        Variable {
            key: ptr::null(),
            value: ptr::null(),
        }
    }

    #[test]
    fn set_variables_records_what_the_core_declared() {
        let mut host = host_with(HashMap::new(), false);
        let (a, _ak, _av) = declaration("mgba_sgb_borders", "Use Super Game Boy Borders; ON|OFF");
        let (b, _bk, _bv) =
            declaration("mgba_gb_colors_preset", "Game Boy Palette Preset; 0|1|2|3");
        let list = [a, b, end_of_list()];
        let ok = {
            let _active = Active::bind(&mut host);
            unsafe { environment(SET_VARIABLES, list.as_ptr() as *mut c_void) }
        };

        assert!(ok);
        assert_eq!(
            host.declared.get("mgba_sgb_borders").map(Vec::as_slice),
            Some(["ON".to_string(), "OFF".to_string()].as_slice())
        );
        assert_eq!(
            host.declared
                .get("mgba_gb_colors_preset")
                .map(Vec::as_slice),
            Some(["0", "1", "2", "3"].map(str::to_string).as_slice())
        );
        assert_eq!(
            host.declared.len(),
            2,
            "the walk ran past the terminator and read whatever was after it"
        );
        assert!(
            !host.declared.contains_key("mgba_sgb_border"),
            "a key the core never declared came back declared"
        );
    }

    #[test]
    fn set_variables_with_no_list_declares_nothing() {
        let mut host = host_with(HashMap::new(), false);
        host.declared
            .insert("stale".to_string(), vec!["x".to_string()]);

        let ok = {
            let _active = Active::bind(&mut host);
            unsafe { environment(SET_VARIABLES, ptr::null_mut()) }
        };

        assert!(ok);
        assert!(host.declared.is_empty(), "a stale declaration survived");
    }

    #[test]
    fn get_variable_writes_the_options_pointer_for_the_core_to_read() {
        let mut options = HashMap::new();
        options.insert("gpsp_serial".to_string(), CString::new("rfu").unwrap());
        let mut host = host_with(options, false);
        let _active = Active::bind(&mut host);

        let key = CString::new("gpsp_serial").unwrap();
        let mut var = Variable {
            key: key.as_ptr(),
            value: ptr::null(),
        };
        let ok = unsafe { environment(GET_VARIABLE, &mut var as *mut Variable as *mut c_void) };

        assert!(ok);
        let value = unsafe { CStr::from_ptr(var.value) };
        assert_eq!(value.to_str().unwrap(), "rfu");
    }

    #[test]
    fn get_variable_reports_false_for_an_unknown_key() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);

        let key = CString::new("nope").unwrap();
        let mut var = Variable {
            key: key.as_ptr(),
            value: ptr::null(),
        };
        let ok = unsafe { environment(GET_VARIABLE, &mut var as *mut Variable as *mut c_void) };

        assert!(!ok);
        assert!(var.value.is_null());
    }

    #[test]
    fn get_variable_update_reports_and_clears_the_dirty_flag() {
        let mut host = host_with(HashMap::new(), true);
        let _active = Active::bind(&mut host);

        let mut dirty = false;
        let ok =
            unsafe { environment(GET_VARIABLE_UPDATE, &mut dirty as *mut bool as *mut c_void) };
        assert!(ok);
        assert!(dirty, "first call must report the pending change");

        let mut dirty_again = true;
        let ok = unsafe {
            environment(
                GET_VARIABLE_UPDATE,
                &mut dirty_again as *mut bool as *mut c_void,
            )
        };
        assert!(ok);
        assert!(!dirty_again, "flag must be cleared after being read once");
    }

    #[test]
    fn get_variable_refuses_a_null_key() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);

        let mut var = Variable {
            key: ptr::null(),
            value: ptr::null(),
        };
        let ok = unsafe { environment(GET_VARIABLE, &mut var as *mut Variable as *mut c_void) };
        assert!(!ok);
    }

    thread_local! {
        static TEST_AUDIO_STATUS: RefCell<Vec<(bool, c_uint, bool)>> =
            const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn test_audio_status(active: bool, occupancy: c_uint, underrun: bool) {
        TEST_AUDIO_STATUS.with(|r| r.borrow_mut().push((active, occupancy, underrun)));
    }

    #[test]
    fn set_audio_buffer_status_callback_stores_what_the_core_hands_over() {
        let mut host = host_with(HashMap::new(), false);
        let mut cb = AudioBufferStatusCallback {
            callback: Some(test_audio_status),
        };
        let ok = {
            let _active = Active::bind(&mut host);
            unsafe {
                environment(
                    SET_AUDIO_BUFFER_STATUS_CALLBACK,
                    &mut cb as *mut AudioBufferStatusCallback as *mut c_void,
                )
            }
        };

        assert!(ok, "refusing this turns the cores' frameskip off entirely");
        assert!(host.audio_status.is_some(), "the callback was never stored");
    }

    #[test]
    fn set_audio_buffer_status_callback_null_withdraws_it() {
        let mut host = host_with(HashMap::new(), false);
        host.audio_status = Some(test_audio_status);
        let ok = {
            let _active = Active::bind(&mut host);
            unsafe { environment(SET_AUDIO_BUFFER_STATUS_CALLBACK, ptr::null_mut()) }
        };

        assert!(ok, "withdrawing is a legal call and must be answered true");
        assert!(host.audio_status.is_none());
    }

    #[test]
    fn set_frame_skip_tells_the_core_to_skip_by_reporting_an_underrun() {
        TEST_AUDIO_STATUS.with(|r| r.borrow_mut().clear());
        let mut host = host_with(HashMap::new(), false);
        host.audio_status = Some(test_audio_status);
        {
            let _active = Active::bind(&mut host);
            unsafe {
                report_audio_status(true);
                report_audio_status(false);
            }
        }

        TEST_AUDIO_STATUS.with(|r| {
            assert_eq!(
                r.borrow().as_slice(),
                &[(true, 0, true), (true, 100, false)],
                "the skip and the draw did not read as an underrun and a healthy buffer"
            );
        });
    }

    #[test]
    fn set_frame_skip_is_a_noop_when_the_core_registered_no_callback() {
        TEST_AUDIO_STATUS.with(|r| r.borrow_mut().clear());
        let mut host = host_with(HashMap::new(), false);
        {
            let _active = Active::bind(&mut host);
            unsafe { report_audio_status(true) };
        }

        TEST_AUDIO_STATUS.with(|r| assert!(r.borrow().is_empty()));
    }

    thread_local! {
        static TEST_RECEIVED: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
        static TEST_RECEIVED_CLIENT_IDS: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
        static TEST_POLLS: Cell<u32> = const { Cell::new(0) };
        static TEST_START_CLIENT: Cell<Option<u16>> = const { Cell::new(None) };
        static TEST_STOP_CALLS: Cell<u32> = const { Cell::new(0) };
        static TEST_CONNECTED_CLIENT: Cell<Option<u16>> = const { Cell::new(None) };
        static TEST_DISCONNECTED_CLIENT: Cell<Option<u16>> = const { Cell::new(None) };
    }

    fn reset_test_netpacket_recorders() {
        TEST_RECEIVED.with(|r| r.borrow_mut().clear());
        TEST_RECEIVED_CLIENT_IDS.with(|c| c.borrow_mut().clear());
        TEST_POLLS.with(|p| p.set(0));
        TEST_START_CLIENT.with(|c| c.set(None));
        TEST_STOP_CALLS.with(|c| c.set(0));
        TEST_CONNECTED_CLIENT.with(|c| c.set(None));
        TEST_DISCONNECTED_CLIENT.with(|c| c.set(None));
    }

    unsafe extern "C" fn test_receive(buf: *const c_void, len: usize, client_id: u16) {
        let bytes = std::slice::from_raw_parts(buf as *const u8, len).to_vec();
        TEST_RECEIVED.with(|r| r.borrow_mut().push(bytes));
        TEST_RECEIVED_CLIENT_IDS.with(|c| c.borrow_mut().push(client_id));
    }

    unsafe extern "C" fn test_receive_reentrant(buf: *const c_void, len: usize, client_id: u16) {
        test_receive(buf, len, client_id);
        let reentrant = b"reentrant";
        netpacket_send(0, reentrant.as_ptr() as *const c_void, reentrant.len(), 0);
    }

    unsafe extern "C" fn test_start_reentrant(
        client_id: u16,
        _send: NetpacketSend,
        poll_receive: NetpacketPollReceive,
    ) {
        TEST_START_CLIENT.with(|c| c.set(Some(client_id)));
        poll_receive();
    }

    unsafe extern "C" fn test_poll() {
        TEST_POLLS.with(|p| p.set(p.get() + 1));
    }

    unsafe extern "C" fn test_start(
        client_id: u16,
        _send: NetpacketSend,
        _poll_receive: NetpacketPollReceive,
    ) {
        TEST_START_CLIENT.with(|c| c.set(Some(client_id)));
    }

    unsafe extern "C" fn test_stop() {
        TEST_STOP_CALLS.with(|c| c.set(c.get() + 1));
    }

    unsafe extern "C" fn test_connected(client_id: u16) -> bool {
        TEST_CONNECTED_CLIENT.with(|c| c.set(Some(client_id)));
        true
    }

    unsafe extern "C" fn test_disconnected(client_id: u16) {
        TEST_DISCONNECTED_CLIENT.with(|c| c.set(Some(client_id)));
    }

    fn test_netpacket_callback() -> NetpacketCallback {
        NetpacketCallback {
            start: Some(test_start),
            receive: Some(test_receive),
            stop: None,
            poll: Some(test_poll),
            connected: None,
            disconnected: None,
            protocol_version: ptr::null(),
        }
    }

    #[test]
    fn set_netpacket_interface_stores_the_callback_the_core_hands_over() {
        let mut host = host_with(HashMap::new(), false);
        let mut cb = test_netpacket_callback();
        let ok = {
            let _active = Active::bind(&mut host);
            unsafe {
                environment(
                    SET_NETPACKET_INTERFACE,
                    &mut cb as *mut NetpacketCallback as *mut c_void,
                )
            }
        };

        assert!(ok);
        assert!(host.netpacket.is_some(), "the callback was never stored");
    }

    #[test]
    fn set_netpacket_interface_null_data_withdraws_the_interface() {
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        let ok = {
            let _active = Active::bind(&mut host);
            unsafe { environment(SET_NETPACKET_INTERFACE, ptr::null_mut()) }
        };

        assert!(ok, "withdrawing is a legal call and must be answered true");
        assert!(
            host.netpacket.is_none(),
            "a NULL data pointer must clear a previously registered callback"
        );
    }

    #[test]
    fn netpacket_send_pushes_the_cores_packet_onto_outbound() {
        let mut host = host_with(HashMap::new(), false);
        let packet = b"link cable byte";
        {
            let _active = Active::bind(&mut host);
            unsafe {
                netpacket_send(
                    NETPACKET_RELIABLE,
                    packet.as_ptr() as *const c_void,
                    packet.len(),
                    0,
                )
            };
        }

        assert_eq!(host.net.take_outbound().as_deref(), Some(&packet[..]));
        assert_eq!(host.net.take_outbound(), None, "only one packet was sent");
    }

    #[test]
    fn netpacket_send_ignores_a_null_or_empty_packet() {
        let mut host = host_with(HashMap::new(), false);
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_send(0, ptr::null(), 4, 0) };
            unsafe { netpacket_send(0, [1u8].as_ptr() as *const c_void, 0, 0) };
        }

        assert_eq!(
            host.net.take_outbound(),
            None,
            "a null buffer or zero length must not enqueue a phantom packet"
        );
    }

    #[test]
    fn netpacket_poll_receive_drains_inbound_into_the_cores_receive_in_order() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.set_active(true);
        host.net_peer = Some(1);
        host.net.push_inbound(b"first".to_vec());
        host.net.push_inbound(b"second".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_poll_receive() };
        }

        TEST_RECEIVED.with(|r| {
            assert_eq!(
                r.borrow().as_slice(),
                &[b"first".to_vec(), b"second".to_vec()],
                "order was not kept"
            );
        });
        assert_eq!(host.net.take_inbound(), None, "queue must be drained");
    }

    #[test]
    fn netpacket_poll_receive_does_nothing_without_a_receive_callback() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.net.set_active(true);
        host.net.push_inbound(b"stranded".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_poll_receive() };
        }

        TEST_RECEIVED.with(|r| assert!(r.borrow().is_empty()));
        assert_eq!(
            host.net.take_inbound().as_deref(),
            Some(&b"stranded"[..]),
            "with nowhere to hand the packet it must be left queued, not dropped"
        );
    }

    #[test]
    fn netpacket_poll_receive_does_nothing_once_the_session_is_no_longer_active() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.push_inbound(b"stale".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_poll_receive() };
        }

        TEST_RECEIVED.with(|r| assert!(r.borrow().is_empty(), "an ended session reached the core"));
        assert_eq!(
            host.net.take_inbound().as_deref(),
            Some(&b"stale"[..]),
            "the packet must be left queued, not delivered to a session that already ended"
        );
    }

    #[test]
    fn netpacket_poll_receive_does_nothing_without_a_recorded_peer() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.set_active(true);
        host.net.push_inbound(b"orphaned".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_poll_receive() };
        }

        TEST_RECEIVED.with(|r| {
            assert!(
                r.borrow().is_empty(),
                "a packet must not be delivered with no peer to tag it"
            )
        });
        assert_eq!(
            host.net.take_inbound().as_deref(),
            Some(&b"orphaned"[..]),
            "the packet must be left queued, not delivered mislabelled as our own id"
        );
    }

    #[test]
    fn netpacket_poll_receive_tags_packets_with_the_peers_client_id() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(0) };
        }
        reset_test_netpacket_recorders();
        host.net.push_inbound(b"from the peer".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_poll_receive() };
        }

        TEST_RECEIVED_CLIENT_IDS.with(|c| {
            assert_eq!(
                c.borrow().as_slice(),
                &[1],
                "packets must be tagged with the peer's id, not the host's own"
            );
        });
    }

    #[test]
    fn drain_link_hands_the_core_everything_waiting_then_polls() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.set_active(true);
        host.net_peer = Some(1);
        host.net.push_inbound(b"queued".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED.with(|r| assert_eq!(r.borrow().as_slice(), &[b"queued".to_vec()]));
        TEST_POLLS.with(|p| assert_eq!(p.get(), 1, "poll must run once a frame"));
    }

    #[test]
    fn drain_link_polls_even_with_nothing_inbound() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.set_active(true);
        host.net_peer = Some(1);
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_POLLS.with(|p| assert_eq!(p.get(), 1));
    }

    #[test]
    fn drain_link_skips_poll_when_the_core_offered_none() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            poll: None,
            ..test_netpacket_callback()
        });
        host.net.set_active(true);
        host.net_peer = Some(1);
        host.net.push_inbound(b"still delivered".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED.with(|r| {
            assert_eq!(r.borrow().as_slice(), &[b"still delivered".to_vec()]);
        });
        TEST_POLLS.with(|p| assert_eq!(p.get(), 0, "poll is optional and was not offered"));
    }

    #[test]
    fn drain_link_is_a_noop_when_the_core_never_registered_netpacket() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.net.set_active(true);
        host.net.push_inbound(b"nobody asked".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED.with(|r| assert!(r.borrow().is_empty()));
        TEST_POLLS.with(|p| assert_eq!(p.get(), 0));
        assert_eq!(
            host.net.take_inbound().as_deref(),
            Some(&b"nobody asked"[..]),
            "with no registered core the packet must be left queued, not lost"
        );
    }

    #[test]
    fn drain_link_does_nothing_once_the_session_is_no_longer_active() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.push_inbound(b"stale".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED.with(|r| assert!(r.borrow().is_empty(), "an ended session reached the core"));
        TEST_POLLS.with(|p| assert_eq!(p.get(), 0, "an ended session must not be polled either"));
        assert_eq!(
            host.net.take_inbound().as_deref(),
            Some(&b"stale"[..]),
            "the packet must be left queued, not delivered to a session that already ended"
        );
    }

    #[test]
    fn drain_link_does_nothing_without_a_recorded_peer() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        host.net.set_active(true);
        host.net.push_inbound(b"orphaned".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED.with(|r| {
            assert!(
                r.borrow().is_empty(),
                "a packet must not be delivered with no peer to tag it"
            )
        });
        TEST_POLLS.with(|p| {
            assert_eq!(
                p.get(),
                0,
                "must not even poll with no peer to tag a receive"
            )
        });
        assert_eq!(
            host.net.take_inbound().as_deref(),
            Some(&b"orphaned"[..]),
            "the packet must be left queued, not delivered mislabelled as our own id"
        );
    }

    #[test]
    fn drain_link_tags_packets_with_the_peers_client_id() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(0) };
        }
        reset_test_netpacket_recorders();
        host.net.push_inbound(b"from the peer".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED_CLIENT_IDS.with(|c| {
            assert_eq!(
                c.borrow().as_slice(),
                &[1],
                "packets must be tagged with the peer's id, not our own"
            );
        });
    }

    #[test]
    fn drain_link_survives_the_reentrancy_gpsp_documents() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            receive: Some(test_receive_reentrant),
            ..test_netpacket_callback()
        });
        host.net.set_active(true);
        host.net_peer = Some(1);
        host.net.push_inbound(b"queued".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { drain_link() };
        }

        TEST_RECEIVED.with(|r| assert_eq!(r.borrow().as_slice(), &[b"queued".to_vec()]));
        assert_eq!(
            host.net.take_outbound().as_deref(),
            Some(&b"reentrant"[..]),
            "the reentrant netpacket_send call must still reach outbound"
        );
    }

    #[test]
    fn netpacket_poll_receive_survives_the_reentrancy_gpsp_documents() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            receive: Some(test_receive_reentrant),
            ..test_netpacket_callback()
        });
        host.net.set_active(true);
        host.net_peer = Some(1);
        host.net.push_inbound(b"queued".to_vec());
        {
            let _active = Active::bind(&mut host);
            unsafe { netpacket_poll_receive() };
        }

        assert_eq!(host.net.take_outbound().as_deref(), Some(&b"reentrant"[..]));
    }

    #[test]
    fn begin_link_survives_a_core_that_reenters_from_start() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            start: Some(test_start_reentrant),
            ..test_netpacket_callback()
        });
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(0) };
        }

        TEST_START_CLIENT.with(|c| assert_eq!(c.get(), Some(0)));
        assert!(host.net.is_active());
    }

    #[test]
    fn begin_link_hands_the_core_its_client_id_and_marks_the_session_active() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());
        assert!(
            !host.net.is_active(),
            "a fresh link is not backing a session"
        );
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(1) };
        }

        TEST_START_CLIENT.with(|c| assert_eq!(c.get(), Some(1), "client id was not forwarded"));
        assert!(
            host.net.is_active(),
            "starting a session must mark the link active"
        );
    }

    #[test]
    fn begin_link_is_a_noop_when_the_core_never_registered_netpacket() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(0) };
        }

        TEST_START_CLIENT.with(|c| assert_eq!(c.get(), None, "nothing to start, nothing called"));
        assert!(!host.net.is_active());
    }

    #[test]
    fn begin_link_calls_connected_with_the_peers_client_id() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            connected: Some(test_connected),
            ..test_netpacket_callback()
        });
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(0) };
        }

        TEST_CONNECTED_CLIENT.with(|c| {
            assert_eq!(
                c.get(),
                Some(1),
                "connected was not called with the peer's id"
            )
        });
    }

    #[test]
    fn begin_link_is_fine_with_no_connected_callback() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());

        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(0) };
        }

        assert!(
            host.net.is_active(),
            "a missing connected callback must not stop the session from starting"
        );
    }

    #[test]
    fn halt_link_calls_the_cores_stop_when_it_registered_one() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            stop: Some(test_stop),
            ..test_netpacket_callback()
        });
        {
            let _active = Active::bind(&mut host);
            unsafe { halt_link() };
        }

        TEST_STOP_CALLS.with(|c| assert_eq!(c.get(), 1, "stop was never called"));
    }

    #[test]
    fn halt_link_is_a_noop_when_the_core_never_offered_a_stop() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(test_netpacket_callback());

        {
            let _active = Active::bind(&mut host);
            unsafe { halt_link() };
        }

        TEST_STOP_CALLS.with(|c| assert_eq!(c.get(), 0));
    }

    #[test]
    fn halt_link_calls_disconnected_with_the_peers_client_id() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            disconnected: Some(test_disconnected),
            ..test_netpacket_callback()
        });
        {
            let _active = Active::bind(&mut host);
            unsafe { begin_link(1) };
        }
        {
            let _active = Active::bind(&mut host);
            unsafe { halt_link() };
        }

        TEST_DISCONNECTED_CLIENT.with(|c| {
            assert_eq!(
                c.get(),
                Some(0),
                "disconnected was not called with the peer's id"
            )
        });
    }

    #[test]
    fn halt_link_does_not_call_disconnected_when_no_session_ever_started() {
        reset_test_netpacket_recorders();
        let mut host = host_with(HashMap::new(), false);
        host.netpacket = Some(NetpacketCallback {
            disconnected: Some(test_disconnected),
            ..test_netpacket_callback()
        });

        {
            let _active = Active::bind(&mut host);
            unsafe { halt_link() };
        }

        TEST_DISCONNECTED_CLIENT.with(|c| assert_eq!(c.get(), None, "nothing was ever connected"));
    }

    #[test]
    fn input_state_answers_each_port_from_its_own_mask() {
        let mut host = host_with(HashMap::new(), false);
        host.inputs = [
            ButtonMask::A,
            ButtonMask::B | ButtonMask::START,
            ButtonMask::UP,
            ButtonMask::DOWN,
        ];
        let _active = Active::bind(&mut host);

        let mask = |port| unsafe { input_state(port, DEVICE_JOYPAD, 0, JOYPAD_MASK) } as u16;
        assert_eq!(mask(0), ButtonMask::A);
        assert_eq!(mask(1), ButtonMask::B | ButtonMask::START);
    }

    #[test]
    fn input_state_answers_single_buttons_on_port_1() {
        let mut host = host_with(HashMap::new(), false);
        host.inputs = [0, ButtonMask::B, 0, 0];
        let _active = Active::bind(&mut host);

        let button = |id| unsafe { input_state(1, DEVICE_JOYPAD, 0, id) };
        assert_eq!(button(0), 1, "B is bit 0 of the libretro joypad");
        assert_eq!(button(8), 0, "A is not held on port 1");
    }

    #[test]
    fn input_state_answers_the_famicoms_third_and_fourth_pads() {
        let mut host = host_with(HashMap::new(), false);
        host.inputs = [u16::MAX; 4];
        let _active = Active::bind(&mut host);

        let mask = |port| unsafe { input_state(port, DEVICE_JOYPAD, 0, JOYPAD_MASK) } as u16;
        assert_eq!(mask(2), u16::MAX, "port 2 is not the third pad");
        assert_eq!(mask(3), u16::MAX, "port 3 is not the fourth pad");
        assert_eq!(
            unsafe { input_state(4, DEVICE_JOYPAD, 0, JOYPAD_MASK) },
            0,
            "a fifth pad must stay silent"
        );
    }

    #[test]
    fn input_state_answers_analog_sticks_on_their_own_port() {
        let mut host = host_with(HashMap::new(), false);
        host.sticks = [
            Stick {
                x: -1200,
                y: 1400,
                rx: 500,
                ry: -600,
            },
            Stick {
                x: 30000,
                y: -30000,
                rx: -20000,
                ry: 21000,
            },
            Stick::ZERO,
            Stick::ZERO,
        ];
        let _active = Active::bind(&mut host);

        let axis = |port, index, id| unsafe { input_state(port, DEVICE_ANALOG, index, id) };
        assert_eq!(axis(0, 0, ANALOG_X), -1200);
        assert_eq!(axis(0, 0, ANALOG_Y), 1400);
        assert_eq!(axis(0, 1, ANALOG_X), 500);
        assert_eq!(axis(0, 1, ANALOG_Y), -600);
        assert_eq!(axis(1, 0, ANALOG_X), 30000);
        assert_eq!(axis(1, 1, ANALOG_Y), 21000);
        assert_eq!(axis(2, 0, ANALOG_X), 0);
        assert_eq!(axis(4, 0, ANALOG_X), 0, "a fifth analog port stays silent");
    }

    #[test]
    fn a_small_picture_is_centred_in_the_buffer() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);
        let frame = vec![0xffu8; 160 * 144 * 4];
        unsafe { video_refresh(frame.as_ptr() as *const c_void, 160, 144, 160 * 4) };

        let lit =
            |x: usize, y: usize| unsafe { with_host(|h| h.video[(y * 240 + x) * 4]) }.unwrap() != 0;
        assert!(lit(40, 8), "the top left of the picture is not at (40, 8)");
        assert!(lit(199, 151), "the bottom right is not at (199, 151)");
        assert!(!lit(39, 8), "the picture starts one column too early");
        assert!(!lit(40, 7), "the picture starts one row too early");
    }

    #[test]
    fn the_margin_is_cleared_when_the_picture_shrinks() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);
        unsafe {
            let full = vec![0xffu8; 240 * 160 * 4];
            video_refresh(full.as_ptr() as *const c_void, 240, 160, 240 * 4);
            let small = vec![0x11u8; 160 * 144 * 4];
            video_refresh(small.as_ptr() as *const c_void, 160, 144, 160 * 4);
        }
        let corner = unsafe { with_host(|h| h.video[0]) }.unwrap();
        assert_eq!(corner, 0, "the previous picture is still in the margin");
    }

    /// 板子比画布窄：居中补黑，一个像素都不丢（补边由上层按真实尺寸裁掉）。
    #[test]
    fn a_four_by_three_board_sits_inside_the_cabinet_canvas() {
        let mut host = host_with(HashMap::new(), false);
        host.canvas_w = 512;
        host.canvas_h = 256;
        let _active = Active::bind(&mut host);
        // 320×224：Konami 那类板子。
        let frame = vec![0xffu8; 320 * 224 * 4];
        unsafe { video_refresh(frame.as_ptr() as *const c_void, 320, 224, 320 * 4) };
        let lit = |x: usize, y: usize| unsafe { with_host(|h| h.video[(y * 512 + x) * 4]) }.unwrap() != 0;
        // (512-320)/2 = 96, (256-224)/2 = 16
        assert!(lit(96, 16), "the picture does not start at (96, 16)");
        assert!(lit(415, 239), "the picture does not end at (415, 239)");
        assert!(!lit(95, 16), "the margin was not left clear");
    }

    /// 板子比画布宽：以前会被按画布宽度切掉右边（三国战记 448 宽被切成 384）。
    #[test]
    fn a_board_wider_than_the_old_canvas_keeps_its_right_edge() {
        let mut host = host_with(HashMap::new(), false);
        host.canvas_w = 512;
        host.canvas_h = 256;
        let _active = Active::bind(&mut host);
        // 448×224 的 PGM 板子；最右一列涂成 0x7f 以便检查它落到了哪里。
        let mut frame = vec![0x11u8; 448 * 224 * 4];
        for y in 0..224 {
            let at = (y * 448 + 447) * 4;
            frame[at] = 0x7f;
        }
        unsafe { video_refresh(frame.as_ptr() as *const c_void, 448, 224, 448 * 4) };
        // (512-448)/2 = 32 → 最右列落在 32 + 447 = 479。
        let right = unsafe { with_host(|h| h.video[(100 * 512 + 479) * 4]) }.unwrap();
        assert_eq!(right, 0x7f, "the 448-wide board lost its right edge");
        let after = unsafe { with_host(|h| h.video[(100 * 512 + 480) * 4]) }.unwrap();
        assert_eq!(after, 0, "the margin after the board is not clear");
    }

    fn gradient(w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                px[o] = x as u8;
                px[o + 1] = y as u8;
                px[o + 2] = (x ^ y) as u8;
            }
        }
        px
    }

    #[test]
    fn a_full_size_picture_is_unmoved() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);
        let frame = gradient(GBA_W as usize, GBA_H as usize);
        unsafe {
            video_refresh(
                frame.as_ptr() as *const c_void,
                GBA_W,
                GBA_H,
                GBA_W as usize * 4,
            )
        };

        let shown =
            unsafe { with_host(|h| h.video[..(GBA_W * GBA_H * 4) as usize].to_vec()) }.unwrap();
        assert_eq!(shown, frame);
    }

    #[test]
    fn a_famicom_canvas_keeps_a_famicom_frame_unmoved() {
        let mut host = host_with(HashMap::new(), false);
        host.set_canvas(256, 224);
        let _active = Active::bind(&mut host);
        let frame = gradient(256, 224);
        unsafe {
            video_refresh(
                frame.as_ptr() as *const c_void,
                256,
                224,
                256 * 4, // the source stride, not the canvas stride
            )
        };

        let shown = unsafe { with_host(|h| h.video[..256 * 224 * 4].to_vec()) }.unwrap();
        assert_eq!(
            shown, frame,
            "a 256-wide frame was copied with the old 240-wide stride"
        );
    }

    #[test]
    fn a_small_picture_is_centred_in_the_famicom_canvas() {
        let mut host = host_with(HashMap::new(), false);
        host.set_canvas(256, 224);
        let _active = Active::bind(&mut host);
        let frame = vec![0xffu8; 160 * 144 * 4];
        unsafe { video_refresh(frame.as_ptr() as *const c_void, 160, 144, 160 * 4) };

        // (256-160)/2 = 48 columns and (224-144)/2 = 40 rows of margin.
        let lit =
            |x: usize, y: usize| unsafe { with_host(|h| h.video[(y * 256 + x) * 4]) }.unwrap() != 0;
        assert!(lit(48, 40), "the top left of the picture is not at (48, 40)");
        assert!(
            lit(207, 183),
            "the bottom right is not at (207, 183) on the Famicom canvas"
        );
        assert!(!lit(47, 40), "the picture starts one column too early");
        assert!(!lit(48, 39), "the picture starts one row too early");
    }

    #[test]
    fn a_canvas_larger_than_the_shared_buffer_is_clamped() {
        let mut host = host_with(HashMap::new(), false);
        host.set_canvas(MAX_FRAME_W + 1, MAX_FRAME_H + 1);
        assert_eq!((host.canvas_w, host.canvas_h), (MAX_FRAME_W, MAX_FRAME_H));
        assert!(
            host.canvas_w * host.canvas_h * 4 <= VIDEO_BYTES as u32,
            "the canvas would run past the frame buffer"
        );
    }

    #[test]
    fn get_can_dupe_tells_a_core_the_frontend_keeps_the_last_frame() {
        assert_eq!(GET_CAN_DUPE, 3);

        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);

        let mut can_dupe = false;
        let ok = unsafe { environment(GET_CAN_DUPE, &mut can_dupe as *mut bool as *mut c_void) };

        assert!(ok, "a core that asks has to be answered, not ignored");
        assert!(
            can_dupe,
            "the frontend does keep the last frame, so it must say so"
        );
    }

    #[test]
    fn get_can_dupe_refuses_a_null_pointer() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);

        assert!(!unsafe { environment(GET_CAN_DUPE, ptr::null_mut()) });
    }

    #[test]
    fn a_tate_request_is_recorded_but_the_core_is_told_to_keep_its_geometry() {
        assert_eq!(SET_ROTATION, 1);
        let mut host = host_with(HashMap::new(), false);
        let asked = 1u32;
        {
            let _active = Active::bind(&mut host);
            let ok = unsafe { environment(SET_ROTATION, &asked as *const u32 as *mut c_void) };
            assert!(
                !ok,
                "linkSlot turns the picture itself; a core told `true` would think it is already upright"
            );
        }
        assert_eq!(
            host.rotation,
            Some(1),
            "the request is the only per-board orientation signal the frontend gets"
        );

        // A flipped TATE board asks for 3 and must be recorded as such.
        let asked = 3u32;
        {
            let _active = Active::bind(&mut host);
            assert!(!unsafe { environment(SET_ROTATION, &asked as *const u32 as *mut c_void) });
        }
        assert_eq!(host.rotation, Some(3));

        // Null is a core bug, not a rotation of zero.
        {
            let _active = Active::bind(&mut host);
            assert!(!unsafe { environment(SET_ROTATION, ptr::null_mut()) });
        }
        assert_eq!(host.rotation, Some(3));
    }

    #[test]
    fn a_duplicate_frame_leaves_the_previous_picture_exactly_as_it_was() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);
        let frame = gradient(GBA_W as usize, GBA_H as usize);
        unsafe {
            video_refresh(
                frame.as_ptr() as *const c_void,
                GBA_W,
                GBA_H,
                GBA_W as usize * 4,
            );
            video_refresh(ptr::null(), GBA_W, GBA_H, GBA_W as usize * 4);
        }

        let shown =
            unsafe { with_host(|h| h.video[..(GBA_W * GBA_H * 4) as usize].to_vec()) }.unwrap();
        assert_eq!(
            shown, frame,
            "a duplicate frame changed the picture instead of keeping it"
        );
    }

    #[test]
    fn a_duplicate_frame_keeps_a_centred_game_boy_picture_where_it_is() {
        let mut host = host_with(HashMap::new(), false);
        let _active = Active::bind(&mut host);
        let frame = gradient(160, 144);
        unsafe { video_refresh(frame.as_ptr() as *const c_void, 160, 144, 160 * 4) };
        let drawn = unsafe { with_host(|h| h.video.clone()) }.unwrap();

        unsafe {
            video_refresh(ptr::null(), 160, 144, 160 * 4);
            video_refresh(ptr::null(), 160, 144, 160 * 4);
        }

        let kept = unsafe { with_host(|h| h.video.clone()) }.unwrap();
        assert_eq!(kept, drawn, "the picture did not survive two duplicates");
        let lit = (58 * GBA_W as usize + 140) * 4;
        assert_eq!(
            &kept[lit..lit + 3],
            &[100u8, 50, 100 ^ 50],
            "the picture was blanked or moved where a duplicate should have kept it"
        );
    }

    #[test]
    fn game_info_ext_describes_a_zip_entry() {
        let rom = [0x4e, 0x45, 0x53, 0x1a, 0, 0, 0, 0];
        let state = game_info_ext(
            Path::new("/mnt/sdcard/Games/FC/H017-魂斗罗1.zip"),
            Some("Games/FC/H017-魂斗罗1.NES"),
            rom.as_ptr() as *const c_void,
            rom.len(),
        )
        .expect("zip entry has a usable description");
        let view = &state.view;
        let text = |p: *const c_char| unsafe { CStr::from_ptr(p) }.to_str().unwrap();
        assert_eq!(text(view.full_path), "/mnt/sdcard/Games/FC/H017-魂斗罗1.zip");
        assert_eq!(
            text(view.archive_path),
            "/mnt/sdcard/Games/FC/H017-魂斗罗1.zip"
        );
        assert_eq!(text(view.archive_file), "Games/FC/H017-魂斗罗1.NES");
        assert_eq!(text(view.dir), "/mnt/sdcard/Games/FC");
        assert_eq!(text(view.name), "H017-魂斗罗1", "name is the entry stem");
        assert_eq!(text(view.ext), "nes", "the extension is lower-cased");
        assert!(view.meta.is_null());
        assert!(view.file_in_archive);
        assert!(!view.persistent_data);
        assert_eq!(view.data, rom.as_ptr() as *const c_void);
        assert_eq!(view.size, rom.len());
    }

    #[test]
    fn game_info_ext_describes_a_plain_rom_file() {
        let rom = [0u8; 16];
        let state = game_info_ext(
            Path::new("/mnt/sdcard/Games/FC/D009-地球冒险1汉化版.nes"),
            None,
            rom.as_ptr() as *const c_void,
            rom.len(),
        )
        .unwrap();
        let view = &state.view;
        let text = |p: *const c_char| unsafe { CStr::from_ptr(p) }.to_str().unwrap();
        assert_eq!(
            text(view.full_path),
            "/mnt/sdcard/Games/FC/D009-地球冒险1汉化版.nes"
        );
        assert_eq!(text(view.dir), "/mnt/sdcard/Games/FC");
        assert_eq!(text(view.name), "D009-地球冒险1汉化版");
        assert_eq!(text(view.ext), "nes");
        assert!(view.archive_path.is_null());
        assert!(view.archive_file.is_null());
        assert!(!view.file_in_archive);
        assert_eq!(view.data, rom.as_ptr() as *const c_void);
        assert_eq!(view.size, rom.len());
    }

    #[test]
    fn the_environment_answers_get_game_info_ext_only_when_prepared() {
        let rom = [0u8; 8];
        let mut host = host_with(HashMap::new(), false);
        let mut answer: *const GameInfoExt = ptr::null();
        {
            let _active = Active::bind(&mut host);
            assert!(
                !unsafe { environment(GET_GAME_INFO_EXT, &mut answer as *mut _ as *mut c_void) },
                "no view must be offered before a ROM is prepared"
            );
        }
        assert!(answer.is_null());

        host.game_info_ext = game_info_ext(
            Path::new("/tmp/H017-魂斗罗1.zip"),
            Some("H017-魂斗罗1.nes"),
            rom.as_ptr() as *const c_void,
            rom.len(),
        );
        let ok = {
            let _active = Active::bind(&mut host);
            unsafe { environment(GET_GAME_INFO_EXT, &mut answer as *mut _ as *mut c_void) }
        };
        assert!(ok);
        assert!(!answer.is_null());
        let view = unsafe { &*answer };
        assert!(view.file_in_archive);
        let name = unsafe { CStr::from_ptr(view.name) }.to_str().unwrap();
        let ext = unsafe { CStr::from_ptr(view.ext) }.to_str().unwrap();
        let dir = unsafe { CStr::from_ptr(view.dir) }.to_str().unwrap();
        assert_eq!((dir, name, ext), ("/tmp", "H017-魂斗罗1", "nes"));
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn game_info_ext_matches_the_c_struct_layout() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<GameInfoExt>(), 80);
        assert_eq!(offset_of!(GameInfoExt, full_path), 0);
        assert_eq!(offset_of!(GameInfoExt, archive_path), 8);
        assert_eq!(offset_of!(GameInfoExt, archive_file), 16);
        assert_eq!(offset_of!(GameInfoExt, dir), 24);
        assert_eq!(offset_of!(GameInfoExt, name), 32);
        assert_eq!(offset_of!(GameInfoExt, ext), 40);
        assert_eq!(offset_of!(GameInfoExt, meta), 48);
        assert_eq!(offset_of!(GameInfoExt, data), 56);
        assert_eq!(offset_of!(GameInfoExt, size), 64);
        assert_eq!(offset_of!(GameInfoExt, file_in_archive), 72);
        assert_eq!(offset_of!(GameInfoExt, persistent_data), 73);
    }
}

#[cfg(test)]
mod md_header_tests {
    use super::advertise_md_six_button;

    fn header(peripherals: &[u8; 14]) -> Vec<u8> {
        let mut rom = vec![0u8; 0x400];
        rom[0x100..0x104].copy_from_slice(b"SEGA");
        rom[0x190..0x19E].copy_from_slice(peripherals);
        rom
    }

    #[test]
    fn a_three_button_header_gets_the_six_button_code() {
        let mut rom = header(b"J             ");
        advertise_md_six_button(&mut rom);
        assert!(
            rom[0x190..0x19E].contains(&b'6'),
            "the header has to advertise the six-button pad: {:?}",
            &rom[0x190..0x19E]
        );
        assert_eq!(&rom[0x190..0x191], b"J", "the 3-button code must stay");
    }

    #[test]
    fn a_header_that_already_advertises_six_is_left_alone() {
        let mut rom = header(b"J6            ");
        advertise_md_six_button(&mut rom);
        assert_eq!(&rom[0x190..0x19E], b"J6            ");
    }

    #[test]
    fn non_sega_data_is_not_touched() {
        let mut rom = vec![0u8; 0x400];
        rom[0x190..0x19E].fill(b' ');
        let before = rom.clone();
        advertise_md_six_button(&mut rom);
        assert_eq!(rom, before);
    }
}

/// Apply libretro's masked mapping rules and return the byte offset inside the
/// descriptor, or `None` when `address` is not in this region.
fn region_mapped_address(region: &MemoryRegion, address: usize) -> Option<usize> {
    if region.select != 0 {
        if (address & region.select) != (region.start & region.select) {
            return None;
        }
        let physical = (address & !region.disconnect).wrapping_sub(region.start);
        return (physical < region.len).then_some(physical);
    }
    let offset = address.wrapping_sub(region.start);
    (offset < region.len).then_some(offset)
}

#[cfg(test)]
mod mapping_tests {
    use super::*;
    fn region(start: usize, select: usize, disconnect: usize, len: usize) -> MemoryRegion {
        MemoryRegion {
            ptr: 0x1000,
            offset: 0,
            start,
            select,
            disconnect,
            len,
        }
    }
    #[test]
    fn an_unmasked_gba_region_maps_by_offset() {
        let gba = region(0x0200_0000, 0, 0, 0x40_000);
        assert_eq!(region_mapped_address(&gba, 0x0200_0000), Some(0));
        assert_eq!(region_mapped_address(&gba, 0x0203_FFFF), Some(0x3_FFFF));
        assert_eq!(region_mapped_address(&gba, 0x0204_0000), None);
        assert_eq!(region_mapped_address(&gba, 0x0300_0000), None);
    }
    #[test]
    fn a_masked_region_rejects_addresses_that_do_not_match() {
        let masked = region(0x0200_0000, 0x0F00_0000, 0, 0x40_000);
        assert_eq!(region_mapped_address(&masked, 0x0200_0004), Some(4));
        assert_eq!(region_mapped_address(&masked, 0x0300_0000), None);
    }

}

fn is_arcade_path(rom: &Path) -> bool {
    rom.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s.eq_ignore_ascii_case("arcade") || s.eq_ignore_ascii_case("neogeo")
    })
}

fn is_console_rom_ext(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "gba" | "gb" | "gbc" | "nes" | "sfc" | "smc" | "fig" | "md" | "gen" | "smd" | "bin"
    )
}

fn is_zip_path(rom: &Path) -> bool {
    rom.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

fn extracted_rom_dir() -> PathBuf {
    std::env::temp_dir().join("linkslot-rom")
}

fn rewritten_zip_rom_path(rom: &Path, entry_name: &str) -> PathBuf {
    match entry_name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => rom.with_extension(ext),
        _ => rom.to_path_buf(),
    }
}

/// Extract the first matching console ROM entry from a `.zip` archive.
fn extract_console_zip_entry(rom: &Path) -> Result<Option<(Vec<u8>, String)>, CoreError> {
    let file = std::fs::File::open(rom)?;
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return Ok(None);
    };
    for i in 0..archive.len() {
        if let Ok(mut entry) = archive.by_index(i) {
            if !entry.is_file() {
                continue;
            }
            let name = entry.name().to_string();
            if is_console_rom_ext(&name) {
                let mut buf = Vec::with_capacity(entry.size() as usize);
                std::io::Read::read_to_end(&mut entry, &mut buf)?;
                return Ok(Some((buf, name)));
            }
        }
    }
    Ok(None)
}

/// Materialize an extracted/patched console ROM into a RAM-backed temp directory
/// (`/tmp/linkslot-rom/<stem>.<ext>` on Linux) so `need_fullpath = true` cores
/// such as Genesis Plus GX and gpSP can `fopen(info->path)` directly with the
/// true ROM extension while keeping SD wear at zero.
fn write_extracted_rom_temp(
    dir: &Path,
    rom: &Path,
    entry_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, CoreError> {
    std::fs::create_dir_all(dir)?;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let file_name = rewritten_zip_rom_path(rom, entry_name)
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_else(|| std::ffi::OsString::from("rom.bin"));
    let dest = dir.join(file_name);
    std::fs::write(&dest, bytes)?;
    Ok(dest)
}

/// Read a ROM image from disk, preferring the Fast-Resume sparse cache for
/// plain (non-archive) files.  Zip archives are always opened directly.
fn read_rom_file(rom: &Path) -> Result<Vec<u8>, CoreError> {
    if !is_zip_path(rom) {
        if let Some(bytes) = crate::fastrom::read_cached_if_available(rom) {
            return Ok(bytes);
        }
    }
    Ok(std::fs::read(rom)?)
}

#[cfg(test)]
mod zip_rom_path_tests {
    use super::{is_arcade_path, rewritten_zip_rom_path, write_extracted_rom_temp};
    use std::path::Path;

    #[test]
    fn rewrites_zip_extension_to_inner_console_rom_extension() {
        assert_eq!(
            rewritten_zip_rom_path(Path::new("/roms/MD/sor2.zip"), "Streets of Rage 2.md"),
            Path::new("/roms/MD/sor2.md")
        );
        assert_eq!(
            rewritten_zip_rom_path(Path::new("/roms/GBA/pokemon.zip"), "nested/game.gba"),
            Path::new("/roms/GBA/pokemon.gba")
        );
    }

    #[test]
    fn arcade_and_neogeo_paths_stay_unextracted() {
        assert!(is_arcade_path(Path::new("/mnt/games/Roms/ARCADE/kof97.zip")));
        assert!(is_arcade_path(Path::new("/mnt/games/Roms/NEOGEO/mslug.zip")));
        assert!(!is_arcade_path(Path::new("/mnt/games/Roms/MD/sor2.zip")));
        assert!(!is_arcade_path(Path::new("/mnt/games/Roms/GBA/game.zip")));
    }

    #[test]
    fn write_extracted_rom_temp_replaces_stale_files_with_inner_extension() {
        let dir = std::env::temp_dir().join(format!(
            "linkslot-rom-test-{}",
            std::process::id()
        ));
        let first = write_extracted_rom_temp(
            &dir,
            Path::new("/roms/MD/sor2.zip"),
            "Streets of Rage 2.md",
            b"SEGA",
        )
        .unwrap();
        assert_eq!(first, dir.join("sor2.md"));
        assert_eq!(std::fs::read(&first).unwrap(), b"SEGA");

        let second = write_extracted_rom_temp(
            &dir,
            Path::new("/roms/GBA/emerald.zip"),
            "nested/emerald.gba",
            b"GBA!",
        )
        .unwrap();
        assert_eq!(second, dir.join("emerald.gba"));
        assert!(!first.exists(), "previous extracted ROM must be cleaned up");
        assert_eq!(std::fs::read(&second).unwrap(), b"GBA!");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
