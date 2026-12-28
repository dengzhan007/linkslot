use crate::surface::GfxError;

const VERT_PREAMBLE: &str = "#version 330 core\n#define attribute in\n#define varying out\n";

const FRAG_PREAMBLE: &str = "#version 330 core\n#define varying in\n\
                             #define texture2D texture\nout vec4 FRAG_COLOR;\n";

const VERT_PREAMBLE_ES: &str = "";
const FRAG_PREAMBLE_ES: &str = "#define FRAG_COLOR gl_FragColor\n";

pub fn program(vert: &str, frag: &str) -> Result<gl::types::GLuint, GfxError> {
    let (vp, fp) = match crate::gl::es() {
        true => (VERT_PREAMBLE_ES, FRAG_PREAMBLE_ES),
        false => (VERT_PREAMBLE, FRAG_PREAMBLE),
    };
    crate::gl::program(&format!("{vp}{vert}"), &format!("{fp}{frag}"))
}

pub const RECT_VERT: &str = r#"
attribute vec2 a_pos;
uniform vec4 u_rect;
uniform vec2 u_target;
varying vec2 v_uv;
void main() {
    v_uv = a_pos;
    vec2 p = (u_rect.xy + a_pos * u_rect.zw) / u_target;
    gl_Position = vec4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}
"#;

pub const SPRITE_VERT: &str = r#"
attribute vec2 a_pos;
uniform vec4 u_rect;
uniform vec2 u_target;
uniform vec2 u_turn;
varying vec2 v_uv;
void main() {
    v_uv = a_pos;
    vec2 mid = u_rect.zw * 0.5;
    vec2 local = a_pos * u_rect.zw - mid;
    vec2 turned = vec2(u_turn.x * local.x - u_turn.y * local.y,
                       u_turn.y * local.x + u_turn.x * local.y);
    vec2 p = (u_rect.xy + a_pos * u_rect.zw + (turned - local)) / u_target;
    gl_Position = vec4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}
"#;

