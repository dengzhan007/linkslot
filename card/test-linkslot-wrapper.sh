#!/bin/sh
# Off-device test for card/System/linkSlot/shell/linkslot.sh routing.
#
# LinkSave 0.0.3 removed the whole `net` command family, so the wrapper must hand
# `net ...` to the card's own linkslot-net.sh instead of the engine.  The engine
# branch needs the aarch64 loader and is covered by the device smoke test.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
SCRIPT="$HERE/System/linkSlot/shell/linkslot.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT HUP INT TERM

fail() {
	echo "FAIL: $*"
	exit 1
}

mkdir -p "$TMP/card/System/linkSlot/shell"
cat >"$TMP/card/System/linkSlot/shell/linkslot-net.sh" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" >"$NET_ARGS"
EOF

NET_ARGS="$TMP/net-args.txt"
export NET_ARGS

SLOT_ROOT="$TMP/card" sh "$SCRIPT" net up --timeout 20 >/dev/null 2>&1 || true
[ -f "$NET_ARGS" ] || fail "linkslot.sh net did not reach linkslot-net.sh"

printf '%s\n' up --timeout 20 >"$TMP/expected.txt"
if ! diff -u "$TMP/expected.txt" "$NET_ARGS" >/dev/null 2>&1; then
	fail "net arguments were not forwarded: $(tr '\n' ' ' <"$NET_ARGS")"
fi

# `net status` is the quick probe the link flow uses; it must not gain a prefix.
: >"$NET_ARGS"
SLOT_ROOT="$TMP/card" sh "$SCRIPT" net status >/dev/null 2>&1 || true
printf '%s\n' status >"$TMP/expected.txt"
diff -u "$TMP/expected.txt" "$NET_ARGS" >/dev/null 2>&1 ||
	fail "net status was not forwarded: $(tr '\n' ' ' <"$NET_ARGS")"

echo "ok: linkslot.sh routes net to linkslot-net.sh"
