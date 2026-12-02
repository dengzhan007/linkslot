//! 街机柜与 JAMMA PCB 的绘制。
//!
//! 画布原语只有 `Draw::Rect / Tex / Turned`（没有圆角、没有渐变、没有描边），
//! 所以这里的柜子全部是矩形叠出来的：机身三层、marquee 背光、CRT 玻璃 + 四条
//! 1px 内框、投币门、控制面板、摇杆球头。
//!
//! 一条硬约束：**任何绘制都不能超出传入的 `rect`**。所有子矩形都经过 [`fit`]
//! 与父矩形求交，即使面板被压到 4px 高也不会画到界外（单测钉住）。
//! 这条约束的用处不只是"好看"：书架上的卡带槽位是浮点算出来的，柜子一旦越界
//! 就会盖到相邻卡带或状态栏上，而那种错在 720×480 上肉眼极难发现。

use std::ops::Range;

use slot_gfx::{Draw, TexId};

/// 一屏 PCB 的格数。
pub const BOARD_SLOTS: usize = 3;
/// PCB 之间的间距。
pub const BOARD_GAP: f32 = 6.0;

/// 轴对齐矩形（左上角 + 宽高）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn inset(self, d: f32) -> Rect {
        self.inset_each(d, d, d, d)
    }

    pub fn inset_each(self, left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect {
            x: self.x + left,
            y: self.y + top,
            w: (self.w - left - right).max(0.0),
            h: (self.h - top - bottom).max(0.0),
        }
    }

    /// 是否包含另一个矩形（`slack` 是像素容差）。
    pub fn contains(self, other: Rect, slack: f32) -> bool {
        other.x >= self.x - slack
            && other.y >= self.y - slack
            && other.right() <= self.right() + slack
            && other.bottom() <= self.bottom() + slack
    }

    /// 把子矩形裁进父矩形，保证不越界。
    pub fn fit(self, child: Rect) -> Rect {
        let x = child.x.max(self.x);
        let y = child.y.max(self.y);
        let right = child.right().min(self.right());
        let bottom = child.bottom().min(self.bottom());
        Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    fn centre_x(self, w: f32) -> f32 {
        self.x + (self.w - w) / 2.0
    }
}

/// 两台街机的柜型：Arcade 是窄高单打立式柜，NeoGeo 是宽体 MVS 双打柜。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CabinetKind {
    #[default]
    Arcade,
    Neogeo,
}

/// 柜子/PCB 的配色与可选贴图。
#[derive(Clone, Copy, Debug, Default)]
pub struct Skin {
    /// 机种主色（`collection_style::platform(p).base`，已归一化到 0..1）。
    pub accent: [f32; 4],
    /// marquee 上的文字（选中板标题；没有就只画背光）。
    pub marquee: Option<TexId>,
    /// CRT 里的 attract 占位（没有就用标题顶替）。
    pub crt: Option<TexId>,
    /// 选中呼吸灯 0..1。
    pub glow: f32,
    /// 柜子的配色表。
    pub style: CabinetStyle,
    /// 柜型（Arcade 单打 / NeoGeo 双打）。
    pub kind: CabinetKind,
}

/// 三块一屏的 PCB 布局。
///
/// 槽宽恒定（`area` 三等分减间距），`window` 里有几块就摆几块：1 块居中、
/// 2 块分列、3 块铺满。滚动时**板子换格**（窗口起点变了，同一块板落到左边的
/// 格子里），而格子本身不动——这样选中块在首尾之外永远居中。
pub fn board_rects(area: Rect, window: Range<usize>, len: usize) -> Vec<(usize, Rect)> {
    if len == 0 || area.w <= 0.0 || area.h <= 0.0 {
        return Vec::new();
    }
    // 防御：窗口可能来自外部（`visible_window` 之外的地方也会构造），越出列表
    // 末尾的下标绝不能出现在结果里——调用方会拿它去索引 `boards`。
    let start = window.start.min(len);
    let end = window.end.min(len);
    let count = end.saturating_sub(start).min(BOARD_SLOTS);
    if count == 0 {
        return Vec::new();
    }
    // 板宽恒定、**浮点不取整**：`3*slot_w + 2*GAP == area.w`，三块严格铺满
    // （取整会在右侧留 1px 缝，同一块板在 1/2/3 块时宽度也会差一点点）。
    let slot_w = ((area.w - BOARD_GAP * (BOARD_SLOTS as f32 - 1.0)) / BOARD_SLOTS as f32).max(1.0);
    let total = slot_w * count as f32 + BOARD_GAP * (count.saturating_sub(1)) as f32;
    // 三块铺满时左对齐（余数留右）；只剩 1/2 块时整体居中。
    let start_x = if count == BOARD_SLOTS {
        area.x
    } else {
        area.centre_x(total)
    };
    (0..count)
        .map(|slot| {
            let x = start_x + slot as f32 * (slot_w + BOARD_GAP);
            let rect = Rect::new(x, area.y, slot_w, area.h);
            (start + slot, area.fit(rect))
        })
        .collect()
}

/// 面板里最大的 4:3 内接矩形（居中）。
pub fn crt_rect(panel: Rect) -> Rect {
    const ASPECT: f32 = 4.0 / 3.0;
    let inner = panel.inset(4.0);
    if inner.w <= 0.0 || inner.h <= 0.0 {
        return inner;
    }
    let (mut w, mut h) = (inner.w, inner.w / ASPECT);
    if h > inner.h {
        h = inner.h;
        w = h * ASPECT;
    }
    Rect::new(
        inner.centre_x(w),
        inner.y + (inner.h - h) / 2.0,
        w,
        h,
    )
}

fn fill(out: &mut Vec<Draw>, rect: Rect, colour: [f32; 4]) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    out.push(Draw::Rect {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        colour,
    });
}

/// 在 `parent` 里画一块子矩形（自动裁进父矩形）。
fn fill_in(out: &mut Vec<Draw>, parent: Rect, child: Rect, colour: [f32; 4]) {
    fill(out, parent.fit(child), colour);
}

/// 四条窄矩形拼出的内框（对齐在 `rect` 内侧）。
fn frame_in(out: &mut Vec<Draw>, parent: Rect, rect: Rect, px: f32, colour: [f32; 4]) {
    if px <= 0.0 {
        return;
    }
    fill_in(out, parent, Rect::new(rect.x, rect.y, rect.w, px), colour);
    fill_in(
        out,
        parent,
        Rect::new(rect.x, rect.bottom() - px, rect.w, px),
        colour,
    );
    fill_in(out, parent, Rect::new(rect.x, rect.y, px, rect.h), colour);
    fill_in(
        out,
        parent,
        Rect::new(rect.right() - px, rect.y, px, rect.h),
        colour,
    );
}

fn tex_in(out: &mut Vec<Draw>, parent: Rect, rect: Rect, tex: TexId, alpha: f32) {
    let rect = parent.fit(rect);
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    out.push(Draw::Tex {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        tex,
        alpha,
    });
}

/// 书架上的那台柜子：同一套柜体，细节按 180x250 缩。
pub fn draw_mini_cabinet(out: &mut Vec<Draw>, rect: Rect, skin: &Skin) {
    cabinet_shell(out, rect, skin, 3, false);
}

/// 柜子的各块矩形（全部由传入的 `rect` 算出并裁进其中）。
#[derive(Clone, Copy, Debug)]
pub struct PreviewParts {
    /// 机身（比 `rect` 窄，好让控制台前伸出来）。
    pub body: Rect,
    /// marquee 灯箱。
    pub marquee: Rect,
    /// 灯箱下的喇叭格栅。
    pub speaker: Rect,
    /// 显像管外框。
    pub screen_panel: Rect,
    /// 4:3 玻璃（真正"画面"的区域）。
    pub screen: Rect,
    /// 控制台台面（比机身宽）与它的前唇。
    pub deck: Rect,
    pub deck_lip: Rect,
    /// 投币门。
    pub coin: Rect,
    /// 底部的 JAMMA 插槽。
    pub jamma: Rect,
    /// 踢脚板。
    pub kick: Rect,
    /// 兼容旧字段：等于 [`deck`](Self::deck)。
    pub panel: Rect,
}

/// 立式柜的正面比例：灯箱 / 喇叭 / 显像管 / 控制台 / 投币门 / JAMMA / 踢脚。
pub fn preview_parts(rect: Rect, kind: CabinetKind) -> PreviewParts {
    // NeoGeo 的 MVS 箱体比 Arcade 的立式柜宽一圈。
    let inset_x = match kind {
        CabinetKind::Arcade => (rect.w * 0.045).max(3.0),
        CabinetKind::Neogeo => (rect.w * 0.025).max(3.0),
    };
    let body = rect.inset_each(inset_x, 1.0, inset_x, 1.0);
    let side = (body.w * 0.05).max(3.0);
    let front = body.inset_each(side, 0.0, side, 0.0);
    let marquee = Rect::new(
        front.x + front.w * 0.06,
        body.y + body.h * 0.035,
        front.w * 0.88,
        (body.h * 0.100).max(8.0),
    );
    let speaker = Rect::new(
        front.x + front.w * 0.30,
        marquee.bottom() + body.h * 0.02,
        front.w * 0.40,
        0.0,
    );
    // 4:3 玻璃：marquee 收窄一点、屏幕直接从它下面开始，面板高度按宽度算，
    // 上限 47% 机身（给台面/投币门/JAMMA 条留位置）。玻璃比原来高一截，
    // 4:3 的封面/视频正好铺满。
    let screen_w = front.w * 0.94;
    let screen_h = (screen_w * 3.0 / 4.0).min(body.h * 0.47);
    let screen_panel = Rect::new(
        front.x + front.w * 0.03,
        marquee.bottom() + body.h * 0.020,
        screen_w,
        screen_h,
    );
    let deck = Rect::new(
        body.x,
        screen_panel.bottom() + body.h * 0.040,
        body.w,
        (body.h * 0.090).max(6.0),
    );
    let deck_lip = Rect::new(rect.x, deck.bottom(), rect.w, (body.h * 0.060).max(6.0));
    let coin = Rect::new(
        front.x + front.w * 0.28,
        deck_lip.bottom() + body.h * 0.030,
        front.w * 0.44,
        (body.h * 0.085).max(8.0),
    );
    let jamma = Rect::new(
        front.x + front.w * 0.24,
        coin.bottom() + body.h * 0.015,
        front.w * 0.52,
        (body.h * 0.045).max(4.0),
    );
    let kick = Rect::new(
        body.x,
        body.bottom() - (body.h * 0.065).max(4.0),
        body.w,
        (body.h * 0.065).max(4.0),
    );
    PreviewParts {
        body,
        marquee,
        speaker,
        screen_panel,
        screen: rect.fit(crt_rect(screen_panel)),
        deck,
        deck_lip,
        coin,
        jamma,
        kick,
        panel: deck,
    }
}

