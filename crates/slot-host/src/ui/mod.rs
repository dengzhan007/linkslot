//! Host-mode TV home UI: read-only linkSlot library view (GBA / GB / GBC / FC /
//! SFC / MD / Arcade / NeoGeo), native 1280x720 renderer, controller input and the small
//! navigation/action state machine.

pub mod canvas;
pub mod detail;
pub mod input;
pub mod library;
pub mod render;
pub mod shelf_anim;
pub mod text;
pub mod transition;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};

use crate::image::DecodedImage;
use library::{CoreChoice, HostLibrary, HostPlatform, SortMode, ViewMode};
use render::RenderContext;
use text::TextRenderer;

pub use input::{Button, EvdevInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiMode {
    #[default]
    Auto,
    Gba,
    TestCard,
}

impl UiMode {
    pub fn as_str(self) -> &'static str {
        match self {
            UiMode::Auto => "auto",
            UiMode::Gba => "gba",
            UiMode::TestCard => "testcard",
        }
    }
}

impl FromStr for UiMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(UiMode::Auto),
            "gba" => Ok(UiMode::Gba),
            "testcard" | "test-card" | "card" => Ok(UiMode::TestCard),
            other => Err(format!(
                "invalid --ui value '{other}' (expected auto, gba or testcard)"
            )),
        }
    }
}

/// Handoff written atomically to `/run/linkdock/action.json` when a menu
/// action asks the launcher/linkSlot to take over.  linkDock itself never
/// launches ROMs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRequest {
    pub schema: u32,
    pub action: String,
    pub platform: String,
    pub stem: String,
    pub rom: String,
    /// True when the host launch dialog selected "从头开始": bypass the
    /// automatic quick-save resume (the host counterpart of a long A press).
    #[serde(default)]
    pub clean: bool,
}

/// Full-screen linkSlot settings pages that the host M menu can hand off to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Bluetooth,
    Controllers,
}

/// Host-mode TV render/output resolution.  The logical UI layout stays
/// 1280x720 in both modes; 1080p renders all native UI textures at 1.5x.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HostResolution {
    #[default]
    P720,
    P1080,
}

impl HostResolution {
    pub const ALL: [HostResolution; 2] = [HostResolution::P720, HostResolution::P1080];

    pub fn scale(self) -> f32 {
        match self {
            HostResolution::P720 => 1.0,
            HostResolution::P1080 => 1.5,
        }
    }

