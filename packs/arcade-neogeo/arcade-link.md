# 街机联机白名单（arcade-link.json）

这个文件就是街机联机白名单本体，**随街机平台包一起下发**，app 里没有内置表。
`packs/arcade-neogeo/pack.json` 的同级 `arcade-link.json` 会被打包到：

```
System/linkSlot/extensions/platforms/arcade-neogeo/metadata/arcade-link.json
```

## 为什么放在包里

- 白名单是"这批 set 实测过两机锁步"的结论，必须和 **FBNeo 核心版本**配套：
  存档布局一改，旧名单就可能脱步。核心和白名单同包更新，避免"新核心 + 旧名单"。
- 更新名单不用发 app 版本，重打平台包即可；开发机仍可用
  `linkSlot/mods/arcade-link/arcade-link.json` 覆盖。

## 收录标准

1. 双人**同时**游玩（不是轮流）；
2. 驱动有完整存档，副机可接管；
3. 掌机 CPU 跑得动（PC 上留足余量）；
4. 通过 `crates/slot-retro/examples/det_probe.rs`：主机存档 → 副机接管 →
   600 帧、每 60 帧比对状态签名，全部一致。

## 数据来源

- `2026-12-01`：两实例 TCP 锁步 soak + 无头探针全库筛选（312 个 set）。
- `2026-12-03`：`Games/ARCADE/街机横版游戏甄选` 批次复测。其中 PGM 家族
  （`kov` / `kov2` / `kovsh` / `olds` / `theglad` / `dmnfrnt` …）必须配合
  `build/fbneo-pgm-ncyclesdone-scan.patch` 重编的 FBNeo 核心才通过；
  `cyborgforce` / `slapshot` 为 2P；`lightbrj` 复测不稳定，已排除。

每个条目带 `verified` 日期；`players` 是机台座位数（4 人房要求 `players >= 4`）。

## 修改方式

- 正发布路径：改本文件 → 重打街机平台包（`build/README.md` 的 arcade 命令已带
  `arcade-link.json` payload）；
- 开发/临时：卡上 `linkSlot/mods/arcade-link/arcade-link.json`（schema 相同，
  `disabled: true` 可禁用某个 set）。