/// 柜子的配色。机身、控制台、投币门都由一个基色推出来（几档明暗），
/// 所以换一版风格只要换这张表，不用改绘制代码。
///
/// 默认的 [`CabinetStyle::neon`] 复刻当初的投币厅配色；另外两版是按项目
/// 「Console flat」配色（暖炭黑 / 奶油 / 红）拟的稿。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CabinetStyle {
    /// 机身塑料基色：正面三段与侧板都按它乘明暗系数。
    pub plastic: [f32; 4],
    /// marquee 灯箱的三段（上、中、下）。
    pub marquee: [[f32; 4]; 3],
    /// 灯箱描边。
    pub marquee_rim: [f32; 4],
    /// 灯箱上的细条纹。
    pub stripes: [f32; 4],
    /// 控制台台面；前唇按它压暗，台面高光单独给。
    pub deck: [f32; 4],
    pub deck_edge: [f32; 4],
    /// 投币门的金属色。
    pub metal: [f32; 4],
    /// 摇杆球与按键排。
    pub buttons: [[f32; 4]; 6],
    /// JAMMA 金手指与插槽边。
    pub gold: [f32; 4],
}

fn shade(c: [f32; 4], by: f32) -> [f32; 4] {
    [
        (c[0] * by).clamp(0.0, 1.0),
        (c[1] * by).clamp(0.0, 1.0),
        (c[2] * by).clamp(0.0, 1.0),
        c[3],
    ]
}

impl Default for CabinetStyle {
    fn default() -> Self {
        CabinetStyle::neon()
    }
}

impl CabinetStyle {
    /// 现行配色：玻璃炭黑机身、暖色灯箱、机种色画龙点睛。
    pub fn neon() -> CabinetStyle {
        CabinetStyle {
            plastic: [0.100, 0.110, 0.130, 1.0],
            marquee: [
                [1.00, 0.94, 0.74, 1.0],
                [0.98, 0.80, 0.46, 1.0],
                [0.82, 0.38, 0.34, 1.0],
            ],
            marquee_rim: [1.0, 0.96, 0.85, 0.9],
            stripes: [1.0, 1.0, 1.0, 0.16],
            deck: [0.190, 0.200, 0.240, 1.0],
            deck_edge: [0.42, 0.45, 0.52, 1.0],
            metal: [0.140, 0.150, 0.180, 1.0],
            buttons: [
                [0.88, 0.30, 0.41, 1.0],
                [0.95, 0.72, 0.30, 1.0],
                [0.18, 0.83, 0.69, 1.0],
                [0.31, 0.65, 1.0, 1.0],
                [0.62, 0.45, 0.85, 1.0],
                [0.95, 0.96, 0.98, 1.0],
            ],
            gold: [0.72, 0.58, 0.22, 1.0],
        }
    }

    /// 拟稿 A「炭黑 · 奶油灯箱」：机身就是菜单的 surface 色，灯箱换成奶油
    /// 胶囊，摇杆球和按键只用红 / 奶油 / 灰三色。
    pub fn console() -> CabinetStyle {
        CabinetStyle {
            plastic: [0.149, 0.149, 0.169, 1.0],
            marquee: [
                [0.945, 0.933, 0.906, 1.0],
                [0.886, 0.871, 0.839, 1.0],
                [0.808, 0.792, 0.761, 1.0],
            ],
            marquee_rim: [1.0, 0.99, 0.96, 1.0],
            stripes: [0.0, 0.0, 0.0, 0.07],
            deck: [0.208, 0.208, 0.231, 1.0],
            deck_edge: [0.871, 0.863, 0.839, 1.0],
            metal: [0.231, 0.235, 0.259, 1.0],
            buttons: [
                [0.769, 0.231, 0.196, 1.0],
                [0.871, 0.863, 0.839, 1.0],
                [0.478, 0.478, 0.510, 1.0],
                [0.871, 0.863, 0.839, 1.0],
                [0.769, 0.231, 0.196, 1.0],
                [0.478, 0.478, 0.510, 1.0],
            ],
            gold: [0.667, 0.545, 0.229, 1.0],
        }
    }

    /// 拟稿 B「纸白柜」：奶白色机身，深色玻璃与红强调，像一页纸做的柜子。
    pub fn paper() -> CabinetStyle {
        CabinetStyle {
            plastic: [0.780, 0.761, 0.722, 1.0],
            marquee: [
                [0.980, 0.973, 0.957, 1.0],
                [0.949, 0.933, 0.898, 1.0],
                [0.902, 0.878, 0.831, 1.0],
            ],
            marquee_rim: [1.0, 1.0, 1.0, 1.0],
            stripes: [0.0, 0.0, 0.0, 0.08],
            deck: [0.561, 0.549, 0.522, 1.0],
            deck_edge: [0.949, 0.933, 0.898, 1.0],
            metal: [0.400, 0.396, 0.404, 1.0],
            buttons: [
                [0.769, 0.231, 0.196, 1.0],
                [0.980, 0.973, 0.957, 1.0],
                [0.173, 0.173, 0.188, 1.0],
                [0.980, 0.973, 0.957, 1.0],
                [0.769, 0.231, 0.196, 1.0],
                [0.173, 0.173, 0.188, 1.0],
            ],
            gold: [0.667, 0.545, 0.229, 1.0],
        }
    }
}

/// The attract placeholder on the CRT: a neon skyline, a floor grid and two
/// silhouettes, drawn with rectangles only (the canvas has no other primitive).
fn attract_scene(out: &mut Vec<Draw>, clip: Rect, glass: Rect) {
    if glass.w <= 0.0 || glass.h <= 0.0 {
        return;
    }
    let half = glass.h * 0.55;
    fill_in(
        out,
        clip,
        Rect::new(glass.x, glass.y, glass.w, half),
        [0.05, 0.05, 0.14, 1.0],
    );
    fill_in(
        out,
        clip,
        Rect::new(glass.x, glass.y + half, glass.w, glass.h - half),
        [0.12, 0.05, 0.15, 1.0],
    );
    for i in 0..14u32 {
        let tower_w = (glass.w / 15.0).max(2.0);
        let height = glass.h * (0.16 + ((i * 37) % 50) as f32 / 100.0);
        let x = glass.x + i as f32 * glass.w / 14.0;
        let tower = Rect::new(x, glass.bottom() - height, tower_w, height);
        fill_in(out, clip, tower, [0.09, 0.08, 0.17, 1.0]);
        let mut wy = tower.y + 6.0;
        while wy < tower.bottom() - 6.0 {
            fill_in(
                out,
                clip,
                Rect::new(tower.x + 3.0, wy, (tower_w * 0.45).max(1.0), 2.0),
                [0.55, 0.40, 0.85, 0.45],
            );
            wy += 12.0;
        }
    }
    for line in 0..6u32 {
        let y = glass.y + glass.h * (0.64 + 0.05 * line as f32);
        fill_in(
            out,
            clip,
            Rect::new(glass.x, y, glass.w, 1.0),
            [0.18, 0.83, 0.69, 0.14],
        );
    }
    for (fx, colour) in [
        (glass.x + glass.w * 0.34, [0.88, 0.30, 0.41, 0.85]),
        (glass.x + glass.w * 0.66, [0.31, 0.65, 1.0, 0.85]),
    ] {
        fill_in(
            out,
            clip,
            Rect::new(
                fx - glass.w * 0.045,
                glass.y + glass.h * 0.43,
                glass.w * 0.09,
                glass.h * 0.09,
            ),
            colour,
        );
        fill_in(
            out,
            clip,
            Rect::new(
                fx - glass.w * 0.035,
                glass.y + glass.h * 0.52,
                glass.w * 0.07,
                glass.h * 0.17,
            ),
            colour,
        );
    }
    for line in 0..(glass.h / 3.0) as u32 {
        let y = glass.y + line as f32 * 3.0;
        fill_in(
            out,
            clip,
            Rect::new(glass.x, y, glass.w, 1.0),
            [0.0, 0.0, 0.0, 0.14],
        );
    }
}

