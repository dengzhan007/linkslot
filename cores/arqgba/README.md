# arqGBA（GBA 第三核心，可选）

- 上游：https://github.com/Arqulation/arqGBA （v2.5，commit `17e84e839598033c006921d174bb0e72e33852bc`）
- 许可：GPL-2.0-or-later（随包附对应源码与 `licenses/arqgba-*`）
- 交付方式：LSP 扩展包，不随基础卡包分发；核心 id 为 `arqgba`，库文件名为
  `arq_gba_libretro.so`，芯片丝印 `arqGBA`。
- 功能：GBA（当前 linkSlot 仅把它作为 GBA 第三核心）；`SET_NETPACKET_INTERFACE`
  （协议 `arqGBA link 3`），`Link Mode = Separate` 时支持 Link Cable / Wireless Adapter；
  核心选项前缀为 `arq_gba_*`（如 `arq_gba_color_correction`）。
- 旧 `armgba` 配置会在读取 `selected_core.txt` 时迁移为 `arqgba`；旧 `armGBA`
  扩展包需要先卸载，再安装新的 arqGBA 扩展包。`.sav` 存档兼容，旧核心的即时存档不保证兼容。

## 构建

推荐直接使用上游发布的 aarch64 预编译核心（与 `pack.json` 的版本/来源一致）：

- 发布页：https://github.com/Arqulation/arqGBA/releases/tag/v2.5
- 资产：`arq_gba_libretro-2.5-aarch64.zip`
- SHA-256：`6ac0c85840b6cc0acf5dbe0604467f9021ab1c3c25468c02ce029c9cd8638049`
- 解压后得到 `arq_gba_libretro.so`（aarch64，GLIBC 2.29）。

也可以从源码构建：

```sh
docker run --rm --platform linux/arm64 \
  -v "$PWD:/src" -w /src rust:1-bullseye \
  sh -lc 'sh cores/arqgba/build.sh build \
    17e84e839598033c006921d174bb0e72e33852bc \
    /src/target/cores/arqgba-work \
    /src/target/cores/arq_gba_libretro.so'
```

产物：

- `target/cores/arq_gba_libretro.so`（aarch64，GLIBC 2.29）
- `target/cores/arqgba-work/arqGBA-<commit>.tar.gz`（GPL 对应源码，含 `arqulators` 子模块）

`build.sh` 也支持预置源码目录 `target/cores/arqgba-work/arqGBA/`；需要包含
`arqulators/` 子模块内容（GitHub 自动生成的 source tarball 不含子模块）。

## 打包

```sh
python3 build/pack_lsp.py \
  --meta packs/arqgba/pack.json \
  --payload System/linkSlot/cores/arqgba/arq_gba_libretro.so=target/cores/arqgba-release/unpacked/arq_gba_libretro.so \
  --out dist/packs/linkslot-pack-arqgba-v2.5.0.lsp
```