# W4 运行时 SVG 栈盘点与像素基线（结论：按停止条件停止）

> 基线：DEV `ba96db0`（W1+W3a+W3b 已提交，版本 1.4.7 未改）。
> 本文是 W4 的"先盘点与像素基线"交付；未删 `resvg/usvg/tiny-skia`，未改运行时渲染路径。
> 重新生成/校验基线：`cargo test -p slot-ui --test svg_inventory`；重录：`SVG_GOLDEN_BLESS=1 cargo test -p slot-ui --test svg_inventory`。

## 0. 结论

**W4 在盘点阶段触发设计停止条件，不进入固定模板构建期栅格化或删依赖。**

1. **依赖不可部分删除**：`slot-ui` 通过 `resvg 0.48.1 → usvg 0.48.1 → tiny-skia 0.12 / tiny-skia-path` 统一渲染；只要 `art::render_svg` / `silhouette::render` 仍有任一调用点，整个 SVG 栈就必须保留，任何固定模板预栅格化带来的主 ELF 收益为 **0**。
2. **存在无法合理枚举的动态模板**：
   - `board_face` 对 `board*.svg` 做 6 个颜色占位符替换（`DEEP/FLOOR/PLASTIC/SHELL/SHELL_MID/SHELL_DEEP`），其中 GBA PCB 取 `shell.colour`、各壳色来自任意 RGB 的 `ShellChoice` 或机种色表；5 个模板还含 `pattern`、`linearGradient/radialGradient`、`feGaussianBlur`、`clipPath`、`use`。变体域为 9 机种 × 2^24 颜色以上，且颜色替换发生在 SVG 解析前，经渐变/模糊/图案后不能用简单像素染色逐字节还原。
   - `gbc_picker::selection_frame_face*` / `selection_caret_face` 直接在运行时用浮点几何 `format!` 生成 SVG 路径。
   - `link_art` 含 9 个模板 + 运行时生成的弧线/箭头/点击线条，另有 2 种语言文本与画布宽度（640/720）维度。
3. **收益上限不足／与设计自身验收冲突**：
   - 当前 device 未剥离 ELF（`21,409,024 B`）中 `nm -S -C` 归属：`resvg` 50,880 + `usvg` 155,324 + `tiny_skia` 117,680 = **323,884 B（0.309 MiB）**（仅命名函数，不含泛型/匿名代码/rodata）。
   - `fontdue` 21,880 B **不能移除**：`slot-ui/src/text.rs`（运行时文字）与 `icon.rs`（Nerd Font 图标）均依赖它；设计 4.5 要求 "resvg/usvg/tiny_skia/fontdue 相关符号全部消失" 与当前文字管线冲突，除非连带重写文字渲染（超出 W4 范围）。
   - 原始预栅格 RGBA 体量远超可删除符号：基线中 9 张默认 `board_face` 合计 **3.39 MiB**，`link_art` 每（语言×有效宽度）34 张合计约 **2.5 MiB**。塞回 ELF 会吃掉全部收益；走卡上资产则新增读卡/解码与 manifest/版本工作，且仍解决不了动态壳色和生成路径。
4. 设计明确写着："若盘点发现无法合理枚举，本项降级或停止；不要为 0.48MiB 大面积重写渲染代码" → 本次按停止处理；基线测试保留，作为未来独立立项的前置回归门槛。

## 1. 模板清单（`crates/slot-ui/assets/*.svg`，28 个，其中 27 个运行时使用）

`wordmark.svg` 仅 `tests/clock.rs` 使用，不进入主 ELF 渲染路径。