/// 一台立式柜的正面：机身 + 侧板 + 灯箱 + 喇叭 + 显像管 + 前伸控制台 +
/// 投币门 + JAMMA 槽 + 踢脚。`detail` 关掉的是 4px 以下会糊成一片的小件。
///
/// 所有颜色都来自 [`Skin::style`]：塑料基色乘几档明暗就是机身/侧板/踢脚，
/// 换一版风格只换配色表。
fn cabinet_shell(out: &mut Vec<Draw>, rect: Rect, skin: &Skin, buttons: u8, detail: bool) {
    if rect.w <= 4.0 || rect.h <= 8.0 {
        return;
    }
    let accent = skin.accent;
    let st = skin.style;
    let kind = skin.kind;
    let glow = skin.glow.clamp(0.0, 1.0);
    let p = preview_parts(rect, kind);
    // 细节按柜宽缩：书架上的小柜子不能画成 2px 的噪声。
    let s = (rect.w / 310.0).clamp(0.45, 1.0);
    let px = move |n: f32| (n * s).max(1.0);

    // --- 机身：两侧深色侧板 + 正面三段明暗
    fill_in(out, rect, p.body, st.plastic);
    let side = (p.body.w * 0.05).max(3.0);
    for x in [p.body.x, p.body.right() - side] {
        fill_in(
            out,
            rect,
            Rect::new(x, p.body.y, side, p.body.h),
            shade(st.plastic, 0.45),
        );
    }
    let front = p.body.inset_each(side, 0.0, side, 0.0);
    for (from, to, by) in [(0.00, 0.45, 1.50), (0.45, 0.75, 1.20), (0.75, 1.00, 1.00)] {
        fill_in(
            out,
            rect,
            Rect::new(front.x, front.y + front.h * from, front.w, front.h * (to - from)),
            shade(st.plastic, by),
        );
    }
    // 包边（T-molding）：Arcade 是亮边 + 内侧机种色；NeoGeo 是红色包边 + 奶油内线。
    if kind == CabinetKind::Neogeo {
        frame_in(out, rect, p.body, px(2.0), [accent[0], accent[1], accent[2], 1.0]);
        frame_in(
            out,
            rect,
            p.body.inset(px(2.0)),
            px(1.0),
            [0.96, 0.94, 0.90, 0.80],
        );
    } else {
        frame_in(out, rect, p.body, px(2.0), shade(st.plastic, 2.6));
        frame_in(
            out,
            rect,
            p.body.inset(px(2.0)),
            px(1.0),
            [accent[0] * 0.55, accent[1] * 0.55, accent[2] * 0.55, 0.55],
        );
    }

    // --- marquee 灯箱：Arcade 三段纸灯箱 + 红条；NeoGeo 整条红灯箱 + 奶油底线。
    fill_in(
        out,
        rect,
        p.marquee.inset(-px(2.0)),
        [accent[0] * 0.5, accent[1] * 0.5, accent[2] * 0.5, 0.30 + 0.35 * glow],
    );
    if kind == CabinetKind::Neogeo {
        fill_in(out, rect, p.marquee, [accent[0], accent[1], accent[2], 1.0]);
        fill_in(
            out,
            rect,
            Rect::new(p.marquee.x, p.marquee.y + p.marquee.h * 0.10, p.marquee.w, p.marquee.h * 0.12),
            [1.0, 1.0, 1.0, 0.10],
        );
        fill_in(
            out,
            rect,
            Rect::new(p.marquee.x, p.marquee.bottom() - px(3.0), p.marquee.w, px(3.0)),
            [0.98, 0.96, 0.92, 1.0],
        );
    } else {
        for (index, (from, to)) in [(0.00, 0.40), (0.40, 0.72), (0.72, 1.00)].iter().enumerate() {
            fill_in(
                out,
                rect,
                Rect::new(
                    p.marquee.x,
                    p.marquee.y + p.marquee.h * from,
                    p.marquee.w,
                    p.marquee.h * (to - from),
                ),
                st.marquee[index],
            );
        }
        fill_in(
            out,
            rect,
            Rect::new(p.marquee.x, p.marquee.bottom() - px(3.0), p.marquee.w, px(3.0)),
            [accent[0], accent[1], accent[2], 1.0],
        );
    }
    frame_in(out, rect, p.marquee, px(1.0), st.marquee_rim);
    for line in 0..3u32 {
        let y = p.marquee.y + p.marquee.h * (0.22 + 0.20 * line as f32);
        fill_in(
            out,
            rect,
            Rect::new(p.marquee.x + px(3.0), y, p.marquee.w - px(6.0), px(1.0)),
            st.stripes,
        );
    }
    if let Some(tex) = skin.marquee {
        tex_in(out, rect, p.marquee.inset(px(3.0)), tex, 1.0);
    }

    // --- 显像管：黑框 + 1px 内框 + 四角螺丝 + 4:3 玻璃
    fill_in(out, rect, p.screen_panel, shade(st.plastic, 0.20));
    frame_in(out, rect, p.screen_panel, px(2.0), shade(st.plastic, 1.50));
    if detail {
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let x = if dx < 0.5 { p.screen_panel.x } else { p.screen_panel.right() };
            let y = if dy < 0.5 { p.screen_panel.y } else { p.screen_panel.bottom() };
            let sx = if dx < 0.5 { x + px(4.0) } else { x - px(6.0) };
            let sy = if dy < 0.5 { y + px(4.0) } else { y - px(6.0) };
            fill_in(
                out,
                rect,
                Rect::new(sx, sy, px(2.0), px(2.0)),
                shade(st.plastic, 3.80),
            );
        }
    }
    fill_in(out, rect, p.screen, [0.012, 0.016, 0.022, 1.0]);
    match skin.crt {
        // 有 attract 图就铺满玻璃（图是 4:3 的，不会被拉变形）。
        Some(tex) => tex_in(out, rect, p.screen, tex, 0.9),
        // 没有就画设计稿里的霓虹画面——标题纹理不能拉进来，会被拉成竖条。
        None => attract_scene(out, rect, p.screen),
    }
    frame_in(out, rect, p.screen, px(1.0), shade(st.plastic, 1.00));
    // NeoGeo 的 MVS 屏幕内圈是红色（Arcade 保持深色边框）。
    if kind == CabinetKind::Neogeo {
        frame_in(
            out,
            rect,
            p.screen.inset(-px(2.0)),
            px(2.0),
            [accent[0], accent[1], accent[2], 0.95],
        );
    }

    // --- 控制台：台面比机身宽（前伸），加一条前唇
    fill_in(out, rect, p.deck, st.deck);
    fill_in(
        out,
        rect,
        Rect::new(p.deck.x, p.deck.y, p.deck.w, px(1.0)),
        st.deck_edge,
    );
    fill_in(
        out,
        rect,
        Rect::new(p.deck.x, p.deck.bottom() - px(1.0), p.deck.w, px(1.0)),
        [accent[0] * 0.8, accent[1] * 0.8, accent[2] * 0.8, 0.9],
    );
    fill_in(out, rect, p.deck_lip, shade(st.deck, 0.45));
    frame_in(out, rect, p.deck_lip, px(1.0), shade(st.deck, 1.15));

    // 摇杆 + 按键：Arcade 单打（1 摇杆 + 6 键 + 2 START），
    // NeoGeo 双打（2 摇杆 + 每组 4 键 + 中间 2 START）。
    let key = (p.deck.h * 0.30).max(4.0);
    let base_w = (p.deck.w * 0.075).max(6.0);
    let stick = |out: &mut Vec<Draw>, at: f32| {
        let sx = p.deck.x + p.deck.w * at;
        fill_in(
            out,
            rect,
            Rect::new(sx - base_w / 2.0, p.deck.y + p.deck.h * 0.55, base_w, (p.deck.h * 0.28).max(1.0)),
            shade(st.deck, 0.28),
        );
        fill_in(
            out,
            rect,
            Rect::new(sx - px(2.0), p.deck.y + p.deck.h * 0.30, px(4.0), p.deck.h * 0.40),
            shade(st.deck, 2.70),
        );
        fill_in(
            out,
            rect,
            Rect::new(sx - px(5.0), p.deck.y + p.deck.h * 0.04, px(10.0), px(10.0)),
            st.buttons[0],
        );
    };
    let button = |out: &mut Vec<Draw>, cx: f32, cy: f32, colour: [f32; 4]| {
        fill_in(out, rect, Rect::new(cx, cy, key, key), colour);
        fill_in(
            out,
            rect,
            Rect::new(cx + key * 0.22, cy + key * 0.20, key * 0.30, key * 0.30),
            [1.0, 1.0, 1.0, 0.35],
        );
    };
    if kind == CabinetKind::Neogeo {
        // MVS 面板：红色前条 + 两组 4 键。
        fill_in(
            out,
            rect,
            Rect::new(p.deck.x, p.deck.bottom() - px(2.0), p.deck.w, px(2.0)),
            [accent[0], accent[1], accent[2], 1.0],
        );
        stick(out, 0.12);
        stick(out, 0.88);
        for (group, origin) in [0.24f32, 0.56].iter().enumerate() {
            for i in 0..4 {
                let cx = p.deck.x + p.deck.w * origin + i as f32 * (p.deck.w * 0.072);
                let cy = p.deck.y + p.deck.h * 0.30;
                button(
                    out,
                    cx,
                    cy,
                    st.buttons[(group + i) % st.buttons.len()],
                );
            }
        }
        // 中间 1P/2P START。
        for (at, colour) in [
            (0.455f32, [0.95, 0.93, 0.88, 1.0]),
            (0.505, [accent[0], accent[1], accent[2], 1.0]),
        ] {
            fill_in(
                out,
                rect,
                Rect::new(p.deck.x + p.deck.w * at, p.deck.y + p.deck.h * 0.62, px(4.0), px(4.0)),
                colour,
            );
        }
    } else {
        stick(out, 0.22);
        let count = buttons.clamp(1, 6) as usize;
        let rows = if count > 3 { 2 } else { 1 };
        let per_row = count.div_ceil(rows);
        for i in 0..count {
            let row = i / per_row;
            let col = i % per_row;
            let cx = p.deck.x + p.deck.w * 0.45 + col as f32 * (p.deck.w * 0.13);
            let cy = p.deck.y + p.deck.h * (0.26 + 0.38 * row as f32);
            button(out, cx, cy, st.buttons[i % st.buttons.len()]);
        }
        // 1P/2P START。
        for (at, colour) in [
            (0.80f32, [0.95, 0.93, 0.88, 1.0]),
            (0.86, [accent[0], accent[1], accent[2], 1.0]),
        ] {
            fill_in(
                out,
                rect,
                Rect::new(p.deck.x + p.deck.w * at, p.deck.y + p.deck.h * 0.56, px(4.0), px(4.0)),
                colour,
            );
        }
    }

    // NeoGeo 的记忆卡槽：面板和投币门之间一小块金属板。
    if kind == CabinetKind::Neogeo {
        let card = Rect::new(
            p.body.centre_x(p.body.w * 0.30),
            p.deck_lip.bottom() + px(2.0),
            p.body.w * 0.30,
            px(7.0),
        );
        fill_in(out, rect, card, shade(st.metal, 1.40));
        frame_in(out, rect, card, px(1.0), shade(st.metal, 2.60));
        fill_in(
            out,
            rect,
            Rect::new(card.x + card.w * 0.18, card.y + card.h * 0.42, card.w * 0.64, px(2.0)),
            [0.02, 0.02, 0.03, 1.0],
        );
    }

    // --- 投币门：门板 + 两条投币口 + 锁 + 散热横纹
    fill_in(out, rect, p.coin, st.metal);
    frame_in(out, rect, p.coin, px(1.0), shade(st.metal, 2.50));
    let hatch = shade(st.metal, 2.0);
    for line in 0..2u32 {
        let y = p.coin.y + p.coin.h * (0.14 + 0.12 * line as f32);
        fill_in(
            out,
            rect,
            Rect::new(p.coin.x + px(2.0), y, p.coin.w - px(4.0), px(1.0)),
            [hatch[0], hatch[1], hatch[2], 0.6],
        );
    }
    for index in 0..2u32 {
        let slot = Rect::new(
            p.coin.x + p.coin.w * (0.14 + 0.30 * index as f32),
            p.coin.y + p.coin.h * 0.42,
            (p.coin.w * 0.10).max(2.0),
            (p.coin.h * 0.46).max(2.0),
        );
        fill_in(out, rect, slot, [0.02, 0.02, 0.03, 1.0]);
        fill_in(
            out,
            rect,
            Rect::new(slot.x + px(1.0), slot.y + slot.h * 0.18, (slot.w - px(2.0)).max(1.0), px(2.0)),
            [accent[0], accent[1], accent[2], 0.85],
        );
    }
    fill_in(
        out,
        rect,
        Rect::new(
            p.coin.right() - px(9.0),
            p.coin.y + p.coin.h * 0.42,
            px(4.0),
            px(4.0),
        ),
        shade(st.metal, 4.00),
    );

    // --- JAMMA 插槽：深口 + 金手指
    fill_in(out, rect, p.jamma, [0.03, 0.03, 0.04, 1.0]);
    frame_in(out, rect, p.jamma, px(1.0), st.gold);
    let fingers = if detail { 9 } else { 5 };
    let pitch = p.jamma.w / (fingers as f32 + 1.0);
    for i in 1..=fingers {
        let x = p.jamma.x + pitch * i as f32;
        fill_in(
            out,
            rect,
            Rect::new(x, p.jamma.y + px(2.0), (pitch * 0.45).max(1.0), (p.jamma.h - px(4.0)).max(1.0)),
            [st.gold[0], st.gold[1], st.gold[2], 0.9],
        );
    }

    // --- 踢脚板
    fill_in(out, rect, p.kick, shade(st.plastic, 0.60));
    fill_in(
        out,
        rect,
        Rect::new(p.kick.x, p.kick.y, p.kick.w, px(1.0)),
        shade(st.plastic, 2.0),
    );
}

