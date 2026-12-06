# 街机联机白名单 · arcade-link

给街机「2 人联机」加游戏，或者把某个板子屏蔽掉，**不用重新刷程序**。

程序自带 18 个实测过的兜底条目（快打旋风、恐龙快打、三国志 2、圆桌骑士……）。
这个 mod 只负责在兜底之上**增删**。

## 加一个游戏

1. 先用两台机器（或 PC 上两个实例）实测：进入游戏 → 联机 → 创建/加入，
   跑满 1 分钟，两边日志里 `link: probe state=` 在同一 `linked` 帧应当一致，
   且没有 `link: desync`；
2. 在 `arcade-link.json` 里加一行；
3. 版本号 `2026.12.1` → `2026.12.2`，用 Web 的 mod 页面重新安装即可。

```json
{
  "schema": 1,
  "sets": [
    { "set": "mslug", "players": 2, "verified": "2026-12-01" },
    { "set": "sf2ce", "players": 2, "disabled": true }
  ]
}
```

| 字段 | 说明 |
|---|---|
| `set` | FBNeo 的 set 名（就是 `Games/ARCADE` 里的 zip 名，不区分大小写按原名） |
| `players` | 原机台同时游玩人数（1～4），只影响界面显示 |
| `verified` | 实测日期，方便以后回查 |
| `disabled` | `true` 表示**移除**这个条目，包括程序内置的 |

## 生效规则

```
程序内置表 → 平台包 metadata/arcade-link.json → 本 mod 的 arcade-link.json
```

后者覆盖前者。`disabled` 只能移除，不能把已经移除的再"加回来"——
要恢复内置条目，把对应那行删掉即可。

## 校验

只有同时满足下面两条的 `set` 才会生效，否则忽略并写一行日志：

1. 街机 DAT 里有这个 set；
2. `Games/ARCADE` 里确实有对应的 zip。

这样即使 mod 写错，也只会"少一个游戏"，不会让联机入口点开就报缺核心。

## 关闭

Web 的 mod 页面里关掉本 mod，或者直接删除 `linkSlot/mods/arcade-link/`，
就会回到程序内置的 18 个条目。
