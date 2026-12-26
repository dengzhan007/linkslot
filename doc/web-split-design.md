# linkSlot Web端按需进程拆分详细设计（交接版）

> 状态：**设计文档，仅评估与交接；本文不授权实施、构建或发布。**
> 基线：2026-12-25，`DEV` 分支 `aa85a8b`（已落盘 W1 host字体外置、W3a/W3b 媒体helper；W4/W2按门禁停止）。
> 关联：[第二阶段拆分设计](binary-split-phase2-design.md)、[第二阶段实施记录](binary-split-phase2-progress.md)。

## 0. 给执行人的结论

推荐只做**一个按需启动的 `linkslot-web` 进程 + 共享无头业务库 + 主进程小型 WebSupervisor/实时IPC**。

- 不是把HTTP监听单独拆走而把业务留在main；那样几乎不缩体积，还增加一层转发。
- 不是把合集/导入/同步/BGM每个路由拆成微服务；一个Web daemon内部模块化即可。
- 不是常驻systemd服务；只有用户在手柄上打开Web菜单时才启动，退出Web/主程序退出时回收。
- 目标收益是**主ELF减少约0.4～0.8MB、正常预读理论省约17～34ms**，以及主程序职责/网络攻击面隔离。若只追求开机提速，这不是高优先项；若目标是独立维护/更新Web、保持主程序轻量，值得做。

当前主程序已经从不含Web拆分的W3b静态产物约17,377,080 B；Web专属符号约432KB，静态素材约4.85MB已外置，因此**不要承诺再省几个MB**。实际缩减以feature构建/剥离前后字节为准。

---

## 1. 当前真实结构（为什么不能直接搬目录）

### 1.1 生命周期

- `App::open_web()`（`crates/slot/src/app.rs` 约19370）仅在用户选择Web菜单时调用；后台`slot-web-start`线程调用`WebServer::start_with(root, canvas)`。
- `App`保存`web: Option<WebServer>`和`web_starting`；打开期间手柄停在Web弹窗，`stop_web()`关闭服务并刷新书架。
- `WebServer`是同一进程的`TcpListener` accept线程和每连接线程。Fast-Resume/普通首帧不启动它，但机器码和部分依赖仍被链接、被launcher预读。

### 1.2 主ELF当前量级（W3b二进制，nm归类，非直接可节省承诺）

| 符号类别 | 大小 | 说明 |
|---|---:|---|
| `slot::web::*`直接符号 | 431,976 B（0.412 MiB） | 路由、请求处理、Web逻辑代码 |
| mime/multipart/multer/http | 79,968 B | 多与Web有关，需最终链接验证 |
| ureq/rustls/webpki/ring | 52,660 B | 可能被主程序网络时间/同步共享，不能全算Web |
| zip/deflate/zopfli/crc/flate2 | 240,016 B | 导入/升级/合集共享，不能全算Web |
| tianma/gbastation/collection | 145,692 B | 手持本地功能仍用，不能全算Web |
| png/jpeg/image | 197,900 B | 封面/截图/日志等，主程序其他功能也用 |

另有很多泛型/std/匿名符号不归属具体crate，所以真实缩减要等主程序移除Web server实现后实测量。当前Web静态页、JS、WASM、图标已经外置在`System/linkSlot/assets/web`（约4.85MB）；拆分**不再节省这4.85MB**。

### 1.3 当前Web依赖的实时状态（必须改造成IPC）

`crates/slot/src/web/mod.rs`的`Shared`包含这些不能跨进程直接共享的字段：

