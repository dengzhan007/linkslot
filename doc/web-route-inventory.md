# linkSlot Web 路由盘点与迁移分类（S0 基线）

> 基线：DEV `d5d1421`（W1/W3 已交付，版本 1.4.7）。自动梳理自 `crates/linkslot-web/src/web/api.rs` `ROUTES` 与 `mod.rs` 静态/页面分发（迁移后路径）；本文件是 S0 冻结清单，迁移后路由路径/方法/响应语义保持不变。

分类：**A** 纯 daemon（无 main 实时状态）；**B** 需 main 实时状态/IPC；**C** 长任务需 job 租约（daemon 内执行，main 授权/回收 busy）；**D** 不迁/危险动作（首版留 main 或拒绝）。

非 `/api/**` 路由（`mod.rs` `route_inner`）：

- 静态/页面：`GET/HEAD /`、`/index.html`、`/app.js`、`/app.css`、`/icon.svg`、`/play`、`/play/**`、`/mod-docs`、`/mod-docs/**`、`/mod-ui/**` → 全部 **A**，静态资源从卡上 `System/linkSlot/assets/web` 读/cache 或内嵌，无 main 状态。`/api/i18n` 在下方 `/api/**` 路由表中。
- 其它路径：404；未知 `/api/**` 404/405（`api::route`）。

## `/api/**` 路由表