pub const GAME_FRAG: &str = r#"
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform sampler2D u_game;
uniform sampler2D u_paper;
uniform vec2 u_src;
uniform vec4 u_uv;
uniform float u_bright;
uniform float u_mode;
uniform float u_paper_size;
uniform vec4 u_rect;
uniform vec2 u_fbo;
uniform vec4 u_pic;
varying vec2 v_uv;
const vec3 offsets = vec3(3.141592654) * vec3(1.0 / 2.0, 1.0 / 2.0 - 2.0 / 3.0, 1.0 / 2.0 - 4.0 / 3.0);
const vec3 luma_coeff = vec3(0.2126, 0.7152, 0.0722);
vec2 grid_band(vec2 x) {
    return floor(x) / 3.0 + min(fract(x), vec2(1.0 / 3.0));
}
float dot_weight(vec2 f, vec2 o, float bloom) {
    return exp(-4.0 * length(f - (o + vec2(0.5))) * bloom);
}
void main() {
    vec2 uv = u_uv.xy + v_uv * u_uv.zw;
    vec2 f = fract(uv * u_src);
    vec3 c = texture2D(u_game, uv).rgb;
    bool inside = all(greaterThanEqual(uv, u_pic.xy)) && all(lessThan(uv, u_pic.zw));
    if (!inside) {
    } else if (u_mode > 5.5) {
        // dot.glsl（Themaister，public domain）的忠实版：gamma 2.4、blend 0.65、
        // shine 0.05，不再混回原图。数值与 lcd3x.rs 的 halftone_* 常量一致。
        vec3 gray = vec3(0.30, 0.59, 0.11);
        vec2 texel = floor(uv * u_src) + 0.5;
        vec3 sum = vec3(0.0);
        vec3 mid = vec3(0.0);
        for (int j = -1; j <= 1; j++) {
            for (int i = -1; i <= 1; i++) {
                vec2 off = vec2(float(i), float(j));
                vec3 sc = texture2D(u_game, (texel + off) / u_src).rgb;
                float bloom = mix(1.05, 0.95, dot(sc, gray));
                float w = exp(-2.4 * length(f - (off + 0.5)) * bloom);
                sum += sc * w;
                if (i == 0 && j == 0) {
                    mid = sc * w;
                }
            }
        }
        c = mix(1.2 * mid, sum, 0.65);
    } else if (u_mode > 3.5) {
        c = pow(c, vec3(1.05));
        vec2 d = abs(f - 0.5);
        float x2 = max(d.x, d.y);
        x2 = x2 * x2;
        float x4 = x2 * x2;
        float w = 48.0 * (x4 - (8.0 / 3.0) * x4 * x2);
        w = w * (w + (1.0 - w) * 0.65) * 0.65;
        float luma = dot(c, luma_coeff);
        w = w * luma;
        c = mix(c, vec3(1.0), w);
        vec3 bg = vec3(texture2D(u_paper, (floor(gl_FragCoord.xy) + 0.5) / u_paper_size).r) * c;
        c = mix(c, bg, dot(c, luma_coeff));
    } else if (u_mode > 2.5) {
        float bloom = mix(1.05, 0.95, dot(c, vec3(0.30, 0.59, 0.11)));
        float mid = dot_weight(f, vec2(0.0), bloom);
        float sum = 0.0;
        for (int j = -1; j <= 1; j++) {
            for (int i = -1; i <= 1; i++) {
                sum += dot_weight(f, vec2(float(i), float(j)), bloom);
            }
        }
        c = mix(c, mix(1.2 * c * mid, c * sum, 0.85), 0.85);
    } else if (u_mode > 1.5) {
        vec2 hp = 0.5 * u_uv.zw * u_src / (u_rect.zw * u_fbo);
        vec2 edge = (grid_band(f + hp) - grid_band(f - hp)) / (2.0 * hp);
        c *= 1.0 - 0.75 * max(edge.x, edge.y);
    } else if (u_mode > 0.5) {
        vec2 angle = f * 6.283185307;
        float yfactor = (16.0 + sin(angle.y)) / 17.0;
        vec3 xfactors = (4.0 + sin(angle.x + offsets)) / 5.0;
        c *= yfactor * xfactors;
    }
    FRAG_COLOR = vec4(c * u_bright, 1.0);
}
"#;

pub const SPRITE_FRAG: &str = r#"
precision mediump float;
uniform sampler2D u_tex;
uniform vec4 u_colour;
varying vec2 v_uv;
void main() {
    FRAG_COLOR = texture2D(u_tex, v_uv) * u_colour;
}
"#;

pub const BLIT_VERT: &str = r#"
attribute vec2 a_pos;
uniform vec4 u_uv;
varying vec2 v_uv;
void main() {
    v_uv = u_uv.xy + a_pos * u_uv.zw;
    gl_Position = vec4(a_pos * 2.0 - 1.0, 0.0, 1.0);
}
"#;

pub const TURN_VERT: &str = r#"
attribute vec2 a_pos;
uniform float u_ccw;
varying vec2 v_uv;
void main() {
    vec2 cw = vec2(1.0 - a_pos.y, a_pos.x);
    vec2 ccw = vec2(a_pos.y, 1.0 - a_pos.x);
    v_uv = mix(cw, ccw, u_ccw);
    gl_Position = vec4(a_pos * 2.0 - 1.0, 0.0, 1.0);
}
"#;

pub const BLIT_FRAG: &str = r#"
precision mediump float;
uniform sampler2D u_tex;
uniform vec3 u_gain;
varying vec2 v_uv;
void main() {
    FRAG_COLOR = vec4(texture2D(u_tex, v_uv).rgb * u_gain, 1.0);
}
"#;

