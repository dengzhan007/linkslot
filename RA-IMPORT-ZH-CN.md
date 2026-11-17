# RA 定义导入（工具已拆分到 linkslot_tool）

RA → linkSlot 本地定义的导入工具已拆分为独立仓库：

- 路径（本机）：`D:\workspace\linkslot_tool`
- 命令：`linkslot-ra`
- 许可：GPL-3.0-or-later

主仓库不再包含 `ra_import.py` / `ra_fetch_badges.py`；转换逻辑、徽章下载和 `.lsp`
打包都在工具仓库里。本文保留平台支持与 hash 规则，作为格式参考。

## 输入

| 输入 | 说明 |
|---|---|
| `patch.json` | **必需**：RA 完整 `PatchData`（含 `MemAddr` 条件串），由你使用的、已获授权的 RA 客户端在本地导出 |
| ROM | **必需**：用于计算本地 SHA-256 与 RA hash |
| `--api-json` | 可选：`API_GetGameExtended` 响应（标题/徽章补充） |

> 公开 Web API 的 `API_GetGameExtended` 只返回 `MemAddr` 的逻辑 MD5，不返回条件串；
> Connect API（`dorequest.php`）只面向模拟器/授权客户端。因此工具**不抓取**触发
> 逻辑，必须由用户提供本地 `patch.json`。

## 用法

```bash
linkslot-ra \
  --patch-json tmp/contra-patch.json \
  --rom "Games/FC/Contra (USA).nes" \
  --platform FC \
  --badges-dir tmp/badges \
  --out dist/packs/linkslot-pack-ra-1447-v1.0.0.lsp
```

可选：

- `--url https://retroachievements.org/game/1447`：核对 ROM 的 RA hash 是否为官方 dump；
- `--remap addr.json`：人工校对地址后做重映射（汉化 ROM 用）；
- `--no-network` / `--no-badges`：完全离线只出定义。

完整参数见工具仓库的 `README.md`。

## 输出

```
linkSlot/Achievements/defs/<平台>/<ROM stem>.json
linkSlot/Achievements/badges/<平台>/<sha256>/<成就ID>.png   # 有徽章时
```

设备端由 `crates/slot/src/cheevos.rs` 加载定义，按 `platform + sha256` 匹配，
rcheevos 求值后把解锁记录写到 `linkSlot/Achievements/games/<平台>/<sha256>.json`。

## 平台与 hash 规则

| 平台 | RA hash | 设备求值 |
|---|---|---|
| FC/NES | 去 16 字节 iNES 头的 MD5 | ✅ 已支持 |
| SFC/SNES | 有 512 字节 copier 头时去掉，再 MD5 | ✅ 0x7E0000 WRAM fallback（待真机） |
| GB / GBC / GBA | 整文件 MD5 | ✅ SET_MEMORY_MAPS（mgba/gpsp，待真机） |
| MD | 暂不支持 hash（header 规则待核对） | ⏳ 64KB fallback 已写，待真机 |

## 汉化 ROM 提醒

`MemAddr` 里的内存地址不会自动适配汉化 ROM。只改文本/字库的汉化通常地址不变；
改了 PRG/数据表/bank 的汉化需要人工用调试器定位新地址，再通过 `--remap` 或直接
修改定义。单条成就解锁不能证明地址全部正确，需做反向测试和多成就交叉验证。