| 方法 | 路径 | handler | 分类 | 副作用/迁移备注 |
|---|---|---|---|---|
| Get | `/api/status` | `w_status` | A | overview: version/wifi/storage/developer_mode; writable/developer_mode来自main policy快照 |
| Get | `/api/achievements` | `super::achievements::list` | A | A 读取成就缓存/徽章(cheevos) |
| Get | `/api/achievements/public` | `super::achievements::public` | A | A 读取成就缓存/徽章(cheevos) |
| Get | `/api/achievements/public/badge` | `super::achievements::public_badge` | A | A 读取成就缓存/徽章(cheevos) |
| Get | `/api/achievements/game` | `super::achievements::game` | A | A 读取成就缓存/徽章(cheevos) |
| Get | `/api/achievements/badge` | `super::achievements::badge` | A | A 读取成就缓存/徽章(cheevos) |
| Get | `/api/saves` | `w_list_saves` | A |  |
| Post | `/api/saves/delete` | `delete_save` | A | A 删除存档 |
| Post | `/api/saves/upload` | `super::save_upload::upload` | A | A 存档上传 |
| Get | `/api/shots` | `super::shots::list` | A |  |
| Get | `/api/shots/file` | `super::shots::file` | A |  |
| Get | `/api/shots/thumb` | `super::shots::thumb` | A |  |
| Post | `/api/shots/delete` | `super::shots::delete` | A | A 截屏删除 |
| Get | `/api/file` | `file_get` | A |  |
| Put | `/api/file` | `file_put` | A |  |
| Get | `/api/files` | `super::files::list` | A |  |
| Get | `/api/files/download` | `super::files::download` | A |  |
| Get | `/api/logs/export` | `w_logs_export` | A | A 导出日志(需boot_evidence) |
| Post | `/api/logs/clear` | `w_logs_clear` | A | A 清空日志 |
| Get | `/api/files/view` | `super::files::view` | A |  |
| Get | `/api/files/text` | `super::files::text` | A |  |
| Post | `/api/files/upload` | `super::files::upload` | C | C 文件上传到卡 |
| Post | `/api/files/mkdir` | `super::files::mkdir` | A |  |
| Post | `/api/files/rename` | `super::files::rename` | A |  |
| Post | `/api/files/move` | `super::files::move_entry` | A |  |
| Post | `/api/files/delete` | `super::files::delete` | A |  |
| Get | `/api/play/rom` | `super::play::rom` | A |  |
| Get | `/api/play/save` | `super::play::save` | A |  |
| Put | `/api/play/save` | `super::play::save_put` | A |  |
| Get | `/api/roms` | `w_roms_list` | A |  |
| Post | `/api/roms/delete` | `super::roms::delete_many` | A | A 批量删除+library_changed |
| Get | `/api/rom/cover` | `super::roms::cover` | A | A 写封面+删label cache+library_changed |
| Get | `/api/rom/sha256` | `super::roms::sha256_get` | A |  |
| Put | `/api/rom/cover` | `super::roms::cover_put` | A | A 写封面+删label cache+library_changed |
| Get | `/api/rom/box-front` | `super::roms::box_front_get` | A |  |
| Put | `/api/rom/box-front` | `super::roms::box_front_put` | A |  |
| Post | `/api/rom/box-front/delete` | `super::roms::box_front_delete` | A |  |
| Get | `/api/rom/intro` | `super::roms::intro_get` | A |  |
| Put | `/api/rom/intro` | `super::roms::intro_put` | A |  |
| Put | `/api/rom/video` | `super::roms::video_put` | C | media probe: linkslot-media helper probe-video --stdin；缺件明确错误 |
| Put | `/api/rom/color` | `super::roms::color_put` | A |  |
| Put | `/api/rom/model` | `super::roms::model_put` | A |  |
| Get | `/api/rom/fronts` | `super::roms::fronts_get` | A |  |
| Get | `/api/rom/fronts/index` | `super::roms::fronts_index` | A |  |
| Get | `/api/rom/front` | `super::roms::front_get` | A |  |
| Get | `/api/rom/front/template` | `super::roms::front_template` | A |  |
| Get | `/api/rom/front/default` | `super::roms::front_default` | A |  |
| Post | `/api/rom/fronts` | `super::roms::front_put` | A |  |
| Put | `/api/rom/fronts/select` | `super::roms::front_select` | A |  |
| Post | `/api/rom/fronts/delete` | `super::roms::front_delete` | A |  |
| Get | `/api/rom/fronts/project` | `super::roms::front_project_get` | A |  |
| Put | `/api/rom/fronts/project` | `super::roms::front_project_put` | A |  |
| Post | `/api/rom/fronts/copy` | `super::roms::front_copy` | A |  |
| Get | `/api/rom/fronts/export` | `super::roms::front_export` | A |  |
| Post | `/api/rom/fronts/import` | `super::roms::front_import` | A |  |
| Get | `/api/rom/zip/list` | `super::zip_import::list` | A |  |
| Post | `/api/rom/zip/extract` | `super::zip_import::extract` | C | C zip上传解包；防zip穿越 |
| Put | `/api/rom/cheat` | `super::roms::cheat_put` | A |  |
| Put | `/api/rom/cheat/upload` | `super::roms::cheat_upload` | C |  |
| Put | `/api/rom/guide` | `super::roms::guide_put` | C |  |
| Post | `/api/rom/guide` | `super::roms::guide_set` | C |  |
| Post | `/api/library/migrate` | `library_migrate` | C | C 库布局迁移 |
| Post | `/api/collection/export` | `super::collection::export` | C | C job lease；合集导出线程 |
| Get | `/api/collection/status` | `w_collection_status` | A |  |
| Post | `/api/collection/cancel` | `w_collection_cancel` | A |  |
| Post | `/api/collection/upload/start` | `super::collection::upload_start` | C | C 上传会话/临时文件 |
| Put | `/api/collection/upload` | `super::collection::upload_chunk` | C | C 上传分片；写临时文件 |
| Post | `/api/collection/upload/finish` | `super::collection::upload_finish` | C | C 最终commit前需writable/lease |
| Post | `/api/collection/upload/cancel` | `w_collection_upload_cancel` | C |  |
| Post | `/api/rom/add` | `super::roms::add` | A |  |
| Post | `/api/rom/delete` | `super::roms::delete` | A | A 删除ROM/相关资源+library_changed |
| Post | `/api/rom/rename` | `super::roms::rename` | A | A 重命名+library_changed |
| Put | `/api/rom` | `super::roms::rom_put` | A | A 上传ROM+library_changed |
| Get | `/api/sync` | `w_sync_info` | A |  |
| Post | `/api/sync/config` | `sync_config` | A |  |
| Post | `/api/sync/test` | `sync_test` | C | C job lease + 外部引擎探测 |
| Post | `/api/sync/run` | `sync_run` | C | C job lease；调用 linksave CLI白名单 |
| Get | `/api/sync/profile` | `sync_profile` | A |  |
| Post | `/api/sync/migrate` | `sync_migrate` | C | C job lease；云端迁移 |
| Get | `/api/network` | `w_network_status` | A |  |
| Get | `/api/settings` | `w_settings_info` | A | wallpaper effects需IPC写main实时状态；语言/上传上限/其他卡配置可直接写；developer_mode只读由main推policy |
| Get | `/api/link/trust` | `super::link_trust::list` | A |  |
| Put | `/api/link/trust` | `super::link_trust::save_policy` | A |  |
| Post | `/api/link/trust/entry` | `super::link_trust::save_entry` | A |  |
| Get | `/api/clock` | `clock_info` | A | main唯一权威：IPC state_request(clock_set) -> App Power.set_clock + persist；GET可读卡上配置 |
| Post | `/api/clock` | `clock_set` | A | main唯一权威：IPC state_request(clock_set) -> App Power.set_clock + persist；GET可读卡上配置 |
| Get | `/api/backdrops` | `super::backdrops::list` | A |  |
| Put | `/api/backdrops` | `super::backdrops::save` | A |  |
| Post | `/api/backdrops/delete` | `super::backdrops::delete` | A |  |
| Post | `/api/backdrops/reset` | `super::backdrops::reset` | A |  |
| Get | `/api/bezel` | `super::bezels::info` | A |  |
| Put | `/api/bezel` | `super::bezels::save` | A |  |
| Post | `/api/bezel/delete` | `super::bezels::delete` | A |  |
| Get | `/api/masks` | `super::masks::list` | A | A 遮罩文件读写(developer/protected由Shared策略) |
| Put | `/api/masks` | `super::masks::save` | A | A 遮罩文件读写(developer/protected由Shared策略) |
| Post | `/api/masks/delete` | `super::masks::delete` | A |  |
| Post | `/api/settings` | `settings_save` | A | wallpaper effects需IPC写main实时状态；语言/上传上限/其他卡配置可直接写；developer_mode只读由main推policy |
| Get | `/api/led` | `super::led::info` | A | GET含runtime快照(由main推送)；POST保存配置/模式需通知main重载(LedChanged)；preview需main执行 |
| Post | `/api/led` | `super::led::save` | A | GET含runtime快照(由main推送)；POST保存配置/模式需通知main重载(LedChanged)；preview需main执行 |
| Post | `/api/led/mode` | `super::led::switch_mode` | A |  |
| Post | `/api/led/preview` | `super::led::preview` | A |  |
| Get | `/api/sfx` | `super::sfx::info` | A | POST/mode/upload/配置预览：daemon读配置/渲染WAV；变更需通知main重载SFX配置(generation) |
| Post | `/api/sfx` | `super::sfx::save` | A | POST/mode/upload/配置预览：daemon读配置/渲染WAV；变更需通知main重载SFX配置(generation) |
| Post | `/api/sfx/mode` | `super::sfx::switch_mode` | A |  |
| Put | `/api/sfx/upload` | `super::sfx::upload` | A |  |
| Get | `/api/sfx/preview` | `super::sfx::preview` | A |  |
| Get | `/api/bgm` | `super::bgm::info` | A |  |
| Post | `/api/bgm/settings` | `super::bgm::save_settings` | A | IPC state_request(bgm_settings) -> App apply+persist；上传/删除文件为A并通知库变化? BGM文件属于卡内容 |
| Put | `/api/bgm/upload` | `super::bgm::upload` | C | media probe: linkslot-media helper probe-bgm --path；缺件明确错误 |
| Get | `/api/bgm/file` | `super::bgm::file` | A |  |
| Post | `/api/bgm/delete` | `super::bgm::delete` | A | A 删除BGM文件 |
| Get | `/api/boot-intro` | `super::boot_intro::info` | A | A卡片配置/BIOS/遮罩；bake调用slot-retro(mGBA core) |
| Post | `/api/boot-intro` | `super::boot_intro::save` | A | A卡片配置/BIOS/遮罩；bake调用slot-retro(mGBA core) |
| Put | `/api/boot-intro/bios` | `super::boot_intro::upload_bios` | A |  |
| Put | `/api/boot-intro/mask` | `super::boot_intro::upload_mask` | A |  |
| Get | `/api/i18n` | `super::i18n::info` | A |  |
| Get | `/api/network/scan` | `w_network_scan` | A |  |
| Post | `/api/crypto/encrypt` | `crypto_encrypt` | A |  |
| Get | `/api/crypto/user-key` | `crypto_user_key_info` | A | A/B 用户密钥读写(卡配置) |
| Post | `/api/crypto/user-key` | `crypto_user_key_save` | A | A/B 用户密钥读写(卡配置) |
| Post | `/api/crypto/decrypt` | `crypto_decrypt` | A |  |
| Post | `/api/network/connect` | `network_connect` | A |  |
| Post | `/api/network/save` | `network_save` | A |  |
| Post | `/api/network/forget` | `network_forget` | A |  |
| Post | `/api/log/level` | `log_level_set` | A |  |
| Get | `/api/mods` | `w_mods_list` | A |  |
| Get | `/api/mods/docs.zip` | `super::mod_docs::export` | A |  |
| Get | `/api/mods/item` | `super::mods::item` | A |  |
| Get | `/api/mods/permissions` | `super::mods::permissions` | A |  |
| Post | `/api/mods/permissions` | `super::mods::save_permissions` | A |  |
| Post | `/api/mods/item` | `super::mods::save_item` | A |  |
| Get | `/api/mods/files` | `super::mods::files` | A |  |
| Get | `/api/mods/file` | `super::mods::file_item` | A |  |
| Post | `/api/mods/file` | `super::mods::save_file` | A |  |
| Post | `/api/mods/toggle` | `super::mods::toggle` | A | A 切换启用(+库变化) |
| Post | `/api/mods/delete` | `super::mods::delete` | A | A mods删除 |
| Post | `/api/mods/uninstall` | `super::mods::uninstall` | A | A mod卸载+删文件 |
| Get | `/api/mods/action` | `super::mods::action_item` | A |  |
| Post | `/api/mods/action` | `super::mods::save_action` | A |  |
| Post | `/api/mods/action/toggle` | `super::mods::toggle_action` | A |  |
| Post | `/api/mods/action/delete` | `super::mods::delete_action` | A |  |
| Post | `/api/mods/test` | `super::mods::test` | A |  |
| Post | `/api/mods/check` | `super::mods::check` | A |  |
| Post | `/api/upgrade` | `super::upgrade::upload` | C | C 大文件spool升级包校验；apply留主程序(不在Web路由) |
| Get | `/api/packs` | `super::packs::list` | A |  |
| Post | `/api/packs/install` | `super::packs::install` | C | C 扩展包安装；写 System/linkSlot/cores 限制 |
| Post | `/api/packs/remove` | `super::packs::remove` | C | C 卸载扩展包；写卡并触发库变化 |
| Get | `/api/upgrade/status` | `w_upgrade_status` | A |  |
| Post | `/api/tianma/start` | `super::tianma::start` | C | C job lease；tianma导入线程 |
| Get | `/api/tianma/status` | `w_tianma_status` | A |  |
| Post | `/api/tianma/cancel` | `w_tianma_cancel` | A |  |
| Post | `/api/gbastation/games` | `super::gbastation::games` | C |  |
| Post | `/api/gbastation/start` | `super::gbastation::start` | C | C job lease；gba station下载/导入线程 |
| Get | `/api/gbastation/status` | `w_gbastation_status` | A |  |
| Post | `/api/gbastation/cancel` | `w_gbastation_cancel` | A |  |

