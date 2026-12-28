use std::collections::HashMap;
use std::path::Path;

use slot_model::{core as model_core, CoreSpec, Platform};

pub const SELECTED_CORE_FILE: &str = "linkSlot/Config/selected_core.txt";

/// Legacy record of the alternative core last placed in the old GBA hot socket.
/// Since the v4 single-main-core picker there is no hot socket to remember;
/// the file read/write API is kept only for compatibility with older cards.
pub const TRAY_ALT_FILE: &str = "linkSlot/Config/core_tray.txt";

/// 前端可以直接选择/加载的核心。
///
/// 具体的身份与能力（动态库名、显示名、可运行机种、固定选项、颜色校正）
/// 全部来自 `slot-model` 的 [`CORES`](slot_model::CORES) 表；本枚举只负责
/// "有哪些核心"以及让 `match` 保持穷尽检查。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Core {
    #[default]
    Mgba,
    Gpsp,
    /// Famicom/NES。Deliberately absent from [`Core::ALL`]; see its docs.
    Nes,
    /// Super Famicom / SNES. `supafaust` is the libretro core on the card.
    Snes,
    /// Mega Drive / Genesis. `genesis_plus_gx` is the libretro core on the card.
    Gpgx,
    /// Super Famicom / SNES 的官方随包核心（v1.0.0 起默认）；`Snes`（supafaust）
    /// 保留为可选核心，用户自备二进制。
    Snes9x,
    /// Famicom/NES 的高兼容可选核心（LSP 扩展包安装）。
    Nestopia,
    /// GBA 的第三个核心（LSP 扩展包安装）；支持 netpacket 联机。
    Arqgba,
    /// FBNeo：街机 + NeoGeo 的唯一核心，由平台扩展包提供。追加在最后，
    /// 因为 `index()` 就是判别值，中间插入会让旧记录错位。
    Fbneo,
    /// OnscripterYuri：ONS 视觉小说核心，由平台扩展包提供。追加在最后，
    /// 因为 `index()` 就是判别值，中间插入会让旧记录错位。
    Onsyuri,
}

impl Core {
    /// The cores the picker board has physical sockets for. Exactly two:
    /// the board lays them out from `SOCKET_U: [f32; 2]`, so a third entry
    /// would index past the drawn sockets. [`Core::EVERY`] is the list of
    /// every core we ship; use that when iterating cores in general.
    pub const ALL: [Core; 2] = [Core::Mgba, Core::Gpsp];

    /// Every core the app can load, including ones with no picker socket
    /// (the Famicom core is chosen by the cart's platform, not by hand).
    pub const EVERY: [Core; 10] = [
        Core::Mgba,
        Core::Gpsp,
        Core::Nes,
        Core::Snes,
        Core::Gpgx,
        Core::Snes9x,
        Core::Nestopia,
        Core::Arqgba,
        Core::Fbneo,
        Core::Onsyuri,
    ];

