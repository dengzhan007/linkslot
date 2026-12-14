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
    } else if (u_mode > 6.5) {
        // 反射：先由 REFLECT_FRAG 把慢响应残影叠进 u_game，这里再轻微柔化、
        // 压出细像素栅格，并在画面上下各留一条柔和的玻璃反光带。
        vec2 texel = 1.0 / u_src;
        vec2 lo = u_pic.xy + 0.5 * texel;
        vec2 hi = u_pic.zw - 0.5 * texel;
        vec2 at = clamp(uv, lo, hi);
        vec2 soft = texel * 0.85;
        vec3 blurred = texture2D(u_game, at).rgb * 0.40;
        blurred += texture2D(u_game, clamp(at + vec2(soft.x, 0.0), lo, hi)).rgb * 0.15;
        blurred += texture2D(u_game, clamp(at - vec2(soft.x, 0.0), lo, hi)).rgb * 0.15;
        blurred += texture2D(u_game, clamp(at + vec2(0.0, soft.y), lo, hi)).rgb * 0.15;
        blurred += texture2D(u_game, clamp(at - vec2(0.0, soft.y), lo, hi)).rgb * 0.15;
        vec3 tone = pow(clamp(blurred, 0.0, 1.0), vec3(0.93));
        float luma = dot(tone, luma_coeff);
        tone = mix(vec3(luma), tone, 1.06);
        vec2 edge = min(f, 1.0 - f);
        vec2 gap = 1.0 - smoothstep(vec2(0.035), vec2(0.14), edge);
        tone *= 1.0 - gap.x * 0.15 - gap.y * 0.09 + gap.x * gap.y * 0.0135;
        float top_d = (v_uv.y - 0.065) / 0.042;
        float bottom_d = (v_uv.y - 0.935) / 0.045;
        float top = exp(-top_d * top_d);
        float bottom = exp(-bottom_d * bottom_d);
        float across = 0.72 + 0.28 * smoothstep(0.0, 1.0, v_uv.x);
        vec3 gloss = (top * vec3(0.10, 0.12, 0.145) + bottom * vec3(0.10, 0.105, 0.115)) * across;
        tone += (1.0 - tone) * gloss;
        c = clamp(tone, 0.0, 1.0);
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

/// 反射式 LCD 的慢响应：像素由亮转暗比由暗转亮快，每帧只向当前帧靠近一部分；
/// 差值落到 8 位精度以内时直接收尾，避免残影永远拖着一档。与 `reflective.rs`
/// 的 `response()` / `settle()` 保持同一套数值。
pub const REFLECT_FRAG: &str = r#"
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
    fn the_reflection_branch_keeps_its_blur_mesh_and_two_glass_bands() {
        let frag = super::GAME_FRAG;
        assert!(frag.contains("u_mode > 6.5"), "反射分支必须排在网点之前");
        assert!(frag.contains("vec2 soft = texel * 0.85;"), "柔化偏移不在了");
        assert!(frag.contains("vec2 gap = 1.0 - smoothstep"), "像素栅格不在了");
        assert!(frag.contains("v_uv.y - 0.065"), "上反光带不在了");
        assert!(frag.contains("v_uv.y - 0.935"), "下反光带不在了");
        assert!(super::REFLECT_FRAG.contains("u_keep.x"), "转亮保留系数不在了");
        assert!(super::REFLECT_FRAG.contains("u_keep.y"), "转暗保留系数不在了");
        assert!(super::REFLECT_FRAG.contains("1.5 / 255.0"), "收尾阈值不在了");
    }
}