## 分类汇总

- `/api/**` 路由总数：**155**（另有 `mod.rs` 的静态/页面/`mod-ui`/`play` 分发）。
- **A**：静态/i18n、只读状态/目录、ROM/封面/存档/截图/BGM 文件管理、合集/mods/日志/开发者文件等卡文件操作（固定 `X-Slot-Web: 1` + `writable` 检查 + developer_mode 越界保护不变）。
- **B**：`POST /api/clock`、`POST /api/bgm/settings`、`POST /api/led`/`/api/led/mode`/`/api/led/preview`、`POST /api/sfx`/`/api/sfx/mode`/`POST /api/sfx/upload`、`POST /api/settings` 的 `wallpaper_*` 实时 effect、`GET /api/led` (runtime snapshot)、`GET /api/status`（developer_mode/实时快照）。经版本化 IPC `state_request` → main 唯一权威应用/持久化后 `reply`；`writable`/`developer_mode` 由 main 单调 `policy` 推送；`library_changed`/`sfx_generation` 事件通知主刷新。
- **C**：同步 test/run/migrate、合集 export/上传会话、tianma/gbastation 导入、扩展包安装/卸载、升级包校验、库迁移、zip 解包、文件上传等长任务；daemon `HeadlessJobManager` 串行执行，先向 main `job_acquire` 获取全局租约，结束/取消/崩溃时 `job_release` 或 supervisor EOF 回收，保证一次仅一个全局长任务；`/api/upgrade` 只校验入库，apply/重启/刷机不在 Web 路由（D 保持 main 决策）。
- **D**：无新增；`/api/upgrade/apply` 本就不存在（旧页面断言不出现），升级应用/重启/刷机仍留主程序物理输入/菜单。
- 所有写路由继续经 `guard_write`（`X-Slot-Web:1` + `writable` 409）；daemon 写队列串行化，上传先写临时文件，最终 rename/commit 前复查 lease；main `stop_web` 先推 `writable=false` 并等待短请求收尾，超时才 kill。

## 浏览器可观察行为冻结

- 路由/方法/状态码/JSON 结构/头/缓存语义保持现状；既有 `web/tests.rs` 与路由单测迁移到 `linkslot-web` crate 后在进程内后端运行，helper/IPC 端用端到端 parity 测试覆盖。
- 静态文件仍走 `System/linkSlot/assets/web`；上传/路径校验继续使用 `roms::checked_target`/`paths` 集中规则，不放宽 developer_mode/protected/symlink 检查。
