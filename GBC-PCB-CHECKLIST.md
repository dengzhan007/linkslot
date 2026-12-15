# GBC PCB 样式改造 — 待完成清单

参考图：`hardware-drafts/gbc-multicore/gbc-picker-screen-final.png`
目标：GBC 核心选择页改为参考图的实拍透壳 + 翡翠绿 PCB 风格；打开后的外壳颜色跟随用户实际自定义的卡带颜色（参考图中为透明壳）。

> 进度说明：素材烘焙与主要代码接入已完成，以下是**尚未完成 / 待验证**的工作。

---

## P0 必须完成（阻塞交付）

- [ ] **恢复可用的编译/测试环境**
  - 现状：本机只有 `stable-x86_64-pc-windows-msvc` 工具链，但缺少 MSVC 链接器（`link.exe` 被 Git Bash 的 GNU `link` 遮蔽，且无 VS Build Tools / Windows SDK），`cargo test` 在 build script 链接阶段失败。
  - 可选方案：
    - 安装 Visual Studio Build Tools（MSVC + Windows SDK）后直接 `RUSTUP_TOOLCHAIN=stable cargo test -p slot-ui --test gbc_picker_art`；
    - 或安装完整的 `x86_64-pc-windows-gnu` Rust 工具链 + MSYS2 gcc 后测试（已手动放入 GNU std 到 msvc 工具链，但 host build script 仍走 msvc，需完整 GNU toolchain）。
- [ ] **让工作区通过编译**
  - `cargo check -p slot-ui`
  - `cargo check -p slot`
  - 重点检查：
    - `crates/slot-ui/src/gbc_picker.rs` 中 `art::render_svg`、`CartFace`、`Core`、`text::*` 引用与类型；
    - `crates/slot/src/app.rs` 新增字段 `gbc_extension_face` / `gbc_standby_chip_faces` / `gbc_highlight_face` / `gbc_caret_face` 与 setter 是否完整；
    - `crates/slot/src/frontend.rs` `UiFaces` 新字段是否与 `place_ui_faces` 上传逻辑一致；
    - 移除 `draw_gbc_core_picker` 中的临时代码（`core_x` / `core_y` 目前用 `let _ = (core_x, core_y);` 占位，可删掉）。
- [ ] **修复所有编译警告 / 格式**
  - `cargo fmt --all`
  - `cargo clippy -p slot-ui -p slot`（可选但建议）

---

## P1 更新测试（与旧素材断言解耦）

- [ ] **`crates/slot-ui/tests/gbc_picker_art.rs`**
  - [ ] 尺寸断言从 `(560, 603)` 改为 `(1443, 1634)`。
  - [ ] 「灰壳 + 翡翠绿 PCB」测试改为新素材断言：
    - 外壳像素仍在、不透明、低彩度灰白，例如 `(700, 250)` ≈ `[198, 196, 194]`；
    - PCB 像素为绿色，例如 `(700, 500)` ≈ `[149, 175, 127]`；
    - 角落 `(0, 0)` alpha 为 0（白底已抠透明）。
  - [ ] 标题空白基线测试：胶囊中心 `TITLE_CENTER_X/TITLE_CENTER_Y`（约 `(675, 1305)`）空白时应为绿色 PCB 底色，而不是旧设计深蓝 ROM。
  - [ ] 动态标题测试：
    - 改动像素必须全部落在胶囊范围内（建议 `x 520..830, y 1270..1340`）；
    - 墨色断言使用新 `MARK_INK = [239, 231, 212]`（暖白丝印）；
    - 空标题 vs `"MATCHA"`、不同标题 `"MATCHA"` vs `"OOLONG"`、长标题 `"Pokemon Crystal"` 均需验证变化量。
  - [ ] 偏移/布局测试增加新几何检查：
    - `EXTENSION_X > STAGE_X + STAGE_W` 仍成立；
    - `CORE_LABEL_X/Y/W/H` 落在主板内；
    - 新选框 `CORE_FRAME_X/Y/W/H` 与 `CARET_X/Y/W/H` 落在屏幕内。
  - [ ] 建议新增：
    - `core_chip_face(Core::Mgba)` 尺寸为 `248×112`；
    - `core_chip_face(Core::Gpsp)` / `Core::Armgba` 与 mGBA 贴片不同且含中性标签墨色；
    - `extension_face()` 尺寸 `392×856`；
    - `extension_chip_face(Core::Armgba)` 尺寸 `292×280`、`extension_chip_face(Core::Gpsp)` 尺寸 `284×280`；
    - `selection_frame_face()` / `selection_caret_face()` 非全透明。
