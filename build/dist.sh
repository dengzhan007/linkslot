#!/bin/sh
# 唯一出包入口（P2-04）。
#
#   build/dist.sh [h700|host] [选项]
#
# 选项：
#   --out DIR          产物目录（默认 artifacts/linkslot）
#   --build-dir DIR    Cargo 中间目录（默认 target/dist-build）
#   -j, --jobs N       Cargo 并行度
#   --no-cores         复用已有核心，不重新取/编（产物不能作为发布包）
#   --no-package       只组装，不生成 zip
#   --release          出包时执行发布门槛（verify --release：许可证/对应源码/GLIBC）
#   --dry-run          只打印将执行的命令
#   --in-container     内部使用：已在构建容器中
#
# 环境变量：DOCKER_IMAGE / DOCKER_PLATFORM / JOBS / REGISTRY
#
# 包名：DEV 分支出包不加版本号，用 dev 小版本号：
#   linkslot-v<Cargo.toml 版本>-dev-<三位>-h700.zip（例如 linkslot-v1.2.14-dev-001-h700.zip）
#   NNN 记在 dist/dev-build.txt（"<版本> <构建号>"），同一基础版本内递增，版本变化时重置为 001；
#   其它分支仍出 linkslot-v<版本>-h700.zip。新语义版本只由 test 分支构建。
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd -P)
TARGET=h700
OUT="$ROOT/artifacts/linkslot"
BUILD="$ROOT/target/dist-build"
JOBS=${JOBS:-}
NO_CORES=0
NO_PACKAGE=0
RELEASE=0
DRY=0
IN_CONTAINER=0

DOCKER_IMAGE=${DOCKER_IMAGE:-rust:1-bullseye}
DOCKER_PLATFORM=${DOCKER_PLATFORM:-linux/arm64}
REGISTRY=${REGISTRY:-ghcr.io/luguiyi/linkslot-build}

SLOT_BUILD_DATE=${SLOT_BUILD_DATE:-$(date -u +%Y-%m-%d)}
export SLOT_BUILD_DATE
if command -v git >/dev/null 2>&1; then
	SLOT_GIT_HASH=${SLOT_GIT_HASH:-$(git -C "$ROOT" rev-parse --short=7 HEAD 2>/dev/null || true)}
	[ -n "${SLOT_GIT_HASH:-}" ] && export SLOT_GIT_HASH
	SLOT_GIT_BRANCH=${SLOT_GIT_BRANCH:-$(git -C "$ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null || true)}
	[ -n "${SLOT_GIT_BRANCH:-}" ] && export SLOT_GIT_BRANCH
fi

say() { printf '==> %s\n' "$*"; }
warn() { printf '警告：%s\n' "$*" >&2; }
die() { printf '错误：%s\n' "$*" >&2; exit 1; }
run() {
	if [ "$DRY" = 1 ]; then
		printf '  [dry]'; for a in "$@"; do printf ' %s' "$a"; done; printf '\n'
	else
		"$@"
	fi
}

usage() {
	cat <<'EOF'
用法：build/dist.sh [h700|host] [选项]

  h700   生成 SD 卡整包（默认）
  host   只构建桌面版可执行文件，不碰核心、不出卡包

选项见脚本头部注释。
EOF
}

for arg in "$@"; do
	case "$arg" in
	-h | --help) usage; exit 0 ;;
	--dry-run) DRY=1 ;;
	--in-container) IN_CONTAINER=1 ;;
	esac
done

while [ $# -gt 0 ]; do
	case "$1" in
	h700 | host) TARGET=$1 ;;
	--out) shift; OUT=$1 ;;
	--out=*) OUT=${1#--out=} ;;
	--build-dir) shift; BUILD=$1 ;;
	--build-dir=*) BUILD=${1#--build-dir=} ;;
	-j | --jobs) shift; JOBS=$1 ;;
	--jobs=*) JOBS=${1#--jobs=} ;;
	--no-cores) NO_CORES=1 ;;
	--no-package) NO_PACKAGE=1 ;;
	--release) RELEASE=1 ;;
	--dry-run | --in-container | --release) ;;
	-h | --help) usage; exit 0 ;;
	*) die "未知参数：$1" ;;
	esac
	shift