    pub fn fb_size(self) -> (u32, u32) {
        match self {
            HostResolution::P720 => (1280, 720),
            HostResolution::P1080 => (1920, 1080),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HostResolution::P720 => "720P",
            HostResolution::P1080 => "1080P",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            HostResolution::P720 => "720p",
            HostResolution::P1080 => "1080p",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "720" | "720p" | "1280x720" => Some(HostResolution::P720),
            "1080" | "1080p" | "1920x1080" => Some(HostResolution::P1080),
            _ => None,
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            HostResolution::P720 => HostResolution::P1080,
            HostResolution::P1080 => HostResolution::P720,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEffect {
    None,
    Redraw,
    OpenSettings(SettingsPage),
    /// Ask the host loop to switch fb0/EGL output to another resolution.
    SwitchResolution(HostResolution),
    Leave(&'static str),
}

impl UiEffect {
    pub fn is_redraw(&self) -> bool {
        matches!(self, UiEffect::Redraw)
    }
}

/// TV-side game options page.  The first version edits the same per-game
/// emulator core selection that linkSlot's shelf X opens on the handheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OptionsPage {
    pub(crate) stem: String,
    pub(crate) title: String,
    pub(crate) choices: Vec<CoreChoice>,
    pub(crate) cursor: usize,
    pub(crate) saved_core: String,
    pub(crate) notice: Option<String>,
}

/// Compact grid layout: 6 columns x 3 rows = 18 games per page.
pub(crate) const GRID_COLUMNS: usize = 6;
pub(crate) const GRID_PAGE_SIZE: usize = 18;

/// On-screen keyboard shown by host-mode search (4x10 keys, controller driven).
pub(crate) const SEARCH_KEY_ROWS: usize = 4;
pub(crate) const SEARCH_KEY_COLS: usize = 10;
pub(crate) const SEARCH_KEYS: [[&str; SEARCH_KEY_COLS]; SEARCH_KEY_ROWS] = [
    ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"],
    ["K", "L", "M", "N", "O", "P", "Q", "R", "S", "T"],
    ["U", "V", "W", "X", "Y", "Z", "0", "1", "2", "3"],
    ["4", "5", "6", "7", "8", "9", "退格", "空格", "清空", "确定"],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchFocus {
    Keyboard,
    Results,
}

impl SearchFocus {
    pub(crate) fn toggled(self) -> Self {
        match self {
            SearchFocus::Keyboard => SearchFocus::Results,
            SearchFocus::Results => SearchFocus::Keyboard,
        }
    }
}

/// Host-style all-platform game search overlay state. `results` holds
/// `(platform, index into that platform's sorted game list)` pairs.
#[derive(Debug, Clone)]
pub(crate) struct SearchState {
    pub(crate) query: String,
    pub(crate) key_cursor: usize,
    pub(crate) focus: SearchFocus,
    pub(crate) result_cursor: usize,
    pub(crate) results: Vec<(HostPlatform, usize)>,
}

impl SearchState {
    fn new(library: &HostLibrary) -> Self {
        let mut state = SearchState {
            query: String::new(),
            key_cursor: 0,
            focus: SearchFocus::Keyboard,
            result_cursor: 0,
            results: Vec::new(),
        };
        state.refresh(library, true);
        state
    }

    /// Re-run the query across every platform. Matches title, file stem,
    /// full pinyin (e.g. `baokemeng`) and pinyin initials (`bkm`), so Chinese
    /// titles remain searchable from the controller's A-Z keyboard.
    fn refresh(&mut self, library: &HostLibrary, reset_cursor: bool) {
        let raw = self.query.trim().to_lowercase();
        let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        let mut ranked: Vec<(u8, HostPlatform, usize)> = Vec::new();
        for platform in HostPlatform::ALL {
            for (idx, game) in library.games_for(platform).iter().enumerate() {
                if raw.is_empty() {
                    ranked.push((6, platform, idx));
                    continue;
                }
                let title = game.title.to_lowercase();
                let stem = game.stem.to_lowercase();
                let (pinyin_full, pinyin_initials) = title_pinyin_keys(&game.title);
                let score = if title.starts_with(&raw) {
                    0
                } else if title.contains(&raw) {
                    1
                } else if !compact.is_empty() && pinyin_full.starts_with(&compact) {
                    2
                } else if !compact.is_empty() && pinyin_full.contains(&compact) {
                    3
                } else if !compact.is_empty() && pinyin_initials.contains(&compact) {
                    4
                } else if stem.contains(&raw) {
                    5
                } else {
                    continue;
                };
                ranked.push((score, platform, idx));
            }
        }
        ranked.sort_by_key(|(score, platform, idx)| (*score, platform.index(), *idx));
        self.results = ranked.into_iter().map(|(_, p, i)| (p, i)).collect();
        if self.results.is_empty() || reset_cursor || self.result_cursor >= self.results.len() {
            self.result_cursor = 0;
        }
    }
}

fn title_pinyin_keys(title: &str) -> (String, String) {
    let mut full = String::new();
    let mut initials = String::new();
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            let ch = ch.to_ascii_lowercase();
            full.push(ch);
            initials.push(ch);
        } else if let Some(reading) = slot_store::pinyin::first_reading(ch) {
            full.push_str(reading);
            if let Some(first) = reading.chars().next() {
                initials.push(first);
            }
        }
    }
    (full, initials)
}

pub struct HostSession {
    pub(crate) library: HostLibrary,
    pub(crate) selected: usize,
    /// Per-platform cursor remembered while cycling platforms with L1/R1.
    pub(crate) platform_memory: [usize; HostPlatform::COUNT],
    pub(crate) sort: SortMode,
    pub(crate) view: ViewMode,
    pub(crate) dialog: bool,
    /// Host-style game detail page opened by A (replaces the old launch
    /// dialog): cover/metadata, demo video, description and the 继续游戏 /
    /// 重新开始 choice.
    pub(crate) detail: Option<detail::DetailState>,
    /// M menu overlay state: 0 = Bluetooth, 1 = Controllers, 2 = 输出分辨率,
    /// 3 = Exit host mode.
    pub(crate) menu_open: bool,
    pub(crate) menu_cursor: usize,
    pub(crate) resolution: HostResolution,
    /// True only when fb0 has enough reserved memory for the 1920x1080 host
    /// layout. On H700 fb0 is ~7.4 MB (720P double-buffered), so the M menu
    /// shows the resolution row as fixed 720P instead of offering a switch
    /// that EGL cannot allocate.
    pub(crate) native_1080p_supported: bool,
    /// Continuous floating shelf position (mid-transition) and its tween.
    pub(crate) shelf_pos: f32,
    pub(crate) shelf_anim: Option<shelf_anim::ShelfAnimState>,
    pub(crate) shelf_wrap: Option<shelf_anim::WrapAnimState>,
    pub(crate) background: Vec<u8>,
    pub(crate) text: TextRenderer,
    pub(crate) cover_cache: HashMap<PathBuf, Option<DecodedImage>>,
    pub(crate) options_page: Option<OptionsPage>,
    /// Host-style X search overlay (all platforms, controller keyboard).
    pub(crate) search: Option<SearchState>,
    pending_action: Option<ActionRequest>,
    pending_cart_sfx: bool,
    last_minute: Option<u64>,
    last_power: Option<bool>,
    last_output_height: Option<u32>,
}

impl HostSession {
    pub fn load(root: impl Into<PathBuf>) -> Result<Self, String> {
        Self::load_with_resolution(root, HostResolution::P720)
    }

    pub fn load_with_resolution(
        root: impl Into<PathBuf>,
        resolution: HostResolution,
    ) -> Result<Self, String> {
        #[cfg(feature = "embedded-font")]
        let text = TextRenderer::new().map_err(|err| err.to_string())?;
        #[cfg(not(feature = "embedded-font"))]
        {
            let root = root.into();
            return Self::load_with_card_font(root, resolution);
        }
        #[cfg(feature = "embedded-font")]
        Self::load_with_resolution_and_text(root, resolution, text)
    }

    /// Core constructor with an explicitly supplied text renderer.  The caller
    /// owns font loading/probing; this never touches a global font cache.
    pub fn load_with_resolution_and_text(
        root: impl Into<PathBuf>,
        resolution: HostResolution,
        text: TextRenderer,
    ) -> Result<Self, String> {
        let mut library = HostLibrary::load(root);
        if library.is_empty() {
            if let Some(first) = HostPlatform::ALL
                .iter()
                .copied()
                .find(|platform| !library.games_for(*platform).is_empty())
            {
                library.set_platform(first);
            }
        }
        let selected = library.initial_selection();
        let mut platform_memory = [0usize; HostPlatform::COUNT];
        platform_memory[library.platform().index()] = selected;
        let background = match resolution {
            HostResolution::P720 => render::build_background(),
            HostResolution::P1080 => render::build_background_scaled(resolution.scale()),
        };
        Ok(HostSession {
            library,
            selected,
            platform_memory,
            sort: SortMode::Recent,
            view: ViewMode::Shelf,
            dialog: false,
            detail: None,
            menu_open: false,
            menu_cursor: 0,
            resolution,
            native_1080p_supported: true,
            shelf_pos: selected as f32,
            shelf_anim: None,
            shelf_wrap: None,
            background,
            text,
            cover_cache: HashMap::new(),
            options_page: None,
            search: None,
            pending_action: None,
            pending_cart_sfx: false,
            last_minute: None,
            last_power: None,
            last_output_height: None,
        })
    }

    /// Device host-mode entry: read the wide host font from
    /// `<root>/System/linkSlot/assets/fonts/SlotHost-UI.ttf` and normalise the
    /// root to an owned path before constructing the session.
    pub fn load_with_card_font(
        root: impl Into<PathBuf>,
        resolution: HostResolution,
    ) -> Result<Self, String> {
        let root = root.into();
        let font_path = root.join(text::HOST_UI_FONT_REL);
        let text = TextRenderer::from_file(&font_path)
            .map_err(|err| format!("{}: {err}", font_path.display()))?;
        Self::load_with_resolution_and_text(root, resolution, text)
    }

    pub fn resolution(&self) -> HostResolution {
        self.resolution
    }

    /// Whether this host's framebuffer can run the native 1920x1080 layout.
    pub fn native_1080p_supported(&self) -> bool {
        self.native_1080p_supported
    }

    pub fn set_native_1080p_supported(&mut self, supported: bool) {
        self.native_1080p_supported = supported;
    }

    pub fn scale(&self) -> f32 {
        self.resolution.scale()
    }

    pub fn root(&self) -> &Path {
        &self.library.root
    }

    pub fn platform(&self) -> HostPlatform {
        self.library.platform()
    }

    pub fn current_stem(&self) -> Option<&str> {
        self.library
            .games()
            .get(self.selected)
            .map(|game| game.stem.as_str())
    }

    /// Restore the previous platform and cursor after the desktop reloads a
    /// library when a game exits.  Falls back to the platform's preferred game
    /// if the old stem is no longer present.
    pub fn restore_selection(&mut self, platform: HostPlatform, stem: &str) {
        self.platform_memory[self.library.platform().index()] = self.selected;
        self.library.set_platform(platform);
        let len = self.library.games().len();
        self.selected = self
            .library
            .games()
            .iter()
            .position(|game| game.stem == stem)
            .unwrap_or_else(|| self.library.initial_selection_for(platform).min(len.saturating_sub(1)));
        if len == 0 {
            self.selected = 0;
        }
        self.platform_memory[platform.index()] = self.selected;
        self.detail = None;
        self.reset_shelf_motion();
    }

    fn reset_shelf_motion(&mut self) {
        self.shelf_pos = self.selected as f32;
        self.shelf_anim = None;
        self.shelf_wrap = None;
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn menu_cursor(&self) -> usize {
        self.menu_cursor
    }

    /// Re-open the M menu (used when a Bluetooth / Controllers settings page
    /// closes back to the host desktop).
    pub fn open_menu(&mut self) {
        self.menu_open = true;
        self.dialog = false;
        if let Some(detail) = self.detail.as_mut() {
            detail.pause_video();
        }
        self.reset_shelf_motion();
    }

    pub fn shelf_anim_active(&self) -> bool {
        self.shelf_anim.is_some() || self.shelf_wrap.is_some()
    }

    pub fn shelf_anim_done(&self) -> bool {
        if let Some(wrap) = self.shelf_wrap.as_ref() {
            return wrap.u >= 1.0;
        }
        self.shelf_anim.as_ref().is_some_and(|anim| anim.u >= 1.0)
    }

    /// Advance the shelf switch tween. Returns true while a GPU frame should be
    /// drawn (including the final settled frame).
    pub fn shelf_anim_step(&mut self, now: Instant) -> bool {
        if let Some(wrap) = self.shelf_wrap.as_mut() {
            let raw = now.saturating_duration_since(wrap.started).as_secs_f32()
                / wrap.duration.as_secs_f32().max(0.001);
            wrap.u = raw.clamp(0.0, 1.0);
            if raw >= 1.0 {
                self.shelf_pos = self.selected as f32;
            }
            return true;
        }
        if let Some(anim) = self.shelf_anim.as_mut() {
            let raw = now.saturating_duration_since(anim.started).as_secs_f32()
                / anim.duration.as_secs_f32().max(0.001);
            let u = raw.clamp(0.0, 1.0);
            anim.u = u;
            let q = shelf_anim::ease_switch(u);
            self.shelf_pos = anim.from_pos + (anim.to_pos - anim.from_pos) * q;
            if raw >= 1.0 {
                self.shelf_pos = anim.to_pos;
            }
            return true;
        }
        false
    }

    pub fn finish_shelf_anim(&mut self) {
        self.reset_shelf_motion();
    }

    pub fn shelf_anim_frame(&self) -> Option<shelf_anim::ShelfAnimFrame> {
        shelf_anim::frame_for_session(self)
    }

    pub fn shelf_game_count(&self) -> usize {
        self.library.games().len()
    }

    /// Stable cache key for the cover texture of a shelf game.
    pub fn shelf_game_key(&self, idx: usize) -> Option<String> {
        let game = self.library.games().get(idx)?;
        let cover = game
            .cover
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(format!(
            "{}|{}|{}|{}",
            self.library.platform().action_name(),
            game.stem,
            game.title,
            cover
        ))
    }

    pub fn shelf_cover_layer(&mut self, idx: usize) -> Option<transition::Layer> {
        shelf_anim::build_cover_layer(self, idx)
    }

    pub fn shelf_title_layer(
        &mut self,
        idx: usize,
        now_secs: u64,
    ) -> Option<shelf_anim::ShelfTitleLayer> {
        shelf_anim::build_title_layer(self, idx, now_secs)
    }

    pub fn shelf_title_key(&self, idx: usize, now_secs: u64) -> Option<String> {
        let game = self.library.games().get(idx)?;
        Some(format!(
            "{}|{}|{}|{}",
            self.library.platform().action_name(),
            game.stem,
            game.meta_line(now_secs, self.library.utc_offset_min),
            self.library.current_core(&game.stem).id
        ))
    }

    /// Static TV desktop background without cards, title copy or pager. Used as
    /// the base layer under the GPU shelf-switch animation.
    pub fn render_shelf_base(&mut self, ctx: &RenderContext<'_>) -> Vec<u8> {
        self.last_minute = Some(ctx.now_secs / 60);
        self.last_power = Some(ctx.external_power);
        self.last_output_height = Some(ctx.output_height);
        shelf_anim::render_shelf_base(self, ctx)
    }

    pub fn sort_mode(&self) -> SortMode {
        self.sort
    }

    pub fn view_mode(&self) -> ViewMode {
        self.view
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog
    }

    pub fn detail_open(&self) -> bool {
        self.detail.is_some()
    }

    pub fn detail(&self) -> Option<&detail::DetailState> {
        self.detail.as_ref()
    }

    /// Describes the currently open detail page's demo clip for the host
    /// loop's streaming decoder. `None` when the page is closed or the game
    /// has no playable video.
    pub fn detail_video_request(&self) -> Option<detail::DetailVideoRequest> {
        let detail = self.detail.as_ref()?;
        if !detail.video_available() {
            return None;
        }
        let path = detail.video_path()?.clone();
        Some(detail::DetailVideoRequest {
            path,
            playing: detail.video_playing,
            has_frame: detail.video_frame.is_some(),
            failed: detail.video_failed,
        })
    }

    pub fn detail_video_playing(&self) -> bool {
        self.detail.as_ref().is_some_and(|d| d.video_playing)
    }

    pub fn set_detail_video_frame(&mut self, rgba: Vec<u8>, width: u32, height: u32) {
        if let Some(detail) = self.detail.as_mut() {
            detail.set_video_frame(rgba, width, height);
        }
    }

    pub fn set_detail_video_progress(&mut self, elapsed_ms: u64, total_ms: u64) {
        if let Some(detail) = self.detail.as_mut() {
            detail.set_video_progress(elapsed_ms, total_ms);
        }
    }

    pub fn finish_detail_video(&mut self, elapsed_ms: u64, total_ms: u64) {
        if let Some(detail) = self.detail.as_mut() {
            detail.finish_video(elapsed_ms, total_ms);
        }
    }

    pub fn fail_detail_video(&mut self) {
        if let Some(detail) = self.detail.as_mut() {
            detail.fail_video();
        }
    }

    /// Whether the detail page needs the host loop to (re)start decoding a
    /// clip: X was pressed on a stopped clip, or playback is rewinding after
    /// the previous pass reached its last frame.
    pub fn detail_video_needs_stream(&self) -> bool {
        self.detail.as_ref().is_some_and(|d| {
            d.video_available() && d.video_playing && d.video_frame.is_none()
        })
    }

    pub fn options_open(&self) -> bool {
        self.options_page.is_some()
    }

    pub fn search_open(&self) -> bool {
        self.search.is_some()
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    /// Inclusive-exclusive game range visible on the current compact-grid page.
    pub fn grid_page_range(&self) -> (usize, usize) {
        let len = self.library.games().len();
        if len == 0 {
            return (0, 0);
        }
        let selected = self.selected.min(len - 1);
        let start = (selected / GRID_PAGE_SIZE) * GRID_PAGE_SIZE;
        (start, (start + GRID_PAGE_SIZE).min(len))
    }

    /// 1-based `(current page, total pages)` for the compact grid, used by the
    /// page-transition progress card.
    pub fn grid_page_info(&self) -> (usize, usize) {
        let len = self.library.games().len();
        if len == 0 {
            return (1, 1);
        }
        let selected = self.selected.min(len - 1);
        (selected / GRID_PAGE_SIZE + 1, len.div_ceil(GRID_PAGE_SIZE))
    }

    /// Stable cache key for one grid tile layer; `selected` is part of the key so
    /// moving the cursor only invalidates the old and the new selected tile.
    pub fn grid_tile_key(&self, idx: usize) -> Option<String> {
        let base = self.shelf_game_key(idx)?;
        let selected = self.selected.min(self.library.games().len().saturating_sub(1));
        Some(format!(
            "{}|{}|{}|{}",
            base,
            idx,
            if idx == selected { 1 } else { 0 },
            self.resolution.label()
        ))
    }

    /// Stable cache key for the selected-game footer strip.
    pub fn grid_footer_key(&self) -> Option<String> {
        let len = self.library.games().len();
        if len == 0 {
            return None;
        }
        let idx = self.selected.min(len - 1);
        let game = self.library.games().get(idx)?;
        Some(format!(
            "{}|{}|{}|{}|{}|{}",
            self.library.platform().action_name(),
            idx,
            game.title,
            self.library.current_core(&game.stem).name,
            len,
            self.resolution.label()
        ))
    }

    /// Cached opaque grid desktop (background + topbar + page head + footer
    /// line + bottom bar) without tiles or the dynamic footer copy.
    pub fn render_grid_base(&mut self, ctx: &RenderContext<'_>) -> Vec<u8> {
        self.last_minute = Some(ctx.now_secs / 60);
        self.last_power = Some(ctx.external_power);
        self.last_output_height = Some(ctx.output_height);
        render::render_grid_base_rgba(self, ctx)
    }

    pub fn render_grid_tile_layer(&mut self, idx: usize) -> Option<render::GridTileLayer> {
        render::render_grid_tile_layer(self, idx)
    }

    pub fn render_grid_footer_layer(&mut self) -> Option<render::GridFooterLayer> {
        render::render_grid_footer_layer(self)
    }

    /// Host-style transition card shown while the next compact-grid page is
    /// prepared incrementally. `page` is 1-based.
    pub fn render_grid_transition_layer(
        &mut self,
        page: usize,
        pages: usize,
    ) -> Option<render::GridTransitionLayer> {
        render::render_grid_transition_layer(self, page, pages)
    }

    pub fn render(&mut self, ctx: &RenderContext<'_>) -> Vec<u8> {
        self.last_minute = Some(ctx.now_secs / 60);
        self.last_power = Some(ctx.external_power);
        self.last_output_height = Some(ctx.output_height);
        render::render_frame(self, ctx)
    }

    /// Render the current desktop without M-menu/dialog overlays. Used as the
    /// cached opaque base under the GPU-composed M menu panel.
    pub fn render_base(&mut self, ctx: &RenderContext<'_>) -> Vec<u8> {
        self.last_minute = Some(ctx.now_secs / 60);
        self.last_power = Some(ctx.external_power);
        self.last_output_height = Some(ctx.output_height);
        render::render_base_rgba(self, ctx)
    }

    /// Render only the M-menu panel as a transparent cropped layer (logical
    /// 1280x720 coordinates); returns `None` when the menu is closed.
    pub fn render_menu_layer(&mut self) -> Option<render::MenuLayer> {
        render::render_menu_layer(self)
    }

    /// Render the detail page without its video card; the host compositor
    /// caches this as an opaque base texture under the small video-card layer.
    pub fn render_detail_base(&mut self, ctx: &RenderContext<'_>) -> Vec<u8> {
        self.last_minute = Some(ctx.now_secs / 60);
        self.last_power = Some(ctx.external_power);
        self.last_output_height = Some(ctx.output_height);
        render::render_detail_base_rgba(self, ctx)
    }

    /// Render only the detail page's video card as a transparent cropped layer.
    pub fn render_detail_video_layer(&mut self) -> Option<detail::DetailVideoLayer> {
        detail::render_video_layer(self)
    }

    /// Stable cache key for the detail page base (everything except the video
    /// card). Video playback progress/frame changes intentionally do not
    /// invalidate it.
    pub fn detail_base_key(
        &self,
        now_secs: u64,
        external_power: bool,
        output_height: u32,
        target: &str,
    ) -> Option<String> {
        let detail = self.detail.as_ref()?;
        let game = &detail.game;
        let cover = game
            .cover
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}|{}|{}|{}|{}",
            game.platform.action_name(),
            game.stem,
            game.title,
            cover,
            game.playtime_seconds,
            game.last_played_at.unwrap_or(0),
            detail.cursor,
            detail.intro_scroll,
            detail.quick_save_at,
            now_secs / 60,
            external_power,
            output_height,
            self.resolution.label(),
            target
        ))
    }

    /// Pre-render the GPU layers used by the host-mode game launch / exit
    /// transitions for the currently selected game.
    pub fn transition_assets(
        &mut self,
        ctx: &RenderContext<'_>,
    ) -> transition::HostTransitionAssets {
        transition::build_assets(self, ctx)
    }

    /// Where the selected cover sits on the current shelf/grid page.
    pub fn selected_cover_rect(&self) -> [f32; 4] {
        transition::selected_cover_rect(self)
    }

    pub fn needs_redraw(&self, now_secs: u64, external_power: bool, output_height: u32) -> bool {
        self.last_minute != Some(now_secs / 60)
            || self.last_power != Some(external_power)
            || self.last_output_height != Some(output_height)
    }

    pub fn take_action(&mut self) -> Option<ActionRequest> {
        self.pending_action.take()
    }

    /// True once per selection change on the shelf/grid (a cartridge switch).
    pub fn take_cart_sfx(&mut self) -> bool {
        std::mem::take(&mut self.pending_cart_sfx)
    }

    fn select_shelf(&mut self, next: usize) -> UiEffect {
        let total = self.library.games().len();
        if total == 0 || next == self.selected {
            return UiEffect::Redraw;
        }
        let prev = self.selected;
        if self.view != ViewMode::Shelf {
            self.selected = next;
            self.reset_shelf_motion();
            self.pending_cart_sfx = true;
            return UiEffect::Redraw;
        }
        let now = Instant::now();
        let wrap = (prev == total - 1 && next == 0) || (prev == 0 && next == total - 1);
        if wrap {
            let dir = if prev == total - 1 && next == 0 {
                1.0
            } else {
                -1.0
            };
            self.shelf_anim = None;
            self.shelf_wrap = Some(shelf_anim::WrapAnimState {
                from_sel: prev,
                to_sel: next,
                started: now,
                duration: Duration::from_millis(shelf_anim::WRAP_MS),
                u: 0.0,
                dir,
            });
            self.shelf_pos = next as f32;
        } else {
            // Interruptible tween: start from the current visual float so rapid
            // presses retarget without snapping back to an integer slot.
            let from_pos = if self.shelf_anim.is_some() || self.shelf_wrap.is_some() {
                self.shelf_pos
            } else {
                prev as f32
            };
            let from_sel = if let Some(anim) = self.shelf_anim.as_ref() {
                anim.to_sel
            } else {
                prev
            };
            self.shelf_wrap = None;
            self.shelf_anim = Some(shelf_anim::ShelfAnimState {
                from_pos,
                to_pos: next as f32,
                from_sel,
                to_sel: next,
                started: now,
                duration: Duration::from_millis(shelf_anim::SWITCH_MS),
                u: 0.0,
                dir: if next > from_sel { -1.0 } else { 1.0 },
            });
            self.shelf_pos = from_pos;
        }
        self.selected = next;
        self.pending_cart_sfx = true;
        UiEffect::Redraw
    }

    fn switch_platform(&mut self, step: i32) -> UiEffect {
        let old = self.library.platform();
        self.platform_memory[old.index()] = self.selected;
        let count = HostPlatform::ALL.len() as i32;
        let next_index = (old.index() as i32 + step).rem_euclid(count) as usize;
        let next = HostPlatform::ALL[next_index];
        if next == old {
            return UiEffect::None;
        }
        self.library.set_platform(next);
        let len = self.library.games().len();
        self.selected = if len == 0 {
            0
        } else {
            self.platform_memory[next.index()].min(len - 1)
        };
        self.platform_memory[next.index()] = self.selected;
        self.reset_shelf_motion();
        if len > 0 {
            self.pending_cart_sfx = true;
        }
        UiEffect::Redraw
    }

    pub fn handle_button(&mut self, button: Button) -> UiEffect {
        if self.dialog {
            return match button {
                Button::Confirm => UiEffect::Leave("ui_exit"),
                Button::Back => {
                    self.dialog = false;
                    UiEffect::Redraw
                }
                _ => UiEffect::None,
            };
        }
        if self.menu_open {
            return match button {
                Button::Up => {
                    self.menu_cursor = (self.menu_cursor + 3) % 4;
                    UiEffect::Redraw
                }
                Button::Down => {
                    self.menu_cursor = (self.menu_cursor + 1) % 4;
                    UiEffect::Redraw
                }
                Button::Left | Button::Right if self.menu_cursor == 2 => {
                    if self.native_1080p_supported {
                        UiEffect::SwitchResolution(self.resolution.toggled())
                    } else {
                        UiEffect::None
                    }
                }
                Button::Confirm => match self.menu_cursor {
                    0 => {
                        self.menu_open = false;
                        self.detail = None;
                        UiEffect::OpenSettings(SettingsPage::Bluetooth)
                    }
                    1 => {
                        self.menu_open = false;
                        self.detail = None;
                        UiEffect::OpenSettings(SettingsPage::Controllers)
                    }
                    2 => {
                        if self.native_1080p_supported {
                            UiEffect::SwitchResolution(self.resolution.toggled())
                        } else {
                            UiEffect::None
                        }
                    }
                    _ => {
                        self.dialog = true;
                        UiEffect::Redraw
                    }
                },
                Button::Back | Button::Exit => {
                    self.menu_open = false;
                    UiEffect::Redraw
                }
                _ => UiEffect::None,
            };
        }
        if self.search.is_some() {
            return self.handle_search_button(button);
        }
        if self.options_page.is_some() {
            return self.handle_options_button(button);
        }
        if self.detail.is_some() {
            return self.handle_detail_button(button);
        }
        if self.library.is_empty() {
            return match button {
                Button::PrevPlatform => self.switch_platform(-1),
                Button::NextPlatform => self.switch_platform(1),
                Button::Search => self.open_search(),
                Button::Exit => {
                    self.menu_open = true;
                    self.dialog = false;
                    UiEffect::Redraw
                }
                _ => UiEffect::None,
            };
        }
        let len = self.library.games().len();
        match button {
            Button::Left => self.select_shelf((self.selected + len - 1) % len),
            Button::Right => self.select_shelf((self.selected + 1) % len),
            Button::PrevPlatform => self.switch_platform(-1),
            Button::NextPlatform => self.switch_platform(1),
            Button::Up if self.view == ViewMode::Grid => {
                let idx = self.selected.min(len.saturating_sub(1));
                let next = if idx >= GRID_COLUMNS {
                    idx - GRID_COLUMNS
                } else {
                    let mut j = idx;
                    while j + GRID_COLUMNS < len {
                        j += GRID_COLUMNS;
                    }
                    j
                };
                self.select_shelf(next)
            }
            Button::Down if self.view == ViewMode::Grid => {
                let idx = self.selected.min(len.saturating_sub(1));
                let next = if idx + GRID_COLUMNS < len {
                    idx + GRID_COLUMNS
                } else {
                    idx % GRID_COLUMNS
                };
                self.select_shelf(next)
            }
            Button::ToggleView => {
                self.view = self.view.toggled();
                self.reset_shelf_motion();
                UiEffect::Redraw
            }
            Button::Confirm => {
                // A opens the TV-style game detail page; the second A starts
                // with the selected mode (继续游戏 / 重新开始).
                let Some(game) = self.library.games().get(self.selected).cloned() else {
                    return UiEffect::None;
                };
                self.reset_shelf_motion();
                let detail = detail::DetailState::new(&self.library, game, &self.text);
                self.detail = Some(detail);
                UiEffect::Redraw
            }
            Button::Search => self.open_search(),
            Button::SwitchCore => self.open_options_page(),
            Button::Exit => {
                self.menu_open = true;
                self.dialog = false;
                self.reset_shelf_motion();
                UiEffect::Redraw
            }
            Button::Back => UiEffect::None,
            Button::Up | Button::Down => UiEffect::None,
        }
    }

    fn handle_detail_button(&mut self, button: Button) -> UiEffect {
        let Some(detail) = self.detail.as_mut() else {
            return UiEffect::None;
        };
        match button {
            Button::Up | Button::Down => {
                if detail.is_ons() || !detail.has_quick_save() {
                    // ONS has a single start option; without a quick save only
                    // 重新开始 is available, so keep the cursor pinned.
                    return UiEffect::None;
                }
                let next = if matches!(button, Button::Up) { 0 } else { 1 };
                if detail.cursor == next {
                    UiEffect::None
                } else {
                    detail.cursor = next;
                    UiEffect::Redraw
                }
            }
            Button::PrevPlatform => {
                if detail.scroll_intro(-(detail::INTRO_SCROLL_STEP as isize)) {
                    UiEffect::Redraw
                } else {
                    UiEffect::None
                }
            }
            Button::NextPlatform => {
                if detail.scroll_intro(detail::INTRO_SCROLL_STEP as isize) {
                    UiEffect::Redraw
                } else {
                    UiEffect::None
                }
            }
            // X (mapped to Search in host mode) plays / pauses the demo clip.
            Button::Search => {
                if detail.toggle_video() {
                    UiEffect::Redraw
                } else {
                    UiEffect::None
                }
            }
            Button::Confirm => {
                if detail.ons_state == Some(detail::OnsState::Incomplete) {
                    return UiEffect::None;
                }
                let clean = detail.selected_clean();
                self.detail = None;
                self.queue_action("launch", clean)
            }
            Button::Back => {
                self.detail = None;
                UiEffect::Redraw
            }
            Button::Exit => {
                detail.pause_video();
                self.menu_open = true;
                self.dialog = false;
                self.reset_shelf_motion();
                UiEffect::Redraw
            }
            Button::Left | Button::Right | Button::ToggleView | Button::SwitchCore => UiEffect::None,
        }
    }

    fn open_options_page(&mut self) -> UiEffect {
        self.detail = None;
        self.reset_shelf_motion();
        if !self.library.platform().has_core_picker() {
            return UiEffect::None;
        }
        let Some(game) = self.library.games().get(self.selected) else {
            return UiEffect::None;
        };
        let saved_core = self.library.current_core_id(&game.stem).to_string();
        let choices = self.library.core_options().to_vec();
        if choices.is_empty() {
            return UiEffect::None;
        }
        let cursor = choices
            .iter()
            .position(|choice| choice.info.id == saved_core)
            .unwrap_or(0);
        self.options_page = Some(OptionsPage {
            stem: game.stem.clone(),
            title: game.title.clone(),
            choices,
            cursor,
            saved_core,
            notice: None,
        });
        UiEffect::Redraw
    }

    fn open_search(&mut self) -> UiEffect {
        let total: usize = HostPlatform::ALL
            .iter()
            .map(|platform| self.library.games_for(*platform).len())
            .sum();
        if total == 0 {
            return UiEffect::None;
        }
        self.detail = None;
        self.reset_shelf_motion();
        self.search = Some(SearchState::new(&self.library));
        UiEffect::Redraw
    }

    fn handle_search_button(&mut self, button: Button) -> UiEffect {
        let Some(search) = self.search.as_mut() else {
            return UiEffect::None;
        };
        match button {
            Button::Back => {
                self.search = None;
                UiEffect::Redraw
            }
            Button::Search => {
                if search.query.is_empty() {
                    UiEffect::None
                } else {
                    search.query.clear();
                    search.refresh(&self.library, true);
                    UiEffect::Redraw
                }
            }
            Button::ToggleView => {
                search.focus = search.focus.toggled();
                UiEffect::Redraw
            }
            Button::NextPlatform => {
                if search.focus == SearchFocus::Results {
                    UiEffect::None
                } else {
                    search.focus = SearchFocus::Results;
                    UiEffect::Redraw
                }
            }
            Button::PrevPlatform => {
                if search.focus == SearchFocus::Keyboard {
                    UiEffect::None
                } else {
                    search.focus = SearchFocus::Keyboard;
                    UiEffect::Redraw
                }
            }
            Button::Up | Button::Down | Button::Left | Button::Right => {
                if search.focus == SearchFocus::Keyboard {
                    let total = SEARCH_KEY_ROWS * SEARCH_KEY_COLS;
                    let mut index = search.key_cursor.min(total - 1);
                    let mut row = index / SEARCH_KEY_COLS;
                    let mut col = index % SEARCH_KEY_COLS;
                    match button {
                        Button::Left => col = (col + SEARCH_KEY_COLS - 1) % SEARCH_KEY_COLS,
                        Button::Right => col = (col + 1) % SEARCH_KEY_COLS,
                        Button::Up => row = (row + SEARCH_KEY_ROWS - 1) % SEARCH_KEY_ROWS,
                        Button::Down => row = (row + 1) % SEARCH_KEY_ROWS,
                        _ => {}
                    }
                    index = row * SEARCH_KEY_COLS + col;
                    if index != search.key_cursor {
                        search.key_cursor = index;
                        UiEffect::Redraw
                    } else {
                        UiEffect::None
                    }
                } else {
                    let len = search.results.len();
                    if len == 0 {
                        return UiEffect::None;
                    }
                    let prev = matches!(button, Button::Up | Button::Left);
                    let next_cursor = if prev {
                        (search.result_cursor + len - 1) % len
                    } else {
                        (search.result_cursor + 1) % len
                    };
                    if next_cursor != search.result_cursor {
                        search.result_cursor = next_cursor;
                        UiEffect::Redraw
                    } else {
                        UiEffect::None
                    }
                }
            }
            Button::Confirm => {
                if search.focus == SearchFocus::Results {
                    let Some(&(platform, idx)) = search.results.get(search.result_cursor) else {
                        return UiEffect::None;
                    };
                    let old_platform = self.library.platform();
                    let old_selected = self.selected;
                    self.search = None;
                    if platform != old_platform {
                        self.platform_memory[old_platform.index()] = old_selected;
                        self.library.set_platform(platform);
                    }
                    if idx < self.library.games().len() {
                        self.selected = idx;
                    }
                    self.platform_memory[platform.index()] = self.selected;
                    self.reset_shelf_motion();
                    self.pending_cart_sfx = true;
                    UiEffect::Redraw
                } else {
                    let total = SEARCH_KEY_ROWS * SEARCH_KEY_COLS;
                    let index = search.key_cursor.min(total - 1);
                    let key = SEARCH_KEYS[index / SEARCH_KEY_COLS][index % SEARCH_KEY_COLS];
                    match key {
                        "退格" => {
                            if search.query.pop().is_some() {
                                search.refresh(&self.library, true);
                            }
                        }
                        "空格" => {
                            if search.query.chars().count() < 32 {
                                search.query.push(' ');
                                search.refresh(&self.library, true);
                            }
                        }
                        "清空" => {
                            if !search.query.is_empty() {
                                search.query.clear();
                                search.refresh(&self.library, true);
                            }
                        }
                        "确定" => {
                            if !search.results.is_empty() {
                                search.focus = SearchFocus::Results;
                                search.result_cursor =
                                    search.result_cursor.min(search.results.len() - 1);
                            } else {
                                return UiEffect::None;
                            }
                        }
                        ch => {
                            if search.query.chars().count() < 32 {
                                search.query.push_str(ch);
                                search.refresh(&self.library, true);
                            }
                        }
                    }
                    UiEffect::Redraw
                }
            }
            Button::SwitchCore | Button::Exit => UiEffect::None,
        }
    }

    fn handle_options_button(&mut self, button: Button) -> UiEffect {
        let action = {
            let Some(page) = self.options_page.as_mut() else {
                return UiEffect::None;
            };
            let len = page.choices.len().max(1);
            match button {
                Button::Left | Button::Up => {
                    page.cursor = (page.cursor + len - 1) % len;
                    page.notice = None;
                    return UiEffect::Redraw;
                }
                Button::Right | Button::Down => {
                    page.cursor = (page.cursor + 1) % len;
                    page.notice = None;
                    return UiEffect::Redraw;
                }
                Button::Confirm => Some((page.choices[page.cursor], page.stem.clone())),
                Button::Back => {
                    self.options_page = None;
                    return UiEffect::Redraw;
                }
                Button::Exit => {
                    self.dialog = true;
                    return UiEffect::Redraw;
                }
                Button::ToggleView
                | Button::PrevPlatform
                | Button::NextPlatform
                | Button::Search
                | Button::SwitchCore => return UiEffect::None,
            }
        };
        let Some((choice, stem)) = action else {
            return UiEffect::None;
        };
        if !choice.installed {
            if let Some(page) = self.options_page.as_mut() {
                page.notice = Some(format!("{} 尚未安装，无法选择", choice.info.name));
            }
            return UiEffect::Redraw;
        }
        match library::write_selected_core(&self.library.root, &stem, choice.info.id) {
            Ok(()) => {
                self.library.set_current_core(&stem, choice.info.id);
                self.options_page = None;
                UiEffect::Redraw
            }
            Err(err) => {
                if let Some(page) = self.options_page.as_mut() {
                    page.notice = Some(err);
                }
                UiEffect::Redraw
            }
        }
    }

    fn queue_action(&mut self, action: &'static str, clean: bool) -> UiEffect {
        let Some(game) = self.library.games().get(self.selected) else {
            return UiEffect::None;
        };
        self.pending_action = Some(ActionRequest {
            schema: 1,
            action: action.to_string(),
            platform: self.library.platform().action_name().to_string(),
            stem: game.stem.clone(),
            rom: game.rom.clone(),
            clean,
        });
        UiEffect::Leave(action)
    }
}

/// Atomically write the handoff JSON next to state.json.  The file persists
/// after linkDock exits so the launcher can consume it.
pub fn write_action_atomic(path: &Path, action: &ActionRequest) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = parent.join("action.json.tmp");
    let mut body = serde_json::to_vec_pretty(action).map_err(io::Error::other)?;
    body.push(b'\n');
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&body)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub fn remove_action(path: &Path) {
    let _ = fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

    struct TempRoot(PathBuf);
    impl TempRoot {
        fn new(tag: &str) -> Self {
            let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "linkdock-ui-session-{}-{tag}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            #[cfg(not(feature = "embedded-font"))]
            {
                // Device-style builds read the wide host face from the card.
                // Seed the test root with the same asset so every existing
                // session test exercises the external-font path.
                let font = path.join(text::HOST_UI_FONT_REL);
                fs::create_dir_all(font.parent().unwrap()).unwrap();
                fs::write(
                    &font,
                    include_bytes!("../../assets/SlotSimplifiedChinese-ui.ttf"),
                )
                .unwrap();
            }
            TempRoot(path)
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_library(root: &Path) {
        let db = library::database_path(root);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE carts (rom TEXT, platform TEXT, stem TEXT, title TEXT, cover TEXT);
             INSERT INTO carts VALUES ('a.gba','GBA','a','Alpha',NULL);
             INSERT INTO carts VALUES ('b.gba','GBA','b','Beta',NULL);
             INSERT INTO carts VALUES ('m.nes','FC','m','Mario',NULL);
             INSERT INTO carts VALUES ('sf2.zip','Arcade','sf2','Street Fighter II',NULL);",
        )
        .unwrap();
    }

    fn make_all_platforms_library(root: &Path) {
        let db = library::database_path(root);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE carts (rom TEXT, platform TEXT, stem TEXT, title TEXT, cover TEXT);
             INSERT INTO carts VALUES ('Roms/GBA/ct.gba','GBA','ct','CT特种部队',NULL);
             INSERT INTO carts VALUES ('Roms/GB/tetris.gb','GB','tetris','俄罗斯方块',NULL);
             INSERT INTO carts VALUES ('Roms/GBC/crystal.gbc','GBC','crystal','宝可梦 水晶',NULL);
             INSERT INTO carts VALUES ('Roms/FC/mario.nes','FC','mario','超级马里奥',NULL);
             INSERT INTO carts VALUES ('Roms/SFC/smw.sfc','SFC','smw','超级马里奥世界',NULL);
             INSERT INTO carts VALUES ('Roms/MD/sonic.md','MD','sonic','索尼克',NULL);
             INSERT INTO carts VALUES ('Roms/Arcade/sf2.zip','Arcade','sf2','街头霸王 II',NULL);
             INSERT INTO carts VALUES ('Roms/NeoGeo/mslug.zip','NeoGeo','mslug','合金弹头',NULL);",
        )
        .unwrap();
    }

    fn write_resume_state(
        root: &Path,
        platform: slot_store::Platform,
        core: slot_store::Core,
        stem: &str,
    ) {
        let dir = slot_store::state_dir(root, platform, core, stem);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("resume.state"), b"fake-state").unwrap();
    }

    fn install_core(root: &Path, id: &str) {
        library::install_core_artifact(root, id);
    }

    #[test]
    fn missing_card_font_is_reported_with_its_path() {
        let tmp = TempRoot::new("missing-font");
        let font = tmp.0.join(text::HOST_UI_FONT_REL);
        let _ = fs::remove_file(&font);
        let err = HostSession::load_with_card_font(&tmp.0, HostResolution::P720)
            .err()
            .expect("missing card font must fail, never fall back silently");
        assert!(err.contains("SlotHost-UI.ttf"), "error lost path: {err}");
    }

    #[test]
    fn navigation_wraps_view_toggle_preserves_selection_and_actions_leave() {
        let tmp = TempRoot::new("nav");
        make_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.view_mode(), ViewMode::Shelf);
        assert_eq!(s.selected_index(), 0);
        assert_eq!(s.handle_button(Button::Left), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 1);
        assert!(s.take_cart_sfx(), "changing selection on the shelf ticks");
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 0);
        assert!(s.take_cart_sfx());
        // Up/Down are grid-only; the shelf ignores them.
        assert_eq!(s.handle_button(Button::Down), UiEffect::None);
        assert_eq!(s.selected_index(), 0);
        assert!(!s.take_cart_sfx());
        assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
        assert!(!s.take_cart_sfx(), "layout toggle keeps the same cartridge");
        assert_eq!(s.view_mode(), ViewMode::Grid);
        assert_eq!(
            s.sort_mode(),
            SortMode::Recent,
            "Y switches layout, not sort"
        );
        // The same selected game is kept across the layout change.
        assert_eq!(s.library.games()[s.selected_index()].stem, "a");
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.library.games()[s.selected_index()].stem, "b");
        assert!(s.take_cart_sfx(), "grid selection steps tick too");
        assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
        assert!(!s.take_cart_sfx());
        assert_eq!(s.view_mode(), ViewMode::Shelf);
        assert_eq!(s.library.games()[s.selected_index()].stem, "b");
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.detail_open(), "A opens the game detail page");
        assert!(!s.detail().unwrap().has_quick_save());
        assert_eq!(s.detail().unwrap().cursor, 1, "no quick save -> 重新开始 by default");
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
        let action = s.take_action().unwrap();
        assert_eq!(action.action, "launch");
        assert_eq!(action.platform, "GBA");
        assert_eq!(action.stem, "b");
        assert_eq!(action.rom, "b.gba");
        assert!(action.clean, "without resume.state the launch must start clean");
        assert!(s.take_action().is_none());
    }

    #[test]
    fn detail_page_defaults_to_continue_when_quick_save_exists_and_down_selects_restart() {
        let tmp = TempRoot::new("detail-mode");
        make_library(&tmp.0);
        write_resume_state(&tmp.0, slot_store::Platform::Gba, slot_store::Core::Mgba, "a");
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.detail_open());
        let detail = s.detail().unwrap();
        assert!(detail.has_quick_save(), "resume.state marks 继续游戏 available");
        assert_eq!(detail.cursor, 0, "默认选中继续游戏");
        assert!(!detail.selected_clean());
        // Up/Down switch between 继续游戏 and 重新开始 without wrapping surprises.
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.detail().unwrap().cursor, 1);
        assert!(s.detail().unwrap().selected_clean());
        assert_eq!(s.handle_button(Button::Down), UiEffect::None);
        assert_eq!(s.handle_button(Button::Up), UiEffect::Redraw);
        assert_eq!(s.detail().unwrap().cursor, 0);
        assert_eq!(s.handle_button(Button::Left), UiEffect::None);
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
        let action = s.take_action().unwrap();
        assert_eq!(action.action, "launch");
        assert!(action.clean, "重新开始必须带上 clean 标志");
        assert!(!s.detail_open());

        // Back cancels without launching; reopening resets to 继续游戏.
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.detail_open());
        assert_eq!(s.detail().unwrap().cursor, 0);
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.detail_open());
        assert!(s.take_action().is_none());
    }

    #[test]
    fn detail_page_without_quick_save_pins_cursor_to_restart_and_carries_metadata() {
        let tmp = TempRoot::new("detail-empty");
        make_library(&tmp.0);
        let info = tmp.0.join("Info/GBA");
        fs::create_dir_all(&info).unwrap();
        let intro = "第一段简介。\n这是一段足够长的介绍文字，用来测试游戏详情页的简介读取与滚动。 ".repeat(8);
        fs::write(info.join("a.txt"), &intro).unwrap();
        fs::write(info.join("a.mp4"), b"not-a-real-clip").unwrap();
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        let detail = s.detail().unwrap();
        assert_eq!(detail.game.stem, "a");
        assert_eq!(detail.game.intro.as_deref(), Some(intro.trim()));
        assert_eq!(detail.game.video, Some(info.join("a.mp4")));
        assert!(detail.video_available());
        assert!(!detail.has_quick_save());
        assert_eq!(detail.cursor, 1);
        assert!(detail.selected_clean());
        assert!(detail.intro_max_scroll > 0, "long intro must be scrollable");
        assert_eq!(s.handle_button(Button::Up), UiEffect::None);
        assert_eq!(s.handle_button(Button::Down), UiEffect::None);
        assert_eq!(s.detail().unwrap().cursor, 1);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
        let action = s.take_action().unwrap();
        assert!(action.clean);
        assert!(!s.detail_open());
    }

    #[test]
    fn detail_page_video_toggle_scroll_and_menu_pause() {
        let tmp = TempRoot::new("detail-controls");
        make_library(&tmp.0);
        let info = tmp.0.join("Info/GBA");
        fs::create_dir_all(&info).unwrap();
        let intro = "长简介用于滚动。 ".repeat(80);
        fs::write(info.join("a.txt"), intro).unwrap();
        fs::write(info.join("a.mp4"), b"fake").unwrap();
        write_resume_state(&tmp.0, slot_store::Platform::Gba, slot_store::Core::Mgba, "a");
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        let max_scroll = s.detail().unwrap().intro_max_scroll;
        assert!(max_scroll >= detail::INTRO_SCROLL_STEP);

        // L1/R1 scroll the intro and clamp at both ends.
        assert_eq!(s.handle_button(Button::PrevPlatform), UiEffect::None);
        assert_eq!(s.detail().unwrap().intro_scroll, 0);
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.detail().unwrap().intro_scroll, detail::INTRO_SCROLL_STEP);
        for _ in 0..20 {
            let _ = s.handle_button(Button::NextPlatform);
        }
        assert_eq!(s.detail().unwrap().intro_scroll, max_scroll);
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::None);
        assert_eq!(s.handle_button(Button::PrevPlatform), UiEffect::Redraw);

        // X (Button::Search in host map) toggles play / pause; finishing rewinds on next X.
        let req = s.detail_video_request().expect("detail advertises demo video");
        assert!(!req.playing && !req.has_frame);
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        assert!(s.detail().unwrap().video_playing);
        assert!(s.detail_video_needs_stream());
        s.set_detail_video_frame(vec![0; 4], 1, 1);
        s.set_detail_video_progress(660, 1320);
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        assert!(!s.detail().unwrap().video_playing, "second X pauses");
        s.finish_detail_video(1320, 1320);
        assert!(s.detail().unwrap().video_ended);
        assert_eq!(s.detail().unwrap().video_progress(), 1.0);
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        let detail = s.detail().unwrap();
        assert!(detail.video_playing && !detail.video_ended && detail.video_frame.is_none());
        assert!(s.detail_video_needs_stream());

        // Opening the M menu pauses playback and keeps the detail page underneath.
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.menu_open());
        assert!(!s.detail().unwrap().video_playing);
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.menu_open());
        assert!(s.detail_open());
        // Choosing a settings page leaves the detail page (settings owns the screen).
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::OpenSettings(SettingsPage::Bluetooth));
        assert!(!s.detail_open());
        assert!(!s.menu_open());
    }

    #[test]
    fn detail_quick_save_follows_the_cards_current_core_and_ignores_empty_file() {
        let tmp = TempRoot::new("detail-core-save");
        make_library(&tmp.0);
        install_core(&tmp.0, "mgba");
        install_core(&tmp.0, "gpsp");
        write_resume_state(&tmp.0, slot_store::Platform::Gba, slot_store::Core::Gpsp, "a");
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(!s.detail().unwrap().has_quick_save(), "mgba card has no resume.state");
        assert_eq!(s.detail().unwrap().core_name, "mGBA");
        assert_eq!(s.detail().unwrap().cursor, 1);
        s.handle_button(Button::Back);

        // Switching the cart to gpSP makes that core's resume.state visible
        // and restores the default "继续游戏" focus.
        s.library.set_current_core("a", "gpsp");
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.detail().unwrap().has_quick_save());
        assert_eq!(s.detail().unwrap().core_name, "gpSP");
        assert_eq!(s.detail().unwrap().cursor, 0);
        s.handle_button(Button::Back);

        // An empty resume.state is treated as absent.
        let path = tmp.0.join("States/GBA/gpsp/a/resume.state");
        fs::write(&path, b"").unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(!s.detail().unwrap().has_quick_save());
        assert_eq!(s.detail().unwrap().cursor, 1);
    }

    #[test]
    fn detail_page_without_video_ignores_x_and_failed_video_falls_back() {
        let tmp = TempRoot::new("detail-no-video");
        make_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.detail_video_request().is_none());
        assert_eq!(s.handle_button(Button::Search), UiEffect::None);
        assert!(!s.detail().unwrap().video_playing);

        // A declared clip that fails to decode marks the card unavailable.
        let info = tmp.0.join("Info/GBA");
        fs::create_dir_all(&info).unwrap();
        fs::write(info.join("a.mp4"), b"broken").unwrap();
        drop(s);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.detail_video_request().is_some());
        s.fail_detail_video();
        assert!(s.detail_video_request().is_none());
        assert_eq!(s.handle_button(Button::Search), UiEffect::None);
    }

    #[test]
    fn host_session_starts_on_first_populated_platform_when_gba_is_empty() {
        let tmp = TempRoot::new("fallback-platform");
        let db = library::database_path(&tmp.0);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE carts (rom TEXT, platform TEXT, stem TEXT, title TEXT, cover TEXT);
             INSERT INTO carts VALUES ('m.nes','FC','m','Mario',NULL);",
        )
        .unwrap();
        drop(conn);
        let s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.platform(), HostPlatform::Fc);
        assert_eq!(s.current_stem(), Some("m"));
    }

    #[test]
    fn platform_switching_cycles_tabs_remembers_cursor_and_queues_platform_action() {
        let tmp = TempRoot::new("platforms");
        make_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.platform(), HostPlatform::Gba);
        // Move GBA cursor to the second game so platform memory can be checked.
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.current_stem(), Some("b"));
        assert!(s.take_cart_sfx());
        // Tab order matches the handheld: GBA → GB → GBC → FC → SFC → MD → 街机 → NEO.
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Gb);
        assert!(s.library.is_empty());
        assert!(!s.take_cart_sfx());
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Gbc);
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Fc);
        assert_eq!(s.current_stem(), Some("m"));
        assert!(s.take_cart_sfx(), "changing platform ticks like a cart swap");
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
        let action = s.take_action().unwrap();
        assert_eq!(action.platform, "FC");
        assert_eq!(action.stem, "m");
        assert!(action.clean, "no resume.state for the FC game -> clean start");

        // SFC / MD are empty in this fixture but still selectable; Arcade has a
        // game and NeoGeo is empty.
        for expected in [
            HostPlatform::Sfc,
            HostPlatform::Md,
            HostPlatform::Arcade,
        ] {
            assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
            assert_eq!(s.platform(), expected);
        }
        assert_eq!(s.current_stem(), Some("sf2"));
        assert!(s.take_cart_sfx());
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Neogeo);
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::None);
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Back), UiEffect::None);
        // ONS is the ninth tab and empty in this fixture.
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Ons);
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::None);
        // Cycle wraps back to GBA and remembers its cursor.
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Gba);
        assert_eq!(s.current_stem(), Some("b"));
        assert!(s.take_cart_sfx(), "returning to a non-empty platform ticks");
        assert_eq!(s.handle_button(Button::PrevPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Ons);
        assert_eq!(s.handle_button(Button::PrevPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Neogeo);
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.menu_open());
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::None);
        assert_eq!(s.platform(), HostPlatform::Neogeo);
        // M menu: Down x3 -> 退出主机模式 -> existing confirm dialog, Back
        // returns to the M menu instead of dropping straight to the desktop.
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert!(s.menu_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());
        assert!(s.menu_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.menu_open());
    }

    #[test]
    fn all_eight_platforms_queue_matching_launch_actions() {
        let tmp = TempRoot::new("all-platform-launch");
        make_all_platforms_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        let expected = [
            (HostPlatform::Gba, "ct", "GBA"),
            (HostPlatform::Gb, "tetris", "GB"),
            (HostPlatform::Gbc, "crystal", "GBC"),
            (HostPlatform::Fc, "mario", "FC"),
            (HostPlatform::Sfc, "smw", "SFC"),
            (HostPlatform::Md, "sonic", "MD"),
            (HostPlatform::Arcade, "sf2", "ARCADE"),
            (HostPlatform::Neogeo, "mslug", "NEOGEO"),
        ];
        assert_eq!(s.platform(), HostPlatform::Gba);
        for (i, (platform, stem, action_name)) in expected.iter().enumerate() {
            if i > 0 {
                assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
            }
            assert_eq!(s.platform(), *platform);
            assert_eq!(s.current_stem(), Some(*stem));
            let _ = s.take_cart_sfx();
            assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
            assert!(s.detail_open(), "{platform:?} A must open the detail page");
            assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
            let action = s.take_action().expect("queued host action");
            assert_eq!(action.platform, *action_name);
            assert_eq!(action.stem, *stem);
            assert!(!action.rom.is_empty());
            assert!(action.clean, "no resume.state -> clean start");
        }
    }

    #[test]
    fn sfc_core_switch_offers_installed_pack_and_persists_choice() {
        let tmp = TempRoot::new("sfc-cores");
        make_all_platforms_library(&tmp.0);
        install_core(&tmp.0, "snes9x");
        install_core(&tmp.0, "supafaust");
        let mut s = HostSession::load(&tmp.0).unwrap();
        while s.platform() != HostPlatform::Sfc {
            assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        }
        assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
        let page = s.options_page.as_ref().expect("core chooser");
        let ids: Vec<_> = page.choices.iter().map(|c| c.info.id).collect();
        assert_eq!(ids, vec!["snes9x", "supafaust"]);
        assert_eq!(page.saved_core, "snes9x");
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(!s.options_open());
        assert_eq!(s.library.current_core_id("smw"), "supafaust");
        let written =
            fs::read_to_string(tmp.0.join("linkSlot/Config/selected_core.txt")).unwrap();
        assert!(written.contains("smw = supafaust"));
    }

    #[test]
    fn grid_view_moves_by_six_columns_with_wrapping_and_pages_follow_selection() {
        let tmp = TempRoot::new("grid-nav");
        let db = library::database_path(&tmp.0);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE carts (rom TEXT, platform TEXT, stem TEXT, title TEXT, cover TEXT);",
        )
        .unwrap();
        for i in 0..20 {
            conn.execute(
                "INSERT INTO carts VALUES (?1,'GBA',?2,?3,NULL)",
                rusqlite::params![format!("g{i}.gba"), format!("g{i:02}"), format!("Game {i}")],
            )
            .unwrap();
        }
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
        assert_eq!(s.view_mode(), ViewMode::Grid);
        assert_eq!(s.selected_index(), 0);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 6);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 12);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 18);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 19);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 0, "Right wraps at the last game");
        assert_eq!(s.handle_button(Button::Left), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 19, "Left wraps at the first game");
        // From the top row, Up wraps to the last available row in that column.
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 0);
        assert_eq!(s.handle_button(Button::Up), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 18);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 0);
    }

    #[test]
    fn options_page_saves_core_without_leaving_and_dialog_uses_confirm_or_back() {
        let tmp = TempRoot::new("options");
        make_library(&tmp.0);
        install_core(&tmp.0, "mgba");
        install_core(&tmp.0, "gpsp");
        let mut s = HostSession::load(&tmp.0).unwrap();
        // M opens the menu; Back closes it without opening the exit dialog.
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.menu_open());
        assert!(!s.dialog_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.menu_open());
        // Bluetooth / Controllers entries hand off to linkSlot's existing pages.
        assert_eq!(
            s.handle_button(Button::Exit),
            UiEffect::Redraw
        );
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::OpenSettings(SettingsPage::Bluetooth));
        assert!(!s.menu_open());
        s.open_menu();
        assert!(s.menu_open());
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::OpenSettings(SettingsPage::Controllers));
        assert!(!s.menu_open());
        s.open_menu();
        // Menu remembers the last cursor (Controllers); Down skips the resolution
        // row, then another Down lands on Exit and confirms.
        assert_eq!(s.menu_cursor(), 1);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.menu_cursor(), 2);
        assert_eq!(
            s.handle_button(Button::Confirm),
            UiEffect::SwitchResolution(HostResolution::P1080)
        );
        assert_eq!(s.resolution(), HostResolution::P720);
        assert!(s.menu_open());
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.menu_cursor(), 3);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert!(s.menu_open());
        // From the dialog Back returns to the M menu.
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());
        assert!(s.menu_open());

        // Start opens the TV-side "切换核心" page in place; it must not hand off
        // or leave host mode before the user confirms a core.
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.menu_open());
        assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
        let page = s.options_page.as_ref().expect("options page open");
        assert_eq!(page.title, "Alpha");
        assert_eq!(page.stem, "a");
        assert_eq!(page.saved_core, "mgba");
        assert_eq!(page.cursor, 0);
        assert!(s.take_action().is_none());
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.options_page.as_ref().unwrap().cursor, 1);
        // B cancels without writing selected_core.txt.
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(s.options_page.is_none());
        assert!(!tmp.0.join(library::SELECTED_CORE_FILE).exists());

        // Reopen, choose gpSP, A saves and returns to the shelf.
        assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.options_page.is_none());
        assert!(s.take_action().is_none());
        assert_eq!(s.library.current_core_id("a"), "gpsp");
        assert_eq!(
            fs::read_to_string(tmp.0.join(library::SELECTED_CORE_FILE)).unwrap(),
            "a = gpsp\n"
        );

        // The exit dialog is still reachable from the options page and Back
        // returns to the options page underneath.
        assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());
        assert!(s.options_page.is_some());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(s.options_page.is_none());

        // M opens the menu; the remembered cursor is on 退出主机模式.
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.menu_open());
        assert_eq!(s.menu_cursor(), 3);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("ui_exit"));
        assert!(s.take_action().is_none());
    }

    #[test]
    fn options_page_disables_unavailable_fallback_core() {
        let tmp = TempRoot::new("options-missing");
        make_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
        let page = s.options_page.as_ref().unwrap();
        assert_eq!(page.choices.len(), 1);
        assert!(!page.choices[0].installed);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.options_page.is_some(), "missing core cannot be saved");
        assert!(s.options_page.as_ref().unwrap().notice.is_some());
        assert!(!tmp.0.join(library::SELECTED_CORE_FILE).exists());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(s.options_page.is_none());
    }

    #[test]
