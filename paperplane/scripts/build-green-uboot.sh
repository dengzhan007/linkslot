#!/usr/bin/env bash
# Build PaperPlane's H700 U-Boot loader (m3h: SPL + TF-A BL31 + suspend stubs +
# U-Boot proper) with CONFIG_LED_STATUS_BIT=268 (PI12 green power LED) instead
# of 267 (PI11 red LED), so the handheld lights green from power-on.
#
# Usage:
#   build-green-uboot.sh PAPERPLANE_REPO OUT_BIN
#
# Needs: aarch64-linux-gnu-gcc, make, patch, tar, curl, python3, bison, flex,
#        swig, dtc, fdtput, sha256sum.
set -euo pipefail

[ $# -eq 2 ] || {
	echo "usage: $0 PAPERPLANE_REPO OUT_BIN" >&2
	exit 2
}

PP_ROOT=$(cd "$1" && pwd)
OUT_BIN=$(mkdir -p "$(dirname "$2")" && cd "$(dirname "$2")" && pwd)/$(basename "$2")
JOBS="${JOBS:-$(nproc)}"
CROSS="${CROSS_COMPILE:-aarch64-linux-gnu-}"
LED_GPIO="${SLOT_UBOOT_LED_BIT:-268}"
# Optional directory of pre-downloaded source tarballs (verified by sha256 before
# use; newly fetched tarballs are saved here). Useful where github.com downloads
# are blocked or offline rebuilds are desired.
CACHE_DIR="${SLOT_UBOOT_DL_CACHE:-}"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# Read pinned source URLs, hashes and build knobs straight from PaperPlane's recipe.
eval "$(python3 -I - "$PP_ROOT" <<'PY'
import json, os, shlex, sys
root = sys.argv[1]
r = json.load(open(os.path.join(root, "chips/h700/loader/loader.json")))
def src(name):
    s = r["sources"][name]
    return json.load(open(os.path.join(root, s)))["source"] if isinstance(s, str) else s
for key, name in (("UBOOT", "u-boot"), ("TFA", "tf-a"), ("STUB", "suspend-stub")):
    s = src(name)
    for f, suffix in (("url", "URL"), ("sha256", "SHA256"), ("saved_as", "FILE"), ("unpacks_to", "DIR")):
        print(f"{key}_{suffix}={shlex.quote(s[f])}")
print(f"DEFCONFIG={shlex.quote(r['loaders']['m3h']['defconfig'])}")
print(f"FIT_ALIGN={shlex.quote(str(r.get('fit_align', '')))}")
print(f"TFA_ARGS_TEXT={shlex.quote(' '.join(r.get('tf_a_make_args', [])))}")
PY
)"

fetch_verified() {
	local url="$1" file="$2" sha="$3"
	if [ -n "$CACHE_DIR" ] && [ -f "$CACHE_DIR/$file" ]; then
		if echo "$sha  $CACHE_DIR/$file" | sha256sum -c - >/dev/null 2>&1; then
			echo "== using cached $file (sha256 ok)"
			cp "$CACHE_DIR/$file" "$WORK/$file"
			return 0
		fi
		echo "== cached $file sha256 mismatch, refetching"
	fi
	echo "== fetching $file"
	curl -fSL --retry 3 -o "$WORK/$file" "$url"
	echo "$sha  $WORK/$file" | sha256sum -c -
	if [ -n "$CACHE_DIR" ]; then
		mkdir -p "$CACHE_DIR"
		cp "$WORK/$file" "$CACHE_DIR/$file"
	fi
}

fetch_verified "$UBOOT_URL" "$UBOOT_FILE" "$UBOOT_SHA256"
fetch_verified "$TFA_URL" "$TFA_FILE" "$TFA_SHA256"
fetch_verified "$STUB_URL" "$STUB_FILE" "$STUB_SHA256"

mkdir -p "$WORK/build"
cd "$WORK/build"
tar -xzf "$WORK/$UBOOT_FILE"
tar -xzf "$WORK/$TFA_FILE"
tar -xzf "$WORK/$STUB_FILE"

apply() {
	echo "== applying $(basename "$2") to $1"
	patch -d "$1" -p1 --fuzz=0 --no-backup-if-mismatch < "$2"
}

