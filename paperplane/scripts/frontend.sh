#!/bin/sh
# PaperPlane frontend entry point for linkSlot (docs/frontends.md):
#
#   frontend.sh build quick|full|none   -> prints FRONTEND_DIR=<folder> last
#   frontend.sh verify FOLDER           -> exits non-zero when FOLDER is stale
#   frontend.sh check IMAGE ROOTFS      -> exits non-zero when the image is bad
#
# linkSlot is a small overlay frontend: the read-only root only gets
# /frontend/linkslot/start.sh, and the application itself stays on GAMES
# (`System/linkSlot/**`, `linkSlot/**`, `Games/**`).  There is therefore
# nothing to compile or pack into the root: the frontend folder is the
# `paperplane/frontend` directory of this repository.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
FRONTEND_DIR="$ROOT/paperplane/frontend"

die() {
	echo "frontend.sh: $*" >&2
	exit 1
}

check_folder() {
	[ -f "$1/frontend.json" ] || die "$1: frontend.json missing"
	[ -x "$1/overlay/frontend/linkslot/start.sh" ] ||
		die "$1: overlay/frontend/linkslot/start.sh missing or not executable"
}

case "${1:-}" in
build)
	mode=${2:-quick}
	case "$mode" in
	quick | full | none) ;;
	*) die "build: expected quick, full or none, got '$mode'" ;;
	esac
	check_folder "$FRONTEND_DIR"
	sh -n "$FRONTEND_DIR/overlay/frontend/linkslot/start.sh" ||
		die "start.sh has a shell syntax error"
	sh -n "$ROOT/card/System/linkSlot/shell/launch.sh" ||
		die "launch.sh has a shell syntax error"
	echo "FRONTEND_DIR=$FRONTEND_DIR"
	;;
verify)
	[ $# -ge 2 ] || die "verify: usage: frontend.sh verify FOLDER"
	check_folder "$2"
	# The folder is checked in as data: every file must equal its source.
	for rel in frontend.json overlay/frontend/linkslot/start.sh; do
		cmp -s "$FRONTEND_DIR/$rel" "$2/$rel" ||
			die "$2/$rel no longer matches $FRONTEND_DIR/$rel"
	done
	;;
check)
	[ $# -ge 3 ] || die "check: usage: frontend.sh check IMAGE ROOTFS"
	start="$3/frontend/linkslot/start.sh"
	[ -f "$start" ] || die "$start missing from the image"
	[ -x "$start" ] || die "$start is not executable in the image"
	head -n 1 "$start" | grep -q '^#!/bin/sh' ||
		die "$start does not start with #!/bin/sh"
	;;
*)
	die "usage: frontend.sh build quick|full|none | verify FOLDER | check IMAGE ROOTFS"
	;;
esac
