# GBC PCB 样式改造 — 完成记录

参考图：`hardware-drafts/gbc-multicore/gbc-picker-screen-final.png`（草稿目录未随仓库提交，本机不存在；验收以已提交的烘焙资产、清单几何数值和实际运行截图为准）。
目标：GBC 核心选择页改为实拍透壳 + 翡翠绿 PCB 风格；打开后的外壳颜色跟随用户实际自定义的卡带颜色（参考图中为透明壳）。

> 2026-12-15 收尾：P0 / P1 / P2 与文档已完成；保持 `1.3.10` 版本号，未打包、未推送。
> 运行验收截图与说明：`doc/gbc-photo-runtime/`（9 张 720×480 / 640×480 / 720×720 客户区实拍运行图）。

---

## P0 必须完成（阻塞交付）

- [x] **恢复可用的编译/测试环境**
  - 本机 Windows MSVC stable 现可直接编译、链接、运行测试与调试二进制；原“缺 MSVC 链接器”记录已过时，无需更换 GNU 工具链。
- [x] **让工作区通过编译**
  - `cargo check -p slot-ui -p slot`、`cargo build -p slot --bin slot` 通过，无错误；调试构建运行版本为 `linkslot 1.3.10 (43744b)`。
  - `gbc_picker.rs` 的 SVG 选框/三角、`CartFace`、`Core`、文字字模引用已实测编译运行；`UiFaces` / `place_ui_faces` / `set_gbc_art_faces` 字段与 setter 全链路有效。
  - `draw_gbc_core_picker` 已删除 `core_x/core_y` 占位与 `let _ = (core_x, core_y);`，并使用正确偏移把标签、选框、三角、扩展板绑定到画布。
- [x] **修复所有编译警告 / 格式**
  - 改动的源码与测试文件已用 `rustfmt --edition 2021` 整理，编译无新增警告；`cargo clippy -p slot-ui -p slot --lib` 在 gbc_picker.rs / face_builder.rs 及本次 GBC app 代码无诊断。
  - 全仓 `cargo fmt --all -- --check` 与 clippy 仍有其它模块的大量既有未格式化/风格告警，本次不为无关模块制造大范围格式 diff；详见 P3。

---

## P1 更新测试（与旧素材断言解耦）

- [x] **`crates/slot-ui/tests/gbc_picker_art.rs`**：7 项全部通过。
  - [x] 尺寸断言 `(1443, 1634)`，RGBA 字节长度正确。
  - [x] 新透明壳 + 翡翠绿 PCB 断言：`(700,250)`≈`[198,196,194]` 不透明低彩度；`(700,500)`≈`[149,175,127]` 绿色；`(0,0)` alpha=0；另守护 880 个半透明边缘像素不再带白底溢色。
  - [x] 标题空白基线：空 stem 与 `"MATCHA"` 不同，`TITLE_CENTER` 中心为绿色 PCB 底而非旧深蓝 ROM。
  - [x] 动态标题：空 vs `"MATCHA"`、`"MATCHA"` vs `"OOLONG"`、`"Pokemon Crystal"` 均验证明显变化量；改变像素全部位于胶囊 `x 520..830, y 1270..1340`；实心墨色等于 `MARK_INK=[239,231,212]`，且重复构建确定一致。
  - [x] 新几何：`EXTENSION_X > STAGE_X + STAGE_W`（含沟槽间距）；标签、选框、三角均落在各自应在的主卡/屏幕内；额外验证三种画布整组居中与提示行不越界。
  - [x] 新增贴片尺寸/颜色/非空：mGBA/gpSP/arqGBA `core_chip_face` 均 `248×112`，替代核心与 mGBA 及彼此不同且含 `CHIP_INK`；`extension_face()` `392×856`；arqGBA `292×280`、gpSP/mGBA 待机 `284×280`；selection frame/caret 非透明且含白色墨。