- `writable`：禁止在游戏、联机、同步等状态修改卡内容；
- `developer_mode`：手持菜单与Web双向同步；
- `busy`：全局长任务互斥（同步/导入/导出只允许一个）；
- `library_changed` / `library_generation`：Web改ROM/封面/合集后通知App刷新书架；
- `clock_request`：Web提交时间设置，由App的`Power/SlotState`权威应用并持久化；
- `bgm_request`：Web提交BGM开关/曲目，由App应用并保存；
- `wallpaper_parallax/vignette`等：实时壁纸效果请求；
- `led_preview`、`led_runtime`、`led_generation`、`sfx_generation`：LED/音效预览及运行时快照；
- `tianma_status/gbastation_status/collection_status`及cancel/upload：Web发起的长任务进度/取消/上传会话；
- `canvas`：掩码编辑器/上传校验需要当前面板画布尺寸；
- `network_cache/storage_cache/library_cache`：只是Web自身读缓存，可完全随daemon迁移。

### 1.4 现有模块的反向耦合

- `app.rs`直接`use crate::web::WebServer`，每帧轮询clock/BGM/wallpaper/LED等请求；`stop_web`还会先处理最后一帧请求并检查library_changed。
- `collection.rs`调用`crate::web::roms::checked_target`。
- `sync_job.rs`、`storage_test.rs`使用`crate::web::util::{run_with_timeout,...}`。
- 游戏简介/主机详情视频解码已由W3移入`linkslot-media`；Web上传视频校验、BGM上传probe会调用媒体helper或共享headless封装，不能继续依赖父进程内存里的解码器。
- Web路由直接操作卡片文件系统，涉及ROM、封面、存档、截图、BGM、合集、mods、LED配置、日志、升级包、开发者文件管理等，不能按“只是网页静态资源”处理。

---

## 2. 目标与非目标

### 2.1 目标

1. 设备手持主`linkslot`不链接HTTP server、multipart解析和Web API路由实现。
2. Web仍是一个整体产品：一个`linkslot-web`进程提供既有URL/端口/页面/API，浏览器端尽量零改动。
3. `SlotState`实时状态只由主进程写；Web通过版本化IPC申请变更并收到结果。
4. 卡文件由无头业务库统一路径校验/原子写；游戏或联机时Web仍不可写。
5. 不常驻、不影响普通开机和Fast-Resume；helper缺失/崩溃可退化并明确报错。
6. 保留桌面/开发进程内Web后端和应急回退开关，迁移期间可A/B。

### 2.2 非目标

- 不重构Web UI/视觉、不改公开HTTP路由语义、不更改鉴权/网络暴露策略（拆分本身不等于安全加固）。
- 不拆SQLite/slot-store成数据库服务；不拆tianma/gbastation/collection成独立服务。
- 不将静态页重新内嵌；不把helper加入launcher预读。
- 不修改存档格式/云协议/ROM内容；不让Web直接持有模拟器对象或GL上下文。
- 初期不做整套权限降级/用户隔离（可列后续安全专项），但IPC和文件路径防护必须做到位。

---

## 3. 目标架构与crate边界

```text
手持 linkslot 主程序
  UI/模拟器/音频/电源/SlotState（唯一权威）
  WebSupervisor：启动、握手、reader线程、非阻塞poll、停止/回收
  web-ipc-client：小协议类型/序列化/错误码
        │ 继承的Unix socketpair（Linux设备）；开发机可为进程内fallback
        ▼
linkslot-web（按需短生命周期进程）
  HTTP监听/连接线程/上传/Range/响应缓存
  路由编排 + 本地只读缓存
  HeadlessJobManager：导入/导出/同步/transcode?（只调用共享库/白名单CLI）
  IPC客户端：状态请求、任务租约、事件上报
        ├── slot-card-ops：纯卡操作/路径校验/原子文件操作/业务校验
        ├── slot-store / slot-i18n / slot-model 等无头crate
        └── 按需调用 linkslot-media（已有视频/BGM helper，Web上传probe用）
```

### 3.1 新workspace crate建议