- [ ] **`crates/slot-ui/tests/picker_shell_tint.rs`**
  - [ ] GBC 用例坐标从 `(33, 301)` / `(100, 300)` 改为新图坐标：
    - 外壳取样：`(700, 250)`（或 `(400, 250)`），应被红/蓝染成对应主色；
    - PCB 不变取样：`(700, 500)`，仅改壳色时像素必须完全一致且 alpha=255。
  - [ ] 增加透明壳（`ShellFinish::Clear` / 默认 clear 色）用例，确认仍保持透明灰白观感、不引入色偏。
- [ ] **回归其他测试**
  - [ ] `crates/slot-ui/tests/board.rs`
  - [ ] `crates/slot/tests/picker_motion.rs`（GBC 开盖动画在 250.8×284.0 新矩形下是否连续、无跳变）
  - [ ] `crates/slot-ui/tests/gb_picker_art.rs`（确认 GBC lid 相关断言未受影响）
  - [ ] `crates/slot-ui/tests/cart.rs`、`render_core_boards.rs` 等如受影响一并处理。

---

## P1 实际渲染核对（必须与参考图对照）

- [ ] **启动应用 / 截取 GBC 核心选择页**（720×480 基准，另查 640 宽与方形画布居中）。
- [ ] 对照 `gbc-picker-screen-final.png` 检查：
  - [ ] 主板位置/大小：`STAGE_X≈149.3, STAGE_Y≈116, STAGE_W≈250.8, STAGE_H≈284`。
  - [ ] 右侧扩展板位置/大小：`EXTENSION_X≈458.3, EXTENSION_Y≈140, EXTENSION_W≈112.65, EXTENSION_H≈246`。
  - [ ] 底部两行提示（`Y/X`、`B/A/◀▶`）位置不溢出、不被卡片遮挡。
  - [ ] 主芯片白色圆角括号选框：粗细、圆角、投影、上方小三角位置是否贴合参考图。
  - [ ] 靶心/胶囊内动态标题：`MATCHA` 字号、垂直居中、暖白色是否接近参考图。
  - [ ] `core_chip_face(Core::Mgba)` 覆盖回主图后是否与参考完全无错位（应像素级一致）。
  - [ ] 扩展板双核心（armGBA 上 / gpSP 下）是否与参考图一致；单核心 / 空槽焊盘 footprint 是否观感自然。
  - [ ] 焦点移到扩展板待机核心时：白色选框、右侧小箭头是否正常（旋转方向、不超出屏幕）。
- [ ] **自定义壳色测试**
  - [ ] 透明壳（参考图状态）：保持透明灰白质感。
  - [ ] 红/蓝/绿等自定义纯色壳：顶盖、侧边、底边颜色一致，PCB 与金手指不被染色。
  - [ ] 改变仅壳色时，PCB 像素逐字节不变。
- [ ] **非 mGBA 主核心测试**
  - [ ] 将 gpSP / armGBA 设为主核心时，左侧芯片标签重绘为对应文字，无残影、字号位置合理。
  - [ ] （边缘场景）mGBA 作为待机模块落到扩展板时的标签重绘与空槽显示正常。

---

## P2 视觉素材细节打磨