- [x] **`crates/slot-ui/tests/picker_shell_tint.rs`**：3 项全部通过。
  - [x] GBC 外壳取样改 `(700,250)`，红/蓝染成对应主色，另加绿色外壳主色断言；PCB `(700,500)` 仅改壳色时 RGBA 与照片逐字节一致且 alpha=255。
  - [x] 新增显式 `ShellFinish::Clear` 用例（中性色与带陈旧红色值两种）保持 `[198,196,194]` 附近灰白、低色差、无紫偏；PCB 完全不变。实机透明壳前盖也改用未染色原图正面，观感一致。
- [x] **回归其他测试**
  - [x] `board.rs` 34/34；`gb_picker_art.rs` 5/5；`cart.rs` 34/34；`render_core_boards.rs` 1/1、`render_board.rs` 1/1。
  - [x] `crates/slot/tests/picker_motion.rs` 5/5（含 GBC）：开盖首帧、滑动、上升、静止全程不透明，连续 morph 最终落在 `250.8×284.0` 新主卡矩形。
  - [x] `crates/slot/tests/app.rs` 的 GBC 相关 5 项全部通过：共享副板核心清单与持久化交换、扩展板/标签/待机贴片/括号/三角位置、仅 mGBA 空槽、非 mGBA 晋升后主板与待机贴片替换、640 宽与方形画布叠加层仍贴合。

---

## P1 实际渲染核对

- [x] **启动应用 / 截取 GBC 核心选择页**：调试二进制在隔离卡根下实际启动，`SLOT_SCRIPT` 走 Start、Right 等输入；存证 `01-clear-shell-720x480.png`、`08-clear-shell-640x480.png`、`09-clear-shell-720x720.png`。
- [x] 对照已提交的烘焙资产与清单目标检查：
  - [x] 主板位置/大小：`STAGE_X=149.3, STAGE_Y=116, STAGE_W=250.8, STAGE_H≈283.997`，基准截图与居中画布均符合。
  - [x] 右侧扩展板：`EXTENSION_X=458.3, EXTENSION_Y=140, EXTENSION_W≈112.654, EXTENSION_H=246`，与主卡独立、不与主板相接。
  - [x] 底部提示：`Y 切换联网芯片 / X 切换前盖` 在 `LEGEND_Y-26`，主行 `B 取消 / ◀▶ 选择 / A 确认` 在 y450；720×480、640×480、720×720 均完整不溢出、不被卡片遮挡。只有 mGBA 时主行只保留 B 取消。
  - [x] 主芯片白色圆角括号：实测 `CORE_STROKE≈1.70`、`CORE_FRAME_PAD=3` 的 SVG 抗锯齿自然、软阴影可见；焦点在 gpSP 时括号移到下槽并让该模块提亮抬升，下指三角正确旋转为向右。640 宽与方形画布修复后与芯片严格对位。
  - [x] 胶囊动态标题：`MATCHA` 暖白、居中清晰；较大字模按暖白丝印覆盖，复核缩放后不溢出胶囊。
  - [x] `core_chip_face(Core::Mgba)`：mGBA 摄影标签在 720/640/方形均与底图自带的 mGBA 字模重合，无重影；640 宽首轮实拍发现偏移后已修复并新增自动回归。
  - [x] 扩展板双核心（arqGBA 上 / gpSP 下）与烘焙裁剪一致；只装 gpSP、只装 mGBA 的空槽实拍已核对（`06`、`07`）：空焊盘/丝印线来自干净橄榄绿底板，未见填充接缝或旧描边叠层。
  - [x] 焦点移到扩展板待机核心：白色括号、右侧小箭头方向正常、完整在屏（`03-focus-on-gpSP-standby.png`）。
- [x] **自定义壳色测试**
  - [x] 透明壳（参考图状态）：主卡开封面与顶盖均保持透明灰白实拍质感，无半透明紫偏（`01`）。
  - [x] 红色 `#c2332e solid` 实机截图 `02-custom-red-720x480.png`：顶盖、透明前盖风格件、侧边、底边均呈同一红色系；PCB 与金手指不被染。红/蓝/绿纯色主卡的壳体贴图另由 `picker_shell_tint` 自动验证；同一 `cart_face` 着色律用于顶盖。
  - [x] 仅壳色变化时 PCB RGBA 逐字节不变：`picker_shell_tint` 对红/蓝正式断言，Clear 对 `[149,175,127,255]` 原像素断言。