/// 主界面左侧的柜内预览：整台柜子 + marquee 标题 + 屏幕下的几何文案。
///
/// `buttons` 是按键数：Arcade 6 键两排 3+3，NeoGeo 4 键一排。
pub fn draw_cabinet_preview(
    out: &mut Vec<Draw>,
    rect: Rect,
    skin: &Skin,
    buttons: u8,
    title: Option<TexId>,
    geometry: Option<TexId>,
) {
    let skin = Skin {
        marquee: skin.marquee.or(title),
        ..*skin
    };
    cabinet_shell(out, rect, &skin, buttons, true);
    if let Some(tex) = geometry {
        let p = preview_parts(rect, skin.kind);
        let line = Rect::new(p.screen.x, p.screen_panel.bottom() + 2.0, p.screen.w, 11.0);
        tex_in(out, rect, line, tex, 0.8);
    }
}

/// The arcade cabinet's CRT attract picture: the game's own cover, fitted into
/// a 4:3 glass (letterboxed, never stretched) over the dark CRT ground and
/// finished with soft scanlines.  `None` when there is no artwork, so the caller
/// keeps the generated neon placeholder.
pub fn crt_face(cover: Option<&std::path::Path>, w: u32, h: u32) -> Option<crate::cart::CartFace> {
    let path = cover?;
    let (w, h) = (w.max(16), h.max(12));
    // 封面填满整块玻璃：裁掉透明边距后按 5:4 拉伸，上下/左右都不留黑边。
    let art = crate::art::stretch_trimmed(path, w, h)?;
    Some(crate::cart::CartFace {
        rgba: crt_ground(&art, w, h),
        w,
        h,
    })
}

/// 把一帧视频拉伸进 `w x h` 的 CRT 玻璃：不留黑边，和封面一样铺满。
pub fn crt_video_frame(src: &[u8], sw: u32, sh: u32, w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.max(16), h.max(12));
    let art = crate::art::stretch_rgba(src, sw, sh, w, h);
    crt_ground(&art, w, h)
}

/// 没有封面也没有视频时的 CRT 画面：一张**标题卡**，不是霓虹占位。
///
/// 之前这块玻璃在没有封面时画的是设计稿的霓虹城市（紫底 + 两个彩色小人），
/// 它和整个 Console Flat 调色板不是一套，插板后停在 attract 上显得像占位图。
/// 这里改成机台自己的待机画面：深底 + 顶部一条 accent 光带 + 居中标题 +
/// 一行 `系统 · 年份`，压上扫描线——和网格里那张「NO COVER」卡是同一套语气，
/// 但读起来是"这台机台正在等着投币"，而不是"贴了张海报"。
pub fn crt_idle_face(title: &str, meta: Option<&str>, w: u32, h: u32) -> crate::cart::CartFace {
    let (lw, lh) = (w.max(32), h.max(24));
    let mut rgba = vec![0u8; (lw * lh * 4) as usize];
    // 竖向渐变：上深蓝灰、下近黑（显像管没信号时的底色）。
    let top = [0x11u8, 0x14, 0x1c];
    let bottom = [0x05u8, 0x06, 0x09];
    for y in 0..lh {
        let t = y as f32 / lh as f32;
        for x in 0..lw {
            let at = ((y * lw + x) * 4) as usize;
            for c in 0..3 {
                rgba[at + c] = (top[c] as f32 * (1.0 - t) + bottom[c] as f32 * t) as u8;
            }
            rgba[at + 3] = 255;
        }
    }
    // 顶部 2px 的 accent 光带，和网格卡面同一套边。
    let accent = crate::switch_style::accent();
    for y in 0..2u32 {
        for x in 0..lw {
            let at = ((y * lw + x) * 4) as usize;
            rgba[at..at + 3].copy_from_slice(&accent);
        }
    }
    let Some(font) = crate::text::label_font() else {
        return crate::cart::CartFace { rgba, w: lw, h: lh };
    };
    let cream = [0xf2, 0xf0, 0xea];
    let muted = [0x9a, 0x9c, 0xa6];
    // 标题：最多三行，按玻璃宽度折行，整块压在玻璃上方 1/3——下半留给
    // INSERT COIN / CREDIT 那几行 OSD（它们自带 45% 黑底，压在字上会打架）。
    let title_layout = crate::text::fit_box(
        font,
        title,
        lw as f32 * 0.84,
        lh as f32 * 0.50,
        3,
        24.0,
        14.0,
    );
    let line_h = crate::text::line_height(title_layout.px);
    let block_h = line_h * title_layout.lines.len() as f32;
    let title_top = ((lh as f32 * 0.30) - block_h * 0.5).max(lh as f32 * 0.12);
    paint_lines(&mut rgba, lw, lh, &title_layout, cream, title_top);
    // 标题下的一条细 accent 线。
    let rule_w = (lw as f32 * 0.24).max(24.0);
    let rule_y = (title_top + block_h + 10.0).min(lh as f32 - 30.0);
    for y in 0..2u32 {
        let py = rule_y.round() as u32 + y;
        if py >= lh {
            break;
        }
        for x in 0..rule_w.round() as u32 {
            let px = ((lw as f32 - rule_w) * 0.5).round() as u32 + x;
            if px >= lw {
                continue;
            }
            let at = ((py * lw + px) * 4) as usize;
            rgba[at..at + 3].copy_from_slice(&accent);
        }
    }
    // 系统 · 年份（灰色小字），贴着底边上方一行。
    if let Some(meta) = meta.filter(|text| !text.trim().is_empty()) {
        let meta_layout = crate::text::fit(font, meta, lw as f32 * 0.80, 1, 14.0, 10.0);
        let meta_top = (rule_y + 14.0).min(lh as f32 - 20.0);
        paint_lines(&mut rgba, lw, lh, &meta_layout, muted, meta_top);
    }
    // 扫描线：每三行压一档，和封面/视频走的 `crt_ground` 一致。
    for y in (0..lh).step_by(3) {
        for x in 0..lw {
            let at = ((y * lw + x) * 4) as usize;
            for c in 0..3 {
                rgba[at + c] = (rgba[at + c] as f32 * 0.86) as u8;
            }
        }
    }
    crate::cart::CartFace { rgba, w: lw, h: lh }
}

/// 把一行行文字居中画进 RGBA 面片，`top` 是第一行的顶边。
fn paint_lines(
    dst: &mut [u8],
    dw: u32,
    dh: u32,
    layout: &crate::text::Layout,
    colour: [u8; 3],
    top: f32,
) {
    let Some(font) = crate::text::label_font() else {
        return;
    };
    let Some(vm) = font.horizontal_line_metrics(layout.px) else {
        return;
    };
    let mut baseline = top + vm.ascent;
    for line in &layout.lines {
        let width = crate::text::line_width(font, line, layout.px, layout.tracking);
        let mut pen = ((dw as f32 - width) * 0.5).max(0.0);
        for ch in line.chars() {
            let (m, cov) = font.rasterize(ch, layout.px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - (m.height as f32 + m.ymin as f32)).round() as i32;
            for y in 0..m.height as i32 {
                for x in 0..m.width as i32 {
                    let alpha = cov[(y * m.width as i32 + x) as usize];
                    if alpha == 0 {
                        continue;
                    }
                    let px = gx + x;
                    let py = gy + y;
                    if px < 0 || py < 0 || px as u32 >= dw || py as u32 >= dh {
                        continue;
                    }
                    let at = ((py as u32 * dw + px as u32) * 4) as usize;
                    let a = alpha as u32;
                    let inv = 255 - a;
                    for c in 0..3 {
                        dst[at + c] =
                            ((colour[c] as u32 * a + dst[at + c] as u32 * inv + 127) / 255) as u8;
                    }
                    dst[at + 3] = 255;
                }
            }
            pen += m.advance_width + layout.tracking;
        }
        baseline += vm.new_line_size;
    }
}

/// CRT 玻璃底色 + 扫描线：`art` 是已经 contain 好的 `w x h` RGBA（留白处透明）。
fn crt_ground(art: &[u8], w: u32, h: u32) -> Vec<u8> {
    // CRT ground: the glass colour the cabinet uses, so the letterbox margins
    // read as the tube rather than as a white border.
    let glass = [0x06u8, 0x07, 0x09];
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for (dst, src) in rgba.chunks_exact_mut(4).zip(art.chunks_exact(4)) {
        let a = src[3] as f32 / 255.0;
        for channel in 0..3 {
            dst[channel] = (src[channel] as f32 * a + glass[channel] as f32 * (1.0 - a)) as u8;
        }
        dst[3] = 255;
    }
    // Scanlines every third row, as on the cabinet's own placeholder.
    for y in (0..h).step_by(3) {
        for x in 0..w {
            let at = ((y * w + x) * 4) as usize;
            for channel in 0..3 {
                rgba[at + channel] = (rgba[at + channel] as f32 * 0.86) as u8;
            }
        }
    }
    rgba
}

/// 投币门的几个小特效贴图（金币 / 火花环）。
///
/// 前端只画 `Draw::Rect` + `Draw::Tex`，所以圆和光环都得先烘成贴图：这里用
/// 距离场逐像素算，边缘自带抗锯齿，缩放时也不会出现台阶。
fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 * (1.0 - t) + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * (1.0 - t) + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * (1.0 - t) + b[2] as f32 * t).round() as u8,
    ]
}