- [ ] `stage.png` 当前约 5.1 MB（PNG filter 0 未压缩优化），评估是否改用自适应 filter 压缩以减小二进制体积；确认无肉眼损失。
- [ ] 检查 `stage.png` 抠图边缘在深色背景（`#1B1B1E`）下无白色描边/明显锯齿。
- [ ] 检查 `extension.png` 空槽 footprint 观感：焊盘/丝印线与橄榄绿板面融合度、无 Coons 填充接缝。
- [ ] 检查 `chip_label_blank.png` / `ext_gpsp_blank.png` 去字区域无残影、色块噪点自然（运行时缩放后不明显）。
- [ ] 检查 `selection_frame_face()` / `selection_caret_face()` 的 SVG 渲染：白线抗锯齿、阴影、小三角比例；必要时调 `CORE_STROKE` / `CORE_FRAME_PAD`。

---

## P2 清理临时文件与代码

- [ ] 删除 `hardware-drafts/gbc-multicore/_tmp_*.png` 共 28 个调试文件：
  `_tmp_a_leftchip.png` `_tmp_a_pill.png` `_tmp_a_rightchip.png` `_tmp_b_rightchip.png` `_tmp_body.png` `_tmp_ext_arm.png` `_tmp_ext_base.png` `_tmp_ext_blank.png` `_tmp_ext_bot.png` `_tmp_ext_comp.png` `_tmp_ext_gpsp.png` `_tmp_ext_mid.png` `_tmp_ext_top.png` `_tmp_ext_tuned.png` `_tmp_label_blank.png` `_tmp_label_mgba.png` `_tmp_main_a.png` `_tmp_probe_chip.png` `_tmp_ref_board.png` `_tmp_ref_leftchip.png` `_tmp_ref_main.png` `_tmp_ref_rightchip.png` `_tmp_shellmask.png` `_tmp_stage_full.png` `_tmp_stage_pill.png` `_tmp_tint_clear.png` `_tmp_tint_green.png` `_tmp_tint_red.png`
- [ ] 修正 `gbc_picker.rs` 注释笔误 “promoted-mCore” → “promoted mGBA”。
- [ ] 确认 `hardware-drafts/gbc-multicore/bake-gbc-runtime.mjs`、`png-lib.mjs` 是否需要随仓库保留；若保留，确认 `.gitignore` 不误忽略/或按项目惯例归档。
- [ ] 检查 `.gitignore` 当前已有 `M` 修改，确认是否本次无意改动，必要时还原。
- [ ] `git diff` 全文复查 `app.rs` / `frontend.rs` / `gbc_picker.rs`，清理旧的 GBC 注释与未用常量引用。
- [ ] 确认没有遗留旧资源引用（如旧的 `gbc_interior.png`、`upstream_board.png` 是否仍被其他模块/测试使用，再决定去留）。

---

## P3 文档与提交

- [ ] 更新 `CHANGELOG.md`（增加 GBC PCB 实拍化改造 + 外壳跟随自定义颜色条目）。
- [ ] 如有必要更新 `README-ZH-CN.md` / `hardware-drafts` 说明。
- [ ] 最终验证命令全部通过：
  - [ ] `cargo fmt --all -- --check`
  - [ ] `cargo test -p slot-ui`
  - [ ] `cargo test -p slot`
  - [ ] （如可运行）手动启动应用走查 GBC 核心选择器全流程
- [ ] 生成最终对比截图存档（可选，用于验收记录）。
- [ ] 提交 git commit（建议信息：`feat(gbc): restyle picker PCB with photographic board and cart-shell tint`）。

---

## 附：当前已改动/新增文件

**修改**
- `crates/slot-ui/src/gbc_picker.rs`
- `crates/slot/src/frontend.rs`
- `crates/slot/src/app.rs`
- `crates/slot-ui/assets/gbc/stage.png`

**新增资源（`crates/slot-ui/assets/gbc/`）**
- `stage_shell_mask.png`
- `chip_label_mgba.png`
- `chip_label_blank.png`
- `extension.png`
- `ext_armgba.png`
- `ext_gpsp.png`
- `ext_gpsp_blank.png`

**新增工具（`hardware-drafts/gbc-multicore/`）**
- `png-lib.mjs`
- `bake-gbc-runtime.mjs`
