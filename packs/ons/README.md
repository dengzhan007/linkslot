# ONS extension pack

`pack.json` declares the `ons` platform and the `onsyuri` libretro core. The
book-shaped cartridge art (`ons_cart.png` / `ons_slot_back.png`) and the
installer/UI live in the app; the pack only ships the core binary.

## Building `onsyuri_libretro.so`

Upstream does not publish prebuilt libretro binaries. Build inside a Debian
bullseye arm64 container (GLIBC <= 2.31) at the pinned commit:

```
git clone --recursive https://github.com/YuriSizuku/OnscripterYuri.git
cd OnscripterYuri
git checkout 08f744b31cc1907b66a15f0402e62321a131ed81
git submodule update --init --recursive
# follow the libretro target under src/onsyuri_libretro/
```

Windows（MinGW-w64）测试用 `onsyuri_libretro.dll` 的中文路径与构建补丁、复现步骤见
`cores/onsyuri/README.md` 和 `cores/onsyuri/patches/`；Linux/arm64 发布构建不需要
应用这些 Windows 补丁。

Then package the resulting `.so` together with `pack.json`:

```
zip -r linkslot-pack-ons-v1.0.0.lsp \
  pack.json \
  System/linkSlot/cores/onsyuri/onsyuri_libretro.so
```

Fill `files[]` in `pack.json` with the `.so` path, size and sha256 before
building the final `.lsp` (same convention as `packs/arcade-neogeo/pack.json`
whose `files` array is filled by the release script).

## Runtime notes

- The app passes `onsyuri_script_encoding` before `retro_init()` and loads the
  root script path-only (`retro_load_game` receives `path`, `data` is null).
- `Games/ONS/<name>.zip` is extracted to `Games/ONS/<name>/` with a
  GBK/UTF-8 legacy-name aware reader; the zip is kept for reinstall.
- Per-game encoding and source metadata live in
  `linkSlot/Config/ons-games.json`.
- ONS does not support save states, save RAM files, netplay, cheats or
  achievements; saves are written by the core inside the game directory.
- Inserting an ONS cart in handheld mode draws a loading bar under the cart
  (85 % during the 0.73 s insert animation, creeping toward 96 % with a shimmer
  while the core is still loading, and completing only once the core is ready).