cp "$PP_ROOT/packages/u-boot-sunxi/configs/"*_defconfig "$UBOOT_DIR/configs/"
sed -i "s/^CONFIG_LED_STATUS_BIT=267$/CONFIG_LED_STATUS_BIT=${LED_GPIO}/" \
	"$UBOOT_DIR/configs/anbernic_rg35xx_h700_lpddr4_defconfig" \
	"$UBOOT_DIR/configs/anbernic_rg35xx_h700_lpddr3_defconfig"

for p in "$PP_ROOT/packages/u-boot-sunxi/patches/"*.patch; do apply "$UBOOT_DIR" "$p"; done
for p in "$PP_ROOT/packages/tf-a/patches/"*.patch; do apply "$TFA_DIR" "$p"; done

# Build LPDDR4 and LPDDR3 suspend stubs for TF-A BL31.
STUB="$WORK/build/$STUB_DIR"
for v in lpddr4 lpddr3; do
	mkdir -p "$WORK/build/stub-$v"
	make -C "$WORK/build/stub-$v" -f "$STUB/Makefile" \
		SRC_DIR="$STUB" \
		UBOOT_DIR="$WORK/build/$UBOOT_DIR" \
		ATF_DIR="$WORK/build/$TFA_DIR" \
		DEFCONFIG="$WORK/build/$UBOOT_DIR/configs/anbernic_rg35xx_h700_${v}_defconfig" \
		OUT="suspend_stub_$v.bin" \
		CROSS_COMPILE="$CROSS"
done

# Build TF-A BL31 with both suspend stubs embedded.
(
	cd "$WORK/build/$TFA_DIR"
	# shellcheck disable=SC2086
	CC="${CROSS}gcc" CROSS_COMPILE="$CROSS" LDFLAGS="" CFLAGS="" \
		make -j"$JOBS" PLAT=sun50i_h616 \
		SUNXI_SYSTEM_SUSPEND=1 \
		SUNXI_SUSPEND_STUB="$STUB/suspend_stub_lpddr4.bin" \
		SUNXI_SUSPEND_STUB2="$STUB/suspend_stub_lpddr3.bin" \
		$TFA_ARGS_TEXT bl31
)
cp "$WORK/build/$TFA_DIR/build/sun50i_h616/release/bl31.bin" "$WORK/build/bl31.bin"

# Apply PaperPlane's H700 loader patch series.
for p in "$PP_ROOT/chips/h700/loader/patches/"*.patch; do apply "$UBOOT_DIR" "$p"; done

cd "$WORK/build/$UBOOT_DIR"
export CROSS_COMPILE="$CROSS" ARCH=arm LDFLAGS=""
make mrproper
make "$DEFCONFIG"
scripts/kconfig/merge_config.sh -m -O . .config "$PP_ROOT/chips/h700/loader/u-boot.fragment"
make olddefconfig

grep -qxF "CONFIG_LED_STATUS_BIT=${LED_GPIO}" .config || {
	echo "ERROR: CONFIG_LED_STATUS_BIT=${LED_GPIO} did not stick in .config" >&2
	grep 'CONFIG_LED_STATUS' .config >&2 || true
	exit 1
}

make -j"$JOBS" BL31="$WORK/build/bl31.bin" HOSTSTRIP=true CONFIG_MKIMAGE_DTC_PATH="scripts/dtc/dtc"

if [ -n "$FIT_ALIGN" ]; then
	echo "== FIT with external data, aligned to $FIT_ALIGN"
	sha256sum u-boot.dtb > "$WORK/u-boot.dtb.sha256"
	cp u-boot.dtb pp-binman.dtb
	fdtput -t x pp-binman.dtb /binman/u-boot-sunxi-with-spl/fit fit,external-offset 0
	fdtput -t x pp-binman.dtb /binman/u-boot-sunxi-with-spl/fit fit,align "$FIT_ALIGN"
	make -j"$JOBS" BL31="$WORK/build/bl31.bin" HOSTSTRIP=true CONFIG_MKIMAGE_DTC_PATH="scripts/dtc/dtc" \
		CONFIG_BINMAN_DTB=./pp-binman.dtb
	sha256sum -c "$WORK/u-boot.dtb.sha256"
fi

cp u-boot-sunxi-with-spl.bin "$OUT_BIN"
bash "$PP_ROOT/tools/build_loader_h700.sh" check "$OUT_BIN" .config
echo "== built green-LED U-Boot: $OUT_BIN ($(stat -c %s "$OUT_BIN") bytes, CONFIG_LED_STATUS_BIT=${LED_GPIO})"
