#!/bin/sh
# 校验组装好的卡目录（P2-05）。
#
#   build/verify.sh <目录> [--release]
#
# 默认做结构检查；--release 额外要求许可证齐全、GLIBC ≤2.31（缺一项即失败）。
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd -P)
DIR=${1:-}
[ -n "$DIR" ] || { echo "用法：build/verify.sh <目录> [--release]" >&2; exit 2; }
shift || true
RELEASE=0
for a in "$@"; do [ "$a" = "--release" ] && RELEASE=1; done

fail=0
ok() { printf '  ok   %s\n' "$*"; }
bad() { printf '  FAIL %s\n' "$*"; fail=$((fail + 1)); }
warn() { printf '  warn %s\n' "$*"; }

[ -d "$DIR" ] || { echo "错误：目录不存在：$DIR" >&2; exit 2; }

echo "==> 必需文件"
for f in \
	"System/linkSlot/bin/linkslot" "System/linkSlot/bin/linksave" "System/linkSlot/bin/linksave_ext" \
	"System/linkSlot/bin/linkslot-media" "System/linkSlot/bin/linkslot-web" \
	"System/launch_frontend.sh" "System/linkSlot/shell/launch.sh" "System/linkSlot/shell/linkslot.sh" "System/linkSlot/shell/linkslot-net.sh" \
	"System/linkSlot/licenses/linkslot-deps.txt" \
	"README-ZH-CN.md" "linkSlot/version.json" "linkSlot/mods/README.txt"; do
	[ -e "$DIR/$f" ] && ok "$f" || bad "缺少 $f"
done
if [ -f "$DIR/System/linkSlot/bin/linkdock" ]; then
	warn "产物仍包含旧的独立 linkdock 二进制（主机模式现在集成在 linkslot --host 中）"
fi

echo "==> 核心（按清单）"
for core in $(python3 "$ROOT/build/manifest.py" list); do
	dylib=$(python3 "$ROOT/build/manifest.py" get "$core" dylib)
	optional=$(python3 "$ROOT/build/manifest.py" get "$core" optional 2>/dev/null || true)
	if [ -f "$DIR/System/linkSlot/cores/$core/$dylib" ]; then
		ok "$core/$dylib"
	elif [ "$optional" = "true" ]; then
		warn "可选核心 $core 未随包提供（用户可自行放入 System/linkSlot/cores/$core/）"
	else
		bad "缺少核心 $core/$dylib"
	fi
done