/// 金币：外缘暗环 → 本体 → 内压印圈 → 左上高光 → 中线缺口。
///
/// 贴图是正圆；下落时前端只改宽高（横向挤压）来表现翻转，所以这里不用管角度。
pub fn coin_token(w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.max(4), h.max(4));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let rim = [0x6c, 0x52, 0x1e];
    let body = [0xd4, 0xac, 0x46];
    let face = [0xe8, 0xc0, 0x5c];
    let dark = [0x8e, 0x6c, 0x28];
    let sheen = [0xff, 0xf2, 0xcc];
    for y in 0..h {
        let ny = (y as f32 + 0.5) / h as f32 * 2.0 - 1.0;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
            let d = (nx * nx + ny * ny).sqrt();
            let mut colour = rim;
            if d < 0.87 {
                colour = body;
            }
            if d < 0.72 {
                colour = face;
            }
            // 内压印圈
            let ring = (d - 0.46).abs();
            if ring < 0.07 {
                colour = mix_rgb(colour, dark, (1.0 - ring / 0.07) * 0.85);
            }
            // 左上高光
            let hd = ((nx + 0.30).powi(2) + (ny + 0.34).powi(2)).sqrt();
            if hd < 0.34 {
                let t = 1.0 - hd / 0.34;
                colour = mix_rgb(colour, sheen, t * t * 0.82);
            }
            // 中线缺口（投币孔的感觉）
            if nx.abs().max(ny.abs()) < 0.11 {
                colour = mix_rgb(colour, dark, 0.85);
            }
            let alpha = if d >= 1.0 {
                0.0
            } else if d > 0.93 {
                (1.0 - d) / 0.07
            } else {
                1.0
            };
            let at = ((y * w + x) * 4) as usize;
            rgba[at] = colour[0];
            rgba[at + 1] = colour[1];
            rgba[at + 2] = colour[2];
            rgba[at + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    rgba
}

/// 光环的可见半径（相对贴图半宽）：前端按 `size = 2 * r / COIN_RING_RADIUS`
/// 换算贴图尺寸，就能让亮环正好落在半径 `r` 上。
pub const COIN_RING_RADIUS: f32 = 0.86;

/// 入槽火花环：一圈软边金色光环 + 一点内辉光。前端放大 + 降 alpha 就是扩散。
pub fn coin_ring(w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.max(4), h.max(4));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let colour = [0xff, 0xe4, 0x9c];
    for y in 0..h {
        let ny = (y as f32 + 0.5) / h as f32 * 2.0 - 1.0;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
            let d = (nx * nx + ny * ny).sqrt();
            let ring = (-(((d - COIN_RING_RADIUS) / 0.13).powi(2))).exp();
            let inner = (-((d / 0.55).powi(2))).exp() * 0.18;
            let alpha = (ring + inner).clamp(0.0, 1.0);
            let at = ((y * w + x) * 4) as usize;
            rgba[at] = colour[0];
            rgba[at + 1] = colour[1];
            rgba[at + 2] = colour[2];
            rgba[at + 3] = (alpha * 255.0).round() as u8;
        }
    }
    rgba
}

/// 没有封面图的街机板：烘一张「默认封面」——深色底 + 机种色描边 + JAMMA PCB
/// 剪影（两颗芯片、丝印标签、金手指）。和 CRT 的 attract 占位同一套画法，
/// 只是烘成 95×95 的贴图，页内所有没有封面的卡带共用一张。
pub fn default_cover(w: u32, h: u32, base: [u8; 3], on_dark: [u8; 3]) -> Vec<u8> {
    let (w, h) = (w.max(8), h.max(8));
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    // 竖向渐变底：上浅下深，和网格卡面的深灰拉开一点点层次。
    for y in 0..h {
        let t = y as f32 / h as f32;
        let top = [0x17, 0x1a, 0x21];
        let bottom = [0x0c, 0x0e, 0x12];
        for x in 0..w {
            let at = ((y * w + x) * 4) as usize;
            for c in 0..3 {
                let v = top[c] as f32 * (1.0 - t) + bottom[c] as f32 * t;
                rgba[at + c] = v as u8;
            }
            rgba[at + 3] = 255;
        }
    }
    let sx = w as f32 / 95.0;
    let sy = h as f32 / 95.0;
    let mut put = |x: f32, y: f32, cw: f32, ch: f32, colour: [f32; 4]| {
        let x0 = (x * sx).round().max(0.0) as i64;
        let y0 = (y * sy).round().max(0.0) as i64;
        let x1 = ((x + cw) * sx).round().min(w as f32) as i64;
        let y1 = ((y + ch) * sy).round().min(h as f32) as i64;
        for py in y0.max(0)..y1.max(0) {
            for px in x0.max(0)..x1.max(0) {
                let at = ((py as u32 * w + px as u32) * 4) as usize;
                let a = colour[3];
                for c in 0..3 {
                    let src = colour[c] * 255.0;
                    let dst = rgba[at + c] as f32;
                    rgba[at + c] = (dst * (1.0 - a) + src * a).clamp(0.0, 255.0) as u8;
                }
            }
        }
    };
    let tint = |mix: f32| {
        [
            base[0] as f32 / 255.0 * mix,
            base[1] as f32 / 255.0 * mix,
            base[2] as f32 / 255.0 * mix,
        ]
    };
    let bright = [
        on_dark[0] as f32 / 255.0,
        on_dark[1] as f32 / 255.0,
        on_dark[2] as f32 / 255.0,
    ];
    // 顶部机种色光带 + 一圈细描边。
    put(0.0, 0.0, 95.0, 2.0, [tint(0.55)[0], tint(0.55)[1], tint(0.55)[2], 1.0]);
    put(0.0, 94.0, 95.0, 1.0, [tint(0.35)[0], tint(0.35)[1], tint(0.35)[2], 1.0]);
    // PCB 板身 + 板边。
    let [board0, board1, board2] = tint(0.26);
    put(9.0, 22.0, 77.0, 54.0, [board0, board1, board2, 1.0]);
    put(9.0, 22.0, 77.0, 1.0, [bright[0], bright[1], bright[2], 0.55]);
    put(9.0, 75.0, 77.0, 1.0, [bright[0], bright[1], bright[2], 0.45]);
    // 走线。
    for line in 0..3 {
        let y = 28.0 + line as f32 * 3.0;
        let [r, g, b] = tint(0.45);
        put(14.0, y, 26.0, 1.0, [r, g, b, 0.8]);
    }
    // 两颗芯片 + 芯片脚（金手指色的小竖线）。
    for chip in 0..2 {
        let cx = 17.0 + chip as f32 * 38.0;
        put(cx, 30.0, 24.0, 15.0, [0.035, 0.042, 0.052, 1.0]);
        for pin in 0..5 {
            let px = cx + 2.0 + pin as f32 * 4.5;
            put(px, 28.0, 1.0, 2.0, [0.55, 0.45, 0.22, 0.9]);
            put(px, 45.0, 1.0, 2.0, [0.55, 0.45, 0.22, 0.9]);
        }
    }
    // 丝印标签：奶油底 + 两行"字"。
    put(20.0, 51.0, 55.0, 11.0, [0.84, 0.83, 0.80, 1.0]);
    put(20.0, 51.0, 55.0, 1.0, [0.25, 0.24, 0.22, 0.8]);
    put(20.0, 61.0, 55.0, 1.0, [0.25, 0.24, 0.22, 0.8]);
    put(24.0, 54.0, 30.0, 1.0, [0.22, 0.22, 0.22, 0.85]);
    put(24.0, 57.0, 21.0, 1.0, [0.30, 0.30, 0.30, 0.8]);
    // 金手指：一条铜色带 + 深色分隔。
    put(14.0, 66.0, 67.0, 5.0, [0.60, 0.50, 0.26, 1.0]);
    for gap in 0..9 {
        put(16.0 + gap as f32 * 7.4, 66.0, 1.0, 5.0, [0.09, 0.09, 0.10, 1.0]);
    }
    // 过孔 + 板角高光。
    for (x, y) in [(12.0, 25.0), (83.0, 25.0), (12.0, 72.0), (83.0, 72.0)] {
        put(x, y, 2.0, 2.0, [bright[0], bright[1], bright[2], 0.9]);
    }
    // 扫描线：每三行压暗一点，和 CRT 的质感一致。
    for y in (0..h).step_by(3) {
        for x in 0..w {
            let at = ((y * w + x) * 4) as usize;
            for c in 0..3 {
                rgba[at + c] = (rgba[at + c] as f32 * 0.90) as u8;
            }
        }
    }
    rgba
}

/// 一块 JAMMA PCB：板身 + 顶部系统色条 + 金手指 + 两颗芯片 + 丝印框。
/// 卡槽口高度（信息卡顶部）。
pub const SLOT_MOUTH_H: f32 = 20.0;

/// 卡带落定后露在槽口外的顶边高度。
pub const SEAT_LIP: f32 = 13.0;

/// 插槽卡的槽口指示灯。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotLed {
    /// 空槽。
    Empty,
    /// 卡带正在落槽。
    Busy,
    /// 卡带已咬合。
    Seated,
}

/// 把信息卡画成 JAMMA 插槽卡：卡面、槽口、导轨、锁扣、LED 与左侧 accent 条。
/// 返回槽口矩形，供上层把丝印/咬合条放进去。
pub fn draw_slot_card(
    out: &mut Vec<Draw>,
    rect: Rect,
    led: SlotLed,
    accent: [f32; 4],
    surface: [f32; 4],
    border: [f32; 4],
) -> Rect {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return rect;
    }
    fill_in(out, rect, rect, surface);
    frame_in(out, rect, rect, 1.0, border);
    let mouth = Rect::new(rect.x + 8.0, rect.y, (rect.w - 16.0).max(1.0), SLOT_MOUTH_H);
    fill_in(out, rect, mouth, [0.015, 0.015, 0.02, 1.0]);
    // 槽口上沿一圈高光、下沿一条内阴影。
    fill_in(out, rect, Rect::new(mouth.x, mouth.y, mouth.w, 1.0), [0.34, 0.35, 0.38, 0.9]);
    fill_in(
        out,
        rect,
        Rect::new(mouth.x, mouth.bottom() - 1.0, mouth.w, 1.0),
        [0.0, 0.0, 0.0, 0.9],
    );
    // 左右金属导轨。
    for x in [mouth.x, mouth.right() - 8.0] {
        fill_in(out, rect, Rect::new(x, mouth.y, 8.0, mouth.h), [0.33, 0.35, 0.38, 1.0]);
        fill_in(
            out,
            rect,
            Rect::new(x + 1.0, mouth.y + 1.0, 6.0, 1.0),
            [0.47, 0.49, 0.52, 1.0],
        );
    }
    // 右侧锁扣。
    fill_in(
        out,
        rect,
        Rect::new(mouth.right() - 28.0, mouth.y + 3.0, 10.0, 7.0),
        [0.38, 0.40, 0.43, 1.0],
    );
    // LED：灰=空 / 琥珀=落槽中 / 绿=咬合。外圈用低透明描边当辉光。
    let (glow, core) = match led {
        SlotLed::Empty => ([0.22, 0.22, 0.24, 0.6], [0.28, 0.28, 0.30, 1.0]),
        SlotLed::Busy => ([0.55, 0.36, 0.10, 0.5], [0.88, 0.64, 0.23, 1.0]),
        SlotLed::Seated => ([0.18, 0.50, 0.28, 0.5], [0.35, 0.85, 0.53, 1.0]),
    };
    fill_in(
        out,
        rect,
        Rect::new(mouth.right() - 18.0, mouth.y + 3.0, 8.0, 8.0),
        glow,
    );
    fill_in(
        out,
        rect,
        Rect::new(mouth.right() - 16.0, mouth.y + 5.0, 4.0, 4.0),
        core,
    );
    // 左侧 accent 条：槽口以下，内容区旁边。
    fill_in(
        out,
        rect,
        Rect::new(rect.x, rect.y + mouth.h + 8.0, 3.0, (rect.h - mouth.h - 16.0).max(1.0)),
        accent,
    );
    mouth
}