- [x] **非 mGBA 主核心测试**
  - [x] gpSP 实机为主（`04-active-gpSP-mGBA-standby.png`）与 arqGBA 实机为主（`05-active-arqGBA-stamped-standbys.png`）：左侧芯片分别重绘 `gpSP` / `arqGBA`，原有 mGBA 摄影字完全消失；长名自动缩小但清晰可读，无残影或越出芯片。
  - [x] 边缘场景：gpSP 或 arqGBA 升为主后 mGBA 落到副板；`04` 实机可见下槽 `mGBA` 已清掉原 gpSP 字；`05` 上槽改烤 gpSP、下槽改烤 mGBA，放大检查无明显旧字残影/色块接缝。

---

## P2 视觉素材细节打磨

- [x] `stage.png` 无损重编码：5,113,513 → 3,447,419 字节（约 −32.6%）；RGBA、尺寸、alpha 与不透明内部像素保持，只优化 zlib/PNG 自适应 filter，经验证不改观感。原始及最终解码像素哈希校验已做。
- [x] 深色底 `#1B1B1E` 边缘检查并处理：880 个半透明轮廓像素原本为白底混色（alpha 150、RGB 偏亮暖白），会造成细奶油色描边。按白底反解前景色并保留覆盖 alpha，去除白底贡献；放大复查圆角、顶部、右侧、底边均无白线/明显锯齿，仅保留自然塑料高光。运行时 PNG 重编码与上述清理一并生效。
- [x] `extension.png` 空槽 footprint：检查原图、mGBA 单核心与 gpSP 单待机两状态；两片 QFP 焊位/丝印与橄榄绿渐变自然融合，透明圆角干净，无 Coons 填充线或接缝。
- [x] `chip_label_blank.png` / `ext_gpsp_blank.png` 去字区域：gpSP、arqGBA、mGBA 三种运行时标签及放大图检查；环氧底噪点连续，无明显残影、硬色块或旧字透出。
- [x] `selection_frame_face()` / `selection_caret_face()`：实拍检查 720/640/方形下白线平滑、外阴影柔和、三角比例适中；`CORE_STROKE` / `CORE_FRAME_PAD` 现有值无需再调。

---

## P2 清理临时文件与代码

- [x] `hardware-drafts/gbc-multicore/_tmp_*.png`：该草稿目录在工作树与提交中均不存在，无可删调试文件；未伪造或重新引入。
- [x] `gbc_picker.rs` 注释笔误已改为 “promoted mGBA”（无连字符）；同步清理旧的灰内壳/深蓝核心/outline socket/共享板过期注释与重复提示行说明。
- [x] `hardware-drafts/gbc-multicore/bake-gbc-runtime.mjs`、`png-lib.mjs`：目录不存在、未被跟踪，没有需要提交的脚本；生产资源已烘焙并随仓库提交，运行时不依赖草稿脚本。
- [x] `.gitignore`：`/hardware-drafts` 已在前序提交 `50e3214` 中提交；收尾开始及结束均无未提交 `.gitignore` 改动，不误还原。另删除本地忽略的旧 `.planning/export_gbc_pcb_assets.py`，避免旧灰壳生成器误覆盖新摄影资产。
- [x] `app.rs` / `frontend.rs` / `gbc_picker.rs` 全文与 diff 复查：移除占位变量、修复偏移叠加、更新渲染器文档、保留前端已有 `UiFaces` 接入；无旧 `mCore` / navy core / 第四版灰内壳描述。
- [x] 旧 `gbc_interior.png`（60,045 B）与 `upstream_board.png`（113,238 B）在生产代码/测试中无引用，已从 `crates/slot-ui/assets/gbc/` 删除；`NOTICE` 与 `licenses/slot-gbc-art-NOTICE.txt` 已改写为 linkSlot 本次新摄影风 GBC 美术的清单与来源说明，不再声称旧上游衍生。

---

