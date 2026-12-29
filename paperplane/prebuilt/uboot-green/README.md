# 绿灯 U-Boot（PI12，`CONFIG_LED_STATUS_BIT=268`）

`u-boot-sunxi-with-spl.bin` 是供 H700（RG34XX）链接 Slot OS 镜像注入的预编译绿灯 U-Boot loader。
PaperPlane 官方原版 U-Boot 使用 `CONFIG_LED_STATUS_BIT=267`（PI11，红色电源/状态灯），上电后
第一时间点亮红灯；本文件改为 `CONFIG_LED_STATUS_BIT=268`（PI12，绿色电源灯），上电即亮绿灯。

- **文件大小**：558,080 字节（1090 个 512B 扇区，与官方 `v0.1.0` loader 扇区数一致，位于扇区 16–1105）。
- **SHA-256**：`56d472d1069e6f4f2ed6e971e8f6e141151b0bfec1bfb307f4a397476ffe5bcd`
  （校验文件：`u-boot-sunxi-with-spl.bin.sha256`，`inject-official-image.sh` 注入前会自动校验）。
- **来源与校验**：完全按 `paperplane/scripts/build-green-uboot.sh` 从 PaperPlane 官方 `v0.1.0`
  tag 源码树构建（默认 `SLOT_UBOOT_LED_BIT=268`），脚本末尾已通过 PaperPlane 官方
  `tools/build_loader_h700.sh check`（`OK`）以及 `CONFIG_LED_STATUS_BIT=268` 断言。
  构建所用的三份源码 tar 包 sha256 与 `chips/h700/loader/loader.json` / `packages/*/package.json`
  锁定的值逐一比对一致：
  - `u-boot` `v2026.01`：`03bb43c58d2343ee48dd191e0f181f0108425b179d84519add3a977071c3f654`
  - `tf-a` `v2.12.0`：`d95aaf292792c98035910d7e6c64ebfb297c897fef510415db1612f6d39f9223`
  - `h700-suspend-stub` `712653d1…`：`3698da9aad40c26c10f6aa31f8366158914e0a351d31f1084c6b8032147f4616`
- **镜像注入**：`paperplane/scripts/inject-official-image.sh` 在未设置 `SLOT_UBOOT_BIN` 时默认把本文件
  写入原始镜像第 16 扇区，并按 PaperPlane 官方 `loader_conf` 规则同步更新 `SYSTEM-A` 的
  `/etc/paperplane-loader`，使 `logger.sh` 的 loader 自检报告 `match=yes`。
  如需显式保留底包原版 U-Boot，可传 `SLOT_KEEP_STOCK_UBOOT=1` 或 `SLOT_UBOOT_BIN=""`。

## 如何重新生成

需要 aarch64 交叉编译器、`bison`、`flex`、`swig`、`dtc`/`fdtput`、`bc`、`libssl-dev`、`python3-pyelftools`、
`patch` 等构建工具（可参考 `.github/workflows/release.yml` 的 `green_power_led` 步骤）。

```sh
# PP_ROOT 指向 PaperPlane v0.1.0 源码目录（build-green-uboot.sh 会读取其中 loader.json / package.json）
./paperplane/scripts/build-green-uboot.sh /path/to/paperplane-v0.1.0 \
  ./paperplane/prebuilt/uboot-green/u-boot-sunxi-with-spl.bin

# 可选：把已下载的源码 tar 包放到缓存目录（sha256 校验通过后直接复用，不联网）
SLOT_UBOOT_DL_CACHE=/path/to/cache ./paperplane/scripts/build-green-uboot.sh \
  /path/to/paperplane-v0.1.0 /path/to/out.bin

# 更新 .sha256 并确认通过官方 check（脚本已内建 check，此处做旁车校验文件刷新）
(cd paperplane/prebuilt/uboot-green && sha256sum u-boot-sunxi-with-spl.bin > u-boot-sunxi-with-spl.bin.sha256)
```

在 GitHub 直连不稳定的环境下，可先按上述 sha256 从 codeload 下载同名 tar 包到 `SLOT_UBOOT_DL_CACHE`：
- `https://codeload.github.com/u-boot/u-boot/tar.gz/refs/tags/v2026.01` → `u-boot-v2026.01.tar.gz`
- `https://codeload.github.com/TrustedFirmware-A/trusted-firmware-a/tar.gz/refs/tags/v2.12.0` → `trusted-firmware-a-v2.12.0.tar.gz`
- `https://codeload.github.com/MagnominusGit/h700-suspend-stub/tar.gz/<commit>` → `h700-suspend-stub-<commit>.tar.gz`
