#!/bin/sh
# linkSlot 的启动包装：PaperPlane 的 GAMES 分区是 FAT32，二进制没有可执行位，
# 因此和 System/linkSlot/bin/linkslot 一样，经动态 loader 启动而不是直接 exec。
# Slot 通过 /bin/sh 调用本脚本，脚本不需要可执行位。
#
# 两个二进制：
#   linksave       LinkSave：云存档同步
#   linksave_ext   LinkSaveExt：mods / achievements / post-sync
# 按第一个参数路由；扩展还没安装时给出明确提示，而不是让 CLI 报“未知命令”。
set -u

ROOT="${SLOT_ROOT:-/mnt/games}"
BIN="$ROOT/System/linkSlot/bin/linksave"
[ -f "$BIN" ] || BIN="$ROOT/System/linkSlot/bin/linkslot_sync"
EXT="$ROOT/System/linkSlot/bin/linksave_ext"
LOADER="/lib/ld-linux-aarch64.so.1"

case "${1:-}" in
mods)
	# 旧 CLI（过渡期回退构建）自己带 mods；LinkSave 没有。先问同步二进制，
	# 它会报告 mods=1 时才走它，否则交给扩展（扩展尚未迁移时会明确报错）。
	if [ -f "$BIN" ] && "$LOADER" "$BIN" version 2>/dev/null | grep -q 'mods=1'; then
		export SLOT_ROOT="$ROOT"
		exec "$LOADER" "$BIN" "$@"
	fi
	if [ -f "$EXT" ]; then
		export SLOT_ROOT="$ROOT"
		exec "$LOADER" "$EXT" "$@"
	fi
	echo "linkslot: 扩展功能尚未安装（$EXT），请更新整包" >&2
	exit 3
	;;
achievements | post-sync)
	if [ ! -f "$EXT" ]; then
		echo "linkslot: 扩展功能尚未安装（$EXT），请更新整包" >&2
		exit 3
	fi
	export SLOT_ROOT="$ROOT"
	exec "$LOADER" "$EXT" "$@"
	;;
net)
	# LinkSave 0.0.3 删掉了整个 net 命令族（net status|test|up）。联网仍然由
	# 卡内脚本负责：链接流程与同步前预热都改走 linkslot-net.sh。
	shift
	exec /bin/sh "$ROOT/System/linkSlot/shell/linkslot-net.sh" "$@"
	;;
*)
	if [ ! -f "$BIN" ]; then
		echo "linkslot: $BIN not found" >&2
		exit 3
	fi
	export SLOT_ROOT="$ROOT"
	exec "$LOADER" "$BIN" "$@"
	;;
esac