/// 封面网格的一页：`cols` 列 × `rows` 行（行高固定，最后一页不满也按同样大小排）。
pub fn grid_rects(
    area: Rect,
    window: Range<usize>,
    len: usize,
    cols: usize,
    rows: usize,
) -> Vec<(usize, Rect)> {
    if len == 0 || area.w <= 0.0 || area.h <= 0.0 || cols == 0 {
        return Vec::new();
    }
    let start = window.start.min(len);
    let end = window.end.min(len);
    let count = end.saturating_sub(start);
    if count == 0 {
        return Vec::new();
    }
    let rows = rows.max(1);
    let gap = 6.0;
    let card_w = ((area.w - gap * (cols as f32 - 1.0)) / cols as f32).max(1.0);
    let card_h = ((area.h - gap * (rows as f32 - 1.0)) / rows as f32).max(1.0);
    (0..count)
        .map(|slot| {
            let col = slot % cols;
            let row = slot / cols;
            let x = area.x + col as f32 * (card_w + gap);
            let y = area.y + row as f32 * (card_h + gap);
            (start + slot, Rect::new(x, y, card_w, card_h))
        })
        .collect()
}

/// 封面网格里的一张卡：封面 + 底部标题条 + 金手指边；选中时 accent 外框。
pub fn draw_grid_card(
    out: &mut Vec<Draw>,
    rect: Rect,
    cover: Option<TexId>,
    title: Option<TexId>,
    selected: bool,
    accent: [f32; 4],
    surface: [f32; 4],
    border: [f32; 4],
) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let body = if selected { rect.inset(1.0) } else { rect };
    fill_in(out, rect, body, surface);
    let fingers_h = 3.0;
    let title_h = (rect.h * 0.11).clamp(8.0, 12.0);
    let cover_h = (rect.h - title_h - fingers_h).max(1.0);
    let cover_rect = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, cover_h);
    match cover {
        Some(tex) => tex_in(out, rect, cover_rect, tex, 1.0),
        None => fill_in(out, rect, cover_rect, [0.10, 0.11, 0.13, 1.0]),
    }
    let title_rect = Rect::new(rect.x + 1.0, rect.y + cover_h, rect.w - 2.0, title_h);
    fill_in(
        out,
        rect,
        title_rect,
        if selected {
            [0.05, 0.055, 0.07, 1.0]
        } else {
            [0.09, 0.095, 0.11, 1.0]
        },
    );
    if let Some(tex) = title {
        tex_in(out, rect, title_rect.inset_each(2.0, 0.0, 2.0, 0.0), tex, 1.0);
    }
    // 卡带底边的金手指：落槽时这一条先进入槽口。
    fill_in(
        out,
        rect,
        Rect::new(rect.x + 1.0, rect.bottom() - fingers_h, (rect.w - 2.0).max(1.0), fingers_h),
        [0.60, 0.50, 0.26, 1.0],
    );
    // 描边画在封面**之后**，才不会被封面盖掉；选中的卡片是"外粗内细"的双线 +
    // 四角白刻度，和未选中的 1px 暗框一眼就能分开。
    if selected {
        frame_in(out, rect, rect, 2.0, accent);
        frame_in(out, rect, rect.inset(2.0), 1.0, [1.0, 1.0, 1.0, 0.85]);
        for (x, y) in [
            (rect.x, rect.y),
            (rect.right() - 7.0, rect.y),
            (rect.x, rect.bottom() - 2.0),
            (rect.right() - 7.0, rect.bottom() - 2.0),
        ] {
            fill_in(out, rect, Rect::new(x, y, 7.0, 2.0), [1.0, 1.0, 1.0, 0.95]);
        }
    } else {
        frame_in(out, rect, body, 1.0, border);
    }
}

/// 咬合条：槽口外露出的卡带顶边（PCB 条 + 奶油标签 + 金手指反光线）。
pub fn draw_seated_cart(out: &mut Vec<Draw>, seat: Rect, label: Option<TexId>) {
    if seat.w <= 0.0 || seat.h <= 0.0 {
        return;
    }
    fill_in(out, seat, seat, [0.078, 0.090, 0.082, 1.0]);
    frame_in(out, seat, seat, 1.0, [0.42, 0.43, 0.40, 1.0]);
    // 槽口里金手指的反光线（卡带底沿）。
    fill_in(
        out,
        seat,
        Rect::new(seat.x + 1.0, seat.bottom() - 4.0, (seat.w - 2.0).max(1.0), 2.0),
        [0.60, 0.50, 0.26, 1.0],
    );
    if let Some(tex) = label {
        let tab = Rect::new(
            seat.x + seat.w * 0.15,
            seat.y + 1.0,
            (seat.w * 0.70).max(1.0),
            (seat.h - 3.0).max(1.0),
        );
        fill_in(out, seat, tab, [0.871, 0.863, 0.839, 1.0]);
        frame_in(out, seat, tab, 1.0, [0.30, 0.29, 0.27, 1.0]);
        tex_in(out, seat, tab.inset_each(2.0, 0.0, 2.0, 0.0), tex, 1.0);
    }
}

/// 架位上的空槽：卡带被插进机器后，这一格**不能变成一个黑洞**。
///
/// 它是"卡不在架上"，不是"格子坏了"：所以底板和卡面同色系（`surface` 压暗一档）、
/// 内圈一条暗描边、底部留一条金手指反光和五个插槽触点，标题压暗留在原位；选中时
/// 仍然画和卡面同一套的"外粗内细 + 四角刻度"红框，位置一眼能对上。
pub fn draw_empty_slot(
    out: &mut Vec<Draw>,
    rect: Rect,
    title: Option<TexId>,
    selected: bool,
    accent: [f32; 4],
    surface: [f32; 4],
    border: [f32; 4],
) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let fingers_h = 3.0;
    let title_h = (rect.h * 0.11).clamp(8.0, 12.0);
    // 底板和普通卡面**同色**：这一格还在架上，只是里面空了。
    fill_in(out, rect, rect, surface);
    // 内凹的槽口：比卡面暗一档，四周留出一圈卡框，读作"框里是个槽"而不是"框是黑的"。
    let socket = Rect::new(
        rect.x + 4.0,
        rect.y + 4.0,
        (rect.w - 8.0).max(1.0),
        (rect.h - title_h - fingers_h - 8.0).max(1.0),
    );
    fill_in(
        out,
        rect,
        socket,
        [surface[0] * 0.42, surface[1] * 0.42, surface[2] * 0.42, 1.0],
    );
    frame_in(
        out,
        rect,
        socket,
        1.0,
        [border[0] * 0.7, border[1] * 0.7, border[2] * 0.7, 0.9],
    );
    // 槽口里的五个触点（空插槽的针脚位）。
    for index in 0..5 {
        fill_in(
            out,
            rect,
            Rect::new(
                socket.x + socket.w * (0.10 + 0.19 * index as f32),
                socket.bottom() - 12.0,
                (rect.w * 0.06).max(1.0),
                7.0,
            ),
            [border[0] * 0.55, border[1] * 0.55, border[2] * 0.55, 0.9],
        );
    }
    // 槽口下沿的金手指反光。
    fill_in(
        out,
        rect,
        Rect::new(
            rect.x + 1.0,
            rect.bottom() - fingers_h,
            (rect.w - 2.0).max(1.0),
            fingers_h,
        ),
        [0.42, 0.36, 0.20, 0.9],
    );
    // 标题条：位置和普通卡面一致，字压到 45% 透明度——读得出是哪块板，又不抢眼。
    let title_rect = Rect::new(
        rect.x + 1.0,
        rect.bottom() - title_h - fingers_h,
        rect.w - 2.0,
        title_h,
    );
    fill_in(
        out,
        rect,
        title_rect,
        [surface[0] * 1.35, surface[1] * 1.35, surface[2] * 1.35, 1.0],
    );
    if let Some(tex) = title {
        tex_in(out, rect, title_rect.inset_each(2.0, 0.0, 2.0, 0.0), tex, 0.45);
    }
    // 选中：和 `draw_grid_card` 同一套双线 + 四角刻度。
    if selected {
        frame_in(out, rect, rect, 2.0, accent);
        frame_in(out, rect, rect.inset(2.0), 1.0, [1.0, 1.0, 1.0, 0.45]);
        for (x, y) in [
            (rect.x, rect.y),
            (rect.right() - 7.0, rect.y),
            (rect.x, rect.bottom() - 2.0),
            (rect.right() - 7.0, rect.bottom() - 2.0),
        ] {
            fill_in(out, rect, Rect::new(x, y, 7.0, 2.0), [1.0, 1.0, 1.0, 0.70]);
        }
    } else {
        frame_in(out, rect, rect, 1.0, border);
    }
}