| crate/二进制 | 职责 | 禁止依赖 |
|---|---|---|
| `crates/slot-web-proto`（lib） | IPC信封/消息版本/错误码/共享DTO（BgmRequest、任务阶段等）；也可放主/Web共用`checked_target`签名需要的纯DTO | winit/EGL/App/Frontend/编解码器 |
| `crates/slot-card-ops`（lib） | 从当前`slot/src/web`抽出的纯无头业务：路径校验、文件/ROM/封面/存档/合集/导入导出等；供主程序本地功能和Web daemon共用 | `App`、`WebServer`、TTY/GL；允许slot-store/serde/zip/image等现有成熟依赖 |
| `crates/linkslot-web`（bin） | `linkslot-web`：把现`web/mod.rs`的HTTP循环、路由实现、缓存和任务编排迁入；只调用上面两库和无头crate | `slot`带UI/模拟器的单体rlib（避免把前端/emu链入helper） |
| `crates/linkslot-media`（已有bin） | Web上传视频/BGM probe的解码helper | 状态不变 |

主`slot`保留：

- `web_supervisor.rs`（新，替代`App.web: WebServer`）：只依赖std/TCP? 不需要TcpListener，只用UnixStream和子进程；约几十KB级。
- `web_protocol`薄client封装。
- 桌面开发用`web-inprocess` feature仍可保留旧`WebServer`路径；设备默认不编译它。

**关键：主程序仍需某些共享函数（collection的checked_target、sync util等）时，将它们移到`slot-card-ops`并双向共用，而不是让主程序继续依赖整个HTTP模块。** 否则Web代码仍会链接，字节不下降。

### 3.2 Cargo feature建议（概念，最终命名统一）

```toml
# crates/slot/Cargo.toml 概念示意
[features]
default = ["host", "media-inprocess", "web-inprocess"]
web-inprocess = []        # 桌面/开发：旧同进程WebServer
web-helper = []           # 设备：仅WebSupervisor/IPC客户端
device = ["slot-gfx/device", "linkplay/device", "external-assets", "media-helper", "web-helper"]
```

- 迁移期先允许两者并存；最终device产物用`cargo tree/nm`确认无旧server符号/独占依赖。
- 不要因为`ureq/zip/png/image`还有其他调用方就强制标optional；只有最终实测能删除的才改依赖，避免无效复杂feature。

---

## 4. 进程启动、握手与生命周期

### 4.1 启动

1. 用户打开Web菜单，`App::open_web`保持当前`WebPopup::Starting`和WiFi activity行为。
2. `WebSupervisor::start(root, canvas, dev_mode, writable, proto_version)`在后台线程启动同目录`linkslot-web`（允许测试环境变量覆盖路径，仅debug/测试；设备先验证helper属root且非组/其他可写）。
3. Linux设备推荐创建`UnixStream::pair()`；子进程继承一端fd，命令行只传`--ipc-fd <N> --proto <N> --root <root> --canvas WxH --port-start 8080 --port-end 8089`。stdout/stderr重定向到日志线程并带`slot: web:`前缀；不能把浏览器数据写stdout。
4. 子进程绑定`0.0.0.0`的8080～8089首个可用端口，读取/加载外部Web静态目录；不扫描ROM全库直到请求需要。
5. 子进程发`hello/ready {proto, build_id, pid, port, url}`。父端在独立线程阻塞读IPC，把消息送`mpsc`；App每帧`poll`非阻塞，不能卡60fps循环。
6. App转到`WebPopup::Started{url}`；若启动/握手超时（建议8～10s）或出错：kill/wait回收，沿用`start_failed`提示，`wifi_activity_finished`，不显示假URL。

> 当前同进程起点在打开后才创建监听线程；独立进程会多出exec/动态装载/字体/IPC初始化。验收把首次打开Web额外延迟作为UX预算单独记录，但不能拖正常开机。

### 4.2 停止/异常