/// 帧混合：把当前帧 `u_tex` 与上一帧 `u_prev` 按液晶响应系数混合。
///
/// 移植自 Slot-Lite 的 `slot-gfx/src/ghost.rs` / `GHOST_FRAG`（`u_keep = [上升, 下降]`）。
/// 每个通道分开比较：`now >= was` 用上升 keep，否则用下降 keep；两帧几乎相同
/// （≤1.5/255）时直接显示新帧，避免静止画面永远被旧帧拖住。
pub const GHOST_FRAG: &str = r#"
precision mediump float;
uniform sampler2D u_tex;
uniform sampler2D u_prev;
uniform vec2 u_keep;
varying vec2 v_uv;
void main() {
    vec3 now = texture2D(u_tex, v_uv).rgb;
    vec3 was = texture2D(u_prev, v_uv).rgb;
    vec3 keep = mix(vec3(u_keep.y), vec3(u_keep.x), step(was, now));
    vec3 c = mix(now, was, keep);
    c = mix(c, now, step(abs(now - was), vec3(1.5 / 255.0)));
    FRAG_COLOR = vec4(c, 1.0);
}
"#;

/// 屏幕反射（漏光）的 3×3 盒式模糊：把当前游戏帧按源纹素九宫格取平均，写入与源帧
/// 同分辨率的 `blur` 目标。展平成九次采样，避免部分 GLES 1.00 驱动拒绝片段着色器里的
/// 动态循环。
///
/// 移植自 RetroGame66/LUCKLUCK-SLOT（MIT，commit 25e39ec）`crates/slot-gfx/src/shaders.rs`
/// 的 `BLUR_FRAG`；详见 `licenses/luckluck-slot-glow-NOTICE.txt`。
pub const BLUR_FRAG: &str = r#"
precision mediump float;
uniform sampler2D u_tex;
uniform vec2 u_step;
varying vec2 v_uv;
void main() {
    vec3 s =
        texture2D(u_tex, v_uv + vec2(-1.0, -1.0) * u_step).rgb +
        texture2D(u_tex, v_uv + vec2( 0.0, -1.0) * u_step).rgb +
        texture2D(u_tex, v_uv + vec2( 1.0, -1.0) * u_step).rgb +
        texture2D(u_tex, v_uv + vec2(-1.0,  0.0) * u_step).rgb +
        texture2D(u_tex, v_uv).rgb +
        texture2D(u_tex, v_uv + vec2( 1.0,  0.0) * u_step).rgb +
        texture2D(u_tex, v_uv + vec2(-1.0,  1.0) * u_step).rgb +
        texture2D(u_tex, v_uv + vec2( 0.0,  1.0) * u_step).rgb +
        texture2D(u_tex, v_uv + vec2( 1.0,  1.0) * u_step).rgb;
    FRAG_COLOR = vec4(s / 9.0, 1.0);
}
"#;

/// 屏幕反射（漏光）：把模糊帧的自身边缘颜色一直向外延伸到屏幕窗口之外，按到窗口的
/// 像素距离平方衰减，只在遮罩 alpha < 0.5 的透光孔里显示。它不是镜面倒影——`clamp`
/// 让光沿直线继续走，不折返。
///
/// `u_win` 是离屏像素中的游戏窗口矩形；`u_panel` 是整块面板像素尺寸（不能叫
/// `u_target`：顶点阶段的同名 uniform 默认 highp，与这里的 mediump 精度不同会在部分
/// 驱动上链接失败）。`u_margin` 是衰减到零的距离，`u_gain` 是窗口边缘的最大不透明度。
/// 遮罩只决定“孔/墙”，不缩放亮度。
///
/// 移植自 RetroGame66/LUCKLUCK-SLOT（MIT，commit 25e39ec）的 `REFLECT_FRAG`；去掉其
/// 色彩矩阵/色板分支（本项目的 GAME_FRAG 没有同名 uniform），其余坐标、衰减、遮罩逻辑
/// 保持一致。详见 `licenses/luckluck-slot-glow-NOTICE.txt`。
pub const REFLECT_FRAG: &str = r#"
precision mediump float;
uniform sampler2D u_blur;
uniform sampler2D u_mask;
uniform vec4 u_win;
uniform vec2 u_panel;
uniform float u_margin;
uniform float u_gain;
varying vec2 v_uv;
void main() {
    vec2 panel = v_uv * u_panel;
    vec2 t = (panel - u_win.xy) / u_win.zw;
    vec2 m = clamp(t, 0.0, 1.0);
    vec3 c = texture2D(u_blur, vec2(m.x, 1.0 - m.y)).rgb;
    vec2 d = max(vec2(0.0), max(-t, t - 1.0)) * u_win.zw;
    float fade = clamp(1.0 - max(d.x, d.y) / u_margin, 0.0, 1.0);
    fade *= fade;
    float outside = (t.x < 0.0 || t.y < 0.0 || t.x > 1.0 || t.y > 1.0) ? 1.0 : 0.0;
    float hole = texture2D(u_mask, v_uv).a < 0.5 ? 1.0 : 0.0;
    FRAG_COLOR = vec4(c, fade * outside * hole * u_gain);
}
"#;