done

abs() { case "$1" in /*) printf '%s\n' "$1" ;; *) printf '%s/%s\n' "$ROOT" "$1" ;; esac; }
OUT=$(abs "$OUT")
BUILD=$(abs "$BUILD")

# ---------- host：桌面构建 ----------
if [ "$TARGET" = host ]; then
	command -v cargo >/dev/null 2>&1 || die "找不到 cargo"
	say "构建桌面版 slot"
	run cargo build --release -p slot
	say "构建桌面版 linksave-ext（扩展：mods / 成就 / 时长）"
	run cargo build -p linksave-ext
	say "完成：target/release/slot.exe（或 slot）"
	exit 0
fi

# ---------- h700：设备整包 ----------
HOST_OS=$(uname -s)
HOST_ARCH=$(uname -m)
NATIVE=0
if [ "$HOST_OS" = "Linux" ]; then
	case "$HOST_ARCH" in aarch64 | arm64) NATIVE=1 ;; esac
fi

# PaperPlane rootfs 为 Debian 13（glibc 2.41）；本机 glibc 高于 2.41 时走容器构建。
if [ "$NATIVE" = 1 ] && command -v ldd >/dev/null 2>&1; then
	version=$(ldd --version 2>&1 | head -n 1)
	glibc=${version##* }
	if [ -n "$glibc" ]; then
		newest=$(printf '%s\n2.41\n' "$glibc" | sort -V | tail -n 1)
		[ "$newest" = "2.41" ] || { say "本机 glibc $glibc > 2.41，改用容器"; NATIVE=0; }
	fi
fi

if [ "$NATIVE" = 0 ] && [ "$IN_CONTAINER" = 0 ]; then
	# The engine comes from outside the repo on this host, so both the binary
	# and (optionally) the LinkSave checkout are mounted into the container and
	# pointed at with container paths.  Without this the inner build would die
	# at "必须设置 LINKSAVE_SRC 或 LINKSAVE_BIN".
	if [ "$DRY" = 1 ]; then
		say "非 aarch64 Linux 主机，将在容器中构建（引擎只读挂载传入）："
		printf '  docker run --rm --platform %s -v %s:/src -w /src ... %s \\\n' \
			"$DOCKER_PLATFORM" "$ROOT" "$DOCKER_IMAGE"
		printf '    sh build/dist.sh h700 --in-container --out /src/artifacts/linkslot\n'
		if [ -n "${LINKSAVE_BIN:-}" ]; then
			printf '  引擎挂载：-v %s:/linksave-bin:ro -e LINKSAVE_BIN=/linksave-bin\n' "$LINKSAVE_BIN"
		elif [ -n "${LINKSAVE_SRC:-}" ]; then
			printf '  源码挂载：-v %s:/linksave-src -e LINKSAVE_SRC=/linksave-src\n' "$LINKSAVE_SRC"
		fi
		exit 0
	fi
	command -v docker >/dev/null 2>&1 ||
		die "当前主机不能原生构建 aarch64，且找不到 docker。请安装 Docker（支持 linux/arm64）或在 glibc ≤2.41 的 aarch64 Linux 上运行。"
	say "在 $DOCKER_IMAGE ($DOCKER_PLATFORM) 容器中构建"
	# MSYS / Git Bash rewrite container-internal paths such as `-w /src` into
	# host paths before docker sees them (the error reads "working directory
	# 'C:/.../msys2/src' is invalid").  Hand docker Windows paths and disable the
	# rewriting for this one call.
	conv_root=$ROOT
	conv_link_bin=${LINKSAVE_BIN:-}
	conv_link_src=${LINKSAVE_SRC:-}
	if command -v cygpath >/dev/null 2>&1; then
		conv_root=$(cygpath -w "$ROOT")
		[ -n "$conv_link_bin" ] && conv_link_bin=$(cygpath -w "$conv_link_bin")
		[ -n "$conv_link_src" ] && conv_link_src=$(cygpath -w "$conv_link_src")
		MSYS2_ARG_CONV_EXCL='*'
		MSYS_NO_PATHCONV=1
		export MSYS2_ARG_CONV_EXCL MSYS_NO_PATHCONV
	fi
	set -- docker run --rm --platform "$DOCKER_PLATFORM" \
		-v "$conv_root:/src" -w /src \
		-v linkslot-cargo-registry:/usr/local/cargo/registry \
		-v linkslot-cargo-git:/usr/local/cargo/git \
		-v linkslot-rustup:/usr/local/rustup \
		-e CARGO_HOME=/usr/local/cargo
	if [ -n "$conv_link_bin" ]; then
		set -- "$@" -v "$conv_link_bin:/linksave-bin:ro" -e LINKSAVE_BIN=/linksave-bin
	elif [ -n "$conv_link_src" ]; then
		set -- "$@" -v "$conv_link_src:/linksave-src" -e LINKSAVE_SRC=/linksave-src
	fi
	if [ -n "${SLOT_GIT_HASH:-}" ]; then
		set -- "$@" -e "SLOT_GIT_HASH=$SLOT_GIT_HASH"
	fi
	if [ -n "${SLOT_GIT_BRANCH:-}" ]; then
		set -- "$@" -e "SLOT_GIT_BRANCH=$SLOT_GIT_BRANCH"
	fi
	if [ -n "${SLOT_BUILD_DATE:-}" ]; then
		set -- "$@" -e "SLOT_BUILD_DATE=$SLOT_BUILD_DATE"
	fi
	set -- "$@" "$DOCKER_IMAGE" sh build/dist.sh h700 --in-container --out /src/artifacts/linkslot
	"$@" ||
		die "容器构建失败（exec format error 时先装 binfmt：docker run --privileged --rm tonistiigi/binfmt --install arm64）"
	exit 0
fi

command -v cargo >/dev/null 2>&1 || die "找不到 cargo"
command -v python3 >/dev/null 2>&1 || die "找不到 python3（读取 manifest / 打包需要）"

cargo_build() {
	if [ -n "$JOBS" ]; then run cargo build "$@" -j "$JOBS"; else run cargo build "$@"; fi
}

say "1/6 构建前端（release，不用 fat LTO）"
cargo_build --release --target-dir "$BUILD" -p slot --no-default-features --features device
[ "$DRY" = 1 ] || [ -f "$BUILD/release/slot" ] || die "缺少 $BUILD/release/slot"
say "1b/6 构建可选媒体解码 helper（linkslot-media）"
cargo_build --release --target-dir "$BUILD" -p linkslot-media
[ "$DRY" = 1 ] || [ -f "$BUILD/release/linkslot-media" ] || die "缺少 $BUILD/release/linkslot-media"
say "1c/6 构建按需 Web 服务（linkslot-web：external-assets + 无 codec/无 UI 渲染）"
cargo_build --release --target-dir "$BUILD" -p linkslot-web --no-default-features --features device,external-assets,media-helper
[ "$DRY" = 1 ] || [ -f "$BUILD/release/linkslot-web" ] || die "缺少 $BUILD/release/linkslot-web"
if [ "$DRY" = 0 ]; then
	# Keep the linker output for crash symbolisation, but never put it on the
	# card.  `.symtab`/`.strtab` are about 4.3 MB and are never read at runtime.
	# Strip only the card copy so an incremental rebuild still starts from the
	# complete executable.
	cp "$BUILD/release/slot" "$BUILD/slot.unstripped"
	command -v strip >/dev/null 2>&1 || die "找不到 strip（剥离设备 ELF 需要 binutils）"
fi

# PaperPlane 的 GBA BIOS 开机动画播放器（独立小二进制）
cargo_build --release --target-dir "$BUILD" -p slot-bootanim
[ "$DRY" = 1 ] || [ -f "$BUILD/release/slot-bootanim" ] || die "缺少 $BUILD/release/slot-bootanim"
cargo_build --profile quickboot --target-dir "$BUILD" -p slot-quickboot
[ "$DRY" = 1 ] || [ -f "$BUILD/quickboot/slot-quickboot" ] || die "缺少 $BUILD/quickboot/slot-quickboot"

say "2/6 准备 linkSlot CLI（LinkSave）"
# 二进制来源（阶段 A）：
#   1) LINKSAVE_SRC=/path/LinkSave  → 从 LinkSave 源码构建（推荐）
#   2) LINKSAVE_BIN=/path/linksave  → 直接用预编译的 aarch64 二进制
#   3) 都未设置                      → 直接失败
SYNC_BIN=""
if [ -n "${LINKSAVE_SRC:-}" ]; then
	[ -f "$LINKSAVE_SRC/Cargo.toml" ] || die "LINKSAVE_SRC 不是 LinkSave 仓库：$LINKSAVE_SRC"
	cargo_build --manifest-path "$LINKSAVE_SRC/Cargo.toml" --profile linkslot \
		--target-dir "$BUILD/linksave" --features tls-rustls
	SYNC_BIN="$BUILD/linksave/linkslot/linksave"
	[ "$DRY" = 1 ] || [ -f "$SYNC_BIN" ] || die "缺少 $SYNC_BIN"
elif [ -n "${LINKSAVE_BIN:-}" ]; then
	SYNC_BIN="$LINKSAVE_BIN"
	[ "$DRY" = 1 ] || [ -f "$SYNC_BIN" ] || die "找不到 LinkSave 二进制：$SYNC_BIN"
else
	die "必须设置 LINKSAVE_SRC（LinkSave 源码目录）或 LINKSAVE_BIN（预编译 linksave 二进制）"
fi

# 0.0.3 起引擎才有 `--profile` / `--data-dir`，本版前端每个云同步调用都带这两个
# 参数；旧引擎会当成未知参数直接失败（见 doc/linksave-0.0.3-upgrade-checklist.md）。
# 这里只能在二进制里查字符串（aarch64 产物未必能在构建机上执行）。
if [ "$DRY" = 0 ]; then
	grep -qa -- '--data-dir' "$SYNC_BIN" ||
		die "同步引擎不含 --data-dir（需要 LinkSave ≥ 0.0.3）：$SYNC_BIN"
	grep -qa -- '--profile' "$SYNC_BIN" ||
		die "同步引擎不含 --profile（需要 LinkSave ≥ 0.0.3）：$SYNC_BIN"
	# 0.0.4 起 `kind = "http"` 走自建 linksave-server；旧引擎会把它当未知
	# 类型拒绝（配置错误）。缺特性只提示、不阻断：WebDAV 仍可正常同步。
	grep -qa -- 'http-backend' "$SYNC_BIN" ||
		warn "同步引擎不含 http-backend（LinkSave < 0.0.4）：Web 端的「LinkSave 服务器」同步在卡上不可用"
	# 0.0.6 起即时存档按「核心构建」分云端 lane；缺 state-format 时前端会
	# 回退到引擎默认的私有 lane（同 profile 设备共享），同步仍可用。
	grep -qa -- 'state-format' "$SYNC_BIN" ||
		warn "同步引擎不含 state-format（LinkSave < 0.0.6）：即时存档不按核心构建分 lane，走默认私有 lane"
	# 0.0.9 起 `kind = "s3"` 走 S3 兼容对象存储；缺特性只提示、不阻断：
	# 现有 WebDAV / HTTP 仍可同步（linkSlot 设置页目前也只编辑这两种类型）。
	grep -qa -- 's3-backend' "$SYNC_BIN" ||
		warn "同步引擎不含 s3-backend（LinkSave < 0.0.9）：无法使用 S3 兼容对象存储同步"
fi


say "2b/6 构建 linksave-ext（扩展：成就 / 游戏时长）"
cargo_build --profile linkslot --target-dir "$BUILD" -p linksave-ext --features tls-rustls
[ "$DRY" = 1 ] || [ -f "$BUILD/linkslot/linksave-ext" ] || die "缺少 $BUILD/linkslot/linksave-ext"

say "3/6 取/编模拟器核心"
if [ "$NO_CORES" = 1 ]; then
	warn "--no-cores：复用 vendor/ 已有核心，产物不能作为发布包"
else
	run sh "$ROOT/build/fetch-cores.sh" device "$ROOT/vendor"
fi

say "4/6 组装卡目录：$OUT"
run rm -rf "$OUT"
run mkdir -p "$OUT"
if [ "$DRY" = 0 ]; then
	# `tr -d '\r'` 让 Windows 上编辑过的 skeleton.txt（CRLF）也能用。
	tr -d '\r' <"$ROOT/build/skeleton.txt" |
		while IFS= read -r dir; do
			case "$dir" in '' | '#'*) continue ;; esac
			mkdir -p "$OUT/$dir"
		done
fi
run cp "$BUILD/release/slot" "$OUT/System/linkSlot/bin/linkslot"
say "剥离设备 linkslot 的内部符号（保留动态符号；未剥离副本：$BUILD/slot.unstripped）"
run strip --strip-unneeded "$OUT/System/linkSlot/bin/linkslot"
if [ "$DRY" = 0 ]; then
	python3 "$ROOT/build/elf_report.py" --assert-stripped "$OUT/System/linkSlot/bin/linkslot" ||
		die "linkslot 剥离校验失败"
fi
# 媒体 helper 只在首次视频/BGM 预览时按需启动；不加入 launch.sh 的预读 dd。
run cp "$BUILD/release/linkslot-media" "$OUT/System/linkSlot/bin/linkslot-media"
run strip --strip-unneeded "$OUT/System/linkSlot/bin/linkslot-media"
# linkslot-web 只在用户打开 Web 菜单时按需启动；严禁加入 launch.sh 的 dd 预读。
run cp "$BUILD/release/linkslot-web" "$OUT/System/linkSlot/bin/linkslot-web"
run strip --strip-unneeded "$OUT/System/linkSlot/bin/linkslot-web"
run cp "$BUILD/release/slot-bootanim" "$OUT/System/linkSlot/bin/slot-bootanim"
run cp "$BUILD/quickboot/slot-quickboot" "$OUT/System/linkSlot/bin/slot-quickboot"
run cp "$SYNC_BIN" "$OUT/System/linkSlot/bin/linksave"
run cp "$BUILD/linkslot/linksave-ext" "$OUT/System/linkSlot/bin/linksave_ext"
# Host mode is built into linkslot (`linkslot --host`); drop any stale binary
# left in an old output directory.
run rm -f "$OUT/System/linkSlot/bin/linkdock"
run cp -R "$ROOT/card/System/." "$OUT/System/"
# Bundled hostapd + libs for PaperPlane hotspot mode (card-side; rootfs unchanged).
if [ -d "$ROOT/paperplane/hostapd" ]; then
	run mkdir -p "$OUT/System/linkSlot/hostapd"
	run cp -R "$ROOT/paperplane/hostapd/." "$OUT/System/linkSlot/hostapd/"
	run chmod +x "$OUT/System/linkSlot/hostapd/sbin/hostapd"
fi
# Bundled bluetoothctl for PaperPlane Bluetooth (card-side; rootfs has no bluetoothctl).
if [ -d "$ROOT/paperplane/bluez" ]; then
	run mkdir -p "$OUT/System/linkSlot/bluez"
	run cp -R "$ROOT/paperplane/bluez/." "$OUT/System/linkSlot/bluez/"
	run chmod +x "$OUT/System/linkSlot/bluez/bin/bluetoothctl"
fi
# 完整字体只在首帧之后由前端从卡上按需解析，开机只解析内嵌的 0.37 MB 子集。
run mkdir -p "$OUT/System/linkSlot/assets/fonts"
run cp "$ROOT/crates/slot-ui/assets/SlotSimplifiedChinese.ttf" \
	"$OUT/System/linkSlot/assets/fonts/SlotSimplifiedChinese.ttf"
# TV host 专属宽字体：独立文件、不预读、不随手持启动解析；assets.py 安装/校验
# 清单与 SHA-256，并反内嵌扫描主 ELF。回退可在 slot 依赖临时启用 embedded-font。
run cp "$ROOT/crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf" \
	"$OUT/System/linkSlot/assets/fonts/SlotHost-UI.ttf"
# Large picker stages and the Web manager/Play bundles are loaded on demand
# from the card, not embedded in the device linkslot ELF.
run python3 "$ROOT/build/assets.py" install --root "$ROOT" --out "$OUT"
if [ "$DRY" = 0 ]; then
	python3 "$ROOT/build/assets.py" verify --dir "$OUT" \
		--binary "$OUT/System/linkSlot/bin/linkslot" \
		--binary "$OUT/System/linkSlot/bin/linkslot-web" ||
		die "外置资源清单/反内嵌校验失败"
fi
[ -d "$ROOT/card/linkSlot" ] && run cp -R "$ROOT/card/linkSlot/." "$OUT/linkSlot/"
[ -d "$ROOT/card/Overlay" ] && run cp -R "$ROOT/card/Overlay/." "$OUT/Overlay/"
run cp "$ROOT/card/Labels/README.txt" "$OUT/Labels/README.txt"
[ -d "$ROOT/card/Wallpapers" ] && run cp -R "$ROOT/card/Wallpapers/." "$OUT/Wallpapers/"
run cp "$ROOT/card/linkSlot/mods/README.txt" "$OUT/linkSlot/mods/README.txt"
run cp "$ROOT/README-ZH-CN.md" "$OUT/README-ZH-CN.md"
# 水版更新日志随卡分发，方便用户直接看这一版改了什么。
for f in "$ROOT"/CHANGELOG-WATER-*.md; do
	[ -e "$f" ] && run cp "$f" "$OUT/$(basename "$f")"
done
run mkdir -p "$OUT/System/linkSlot/licenses"
run cp -R "$ROOT/licenses/." "$OUT/System/linkSlot/licenses/"
run cp "$ROOT/LICENSE" "$OUT/System/linkSlot/licenses/slot-GPL-3.0.txt"
run cp "$ROOT/third_party/rcheevos/LICENSE" "$OUT/System/linkSlot/licenses/rcheevos-MIT.txt"

for core in $(python3 "$ROOT/build/manifest.py" list); do
	dylib=$(python3 "$ROOT/build/manifest.py" get "$core" dylib)
	optional=$(python3 "$ROOT/build/manifest.py" get "$core" optional 2>/dev/null || true)
	if [ "$optional" = "true" ]; then
		# optional 核心不随发布包分发（即使用户机器上的 vendor/ 里有）。
		warn "可选核心 $core 不随包（用户自备时放入 $OUT/System/linkSlot/cores/$core/）"
	elif [ -f "$ROOT/vendor/$dylib" ]; then
		run mkdir -p "$OUT/System/linkSlot/cores/$core"
		run cp "$ROOT/vendor/$dylib" "$OUT/System/linkSlot/cores/$core/$dylib"
	elif [ "$optional" = "true" ]; then
		warn "可选核心 $dylib 未随包（SFC 需用户自备核心，放入 $OUT/System/linkSlot/cores/<核心>/）"
	else
		warn "缺少核心 $dylib，产物不完整"
	fi
done

# 合规：GPL 核心的对应源码与补丁
if [ -f "$ROOT/vendor/gpsp-src.tar.gz" ]; then
	commit=$(python3 "$ROOT/build/manifest.py" get gpsp commit)
	run cp "$ROOT/vendor/gpsp-src.tar.gz" "$OUT/System/linkSlot/licenses/gpsp-$commit.tar.gz"
	[ -f "$ROOT/vendor/gpsp_libretro.so.meta" ] && run cp "$ROOT/vendor/gpsp_libretro.so.meta" "$OUT/System/linkSlot/licenses/gpsp-$commit.meta"
	for p in "$ROOT"/cores/gpsp/*.patch; do [ -e "$p" ] && run cp "$p" "$OUT/System/linkSlot/licenses/gpsp-$(basename "$p")"; done
else
	warn "缺少 gpSP 对应源码，发布包不合规"
fi
if [ -f "$ROOT/vendor/fceumm-src.tar.gz" ]; then
	commit=$(python3 "$ROOT/build/manifest.py" get fceumm commit)
	run cp "$ROOT/vendor/fceumm-src.tar.gz" "$OUT/System/linkSlot/licenses/fceumm-$commit.tar.gz"
	[ -f "$ROOT/vendor/fceumm_libretro.so.meta" ] && run cp "$ROOT/vendor/fceumm_libretro.so.meta" "$OUT/System/linkSlot/licenses/fceumm-$commit.meta"
	for p in "$ROOT"/cores/fceumm/*.patch; do [ -e "$p" ] && run cp "$p" "$OUT/System/linkSlot/licenses/fceumm-$(basename "$p")"; done
else
	warn "缺少 fceumm 对应源码，发布包不合规"
fi
if [ -f "$ROOT/vendor/snes9x-src.tar.gz" ]; then
	commit=$(python3 "$ROOT/build/manifest.py" get snes9x commit)
	run cp "$ROOT/vendor/snes9x-src.tar.gz" "$OUT/System/linkSlot/licenses/snes9x-$commit.tar.gz"
	[ -f "$ROOT/vendor/snes9x_libretro.so.meta" ] && run cp "$ROOT/vendor/snes9x_libretro.so.meta" "$OUT/System/linkSlot/licenses/snes9x-$commit.meta"
	for p in "$ROOT"/cores/snes9x/*.patch; do [ -e "$p" ] && run cp "$p" "$OUT/System/linkSlot/licenses/snes9x-$(basename "$p")"; done
else
	warn "缺少 snes9x 对应源码，发布包不合规"
fi
for p in "$ROOT"/cores/mgba/*.patch; do [ -e "$p" ] && run cp "$p" "$OUT/System/linkSlot/licenses/mgba-$(basename "$p")"; done
[ -f "$ROOT/vendor/mgba_libretro.so.meta" ] && run cp "$ROOT/vendor/mgba_libretro.so.meta" "$OUT/System/linkSlot/licenses/mgba-$(grep '^commit=' "$ROOT/vendor/mgba_libretro.so.meta" | cut -d= -f2).meta"

say "5/6 生成 version.json"
VERSION=${VERSION:-$(awk -F'"' '/^version = /{print $2; exit}' "$ROOT/Cargo.toml")}
[ -n "$VERSION" ] || die "无法从 Cargo.toml 读取 workspace 版本"
DEV_NO=
DEV_TAG=
DEV_FILE="$ROOT/dist/dev-build.txt"
if [ "${SLOT_GIT_BRANCH:-}" = "DEV" ]; then
	# DEV 分支不加语义版本：同一基础版本内 001、002…，版本一变回到 001。
	DEV_NO=$(sh "$ROOT/build/dev_build_no.sh" "$DEV_FILE" "$VERSION")
	DEV_TAG=$(printf 'dev-%03d' "$DEV_NO")
fi
if [ "$DRY" = 0 ]; then
	set -- python3 "$ROOT/build/version_json.py" \
		--dir "$OUT" \
		--version "$VERSION" \
		--commit "${SLOT_GIT_HASH:-unknown}" \
		--upstream "slot-1.6.0" \
		--build-date "$SLOT_BUILD_DATE"
	if [ -n "$DEV_TAG" ]; then
		set -- "$@" --dev "$DEV_TAG"
	fi
	run "$@"
fi

say "6/6 校验与打包"
if [ "$RELEASE" = 1 ]; then
	run sh "$ROOT/build/verify.sh" "$OUT" --release
else
	run sh "$ROOT/build/verify.sh" "$OUT"
fi
if [ "$NO_PACKAGE" = 0 ]; then
	if [ -n "$DEV_TAG" ]; then
		PACKAGE="$ROOT/artifacts/linkslot-v$VERSION-$DEV_TAG-h700.zip"
		say "DEV 构建：基础版本 $VERSION · $DEV_TAG"
	else
		PACKAGE="$ROOT/artifacts/linkslot-v$VERSION-h700.zip"
	fi
	run python3 "$ROOT/build/package.py" --dir "$OUT" --out "$PACKAGE"
	if [ -n "$DEV_NO" ] && [ "$DRY" = 0 ]; then
		mkdir -p "$ROOT/dist"
		printf '%s %s\n' "$VERSION" "$DEV_NO" >"$DEV_FILE"
	fi
fi

say "完成：$OUT"