- 关闭Web弹窗：Supervisor发送`shutdown`，等待活跃短请求收尾/任务策略（见§6）后最多2～3秒，超时kill并wait；回收fd、reader线程。保留当前stop前先处理最后一帧clock/BGM/library事件的语义：应先flush/ack所有已收到请求，再退出。
- 主进程退出/崩溃：daemon监视IPC EOF或父pid变为reparent/不存在，立即取消子helper/任务并退出；关闭socket/TCP端口。
- daemon崩溃：reader收到EOF/异常退出；App显示明确Web已断开/可重试，不无限等待，不影响手持游戏/书架。
- 重复open/close、启动中点取消（当前`web_cancel`）：不能留下两个daemon、僵尸进程、旧端口仍监听。
- 不允许自动重启循环；用户重新打开菜单才重新启动。

---

## 5. 版本化IPC契约

### 5.1 传输格式

- 双向帧：`u32 little-endian payload_len` + UTF-8 JSON对象；长度上限建议256KiB（IPC只传控制命令，不传文件/截图大块数据）。JSON便于`serde`和协议测试；若后续性能需要可改postcard，但v1不可混格式。
- 每条消息含`v: u16`、`id: u64`、`reply_to: Option<u64>`、`kind/type`和payload。未知version/未知kind：拒绝并返回结构化`unsupported`，绝不能误解码。
- 所有字符串/路径UTF-8；root启动后不可改变。payload中不传密码/token；日志不得打印完整敏感内容。

### 5.2 主→Web

| 消息 | 内容/语义 |
|---|---|
| `init` | root、canvas(w,h)、proto version、build_id、developer_mode初始值、writable初始值、media_helper同目录约定 |
| `policy` | 单调递增`policy_seq`：writable及原因、developer_mode、runtime snapshots（led_runtime/generations等） |
| `reply` | 对Web请求的成功/失败结果、错误code和用户可读消息（UTF-8） |
| `library_ack` | 主程序已刷新书架；可选仅作诊断 |
| `job_decision` | 批准/拒绝开始长任务、取消任务 |
| `shutdown` | 优雅退出请求 |

### 5.3 Web→主进程

| 消息 | 触发路由例子 | 主进程动作 |
|---|---|---|
| `ready` | 启动完成 | 保存pid/port/url，更新弹窗 |
| `state_request` | `/api/clock`、`/api/bgm/settings`、`/api/led/preview`、`/api/sfx`、wallpaper effects、developer mode切换 | 校验后用既有App方法应用；写`SlotState/Power`；回`reply` |
| `library_changed` | ROM/封面/标签/收藏/合集/mods导致库变化 | 设置主`library_changed`，必要时停止Web后刷新；回ack |
| `job_acquire` / `job_release` | 长同步/导入/导出/上传会话开始/结束 | 全局busy租约；主当前有占用或writable不允许则拒绝；granted后主界面禁用进游戏/同步等 |
| `job_progress` | 状态/取消/完成 | 更新主UI可见的进度/回调、wifi activity等，按现有字段映射 |
| `browser_activity`可选 | 连接数变化 | 仅在需要保持WiFi/省电时通知，现有`wifi_power_busy`语义迁移 |
| `fatal` | helper内部不可恢复 | App停止/显示错误 |

**单一权威原则**：Web不得直接写`slot.state`、时钟硬件、BGM player、LED硬件或实时运行快照。纯卡文件（ROM/封面/BGM文件）由card-ops原子写；需要实时状态的部分必须请求主进程。

### 5.4 请求时序/失败

- Web HTTP handler收到实时请求后分配`id`，发给main，阻塞等待`reply`或短超时（建议3s；同步配置等按现有API耗时预算）。若超时/EOF返回明确503/错误JSON，不假装已应用。
- 主进程每帧drain IPC，但clock/BGM/LED处理是内存/轻量写，保持当前延迟。不能为IPC把重库扫描搬到主线程。
- `policy_seq`防止乱序：IPC单连接保序，daemon仍检查递增；旧seq丢弃。初始化完成前HTTP路由只能返回starting/503，不服务写请求。
- 事件至少一次/幂等：`library_changed`重复无副作用；job事件带job_id，主只统计当前granted job。daemon崩溃由父回收租约。

### 5.5 写权限和长任务竞态