pub const BEZEL_FRAG: &str = r#"
precision mediump float;
uniform sampler2D u_tex;
uniform vec3 u_gain;
uniform float u_alpha;
varying vec2 v_uv;
void main() {
    vec4 c = texture2D(u_tex, v_uv);
    FRAG_COLOR = vec4(c.rgb * u_gain, c.a * u_alpha);
}
"#;

#[cfg(test)]
mod tests {
    /// 网点分支的数字来自 dot.glsl；它和 `lcd3x.rs` 的 `HALFTONE_*` 常量
    /// 一起构成「忠实版」的定义，改一个就得改另一个。
    #[test]
    fn the_halftone_branch_keeps_the_dot_glsl_numbers() {
        assert!(super::GAME_FRAG.contains("u_mode > 5.5"), "网点分支不在了");
        assert!(super::GAME_FRAG.contains("-2.4 *"), "gamma 2.4 不在了");
        assert!(super::GAME_FRAG.contains("0.65"), "blend 0.65 不在了");
    }

    #[test]
    fn the_old_lcd_reflective_ghosting_branch_is_gone() {
        let game = super::GAME_FRAG;
        assert!(!game.contains("u_mode > 6.5"), "旧反射分支还留着");
        assert!(!game.contains("vec2 soft = texel * 0.85;"), "旧柔化分支还留着");
        assert!(!game.contains("v_uv.y - 0.065"), "旧玻璃反光带还留着");
        assert!(!super::REFLECT_FRAG.contains("u_prev"), "旧残影反馈还在");
        assert!(!super::REFLECT_FRAG.contains("u_keep"), "旧残影时间常数还在");
    }

    #[test]
    fn the_screen_glow_keeps_the_luckluck_blur_edge_and_alpha_only_zone() {
        let blur = super::BLUR_FRAG;
        assert_eq!(blur.matches("texture2D(u_tex").count(), 9, "必须是 3×3 九次采样");
        assert!(blur.contains("s / 9.0"), "盒式平均分母不在了");
        let frag = super::REFLECT_FRAG;
        assert!(frag.contains("vec2 m = clamp(t, 0.0, 1.0);"), "边缘外溢不能是镜像");
        assert!(frag.contains("1.0 - m.y"), "模糊目标的 y 翻转不在了");
        assert!(frag.contains("fade *= fade;"), "平方衰减不在了");
        assert!(frag.contains("float outside ="), "窗口外限制不在了");
        assert!(frag.contains(".a < 0.5 ? 1.0 : 0.0;"), "遮罩只能当孔/墙");
        assert!(!frag.contains("u_target"), "片段阶段不能复用顶点阶段的 u_target 名称");
        assert!(!frag.contains("u_prev"), "漏光不能依赖上一帧");
        assert!(!frag.contains("u_pix"), "像素画量化不能印到模糊漏光上");
    }
}