pub fn draw_pcb(
    out: &mut Vec<Draw>,
    rect: Rect,
    selected: bool,
    accent: [f32; 4],
    title: Option<TexId>,
    name: Option<TexId>,
    meta: Option<TexId>,
) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let board = if selected { rect.inset(1.0) } else { rect };

    // 选中：外框 2px accent + 一层低透明底光（都在 rect 内）。
    if selected {
        fill_in(
            out,
            rect,
            board,
            [accent[0] * 0.10, accent[1] * 0.10, accent[2] * 0.10, 0.6],
        );
        frame_in(out, rect, board, 2.0, accent);
    } else {
        fill_in(out, rect, board, [0.130, 0.135, 0.155, 1.0]);
        frame_in(out, rect, board, 1.0, [0.28, 0.29, 0.33, 1.0]);
    }

    // 板身（深绿黑）+ 丝印白框。
    let pcb = board.inset_each(6.0, 8.0, 6.0, 10.0);
    fill_in(out, rect, pcb, [0.078, 0.090, 0.082, 1.0]);
    frame_in(out, rect, pcb, 1.0, [0.80, 0.80, 0.76, 0.30]);

    // 顶部系统色条：只有选中块用强调色，其余走灰，免得三块都像被选中。
    let bar = Rect::new(pcb.x, pcb.y, pcb.w, 4.0);
    fill_in(
        out,
        rect,
        bar,
        if selected {
            [accent[0], accent[1], accent[2], 0.95]
        } else {
            [0.38, 0.39, 0.43, 0.9]
        },
    );

    // 两颗芯片 + 引脚。
    let chip_w = (pcb.w * 0.42).max(6.0);
    let chip_h = (pcb.h * 0.18).max(4.0);
    for (index, x_ratio) in [0.10f32, 0.46].iter().enumerate() {
        let chip = Rect::new(
            pcb.x + pcb.w * x_ratio,
            pcb.y + pcb.h * (0.24 + 0.26 * index as f32),
            chip_w,
            chip_h,
        );
        fill_in(out, rect, chip, [0.020, 0.020, 0.025, 1.0]);
        for pin in 0..4 {
            let pins = Rect::new(
                chip.x + chip.w * (0.12 + 0.22 * pin as f32),
                chip.y + chip.h,
                (chip.w * 0.06).max(1.0),
                (chip.h * 0.18).max(1.0),
            );
            fill_in(out, rect, pins, [0.30, 0.31, 0.33, 1.0]);
        }
    }

    // 金手指：底部等距竖条。
    let finger_h = (pcb.h * 0.16).max(4.0);
    let finger_y = pcb.bottom() - finger_h;
    for index in 0..10 {
        let finger = Rect::new(
            pcb.x + pcb.w * (0.06 + 0.088 * index as f32),
            finger_y,
            (pcb.w * 0.05).max(1.0),
            finger_h,
        );
        fill_in(out, rect, finger, [0.60, 0.50, 0.26, 1.0]);
    }

    // 贴纸：选中块是奶油底深字（大一号）；其余块是灰底暗字（小一号），
    // 这样架子上三块各是谁一眼就能认出来。
    if let Some(tex) = title.filter(|_| selected).or(name) {
        let lit = selected;
        let height = if lit {
            (pcb.h * 0.24).max(12.0)
        } else {
            (pcb.h * 0.18).max(10.0)
        };
        let label = Rect::new(
            pcb.x + pcb.w * 0.06,
            pcb.y + pcb.h * 0.56,
            pcb.w * 0.88,
            height,
        );
        let (fill, edge) = if lit {
            ([0.871, 0.863, 0.839, 1.0], [0.30, 0.29, 0.27, 1.0])
        } else {
            ([0.243, 0.243, 0.271, 1.0], [0.353, 0.361, 0.384, 1.0])
        };
        fill_in(out, rect, label, fill);
        frame_in(out, rect, label, 1.0, edge);
        let inner = label.inset_each(3.0, 1.0, 3.0, 1.0);
        tex_in(out, rect, inner, tex, if lit { 1.0 } else { 0.95 });
    }
    if let Some(tex) = meta {
        let area = Rect::new(
            pcb.x + 4.0,
            pcb.y + pcb.h * 0.72,
            pcb.w - 8.0,
            (pcb.h * 0.10).max(6.0),
        );
        tex_in(out, rect, area, tex, 0.8);
    }

    // 选中：底部一条 accent 条（"这块被选中"）。
    if selected {
        let strip = Rect::new(board.x + 4.0, board.bottom() - 6.0, board.w - 8.0, 4.0);
        fill_in(out, rect, strip, [accent[0], accent[1], accent[2], 1.0]);
    }
}

/// 把"可见窗口 → 若干块 PCB"这一步收进来。
///
/// 之前这段在 `draw_arcade` 里，测试只能读代码；挪到这里之后，"窗口里有几块就
/// 画几块、只有选中那块带 accent 外框"是可数的（QA 直接数 `Draw` 指令流）。
///
/// `titles` 按**窗口内槽位**给：`titles[slot]` 是那一格要贴的标题纹理，缺省为
/// `None`（非选中块不贴标题）。`index` 是当前选中板的**列表下标**，不是槽位——
/// 首尾两格（`index == 0` / `index == len-1`）正是"用窗口中心"会取错的地方。
/// 架子上每块板的贴纸纹理，按**槽位**给（槽位 0 是最左边那块）。
///
/// 选中槽位用 `titles`（大号奶油贴纸 + 深字），其余槽位用 `names`（小号
/// 灰贴纸 + 暗字），这样三块板各是谁一眼就能认出来。
#[derive(Default, Clone, Copy)]
pub struct BoardLabels<'a> {
    pub titles: &'a [Option<TexId>],
    pub names: &'a [Option<TexId>],
}