当前同进程用原子变量；拆进程后必须保证跨进程一致性：

1. 主程序是`writable`权威。它根据当前`web_writable()`、游戏/联机/同步状态计算，Web打开期间发生任何状态变化都推`policy`。
2. Web在每次写请求/开始上传落盘前检查本地最新lease；lease=false返回现有“请先退出游戏/同步”类错误并记录原因。
3. 开始mutating请求时daemon内部用单writer队列串行化；上传可先写临时文件（不属于卡正式状态），最终rename/commit前再次检查lease。
4. 主程序停止Web/要进入独占状态时先推lease=false，再发shutdown并等待daemon确认所有进行中的commit已结束或已取消；超时才kill。这样不会出现游戏启动同时Web把ROM改了一半。
5. 全局长任务由主`job_acquire`授予互斥；tianma/gbastation/collection/sync任务在daemon里串行，最多一个长任务。主自身也在运行的同步/安装要纳入判断，不能只看原AtomicBool。
6. 取消/关闭：job状态回`cancelled/releasing`，主收回busy；daemon线程完成当前原子写后停止，不留半成品（沿用现有staging/tmp/atomic rename流程）。

---

## 6. 路由/业务迁移分类与顺序

先从`crates/slot/src/web/mod.rs`、`api.rs`、`roms.rs`、`assets.rs`等生成完整路由清单（方法、路径、是否读/写、是否实时状态、是否长任务、依赖crate），逐项归入以下四类，不能漏更新旧页面资源里的AJAX路由。

### 6.1 类别A：完全随daemon（无main）
- 静态HTML/JS/CSS/WASM/图标、i18n、纯目录/文件浏览（含developer_mode权限）、`/api/status`里版本/本地容量可读部分。
- ROM/封面/截图/存档/合集包/日志导出等直接卡操作：用`slot-card-ops`共享实现。
- `network_cache/storage_cache/library_cache`随daemon；library_generation由daemon自己维护并随变更通知main。
- Web上传视频/BGM校验通过共享无头API→`linkslot-media` probe；helper缺失返回现有明确错误，不启动任何模拟器UI。

### 6.2 类别B：请求main实时状态/写实时状态
- `/api/clock`→main Power.set_clock+state persist，成功/失败ack。
- `/api/bgm/settings`及实时路由控制→main apply BgmRequest；文件上传/删除仍类别A但改完发library_changed。
- `/api/led*`模式/预览→main；纯配置列表读取可本地但runtime snapshot以main推送为准。
- wallpaper effects、developer_mode、log level若影响主运行时，必须双向同步/ack，不能只写文件等下次boot。
- 只读实时状态（当前电量、游戏是否运行、LED运行时）由main定期/变化时推`snapshot`，daemon缓存供`/api/status`；不能反向猜测。

### 6.3 类别C：可搬入daemon的长任务，需租约/进度
- 合集导出/上传会话、GBAtation/Tianma安装、同步任务、更新检查/下载等先逐项确认是否依赖活跃Emulator/Session或主UI确认。若依赖实时核心状态，首版仍由main通过RPC执行/只允许空闲；不要强行在daemon复制。
- 可搬的纯文件任务由daemon `HeadlessJobManager`执行，调用`slot-card-ops`/白名单外部脚本（不经shell拼接用户输入），通过`job_*`同步进度/取消。
- `/api/upgrade/apply`、重启/刷机类危险动作首版保持main决策或拒绝在活跃会话执行；绝不能因拆进程绕过现有安全门禁。

### 6.4 类别D：不迁/删除
- `App::open_host_settings`等只是复用`slot_host::ui::SettingsPage`类型，不属于Web路由；不要把host UI又链进daemon。
- Web自己的内存缓存不暴露IPC。
- 测试辅助函数可保留在合适crate，不为了测试把server链接main。

---

## 7. 安全与数据一致性

