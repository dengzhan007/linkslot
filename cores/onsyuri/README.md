# onsyuri（ONS 扩展包核心）

- 上游：https://github.com/YuriSizuku/OnscripterYuri （`v0.7.7beta`，commit `08f744b31cc1907b66a15f0402e62321a131ed81`）
- 许可：GPL-2.0-or-later（发布包需附对应源码与许可证；`licenses/` 需补 `onsyuri-NOTICE`）
- 交付方式：LSP 扩展包，不随基础卡包分发；核心 id 为 `onsyuri`，库文件名为
  `onsyuri_libretro.so`（Android/Linux）或 `onsyuri_libretro.dll`（Windows 测试版）。
- 上游 6 个子模块（`SDL`、`SDL_image`、`SDL_mixer`、`SDL_ttf`、`bzip2`、`lua`）固定在
  OnscripterYuri 仓库记录的子模块提交上，构建前需要 `git submodule update --init --recursive`。

## Linux / Android 构建（发布包）

上游 libretro 构建默认目标为 Linux / Android：使用符号链接组装 `SDL2/*.h`，链接
`-lm -pthread` 并走 Linux 线程/定时器实现。**不要**应用下面的 Windows 补丁，按上游
`src/onsyuri_libretro/` 的 CMake 工程交叉编译即可（arm64 发布包在 Debian bullseye
容器中构建，控制 GLIBC ≤ 2.31）。

## Windows（MinGW-w64）构建与中文路径补丁

上游的 libretro 构建脚本没有 Windows 分支：CMake 依赖 `ln -s` 语义的
`file(CREATE_LINK ... SYMBOLIC)`、链接脚本 `-Wl,--version-script=...` 和
`-lm -pthread`，并且 `SDL_config.h` 固定为 pthread/UNIX timer；`retro_load_game`
里的 `stat()`/`chdir()` 使用窄字符路径，在中文 Windows 下遇到 `Games/ONS/星之梦`
这类 UTF-8 目录名会失败。Windows 使用的 `onsyuri_libretro.dll` 必须在同一上游提交
上叠加以下两个补丁（放在 `patches/` 下，随对应 GPL 源码一起交付）：

| 补丁 | 应用位置 | 内容 |
| --- | --- | --- |
| `patches/0001-windows-mingw-build-and-utf8-path.patch` | OnscripterYuri 仓库根 | `CMakeLists.txt` 增加 `.dll` 输出分支（拷贝 `SDL2` 头文件、Windows 线程/定时器源文件、`--export-all-symbols`、静态链接 libgcc/libstdc++、`winmm`）；`deps/SDL_config.h` 切到 Windows 线程/定时器与 generic cond；`libretro.cpp` 在 `_WIN32` 下用 `MultiByteToWideChar + SetCurrentDirectoryW` 实现 `_wchdir_utf8()`，`retro_load_game` 用它切换游戏目录 |
| `patches/0002-sdl-win32-generic-cond.patch` | `src/onsyuri_libretro/deps/SDL` 子模块根 | `src/thread/windows/SDL_syscond_cv.c` 打开 `SDL_THREAD_GENERIC_COND_SUFFIX`，与 `SDL_config.h` 中的 generic cond 配置配套 |

### 复现 Windows 核心

```sh
git clone --recursive https://github.com/YuriSizuku/OnscripterYuri.git
cd OnscripterYuri
git checkout 08f744b31cc1907b66a15f0402e62321a131ed81
git submodule update --init --recursive

# 在仓库根应用补丁 1，在 SDL 子模块根应用补丁 2
git apply /path/to/linkslot/cores/onsyuri/patches/0001-windows-mingw-build-and-utf8-path.patch
git -C src/onsyuri_libretro/deps/SDL apply /path/to/linkslot/cores/onsyuri/patches/0002-sdl-win32-generic-cond.patch

cmake -S src/onsyuri_libretro -B build-mingw -G "Unix Makefiles" \
  -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc-posix \
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++-posix
cmake --build build-mingw -j
```

产物为 `build-mingw/onsyuri_libretro.dll`，放到
`System/linkSlot/cores/onsyuri/onsyuri_libretro.dll` 即可被 linkSlot 的 PC 版加载。
2026-12-21 真实核心回归使用的构建来源：上游 `08f744b31cc1907b66a15f0402e62321a131ed81`
+ 上述补丁，SHA-256
`5f862442b4c6fca80b3b375120992734b6d5e02ff1176b5e4c0ce275cc1b757c9`（4,350,515 bytes）。

验证中文路径修复时，隔离根应包含含中文名的 `Games/ONS/<中文游戏名>/` 目录（例如
`星之梦`）；启动后日志应出现 `slot: ons load: script=...` 且核心成功加载 `nscript.dat`，
若补丁缺失则 `retro_load_game` 会失败并在核心日志报 `chdir failed` / `stat` 错误。