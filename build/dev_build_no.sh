#!/bin/sh
# Prints the next DEV build number for the given base version.
#
# Usage: build/dev_build_no.sh <counter-file> <version>
#
# The counter file holds "<version> <number>" (e.g. "1.2.14 3").  The number
# keeps counting within one base version and resets to 1 when Cargo.toml's
# version changes.  A missing or malformed file counts as "no previous build".
# The caller writes the counter back after the package succeeded.
set -eu

counter=$1
version=$2

prev_version=
prev_no=0
if [ -f "$counter" ]; then
	# The counter may be edited on Windows: drop CR so CRLF files still parse.
	text=$(tr -d '\r' <"$counter" 2>/dev/null || true)
	set -- $text
	prev_version=${1:-}
	prev_no=${2:-0}
	case "${prev_no:-}" in
	'' | *[!0-9]*) prev_no=0 ;;
	esac
	[ "${prev_version:-}" = "$version" ] || prev_no=0
fi

printf '%s\n' "$((prev_no + 1))"