| 模板 | 字节 | SHA-256 前 12 位 | 运行时特性 |
|---|---:|---|---|
| `board.svg` | 9,846 | `6f188aecd24e…` | pattern×3, gradient×2, filter×1, blur×1, clip×1, opacity×5 |
| `board_fc.svg` | 4,357 | `118b29ddaae5…` | pattern×2, gradient×2, opacity×5 |
| `board_gb.svg` | 4,886 | `88b579f4106d…` | pattern×2, gradient×2, opacity×6 |
| `board_gbc.svg` | 5,079 | `ec63914637ae…` | pattern×2, gradient×2, opacity×6 |
| `board_md.svg` | 2,902 | `bf6da2b2f509…` | pattern×2, gradient×2, opacity×2 |
| `cart.svg` | 1,417 | `b6ead7d1c853…` | — |
| `cart_detail.svg` | 1,272 | `354113131b6d…` | use×4 |
| `chip.svg` | 517 | `24908e1a8e2c…` | pattern×1 |
| `chip_fc.svg` | 867 | `5c179fcde10a…` | pattern×1 |
| `chip_gb.svg` | 1,021 | `5cca48edc353…` | pattern×2 |
| `chip_gbc.svg` | 810 | `31d8810fa8b8…` | pattern×1 |
| `fc_cart.svg` | 373 | `bd64e161b3f5…` | — |
| `fc_cart_detail.svg` | 555 | `7f2bcad909d1…` | — |
| `gb_cart.svg` | 325 | `4b2467a0d89e…` | — |
| `gb_cart_detail.svg` | 2,346 | `db887e8333e5…` | use×4 |
| `gbc_cart.svg` | 247 | `e42321a561c0…` | — |
| `gbc_cart_detail.svg` | 3,062 | `ff501047e347…` | use×4, opacity×5 |
| `link_adapter.svg` | 3,530 | `461c51f16447…` | opacity×6（另叠加运行时 label 文字） |
| `link_hotspot_host.svg` | 4,019 | `0853a22b269e…` | gradient×14, opacity×11 |
| `link_hotspot_join.svg` | 4,109 | `7f61bd6be4aa…` | gradient×14, opacity×10 |
| `link_plug_host.svg` | 1,015 | `c2fcc880ce96…` | gradient×2, opacity×3 |
| `link_plug_join.svg` | 1,016 | `79c0d85d28c6…` | gradient×2, opacity×3 |
| `link_port.svg` | 572 | `e467b121f4da…` | — |
| `link_router.svg` | 844 | `01d6136b6a9d…` | — |
| `link_wifi_host.svg` | 5,429 | `7f9695186cfa…` | gradient×14, opacity×20 |
| `link_wifi_join.svg` | 5,519 | `e6c05802ab0b…` | gradient×14, opacity×19 |
| `socket.svg` | 505 | `677fa2a9f99b…` | pattern×1 |
| `wordmark.svg` | 15,854 | `58daa5b2891b…` | 仅测试（不计运行时） |

## 2. 调用点盘点

| 调用点（源码） | 模板 | 目标尺寸 | 输入/变体 | 调用时机/频率 | 首帧必需 | 基线条目 |
|---|---|---|---|---:|---|---:|
| `silhouette.rs` `silhouette`/`gb_silhouette`/`rasterise*` | `cart.svg`, `fc_cart.svg`, `gb_cart.svg`, `gbc_cart.svg` | GBA 360×202；FC 360×299；GB/GBC 240×276 | 固定尺寸/壳型；`OnceLock` 一次 | 开机书架/卡带着色首次使用 | 是（首帧书架） | 3 mask + 3 shadow |
| `silhouette.rs` `detail_mask`/`fc_detail_mask`/`gb_detail_mask`/`sync_detail_mask` | `cart_detail.svg`, `fc_cart_detail.svg`, `gb_cart_detail.svg`, `gbc_cart_detail.svg` + 4 张 lettering PNG | 同上卡带尺寸 | 固定；`OnceLock` 一次 | 首帧卡带 face 构建 | 是 | 4（经 `labelled_cart_face`） |
| `board.rs` `board_face` | `board.svg`, `board_gb.svg`, `board_gbc.svg`, `board_fc.svg`, `board_md.svg` | 372×209 / 300×342 / 372×310 / 372×252 | 机种 9 种映射 + `ShellChoice.colour` 任意 RGB（另有 GBA PCB 派生色、固定色）；6 处 hex 替换；渐变/pattern/blur/clip | face 构建（face_builder/detail），缓存 | 详情/选择器首帧 | 12（9 默认 + 3 任意壳色） |
| `board.rs` `socket_face` | `socket.svg` | 64×46 | 固定模板，后叠 `Core` 文字（fontdue） | 核心选择器/换核首次 | 是 | 3 |
| `board.rs` `chip_face_for` | `chip.svg`, `chip_gb.svg`, `chip_gbc.svg`, `chip_fc.svg` | 59×41（padded 63×45） | 机种映射 4 模板 + 可选 `Core` 文字 | 核心选择器首次 | 是 | 18 |
| `gbc_picker.rs` `selection_frame_face` / `selection_frame_face_for` / `selection_caret_face` | 运行时 `format!` 生成 SVG 路径/多边形 | 320×? / 按几何参数 / 40×? | 常量几何 + `box_w/box_h/stroke` 参数（FC 168/74/2.1、MD 112/92/2.0）；公开函数可传任意浮点 | 打开核心选择器/换核界面 | 是 | 4（另 1 条 CPU 程序化 caret 作对照） |
| `link_art.rs` `link_art(lang)` | 9 个 `link_*.svg` + 运行时生成 WIFI 线/热点弧/ring/dot/check/箭头/clicks | 端口 `port_w()×92`（画布宽 720/640）；其余固定最大 440×260 | 语言 2 种（adapter 文字）、画布宽 2 种有效值、全部其它颜色为硬编码常量 | 打开链路页异步 `link_art_builder`（线程）；每次语言/画布变化重建 | 否（后台线程，打开后渐显） | 204（34 面 × 3 画布实例 × 2 语言） |