- root路径/符号链接/developer_mode越界防护沿用`roms::checked_target`等并用集中单测覆盖；拆分不能放宽。每个上传先写root内临时文件，大小上限、multipart边界、压缩炸弹/zip路径穿越检查沿用。
- IPC使用继承的socketpair，不创建全局可写socket；若用命名socket，权限0600且校验owner。daemon不监听除HTTP端口外的调试端口。
- helper验证自己与主程序同目录/同包版本；不要仅凭环境变量在release信任任意路径。`SLOT_MEDIA_HELPER`等调试覆盖编译在test/dev或校验权限。
- HTTP目前设备LAN无登录的管理接口，拆进程并不降低其固有风险；若要利用独立进程做权限降标，应另立安全阶段：评估专用用户对`/mnt/sdcard`、ALSA/GPIO/日志/升级所需capabilities；初期不偷偷改权限导致功能缺失。
- 请求日志避免token/上传正文；错误文本UTF-8经IPC/reply正确传到浏览器。
- 同一卡片只允许一个daemon实例（App保证web/web_starting互斥；daemon加进程锁/父pid校验作二道防线）。

---

## 8. 实施阶段（建议独立PR）

### S0 基线与路由清单（只读/测试）
- 在`aa85a8b`基线上保存当前主ELF stripped SHA/大小、launcher预读/首帧日志、Web打开耗时。
- 写自动路由清单测试/脚本，列出所有GET/POST/PUT/DELETE、handler、副作用、IPC分类；冻结浏览器可观察行为。
- 产出`doc/web-route-inventory.md`（本设计不代替逐项清单）。

### S1 抽公共库，不切换进程
- 新建`slot-web-proto`、`slot-card-ops`，移动`checked_target/run_with_timeout`等共享函数及DTO。
- `slot::web`反向引用改为依赖新库；桌面/设备行为不变，所有现有Web测试通过。
- 此PR静态体积应几乎不变，重点是消除环和边界。

### S2 新daemon与协议层
- 新`linkslot-web` crate承接HTTP server/路由；先在主机用独立进程+继承pipe跑通，桌面默认仍在进程内。
- 完成协议编解码、handshake、版本/长度防护、Supervisor状态机、graceful shutdown/kill回收自动测试。
- 设备构建加入`web-helper` feature但暂不切默认；两边可运行同一HTTP integration suite。

### S3 迁移设备到helper
- 先迁类别A只读/静态/文件管理，再迁类别B实时状态，再迁类别C长任务；每个子步发布开关/测试。
- `App.web`替换为`WebSupervisor`；旧`WebServer`路径仅`web-inprocess`。
- 包内提供`linkslot-web`，缺失/崩溃/错版本提示；仍保留旧feature用于应急回退。
- 真机验证Web打开/关闭/任务/刷书架/游戏抢占。

### S4 清理与交付
- 设备默认不再编译旧server；仅桌面/测试保留in-process兼容，或明确限期删除。
- 文档更新运维/端口/helper缺失排查/版本兼容表。最终报告实际主ELF缩减与整包磁盘增量。

---

## 9. 测试与验收

### 9.1 自动测试

1. **协议**：round-trip所有消息；未知version/kind、超大/截断长度、非法UTF-8、非法路径、重复id、EOF、半包关闭均不panic/不泄漏。
2. **Supervisor生命周期**：启动成功/端口耗尽/helper缺失/helper启动即退出/握手超时/运行中崩溃/父close期间的响应/重复start/stop/取消。断言无僵尸（wait完成）、无遗留监听端口/fd/线程。
3. **HTTP parity**：现有`crates/slot/src/web/tests.rs`与各路由单测尽量不改期望地跑在inprocess和helper后端；覆盖静态/i18n、范围/头、ROM/封面/存档/BGM/合集/mods/日志/开发者文件API、上传错误。
4. **实时一致性**：clock/BGM/LED/developer_mode经IPC后主状态持久化再读回一致；主不可写时所有mutating路由失败且文件hash不变；lease撤销时commit串行/取消正确。
5. **长任务**：job_acquire竞争、重复release、父崩溃后租约回收、取消/进度顺序、daemon崩溃无半写；一次只一个长任务。
6. **媒体集成**：Web上传视频/BGM probe走`linkslot-media`，helper缺失时错误与W3约定一致；不把codec链接回daemon/main除非必要。
7. `cargo check --workspace --all-targets`、各相关crate测试、shell syntax检查。