echo "==> 架构与 GLIBC"
check_binary() {
	bin=$1
	[ -f "$bin" ] || return 0
	if command -v file >/dev/null 2>&1; then
		case "$(file -b "$bin")" in
		*aarch64* | *ARM*aarch64*) ok "$(basename "$bin") aarch64" ;;
		*) bad "$(basename "$bin") 不是 aarch64：$(file -b "$bin")" ;;
		esac
	fi
	if command -v readelf >/dev/null 2>&1; then
		max=$(readelf -V "$bin" 2>/dev/null |
			sed -n 's/.*Name: GLIBC_\([0-9][0-9.]*\).*/\1/p' |
			sort -V | tail -n 1)
		if [ -n "$max" ]; then
			newest=$(printf '%s\n2.31\n' "$max" | sort -V | tail -n 1)
			if [ "$newest" = "2.31" ]; then
				ok "$(basename "$bin") GLIBC ≤ 2.31"
			else
				bad "$(basename "$bin") 需要 GLIBC_$max（设备只有 2.31）"
			fi
		fi
	fi
}
for bin in "$DIR/System/linkSlot/bin/linkslot" "$DIR/System/linkSlot/bin/linkslot-web" "$DIR/System/linkSlot/bin/linkslot-media" "$DIR/System/linkSlot/bin/linksave" "$DIR/System/linkSlot/bin/linksave_ext" "$DIR"/System/linkSlot/cores/*/*_libretro.so; do
	[ -e "$bin" ] && check_binary "$bin"
done

if [ -f "$DIR/System/linkSlot/bin/linkslot" ] && command -v readelf >/dev/null 2>&1; then
	# Internal symbols are only needed in target/dist-build/slot.unstripped.
	if readelf -SW "$DIR/System/linkSlot/bin/linkslot" 2>/dev/null | grep -q '] \.symtab '; then
		bad "设备 linkslot 未剥离内部符号（.symtab 仍在）"
	else
		ok "linkslot 内部符号已剥离"
	fi
	for helper in linkslot-web linkslot-media; do
		if [ -f "$DIR/System/linkSlot/bin/$helper" ]; then
			if readelf -SW "$DIR/System/linkSlot/bin/$helper" 2>/dev/null | grep -q '] \.symtab '; then
				bad "$helper 未剥离内部符号（.symtab 仍在）"
			else
				ok "$helper 内部符号已剥离"
			fi
		fi
	done
fi

echo "==> 外置 UI / Web 资源与 host 字体"
if [ -f "$DIR/System/linkSlot/bin/linkslot" ]; then
	if python3 "$ROOT/build/assets.py" verify --dir "$DIR" --binary "$DIR/System/linkSlot/bin/linkslot" --binary "$DIR/System/linkSlot/bin/linkslot-web"; then
		ok "外置资源清单、host 字体哈希与反内嵌校验"
	else
		bad "外置资源清单/文件/反内嵌校验失败"
	fi
else
	if python3 "$ROOT/build/assets.py" verify --dir "$DIR"; then
		ok "外置资源清单与 SHA-256"
	else
		bad "外置资源清单/文件不完整"
	fi
fi

echo "==> TV host 专属字体"
HOST_FONT="$DIR/System/linkSlot/assets/fonts/SlotHost-UI.ttf"
if [ -f "$HOST_FONT" ]; then
	host_size=$(wc -c < "$HOST_FONT" | tr -d ' ')
	host_sha=$(sha256sum "$HOST_FONT" | awk '{print $1}')
	if [ "$host_size" = "2126260" ] && [ "$host_sha" = "17364dd335f23c61b79a92fbf0eb679cae47d1bcacded8f56654f3969d5cef51" ]; then
		ok "SlotHost-UI.ttf 2,126,260 B / SHA-256 一致"
	else
		bad "SlotHost-UI.ttf 大小或 SHA-256 不符（size=$host_size sha=$host_sha）"
	fi
else
	bad "缺少 System/linkSlot/assets/fonts/SlotHost-UI.ttf"
fi

echo "==> version.json 与版本一致性"
if [ -f "$DIR/linkSlot/version.json" ]; then
	version=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$DIR/linkSlot/version.json" 2>/dev/null || true)
	source_version=$(awk -F'"' '/^version = /{print $2; exit}' "$ROOT/Cargo.toml")
	if [ -n "$version" ] && [ "$version" = "$source_version" ]; then
		ok "version.json = $version"
	else
		bad "version.json($version) 与源码版本($source_version) 不一致"
	fi
	python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$DIR/linkSlot/version.json" 2>/dev/null &&
		ok "version.json 可解析" || bad "version.json 损坏"
	if python3 -c 'import json,sys; files=json.load(open(sys.argv[1])).get("files",{}); sys.exit(0 if files.get(sys.argv[2])=="sha256:"+sys.argv[3] else 1)' \
		"$DIR/linkSlot/version.json" \
		"System/linkSlot/assets/fonts/SlotHost-UI.ttf" \
		"17364dd335f23c61b79a92fbf0eb679cae47d1bcacded8f56654f3969d5cef51"; then
		ok "version.json 包含 SlotHost-UI.ttf 哈希"
	else
		bad "version.json 缺少或错误的 SlotHost-UI.ttf 条目"
	fi
else
	bad "缺少 linkSlot/version.json"
fi

echo "==> 清单"
python3 "$ROOT/build/manifest.py" check && ok "cores.toml 结构" || bad "cores.toml 结构"

if [ "$RELEASE" = 1 ]; then
	echo "==> 发布门槛（--release）"
	if python3 "$ROOT/build/manifest.py" check-release; then
		ok "核心许可证 / GLIBC / sha256"
	else
		bad "发布门槛未过（见上）"
	fi
	for p in "$DIR"/System/linkSlot/licenses/*.patch; do
		[ -e "$p" ] && ok "补丁 $(basename "$p")"
	done
	gpsp_commit=$(python3 "$ROOT/build/manifest.py" get gpsp commit)
	[ -f "$DIR/System/linkSlot/licenses/gpsp-$gpsp_commit.tar.gz" ] &&
		ok "gpSP 对应源码" || bad "缺少 gpSP 对应源码"
	fceumm_commit=$(python3 "$ROOT/build/manifest.py" get fceumm commit)
	[ -f "$DIR/System/linkSlot/licenses/fceumm-$fceumm_commit.tar.gz" ] &&
		ok "fceumm 对应源码" || bad "缺少 fceumm 对应源码"
	snes9x_commit=$(python3 "$ROOT/build/manifest.py" get snes9x commit)
	[ -f "$DIR/System/linkSlot/licenses/snes9x-$snes9x_commit.tar.gz" ] &&
		ok "snes9x 对应源码" || bad "缺少 snes9x 对应源码"
	[ -f "$DIR/System/linkSlot/licenses/rcheevos-MIT.txt" ] &&
		ok "rcheevos 许可证" || bad "缺少 rcheevos 许可证"
	[ -f "$DIR/System/linkSlot/licenses/linkdock-GPL-3.0.txt" ] &&
		ok "linkdock 许可证" || bad "缺少 linkdock 许可证"
	[ -f "$DIR/System/linkSlot/licenses/linkdock-NOTICE.txt" ] &&
		ok "linkdock NOTICE" || bad "缺少 linkdock NOTICE"
fi

if [ "$fail" -gt 0 ]; then
	echo "校验失败：$fail 项" >&2
	exit 1
fi
echo "校验通过：$DIR"