pub fn draw_boards(
    out: &mut Vec<Draw>,
    area: Rect,
    window: Range<usize>,
    index: usize,
    len: usize,
    accent: [f32; 4],
    labels: BoardLabels<'_>,
) {
    for (slot, (board, rect)) in board_rects(area, window, len).into_iter().enumerate() {
        let selected = board == index;
        let title = labels.titles.get(slot).copied().flatten();
        let name = labels.names.get(slot).copied().flatten();
        draw_pcb(out, rect, selected, accent, title, name, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skin() -> Skin {
        Skin {
            accent: [0.85, 0.45, 0.20, 1.0],
            marquee: Some(TexId::from_raw(7)),
            crt: Some(TexId::from_raw(9)),
            glow: 0.75,
            style: CabinetStyle::default(),
            kind: CabinetKind::Arcade,
        }
    }

    /// 与 `slot::arcade::visible_window` 同一条规则（这里不反向依赖 `slot`）。
    fn window_for(index: usize, len: usize) -> Range<usize> {
        let start = index.saturating_sub(1).min(len.saturating_sub(BOARD_SLOTS));
        start..(start + BOARD_SLOTS).min(len)
    }

    fn rects(draws: &[Draw]) -> Vec<Rect> {
        draws
            .iter()
            .filter_map(|draw| match draw {
                Draw::Rect { x, y, w, h, .. } => Some(Rect::new(*x, *y, *w, *h)),
                _ => None,
            })
            .collect()
    }

    fn assert_inside(draws: &[Draw], panel: Rect, what: &str) {
        for rect in rects(draws) {
            assert!(
                panel.contains(rect, 0.5),
                "{what}: 画到面板外了：{rect:?} 不在 {panel:?} 里"
            );
        }
    }

    #[test]
    fn every_cabinet_rect_stays_inside_its_panel() {
        let panel = Rect::new(20.0, 56.0, 310.0, 376.0);
        let mut draws = Vec::new();
        draw_mini_cabinet(&mut draws, Rect::new(160.0, 96.0, 120.0, 220.0), &skin());
        assert_inside(&draws, Rect::new(160.0, 96.0, 120.0, 220.0), "mini");

        let mut draws = Vec::new();
        draw_cabinet_preview(
            &mut draws,
            panel,
            &skin(),
            6,
            Some(TexId::from_raw(3)),
            Some(TexId::from_raw(4)),
        );
        assert_inside(&draws, panel, "preview");

        // 压到极小的面板也不能越界（书架上最窄的槽位）。
        let mut draws = Vec::new();
        draw_cabinet_preview(&mut draws, Rect::new(0.0, 0.0, 24.0, 40.0), &skin(), 4, None, None);
        assert_inside(&draws, Rect::new(0.0, 0.0, 24.0, 40.0), "preview-tiny");

        let mut draws = Vec::new();
        draw_pcb(
            &mut draws,
            Rect::new(348.0, 84.0, 110.0, 202.0),
            true,
            [0.9, 0.4, 0.2, 1.0],
            Some(TexId::from_raw(5)),
            None,
            Some(TexId::from_raw(6)),
        );
        assert_inside(
            &draws,
            Rect::new(348.0, 84.0, 110.0, 202.0),
            "pcb-selected",
        );
    }

    #[test]
    fn every_visible_board_can_carry_its_own_name() {
        let area = Rect::new(348.0, 84.0, 364.0, 202.0);
        let title = TexId::from_raw(51);
        let names = [None, Some(TexId::from_raw(52)), Some(TexId::from_raw(53))];
        let titles = [Some(title), None, None];
        let mut out = Vec::new();
        draw_boards(
            &mut out,
            area,
            0..3,
            0,
            3,
            [0.77, 0.23, 0.20, 1.0],
            BoardLabels {
                titles: &titles,
                names: &names,
            },
        );

        let used: Vec<TexId> = out
            .iter()
            .filter_map(|draw| match draw {
                Draw::Tex { tex, .. } => Some(*tex),
                _ => None,
            })
            .collect();
        assert!(used.contains(&title), "the selected board lost its sticker");
        for name in names.iter().flatten() {
            assert!(used.contains(name), "an unselected board has no name");
        }

        // One cream sticker (selected) and two grey ones (the rest).
        let count = |rgb: [f32; 3]| {
            out.iter()
                .filter(|draw| match draw {
                    Draw::Rect { colour, .. } => {
                        (colour[0] - rgb[0]).abs() < 0.01
                            && (colour[1] - rgb[1]).abs() < 0.01
                            && (colour[2] - rgb[2]).abs() < 0.01
                    }
                    _ => false,
                })
                .count()
        };
        assert_eq!(count([0.871, 0.863, 0.839]), 1, "the selected sticker is not cream");
        assert_eq!(count([0.243, 0.243, 0.271]), 2, "the other stickers are not grey");
    }

    #[test]
    fn board_rects_centres_one_and_two_boards() {
        let area = Rect::new(348.0, 84.0, 364.0, 202.0);
        let three = board_rects(area, 0..3, 10);
        assert_eq!(three.len(), 3);
        let widths: Vec<f32> = three.iter().map(|(_, rect)| rect.w).collect();
        assert!(
            widths.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.01),
            "三块必须等宽：{widths:?}"
        );
        assert!((three[0].1.x - area.x).abs() < 0.01, "三块要左对齐");
        // 浮点板宽：三块严格铺满，只允许浮点误差。
        assert!(
            (three[2].1.right() - area.right()).abs() < 0.5,
            "三块没有铺满：末块右边 {} vs {}",
            three[2].1.right(),
            area.right()
        );

        let one = board_rects(area, 4..5, 10);
        assert_eq!(one.len(), 1);
        let centre = area.x + area.w / 2.0;
        assert!(
            (one[0].1.x + one[0].1.w / 2.0 - centre).abs() < 0.01,
            "单块要居中：{:?}",
            one[0].1
        );

        let two = board_rects(area, 4..6, 10);
        assert_eq!(two.len(), 2);
        assert!(two[0].1.right() <= two[1].1.x, "两块不能重叠");
        let span = two[1].1.right() - two[0].1.x;
        assert!((span - (two[0].1.w * 2.0 + BOARD_GAP)).abs() < 0.01);
    }

    #[test]
    fn a_scrolled_window_moves_the_boards_left() {
        let area = Rect::new(348.0, 84.0, 364.0, 202.0);
        // 第 2 块板：窗口 0..3 时在第三格，窗口 2..5 时落到第一格。
        let first = board_rects(area, 0..3, 10);
        let second = board_rects(area, 2..5, 10);
        let before = first.iter().find(|(index, _)| *index == 2).expect("board 2").1;
        let after = second
            .iter()
            .find(|(index, _)| *index == 2)
            .expect("board 2")
            .1;
        assert!(
            after.x < before.x,
            "滚动后同一块板应当左移：{before:?} → {after:?}"
        );
        // 窗口内容也换了（第一格不再是 0 号板）。
        assert_eq!(first[0].0, 0);
        assert_eq!(second[0].0, 2);
    }

    /// 窗口越界（`start >= len` 或 `end > len`）不能吐出越界下标。
    ///
    /// 调用方会拿返回的下标去索引 `boards`，多一个 `len` 就是一次 panic。
    #[test]
    fn the_window_never_returns_a_slot_past_the_list() {
        let area = Rect::new(348.0, 84.0, 364.0, 202.0);
        assert!(board_rects(area, 10..13, 10).is_empty(), "整段越界应为空");
        assert!(board_rects(area, 0..3, 0).is_empty(), "空列表");
        let tail = board_rects(area, 8..12, 10);
        assert_eq!(tail.len(), 2, "只保留 8/9 两块：{tail:?}");
        assert!(tail.iter().all(|(index, _)| *index < 10));
        // 布局仍然在面板内。
        for (_, rect) in tail {
            assert!(area.contains(rect, 0.5));
        }
    }

    /// 选中态跟着 **下标** 走，不是"窗口中间那块"。
    ///
    /// 首尾两格是唯一能区分这两种实现的地方：`index = 0` 时窗口 0..3 的中间是 1，
    /// `index = 9` 时窗口 7..10 的中间是 8，都会取错。
    #[test]
    fn the_selection_follows_the_index_not_the_window_centre() {
        let area = Rect::new(348.0, 84.0, 364.0, 202.0);
        let accent = [0.9f32, 0.4, 0.2, 1.0];
        for index in [0usize, 4, 9] {
            let window = window_for(index, 10);
            let mut draws = Vec::new();
            draw_boards(
                &mut draws,
                area,
                window.clone(),
                index,
                10,
                accent,
                BoardLabels::default(),
            );
            // 选中块的 2px accent 外框 = 4 条（上下 h=2、左右 w=2，alpha 1.0）。
            let frames: Vec<Rect> = draws
                .iter()
                .filter_map(|draw| match draw {
                    Draw::Rect { x, y, w, h, colour }
                        if (*w - 2.0).abs() < 0.01 || (*h - 2.0).abs() < 0.01 =>
                    {
                        (colour[3] > 0.99
                            && (colour[0] - accent[0]).abs() < 0.01
                            && (colour[1] - accent[1]).abs() < 0.01
                            && (colour[2] - accent[2]).abs() < 0.01)
                            .then(|| Rect::new(*x, *y, *w, *h))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(frames.len(), 4, "index={index} 应当只有一块带 2px 外框");
            let x = frames.iter().map(|rect| rect.x).fold(f32::MAX, f32::min);
            let right = frames.iter().map(|rect| rect.right()).fold(0.0, f32::max);
            let slot = board_rects(area, window.clone(), 10)
                .into_iter()
                .find(|(board, _)| *board == index)
                .expect("选中块必须在窗口里")
                .1;
            assert!(
                (x - slot.x).abs() < 1.5 && (right - slot.right()).abs() < 1.5,
                "index={index} 的 accent 框没落在它自己的槽位上：{x}..{right} vs {slot:?}"
            );
        }
    }

    #[test]
    fn the_selected_pcb_draws_more_than_an_unselected_one() {
        let area = Rect::new(348.0, 84.0, 110.0, 202.0);
        let accent = [0.9f32, 0.4, 0.2, 1.0];
        let mut plain = Vec::new();
        draw_pcb(&mut plain, area, false, accent, None, None, None);
        let mut selected = Vec::new();
        draw_pcb(&mut selected, area, true, accent, None, None, None);

        assert!(
            selected.len() > plain.len(),
            "选中态应当多画至少一条（发光/底条）：{} vs {}",
            selected.len(),
            plain.len()
        );
        let has_accent = selected.iter().any(|draw| match draw {
            Draw::Rect { colour, .. } => {
                (colour[0] - accent[0]).abs() < 0.01
                    && (colour[1] - accent[1]).abs() < 0.01
                    && (colour[2] - accent[2]).abs() < 0.01
            }
            _ => false,
        });
        assert!(has_accent, "选中态缺 accent 色条");
    }
}

#[cfg(test)]
mod crt_idle_tests {
    use super::crt_idle_face;

    /// 没有封面/视频时玻璃上要是一张**标题卡**：深底 + 顶部 accent 光带 + 浅色标题，
    /// 而不是一片空白或旧那套霓虹占位。
    #[test]
    fn the_idle_card_prints_the_title_on_a_dark_tube() {
        let face = crt_idle_face(
            "TEENAGE MUTANT NINJA TURTLES",
            Some("KONAMI · 1991 · 4P"),
            320,
            240,
        );
        assert_eq!((face.w, face.h), (320, 240));
        let accent = crate::switch_style::accent();
        // 顶部 2px 是 accent 光带；第 0 行被扫描线压暗，取第 1 行看原色。
        let bar = ((1 * face.w + 16) * 4) as usize;
        assert_eq!(&face.rgba[bar..bar + 3], &accent[..], "顶部要有 accent 光带");
        let ground = ((200 * face.w + 16) * 4) as usize;
        assert!(
            face.rgba[ground] < 40,
            "玻璃底子不该是亮的：{}",
            face.rgba[ground]
        );
        let bright = face
            .rgba
            .chunks_exact(4)
            .filter(|px| px[0] > 200 && px[1] > 200 && px[2] > 190)
            .count();
        assert!(bright > 800, "标题没画出来：{bright} 个亮像素");
    }

    /// 长标题要折行、短标题不折；两种情况都不能画到玻璃外面（越界会被柜子边框截断）。
    #[test]
    fn a_long_title_wraps_and_a_short_one_does_not() {
        let long = crt_idle_face("TEENAGE MUTANT NINJA TURTLES: TURTLES IN TIME", None, 320, 240);
        let short = crt_idle_face("DINO", None, 320, 240);
        let rows_with_ink = |face: &crate::cart::CartFace| {
            (0..face.h)
                .filter(|y| {
                    (0..face.w).any(|x| {
                        let at = ((y * face.w + x) * 4) as usize;
                        face.rgba[at] > 200
                    })
                })
                .count()
        };
        assert!(
            rows_with_ink(&long) > rows_with_ink(&short),
            "长标题应当占更多行"
        );
        // 不留黑边以外的越界（整张面的 alpha 必须全不透明）。
        assert!(long.rgba.chunks_exact(4).all(|px| px[3] == 255));
    }
}
#[cfg(test)]
mod empty_slot_tests {
    use super::{draw_empty_slot, Rect};
    use slot_gfx::Draw;

    fn rects(list: &[Draw]) -> Vec<(Rect, [f32; 4])> {
        list.iter()
            .filter_map(|item| match *item {
                Draw::Rect { x, y, w, h, colour } => Some((Rect::new(x, y, w, h), colour)),
                _ => None,
            })
            .collect()
    }

    fn surface() -> [f32; 4] {
        let c = crate::switch_style::surface();
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            1.0,
        ]
    }

    fn accent() -> [f32; 4] {
        let c = crate::switch_style::accent();
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            1.0,
        ]
    }

    fn border() -> [f32; 4] {
        let c = crate::switch_style::surface_border();
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            1.0,
        ]
    }

    /// 卡带插进机器后那一格是**槽**，不是黑洞：底板和卡面同色，里面才是暗的凹槽。
    #[test]
    fn the_empty_slot_keeps_the_card_body_and_recesses_the_socket() {
        let rect = Rect::new(100.0, 100.0, 150.0, 300.0);
        let mut list = Vec::new();
        draw_empty_slot(&mut list, rect, None, false, accent(), surface(), border());
        let items = rects(&list);
        // 整块底板 = 卡面颜色（不能被画成近黑）。
        assert!(
            items.iter().any(|(r, c)| *r == rect
                && (c[0] - surface()[0]).abs() < 0.01
                && c[3] > 0.5),
            "空槽底板应当和卡面同色"
        );
        // 中间那块凹槽比底板暗一档。
        let socket = items
            .iter()
            .find(|(r, c)| r.w < rect.w - 2.0 && r.h < rect.h - 2.0 && c[0] < surface()[0] * 0.6)
            .expect("没有凹槽");
        assert!(socket.0.w > rect.w * 0.8, "凹槽应当基本铺满卡宽");
    }

    /// 选中时仍然是和卡面同一套的双线框（外 2px accent + 内 1px 白线）。
    #[test]
    fn the_selected_empty_slot_keeps_the_double_frame() {
        let rect = Rect::new(100.0, 100.0, 150.0, 300.0);
        let mut list = Vec::new();
        draw_empty_slot(&mut list, rect, None, true, accent(), surface(), border());
        let items = rects(&list);
        let outer = items
            .iter()
            .find(|(r, c)| (r.w - rect.w).abs() < 0.01 && (c[0] - accent()[0]).abs() < 0.01);
        assert!(outer.is_some(), "选中空槽没有 accent 外框");
        let inner = items
            .iter()
            .find(|(r, c)| r.w < rect.w && r.w > rect.w - 6.0 && c[0] > 0.9 && c[1] > 0.9);
        assert!(inner.is_some(), "选中空槽没有内圈白线");
    }
}