fn x_search_matches_pinyin_across_platforms_and_start_opens_core_switch() {
        let tmp = TempRoot::new("host-search");
        let db = library::database_path(&tmp.0);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE carts (rom TEXT, platform TEXT, stem TEXT, title TEXT, cover TEXT);
             INSERT INTO carts VALUES ('a.gba','GBA','a','Alpha',NULL);
             INSERT INTO carts VALUES ('p.gba','GBA','p','宝可梦 绿宝石',NULL);
             INSERT INTO carts VALUES ('m.nes','FC','m','Mario',NULL);
             INSERT INTO carts VALUES ('sf2.zip','Arcade','sf2','Street Fighter II',NULL);",
        )
        .unwrap();
        drop(conn);
        let mut s = HostSession::load(&tmp.0).unwrap();

        // X opens the host-style search overlay with all four games listed and
        // the keyboard focused on "A".
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        assert!(s.search_open());
        {
            let search = s.search.as_ref().unwrap();
            assert_eq!(search.query, "");
            assert_eq!(search.results.len(), 4);
            assert_eq!(search.focus, SearchFocus::Keyboard);
            assert_eq!(search.key_cursor, 0);
        }
        assert_eq!(s.handle_button(Button::Search), UiEffect::None);
        // B closes the overlay without changing the selected game.
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.search_open());
        assert_eq!(s.current_stem(), Some("a"));

        // Reopen and type B, K, M via the controller keyboard: "BKM" should
        // match 宝可梦 绿宝石 by pinyin initials.
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw); // A -> B
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert_eq!(s.search.as_ref().unwrap().query, "B");
        // B(row0 col1) -> L(row1 col1) -> K(row1 col0)
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Left), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert_eq!(s.search.as_ref().unwrap().query, "BK");
        // K(row1 col0) -> M(row1 col2)
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        {
            let search = s.search.as_ref().unwrap();
            assert_eq!(search.query, "BKM");
            assert_eq!(search.results.len(), 1, "pinyin initials should match one game");
            let (platform, idx) = search.results[0];
            assert_eq!(platform, HostPlatform::Gba);
            assert_eq!(s.library.games_for(platform)[idx].title, "宝可梦 绿宝石");
        }

        // Y switches focus to the result list; A picks the match and closes search.
        assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
        assert_eq!(s.search.as_ref().unwrap().focus, SearchFocus::Results);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(!s.search_open());
        assert_eq!(s.platform(), HostPlatform::Gba);
        assert_eq!(s.current_stem(), Some("p"));

        // X clears a non-empty query instead of closing.
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        {
            let search = s.search.as_mut().unwrap();
            search.query = "MARIO".into();
            search.refresh(&s.library, true);
            assert_eq!(search.results.len(), 1);
        }
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        {
            let search = s.search.as_ref().unwrap();
            assert_eq!(search.query, "");
            assert_eq!(search.results.len(), 4);
        }
        // Selecting a cross-platform result switches platform and selects it.
        {
            let search = s.search.as_mut().unwrap();
            search.query = "MARIO".into();
            search.refresh(&s.library, true);
            search.focus = SearchFocus::Results;
        }
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Fc);
        assert_eq!(s.current_stem(), Some("m"));
        assert!(s.take_cart_sfx());

        // Start opens the "切换核心" core chooser; B cancels without writing.
        assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
        assert!(s.options_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.options_open());

        // Even on an empty platform tab, X can search all other platforms.
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw); // SFC
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw); // MD
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw); // Arcade
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw); // NeoGeo (empty)
        assert_eq!(s.platform(), HostPlatform::Neogeo);
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        assert!(s.search_open());
        assert_eq!(s.search.as_ref().unwrap().results.len(), 4);
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.search_open());
    }

    #[test]
    fn unsupported_native_1080p_keeps_menu_on_720p() {
        let tmp = TempRoot::new("no-1080p");
        make_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        s.set_native_1080p_supported(false);
        assert!(!s.native_1080p_supported());
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.menu_cursor(), 2);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::None);
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Left), UiEffect::None);
        assert_eq!(s.resolution(), HostResolution::P720);
        // Rendering the fixed-resolution row must still succeed.
        let ctx = RenderContext {
            now_secs: 1_790_000_000,
            target: "RG34XX-SP",
            external_power: true,
            output_height: 720,
            input_connected: true,
        };
        let rgba = super::render::render_rgba(&mut s, &ctx);
        assert_eq!(rgba.len(), 1280 * 720 * 4);
    }

    #[test]
    fn host_resolution_scale_labels_and_parse() {
        assert_eq!(HostResolution::default(), HostResolution::P720);
        assert_eq!(HostResolution::P720.scale(), 1.0);
        assert_eq!(HostResolution::P1080.scale(), 1.5);
        assert_eq!(HostResolution::P720.fb_size(), (1280, 720));
        assert_eq!(HostResolution::P1080.fb_size(), (1920, 1080));
        assert_eq!(HostResolution::P720.label(), "720P");
        assert_eq!(HostResolution::P1080.label(), "1080P");
        assert_eq!(HostResolution::P720.toggled(), HostResolution::P1080);
        assert_eq!(HostResolution::P1080.toggled(), HostResolution::P720);
        assert_eq!(HostResolution::parse("720p\n"), Some(HostResolution::P720));
        assert_eq!(HostResolution::parse("1920x1080"), Some(HostResolution::P1080));
        assert_eq!(HostResolution::parse("4k"), None);
    }

    #[test]
    fn empty_library_only_allows_exit_dialog() {
        let tmp = TempRoot::new("empty");
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::None);
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.menu_open());
        assert!(!s.dialog_open());
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());
    }

    #[test]
    fn shelf_switch_tweens_continuously_and_retargets_without_snapping() {
        let tmp = TempRoot::new("shelf-anim");
        make_library(&tmp.0);
        // Add a third GBA game so 0 <-> 1 is an ordinary neighbour move, not a wrap.
        let db = library::database_path(&tmp.0);
        let conn = Connection::open(&db).unwrap();
        conn.execute("INSERT INTO carts VALUES ('c.gba','GBA','c','Gamma',NULL)", [])
            .unwrap();
        drop(conn);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.selected_index(), 0);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 1);
        assert!(s.shelf_anim_active());
        let start = Instant::now();
        assert!(s.shelf_anim_step(start + Duration::from_millis(80)));
        let pos_mid = s.shelf_pos;
        assert!(pos_mid > 0.0 && pos_mid < 1.0, "float track is mid-way: {pos_mid}");
        // Frame sanity: old and new cards share the focus handoff.
        let frame = s.shelf_anim_frame().expect("animation frame");
        let old = frame
            .tiles
            .iter()
            .find(|t| t.idx == 0)
            .expect("old tile visible");
        let new = frame
            .tiles
            .iter()
            .find(|t| t.idx == 1)
            .expect("new tile visible");
        assert_eq!(old.size, 304.0 - 100.0 * pos_mid);
        assert_eq!(new.size, 204.0 + 100.0 * pos_mid);
        assert!((old.focus + new.focus - 1.0).abs() < 1e-4);
        // Mid-flight Left retargets from the current float without snapping.
        assert_eq!(s.handle_button(Button::Left), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 0);
        assert!((s.shelf_pos - pos_mid).abs() < 1e-5);
        assert!(s.shelf_anim_active());
        // Run to completion: final frame is the settled selection.
        let done_at = Instant::now() + Duration::from_millis(400);
        assert!(s.shelf_anim_step(done_at));
        assert!(s.shelf_anim_done());
        assert_eq!(s.shelf_pos, 0.0);
        let final_frame = s.shelf_anim_frame().expect("settled frame");
        let selected = final_frame
            .tiles
            .iter()
            .find(|t| t.idx == 0)
            .expect("selected tile");
        assert_eq!(selected.size, 304.0);
        assert_eq!(selected.ring, 1.0);
        s.finish_shelf_anim();
        assert!(!s.shelf_anim_active());
        // Wrapping from the first game to the last uses the light wrap tween
        // (24 px slide + fade) instead of sweeping the whole shelf.
        assert_eq!(s.handle_button(Button::Left), UiEffect::Redraw);
        assert_eq!(s.selected_index(), 2);
        assert!(s.shelf_anim_active());
        let wrap = s.shelf_anim_frame().expect("wrap frame");
        assert!(wrap.alpha >= 0.0 && wrap.alpha <= 1.0);
        assert!(wrap.shift_x.abs() <= 24.0);
        assert!(s.shelf_anim_step(Instant::now() + Duration::from_millis(90)));
        let mid = s.shelf_anim_frame().expect("mid wrap frame");
        assert!(mid.alpha > 0.0 && mid.alpha < 1.0);
        assert!(mid.shift_x.abs() < 24.0);
        assert!(s.shelf_anim_step(Instant::now() + Duration::from_millis(300)));
        assert!(s.shelf_anim_done());
    }

    #[test]
    fn action_file_is_valid_json_and_replaced_atomically() {
        let tmp = TempRoot::new("action");
        let path = tmp.0.join("run/action.json");
        let action = ActionRequest {
            schema: 1,
            action: "launch".into(),
            platform: "GBA".into(),
            stem: "ct".into(),
            rom: "Roms/GBA/CT.gba".into(),
            clean: true,
        };
        write_action_atomic(&path, &action).unwrap();
        let parsed: ActionRequest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(parsed, action);
        // Legacy handoffs without "clean" still deserialize as a normal launch.
        let legacy: ActionRequest = serde_json::from_str(
            r#"{"schema":1,"action":"launch","platform":"GBA","stem":"ct","rom":"Roms/GBA/CT.gba"}"#,
        )
        .unwrap();
        assert!(!legacy.clean);
        assert!(!tmp.0.join("run/action.json.tmp").exists());
        remove_action(&path);
        assert!(!path.exists());
    }
}

#[cfg(test)]
mod render_tests;
