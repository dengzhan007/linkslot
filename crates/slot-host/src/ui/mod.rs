//! Host-mode TV home UI: read-only linkSlot library view (GBA / FC / Arcade /
//! NeoGeo), native 1280x720 renderer, controller input and the small
//! navigation/action state machine.

pub mod canvas;
pub mod input;
pub mod library;
pub mod render;
pub mod text;
pub mod transition;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEffect {
    None,
    Redraw,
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

pub struct HostSession {
    pub(crate) library: HostLibrary,
    pub(crate) selected: usize,
    /// Per-platform cursor remembered while cycling platforms with L1/R1.
    pub(crate) platform_memory: [usize; 4],
    pub(crate) sort: SortMode,
    pub(crate) view: ViewMode,
    pub(crate) dialog: bool,
    pub(crate) background: Vec<u8>,
    pub(crate) text: TextRenderer,
    pub(crate) cover_cache: HashMap<PathBuf, Option<DecodedImage>>,
    pub(crate) options_page: Option<OptionsPage>,
    pending_action: Option<ActionRequest>,
    pending_cart_sfx: bool,
    last_minute: Option<u64>,
    last_power: Option<bool>,
    last_output_height: Option<u32>,
}

impl HostSession {
    pub fn load(root: impl Into<PathBuf>) -> Result<Self, String> {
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
        let mut platform_memory = [0usize; 4];
        platform_memory[library.platform().index()] = selected;
        let text = TextRenderer::new().map_err(|err| err.to_string())?;
        Ok(HostSession {
            library,
            selected,
            platform_memory,
            sort: SortMode::Recent,
            view: ViewMode::Shelf,
            dialog: false,
            background: render::build_background(),
            text,
            cover_cache: HashMap::new(),
            options_page: None,
            pending_action: None,
            pending_cart_sfx: false,
            last_minute: None,
            last_power: None,
            last_output_height: None,
        })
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

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn render(&mut self, ctx: &RenderContext<'_>) -> Vec<u8> {
        self.last_minute = Some(ctx.now_secs / 60);
        self.last_power = Some(ctx.external_power);
        self.last_output_height = Some(ctx.output_height);
        render::render_frame(self, ctx)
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
        if next != self.selected {
            self.selected = next;
            self.pending_cart_sfx = true;
        }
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
        if self.options_page.is_some() {
            return self.handle_options_button(button);
        }
        if self.library.is_empty() {
            return match button {
                Button::PrevPlatform => self.switch_platform(-1),
                Button::NextPlatform => self.switch_platform(1),
                Button::Exit => {
                    self.dialog = true;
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
                UiEffect::Redraw
            }
            Button::Confirm => self.queue_action("launch"),
            Button::Options => self.open_options_page(),
            Button::Exit => {
                self.dialog = true;
                UiEffect::Redraw
            }
            Button::Back => UiEffect::None,
            Button::Up | Button::Down => UiEffect::None,
        }
    }

    fn open_options_page(&mut self) -> UiEffect {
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
                Button::Back | Button::Options => {
                    self.options_page = None;
                    return UiEffect::Redraw;
                }
                Button::Exit => {
                    self.dialog = true;
                    return UiEffect::Redraw;
                }
                Button::ToggleView
                | Button::PrevPlatform
                | Button::NextPlatform => return UiEffect::None,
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

    fn queue_action(&mut self, action: &'static str) -> UiEffect {
        let Some(game) = self.library.games().get(self.selected) else {
            return UiEffect::None;
        };
        self.pending_action = Some(ActionRequest {
            schema: 1,
            action: action.to_string(),
            platform: self.library.platform().action_name().to_string(),
            stem: game.stem.clone(),
            rom: game.rom.clone(),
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

    fn install_core(root: &Path, id: &str) {
        let path = root
            .join(library::CORES_DIR_REL)
            .join(id)
            .join(format!("{id}_libretro.so"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"fake").unwrap();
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
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
        let action = s.take_action().unwrap();
        assert_eq!(action.action, "launch");
        assert_eq!(action.platform, "GBA");
        assert_eq!(action.stem, "b");
        assert_eq!(action.rom, "b.gba");
        assert!(s.take_action().is_none());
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
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Fc);
        assert_eq!(s.current_stem(), Some("m"));
        assert!(s.take_cart_sfx(), "changing platform ticks like a cart swap");
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("launch"));
        let action = s.take_action().unwrap();
        assert_eq!(action.platform, "FC");
        assert_eq!(action.stem, "m");

        // Arcade has a game; NeoGeo is empty but still selectable.
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Arcade);
        assert_eq!(s.current_stem(), Some("sf2"));
        assert!(s.take_cart_sfx());
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Neogeo);
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::None);
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Back), UiEffect::None);
        // Cycle wraps back to GBA and remembers its cursor.
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Gba);
        assert_eq!(s.current_stem(), Some("b"));
        assert!(s.take_cart_sfx(), "returning to a non-empty platform ticks");
        assert_eq!(s.handle_button(Button::PrevPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), HostPlatform::Neogeo);
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::None);
        assert_eq!(s.platform(), HostPlatform::Neogeo);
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
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.dialog_open());
        // Navigation and actions are suppressed while the dialog is open.
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());

        // X opens the TV-side options page in place; it must not hand off or
        // leave host mode before the user confirms a core.
        assert_eq!(s.handle_button(Button::Options), UiEffect::Redraw);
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
        assert_eq!(s.handle_button(Button::Options), UiEffect::Redraw);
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
        assert_eq!(s.handle_button(Button::Options), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());
        assert!(s.options_page.is_some());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(s.options_page.is_none());

        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Leave("ui_exit"));
        assert!(s.take_action().is_none());
    }

    #[test]
    fn options_page_disables_unavailable_fallback_core() {
        let tmp = TempRoot::new("options-missing");
        make_library(&tmp.0);
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert_eq!(s.handle_button(Button::Options), UiEffect::Redraw);
        let page = s.options_page.as_ref().unwrap();
        assert_eq!(page.choices.len(), 1);
        assert!(!page.choices[0].installed);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert!(s.options_page.is_some(), "missing core cannot be saved");
        assert!(s.options_page.as_ref().unwrap().notice.is_some());
        assert!(!tmp.0.join(library::SELECTED_CORE_FILE).exists());
        assert_eq!(s.handle_button(Button::Options), UiEffect::Redraw);
        assert!(s.options_page.is_none());
    }

    #[test]
    fn empty_library_only_allows_exit_dialog() {
        let tmp = TempRoot::new("empty");
        let mut s = HostSession::load(&tmp.0).unwrap();
        assert!(s.library.is_empty());
        assert_eq!(s.handle_button(Button::Right), UiEffect::None);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::None);
        assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
        assert!(s.dialog_open());
        assert_eq!(s.handle_button(Button::Back), UiEffect::Redraw);
        assert!(!s.dialog_open());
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
        };
        write_action_atomic(&path, &action).unwrap();
        let parsed: ActionRequest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(parsed, action);
        assert!(!tmp.0.join("run/action.json.tmp").exists());
        remove_action(&path);
        assert!(!path.exists());
    }
}

#[cfg(test)]
mod render_tests;
