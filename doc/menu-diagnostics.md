# 游戏内 MENU 诊断日志

用于定位“游戏里点按 MENU 偶尔不出菜单”。诊断只记录 MENU 相关输入与状态，**不改变菜单行为**：
短按仍是松手才打开，长按满 1 秒仍走退出游戏。所有行写入现有 `slot.log`，随日志包导出。

## 行格式

```text
slot: menu-diag: seq=9 t=76.8ms stage=app-track-before action=QuickMenu phase=playing utility=None ... pending_menu=false ...
```

- `seq`：全局递增序号，可跨输入线程和应用主线程排序一次按键的完整链路。
- `t`：linkSlot 应用启动后的毫秒数，与 `slot: boot:` 的应用毫秒同一基准。
- `stage`：链路位置，见下表。

## 阶段与含义

| stage | 位置 | 看什么 |
|---|---|---|
| `raw-evdev` | 输入线程解码原始事件 | `node`、`source`、`code/value`。`value=1` 按下、`0` 松开、`2` 自动重复。失败的一次按键完全没有 `raw-evdev`，说明事件没送到 linkSlot 或节点/键码不匹配 |
| `session-in` | Session 收到事件 | `source`、`slot`、按下/松开、当帧 `now`、当时 `pressed`/`custom_held` |
| `session-custom` / `session-custom-release` | 自定义快捷键接管 | MENU+某键被自定义快捷键占用，按下时丢弃 `QuickMenu`，松手被当作快捷键释放 |
| `session-map` / `session-map-drop` | 按键重映射 | 正常应看到 `Down(Menu) -> Some(Down(Menu))`、`Up(Menu) -> Some(Up(Menu))`；`None` 表示被控件映射吞掉 |
| `session-gesture` | 手势层输出 | 短按按下应为 `[QuickMenu]`，松开应为 `[MenuUp]`；若松开为空且之前出现过 `session-tick ... [Eject]`，说明达到 1 秒长按 |
| `session-tick` | 每帧手势计时 | 按住跨过 1 秒时输出 `[Eject]` |
| `session-ignore` | 非 P1 手柄 | P2–P4 的 MENU 不会打开系统菜单 |
| `session-filter` / `session-release-filter` / `session-tick-filter` | 多 P1 源去重 | 另一个 P1 源被记为仍按住 MENU 时，本次 `QuickMenu`/`MenuUp`/`Eject` 会被过滤 |
| `session-act` | 交给 App 前 | `action`、当前 phase、是否已有浮层或游戏菜单 |
| `app-track-before` / `app-track-after` | App 的 `track_hold_exit` | 比较前后状态：`pending_menu`、`hold_exit_age_ms`、`utility`（`Some((0, 0))` 即主游戏菜单）、`shader_panel`、`game_menu_open`、`power_menu`、`guide_open`、`shutting_down` 等 |
| `app-buffer` | Playing 分支 | `armed deferred menu ... pending_menu=true`：按下已成功登记为待打开 |
| `app-dismiss-*` | 自定义快捷键取消菜单 | `dismiss_in_game_menu` 清掉待打开或主菜单 |
| `app-overlay-close-*` | 关闭着色器浮层 | 浮层关闭时顺带清掉 MENU 状态；第一下 MENU 用来关浮层时不会出菜单 |
| `app-timers-clear` | 每帧清理 | 离开 Playing/Ejecting 时仍有 MENU 状态，被定时器清掉，日志带当时 phase |
| `render-menu` | 设备端首次/变化时绘制游戏菜单 | 已合成并上传游戏菜单纹理，带标题、光标、每页行数、纹理是否就绪 |
| `render-menu-rebuild` | 标签重建路径绘制 | 在重建界面下合成菜单 |
| `frontend-drop-events` | 输入轮询后丢弃 | 标签缓存重建期间 `advance` 提前返回，把这一帧轮询到的 MENU 原始事件丢弃 |

## 正常一次短按应具备的链路

```text
raw-evdev        code=0x138 value=1 (机身) / 0x13c (标准手柄)
session-in       raw=Down(Menu)
session-map      raw=Down(Menu) mapped=Some(Down(Menu))
session-gesture  mapped=Down(Menu) -> [QuickMenu]
session-act      action=QuickMenu phase=Playing ...
app-track-before action=QuickMenu ... pending_menu=false
app-track-after  action=QuickMenu ...
app-buffer       armed deferred menu ... pending_menu=true
raw-evdev        code=... value=0
session-in       raw=Up(Menu)
session-map      raw=Up(Menu) mapped=Some(Up(Menu))
session-gesture  mapped=Up(Menu) -> [MenuUp]
session-act      action=MenuUp phase=Playing ...
app-track-before action=MenuUp ... pending_menu=true
app-track-after  action=MenuUp ... utility=Some((0, 0)) utility_is_game_menu=true
render-menu      composed game menu ... texture_ready=true
```

## 失败时怎么判断

- **没有任何 `raw-evdev`**：按键事件未到 linkSlot，查硬件/驱动或节点映射；若只有 `value=1` 没有 `value=0`，松开事件丢失，之后可能出现 `session-tick [Eject]`。
- **`raw-evdev` 出现但无 `session-in`**：事件在 worker 队列到 Session 之前被丢弃，或设备节点断开；检查 `frontend-drop-events`、`slot: input` 断连日志。
- **有 `session-gesture ... [QuickMenu]` 但无 `[MenuUp]`，且随后 `[Eject]`**：按满 1 秒或松开事件晚到/丢失，走长按退出分支。
- **手势输出了 `[QuickMenu]`，App 却没有 `app-buffer`**：按下被别的界面/阶段消费。看该条 `session-act` 与 `app-track-before` 的 phase、`shader_panel`、`utility`、`game_menu_open` 等。
- **有 `app-buffer` 和 `[MenuUp]`，但 `app-track-after` 的 `utility` 仍不是 `Some((0, 0))`**：打开条件被 `utility_is_game_menu`、`power_menu`、`upgrade`、`shutting_down` 或 phase 挡住；对比该行字段。
- **`app-track-after` 已 `utility=Some((0, 0))` 且 `render-menu ... texture_ready=true` 仍看不见**：输入/菜单状态已打开，问题在渲染/合成/显示层，不在 MENU 识别。
- **菜单刚开就消失，随后出现第二次 `raw-evdev` 按下和 `session-act QuickMenu`**：第二次按下（连击、按键抖动或误触）把已开的菜单关掉；看两次 `raw-evdev` 的毫秒时间差。

## 开销与验证

- 只有 MENU 原始事件、手势输出、App 菜单相关状态或实际菜单重绘时写日志；其他按键、普通游戏帧和渲染帧不写。
- 每次短按预计十几行、约数 KB 文本同步写到 `slot.log`，会增加按键处理耗时，可能轻微影响 MENU 响应，需真机验证。日志不改变状态机，不会把不开的菜单变成打开。
- 已有会话级测试 `controller_input::p2_is_a_game_player_and_not_the_system_player` 可看到 P2 忽略与 P1 正常打开两条完整链路；真机复现仍待带此改动的包上机采集。