## P3 文档与提交

- [x] `CHANGELOG.md`：在现有 `v1.3.10` 下增加 GBC 摄影实拍化、动态标题、核心重烤、透明/自定义壳色、跨画布对位与 PNG/边缘/许可维护条目；未升版本。
- [x] `README-ZH-CN.md`：更新 2.3 核心选择（GBC 独立副板、gpSP/arqGBA 待机与晋升）、5.5 按键、12.3 GBC Clear 与自定义色规则。
- [ ] 最终验证命令全部通过：GBC 相关新增/回归与手动走查全部通过，但全仓仍有以下**本次改动之前即存在、与 GBC 无关**的基线问题，未越权改无关基线：
  - [ ] `cargo fmt --all -- --check`：基线未格式化文件很多（如 collection_plate.rs、conflict.rs、visual_shelves.rs 及其它模块）；本次改动文件单独 rustfmt 检查通过，未对全仓运行写入式 `cargo fmt --all`。
  - [ ] `cargo test -p slot-ui`：库内测试及大多数集成测试通过，唯一看到的是 `golden::the_wide_faces_match_the_golden_hashes` 的 `about` 摘要过期；`about_face` 直接嵌入 `CARGO_PKG_VERSION`，当前包已是 `1.3.10` 而 golden 未重签，本次未改版本或 about；GBC 相关测试均通过。之后单独复跑 `board/cart/gb_picker_art/gbc_picker_art/picker_shell_tint/render_board/render_core_boards` 全绿。
  - [ ] `cargo test -p slot`：完整运行到 `gpsp` 集成测试时仅 `a_game_boy_carts_gpsp_line_is_dropped_and_it_runs_on_the_platform_default` 失败；日志显示 GB 现在实际走 gpsp，这是既有 GB 副核心语义变更留下的旧断言，本次未改 GB 选择逻辑。GBC app 5/5、picker_motion 5/5 定向复跑全绿。
  - [x] 可选 `cargo clippy -p slot-ui -p slot --lib`：命令正常完成，存在其它模块既有风格告警 27+105 条，本次改动文件无新增诊断；未做无关全仓清理。
- [x] 手动启动应用走查 GBC 核心选择器：透明壳、红色自定义壳、焦点移到待机、gpSP 主核心、arqGBA 主核心、仅 mGBA、单 gpSP 待机、640×480、720×720 共 9 组实拍，详见 `doc/gbc-photo-runtime/README.md`。
- [x] 最终运行截图已存档到 `doc/gbc-photo-runtime/`（忽略目录，不污染产品提交）。
- [x] 提交 git commit：建议信息 `feat(gbc): restyle picker PCB with photographic board and cart-shell tint`；只提交本地，不执行 `git push`，不打标签、不构建发行包。

---

## 附：本次最终改动文件

**修改**
- `crates/slot-ui/src/gbc_picker.rs`（透明壳保持、注释清理/格式化；主要摄影实现已在前序提交）
- `crates/slot-ui/assets/gbc/stage.png`（无损压缩 + 透明边去白底污染）
- `crates/slot/src/app.rs`（删除占位变量、修复标签/选框/三角随画布偏移、更新文档注释）
- `crates/slot/src/face_builder.rs`（Clear GBC 顶盖用未染色原图，自定义色继续跟壳色）
- `crates/slot-ui/tests/gbc_picker_art.rs`
- `crates/slot-ui/tests/picker_shell_tint.rs`
- `crates/slot/tests/app.rs`
- `CHANGELOG.md`、`README-ZH-CN.md`、`NOTICE`、`licenses/slot-gbc-art-NOTICE.txt`

**删除**
- `crates/slot-ui/assets/gbc/gbc_interior.png`
- `crates/slot-ui/assets/gbc/upstream_board.png`

**生产资源（`crates/slot-ui/assets/gbc/`）**
- `stage.png`、`stage_shell_mask.png`、`chip_label_mgba.png`、`chip_label_blank.png`、`extension.png`、`ext_armgba.png`、`ext_gpsp.png`、`ext_gpsp_blank.png`