    /// 核心 id（与 `slot-model` 表一致）。
    pub fn id(self) -> &'static str {
        match self {
            Core::Mgba => "mgba",
            Core::Gpsp => "gpsp",
            Core::Nes => "fceumm",
            Core::Snes => "supafaust",
            Core::Gpgx => "genesis_plus_gx",
            Core::Snes9x => "snes9x",
            Core::Nestopia => "nestopia",
            Core::Arqgba => "arqgba",
            Core::Fbneo => "fbneo",
            Core::Onsyuri => "onsyuri",
        }
    }

    /// 表项；表不变量由 `tests/core.rs` 守住。
    pub fn spec(self) -> &'static CoreSpec {
        model_core(self.id()).expect("every Core variant must exist in slot_model::CORES")
    }

    /// The cores offered by the manual core picker for a platform.
    ///
    /// 这是**选择器策略**（GBA 一个常驻运行主核心 U1 + 独立扩展板两个待机位；
    /// SFC/FC 各有两个旧式插槽），不是核心能力；能力见
    /// [`Core::spec().machines`](slot_model::CoreSpec::machines)。
    pub fn options_for(platform: Platform) -> &'static [Core] {
        const GBA: [Core; 3] = [Core::Mgba, Core::Gpsp, Core::Arqgba];
        const MGBA: [Core; 1] = [Core::Mgba];
        /// FC 默认 fceumm；Nestopia 为可选核心（LSP 扩展包安装）。
        const FC: [Core; 2] = [Core::Nes, Core::Nestopia];
        /// SFC 默认 snes9x；supafaust 为可选核心（用户自备，见 README）。
        const SFC: [Core; 2] = [Core::Snes9x, Core::Snes];
        const GENESIS: [Core; 1] = [Core::Gpgx];
        /// 街机与 NeoGeo 共用 FBNeo；ONS 使用 OnscripterYuri。
        const FBNEO: [Core; 1] = [Core::Fbneo];
        const ONS: [Core; 1] = [Core::Onsyuri];
        match platform {
            Platform::Gba => &GBA,
            Platform::Gb | Platform::Gbc => &MGBA,
            Platform::Fc => &FC,
            Platform::Sfc => &SFC,
            Platform::Md => &GENESIS,
            Platform::Arcade | Platform::Neogeo => &FBNEO,
            Platform::Ons => &ONS,
        }
    }

    /// 核心二进制是否在卡上（`System/linkSlot/cores/<核心>/<dylib>_libretro.so`）。
    ///
    /// 只看**宿主**扩展名：桌面板能加载的就是本机格式的核心，卡上那个给设备
    /// 用的 Linux `.so` 不能被当成"桌面也跑得起来"。平台包的激活门另有规则
    /// （见 `platform_packs::core_present`），两者刻意不同。
    pub fn is_available(self, root: &Path) -> bool {
        root.join(slot_model::layout::SYSTEM_CORES)
            .join(self.as_str())
            .join(format!(
                "{}_libretro.{}",
                self.spec().dylib,
                std::env::consts::DLL_EXTENSION
            ))
            .is_file()
    }

    /// 规范核心 id：配置、状态目录与 `System/linkSlot/cores/<id>/` 都使用它。
    /// 动态库文件名前缀另见 [`Core::spec`] 的 `dylib`（两者不一定相同，
    /// 例如 arqGBA 的 id 是 `arqgba`，库文件是 `arq_gba_libretro.so`）。
    pub fn as_str(self) -> &'static str {
        self.id()
    }

    /// 整机 `serialize()` 字节是否足够确定，可直接哈希成联机状态签名。
    ///
    /// Genesis Plus GX（`Core::Gpgx`）的存档里含两端不一致、但不影响模拟的
    /// 字段；拿整份状态做哈希会把正常的 MD 联机判成 desync 并触发重配。
    /// MD 继续走锁步、输入同步和画面签名，但不参与整机状态签名比对。
    pub fn supports_state_sig(self) -> bool {
        !matches!(self, Core::Gpgx)
    }

    /// 该核心是否支持 libretro 即时存档/读档。onsyuri 的 `retro_serialize*`
    /// 是空实现（size 返回 0），必须在会话/UI 层禁用，避免写出 0 字节假存档。
    pub fn uses_libretro_state(self) -> bool {
        !matches!(self, Core::Onsyuri)
    }

    /// 该核心是否使用 libretro 的 SRAM 电池存档。ONS 的存档由核心直接写在
    /// 可写游戏目录里，不走 `Saves/<平台>`，因此跳过 `.sav` 的读写。
    pub fn uses_libretro_save_ram(self) -> bool {
        !matches!(self, Core::Onsyuri)
    }

    /// ONS 核心需要把内容路径原样交给 `retro_load_game()`，不能把目录或
    /// GB 级 zip 读进内存。
    pub fn path_only(self) -> bool {
        matches!(self, Core::Onsyuri)
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn text(self) -> &'static str {
        self.spec().display
    }

    /// Short name for the PCB socket/chip, where the full display name does
    /// not fit inside the cavity.
    pub fn chip_text(self) -> &'static str {
        self.spec().chip
    }

    pub fn parse(s: &str) -> Option<Core> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mgba" => Some(Core::Mgba),
            "gpsp" => Some(Core::Gpsp),
            "fceumm" => Some(Core::Nes),
            "supafaust" | "snes" => Some(Core::Snes),
            "snes9x" | "snes9x_libretro" => Some(Core::Snes9x),
            "nestopia" | "nestopia_libretro" => Some(Core::Nestopia),
            "genesis_plus_gx" | "genesisplusgx" | "gpgx" | "genplusgx" => Some(Core::Gpgx),
            "arqgba" | "arqgba_libretro" | "arq_gba" | "arq_gba_libretro"
            | "armgba" | "armgba_libretro" => Some(Core::Arqgba),
            "fbneo" | "fbneo_libretro" => Some(Core::Fbneo),
            "onsyuri" | "onsyuri_libretro" => Some(Core::Onsyuri),
            _ => None,
        }
    }

    /// Whether this core can run a cart of `platform`（数据来自 `slot-model`）。
    pub fn runs(self, platform: Platform) -> bool {
        self.spec()
            .machines
            .iter()
            .any(|m| *m == platform.machine().id)
    }

    pub fn default_for(platform: Platform) -> Core {
        Core::parse(platform.machine().default_core).unwrap_or_default()
    }
}