汇总：共 **27** 个运行时 SVG 模板，**252** 条调用点像素指纹（`crates/slot-ui/tests/golden/svg_faces.txt`，每行含尺寸/字节数/FNV-1a 64）。测试通过；覆盖每个模板至少一次，以及动态轴的代表值。

## 3. 静态符号与上限（device 未剥离 ELF，W3b `ba96db0`）

`cargo tree -e features -p slot --no-default-features --features device` 仍链接：`resvg 0.48.1`、`usvg 0.48.1`、`tiny-skia 0.12.0`、`tiny-skia-path 0.12.0`、`roxmltree 0.21.1`、`fontdue 0.9.4`、`ttf-parser 0.25.1`。

`nm -S --size-sort -C target/w3b.slot.unstripped` 命名符号归类：

| 类别 | 符号数 | 字节 | 能否随 W4 移除 |
|---|---:|---:|---|
| `resvg::` | 32 | 50,880 | 是（若全调用点消除） |
| `usvg::` | 149 | 155,324 | 是（依赖 `resvg`） |
| `tiny_skia::` | 205 | 117,680 | 是（被 `resvg/usvg` 依赖） |
| 小计 | 386 | **323,884（0.309 MiB）** | — |
| `fontdue::` | 14 | 21,880 | 否（`text.rs`/`icon.rs` 运行时文字） |

- 命名符号 0.309 MiB 已低于"主 ELF 实际减少 ≥0.4 MiB"门槛，还没算删掉 `render_svg`/`rasterise` 后仍需保留的 `png`/字体/文字代码与新增预栅格资产。
- 设计文档对整套 `resvg/usvg/tiny_skia/fontdue` 的估计是 0.48 MiB；扣掉不能删的 `fontdue` 后，乐观上限约 0.45 MiB，还要扣除任何塞回 ELF 的替代资产（原始位图 3.39 MiB/2.5 MiB 级别）或新增外置资产读卡/解码成本。

## 4. 若后续作为独立项目重启的建议

- 先做"stub `render_svg` 返回零"的临时 device 构建，实测整栈移除的精确字节上限（本次因盘点已触发停止，未做该实验构建，避免无意义 15+ 分钟构建）。
- 仅尝试无颜色/无几何动态的固定模板（如 `socket.svg`、`chip*.svg`、`link_*` 中非生成部分）：构建期固定同版本 resvg 预栅格 + PNG/paeth 压紧 + 卡上资产清单；须与 `tests/golden/svg_faces.txt` 逐字节一致。
- `board_face` 单独做专项：要么实现分层覆盖率合成（处理 pattern/gradient/blur/clip）并证明任意壳色误差在现有黄金容差内，要么放弃并维持 `resvg`。

## 5. 本次变更

- 新增 `crates/slot-ui/tests/svg_inventory.rs`：只读盘点/像素基线测试（不改变任何运行时路径或资产）。
- 新增 `crates/slot-ui/tests/golden/svg_faces.txt`：252 条基线指纹。
- 未删除 `resvg/usvg/tiny-skia` 依赖，未改 `slot-ui` 业务代码，未改版本号，未构建整包。