### 9.2 静态产物门禁

- 主`linkslot` arm64 device stripped产物：确认无`slot::web::`HTTP route/server符号（保留的Supervisor/proto不计）、无multipart/TcpListener Web实现；目标比W3b基线17,377,080B实际减少≥0.3～0.4MB，若<0.3MB或只省几十KB则向用户报告是否继续维护helper。
- `linkslot-web`独立strip、aarch64/GLIBC≤2.31校验；不能误把`slot-host`宽字体、GL前端/模拟器核心拖进daemon造成不必要的数十MB helper。若因复用crate不可避免需报告实际大小，评估是否进一步抽库或停止。
- `verify.sh`/`version.json`同时列main、web、media版本/哈希；dist.sh只在用户明确“构建”后改用新server产物；launcher预读保持仅main。

### 9.3 真机/用户体验预算

- **正常开机/Fast-Resume**：3～5次，确认无`linkslot-web`进程启动、WiFi不因Web常驻活动、launcher预读只读主bin；主ELF缩减后预读中位应略降，首帧/游戏帧不劣化。未实测不能写零影响。
- **首次打开Web**：记录弹窗Starting→URL可用延迟；初始建议p95≤500ms（可据真机调整），失败/取消路径明确无残留。
- **页面/API回归**：首页加载、上传大ROM/封面/存档、BGM上传播放预览、视频上传校验、合集/Log导出、mods、手机多请求并发；响应状态/JSON/头尽量与旧版一致。
- **状态/任务**：Web改时钟/BGM后立即回手持验证；游戏中/同步中写接口拒绝；Web长任务时主UI忙碌提示/取消/完成；关Web期间后台任务按产品策略取消或等待，并明确提示。
- **退出/崩溃**：正常关闭回手持书架，library变更后刷新；`kill -9 linkslot-web`主程序可恢复；`kill -9 linkslot`子进程自行退出且端口释放；重新打开可再次启动。

---

## 10. 风险与回退

| 风险 | 预防 | 回退 |
|---|---|---|
| 两进程同时写状态/卡损坏 | main唯一实时权威、policy_seq+写队列+atomic commit+job租约 | 关闭helper，启用`web-inprocess`旧路径 |
| helper启动慢/首次无响应 | 启动后先Ready再弹URL，timeout/kill，显示Starting | 旧同进程feature或提示重试 |
| helper缺失/崩溃不能访问Web | 错误弹窗/明确日志、Supervisor回收 | 重新打开/重装helper，旧后端应急 |
| 复用`slot` rlib导致daemon巨大 | 新crate只依赖headless库，检查size/nm/cargo tree | 继续抽库；不得为了省事把整个模拟器链入 |
| 端口/旧进程残留 | parent pid/pipe EOF、显式shutdown+wait、启动互斥 | kill/wait cleanup；重试 |
| 上传/导入静默行为改变 | HTTP parity suite + route inventory +真机回归 | 按路由feature退化旧后端 |
| 版本错配/浏览器缓存 | proto/build_id握手，version/manifest全列，资产同包；Web UI/daemon同版本 | 拒绝不兼容版本并回旧包 |
| 总体磁盘/首次打开反而变慢 | 报告main省字节、helper新增字节、首次打开p95，不只看预读理论 | 若总维护收益不足，停止helper保留旧同进程 |

**交付完成定义**：主设备构建不链接旧Web server且真实缩减达标；helper按需启动、状态/文件一致性/云端API回归通过；包校验完整；有独立回滚开关。本文仅设计，实施前须用户明确确认；打包/发版须用户明确说“构建”，不得自行push。