pub fn read_selected_cores(root: &Path) -> HashMap<String, Core> {
    crate::ini::read(root, SELECTED_CORE_FILE)
        .into_iter()
        .filter_map(|(stem, name)| Core::parse(&name).map(|core| (stem, core)))
        .collect()
}

pub fn core_for(root: &Path, stem: &str) -> Core {
    crate::ini::value(root, SELECTED_CORE_FILE, stem)
        .as_deref()
        .and_then(Core::parse)
        .unwrap_or_default()
}

pub fn core_for_platform(root: &Path, stem: &str, platform: Platform) -> Core {
    let recorded = crate::ini::value(root, SELECTED_CORE_FILE, stem)
        .as_deref()
        .and_then(Core::parse)
        // The GB / GBC boards' companion slots reuse the installed GBA-family core packs
        // (gpSP / arqGBA) in the approved shared expansion-board artwork, so a recorded
        // board choice is valid there too.
        .filter(|core| {
            core.runs(platform)
                || (matches!(platform, Platform::Gb | Platform::Gbc)
                    && matches!(core, Core::Gpsp | Core::Arqgba))
        });
    // 记录的核心可能已不在卡上（例如老游戏记录着 supafaust，而包只带 snes9x）：
    // 这时回退到机种默认核心，避免"一启动就报缺核心"。
    match recorded {
        Some(core) if core.is_available(root) => core,
        _ => Core::default_for(platform),
    }
}

/// 选择器里实际可用的核心：只保留 `System/<dylib>_libretro.so` 存在的条目。
///
/// 这样"把核心丢进 System/"就等于把它加进了选择器，不需要改配置；全部缺失时
/// 仍返回默认核心，保证 UI 不为空。
///
/// 街机 / NeoGeo 是唯一例外：它们默认不注册，所以平台没有激活时返回**空**列表，
/// 而不是回退到默认核心。否则"没装包"也会被当成"有 FBNeo 可跑"，屏蔽条件就
/// 从平台包跑到选择器里去了。
pub fn available_options(root: &Path, platform: Platform) -> Vec<Core> {
    if matches!(
        platform,
        Platform::Arcade | Platform::Neogeo | Platform::Ons
    ) {
        if !crate::platform_packs::active(root, platform) {
            return Vec::new();
        }
        // `active()` 已经证明卡上有能跑这台机种的核心文件；这里直接返回该机种
        // 声明的核心，不再走 `is_available`——后者按**宿主**扩展名判定，桌面板
        // 上会给一个装着设备 `.so` 的平台包判出空列表，与激活门自相矛盾。
        return Core::options_for(platform).to_vec();
    }
    let mut out: Vec<Core> = Core::options_for(platform)
        .iter()
        .copied()
        .filter(|core| core.is_available(root))
        .collect();
    if out.is_empty() {
        out.push(Core::default_for(platform));
    }
    out
}

/// Cores offered by the physical picker board for `platform`.
///
/// For GB and GBC this is the installed mGBA core plus any installed GBA-family standby cores
/// (gpSP / arqGBA) shown on the shared companion board. Other platforms are unchanged.
pub fn board_options(root: &Path, platform: Platform) -> Vec<Core> {
    let mut out = available_options(root, platform);
    if matches!(platform, Platform::Gb | Platform::Gbc) {
        for core in [Core::Gpsp, Core::Arqgba] {
            if core.is_available(root) && !out.contains(&core) {
                out.push(core);
            }
        }
    }
    out
}

pub fn write_selected_core(root: &Path, stem: &str, core: Core) -> std::io::Result<()> {
    crate::ini::write(root, SELECTED_CORE_FILE, stem, core.as_str())
}

/// Legacy remembered alternative for the removed GBA hot socket (no longer used by the picker).
pub fn tray_alt(root: &Path, platform: Platform) -> Option<Core> {
    crate::ini::value(root, TRAY_ALT_FILE, platform.dir_name())
        .as_deref()
        .and_then(Core::parse)
        .filter(|core| *core != Core::Mgba && core.runs(platform))
}

/// Legacy write API for `core_tray.txt`; the v4 GBA picker persists only `selected_core.txt`.
pub fn write_tray_alt(root: &Path, platform: Platform, core: Core) -> std::io::Result<()> {
    crate::ini::write(root, TRAY_ALT_FILE, platform.dir_name(), core.as_str())
}
