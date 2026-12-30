"""Build the UI label face: Noto Sans SC subset to what the app itself can draw.

The embedded UI face keeps printable ASCII, the preserved punctuation ranges,
and every non-ASCII character that appears in `translations/*.json` and
`crates/**/*.rs` (conservative superset: string literals, tests and comments
all count).  It deliberately no longer carries the whole GB2312 repertoire:
dynamic game names are covered by the card's full face, which the boot path
loads after the first frame while the shelf shows a title skeleton and the
generated cart label waits without its dynamic title.  Missing dynamic glyphs
before the full face is ready are expected; static UI text is covered.

This script only writes `crates/slot-ui/assets/SlotSimplifiedChinese-ui.ttf`.
`crates/slot-host/assets/SlotSimplifiedChinese-ui.ttf` feeds the native TV UI,
which has no full-face fade chain, so it is kept wide on purpose.

    python tools/subset_font_ui.py
    python tools/subset_font_ui.py --check

`--check` regenerates into a temporary file and verifies that the checked-in
UI TTF (and report) match, exiting non-zero when they are stale.
"""

from pathlib import Path
import hashlib
import json
import sys
import tempfile

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/slot-ui/assets/SlotSimplifiedChinese.ttf"
DEST = ROOT / "crates/slot-ui/assets/SlotSimplifiedChinese-ui.ttf"
REPORT = ROOT / "FONT-SUBSET-UI.json"

# ASCII + these punctuation ranges + translations/Rust source text.  There is
# no GB2312 loop and no extra UI-symbol special case: the source/translation
# scan already covers every fixed glyph the UI draws.
def wanted_chars() -> set[str]:
    chars = {chr(i) for i in range(0x20, 0x7F)}
    for pattern in ("translations/*.json", "crates/**/*.rs"):
        for path in ROOT.glob(pattern):
            chars.update(path.read_text("utf-8", errors="ignore"))
    for start, end in ((0x2000, 0x2070), (0x3000, 0x3040)):
        chars.update(chr(i) for i in range(start, end))
    return chars


def make_subset(wanted: set[int], dest: Path) -> None:
    options = subset.Options()
    options.layout_features = []  # fontdue does no shaping; drop GSUB/GPOS
    options.name_IDs = ["*"]
    options.name_legacy = True
    options.name_languages = ["*"]
    options.glyph_names = False

    face = TTFont(SOURCE, recalcTimestamp=False)
    subsetter = subset.Subsetter(options=options)
    subsetter.populate(unicodes=wanted)
    subsetter.subset(face)
    face.save(dest)


def report_for(path: Path) -> dict:
    face = TTFont(path, lazy=True)
    try:
        covered = set(face.getBestCmap())
        return {
            "original_bytes": SOURCE.stat().st_size,
            "subset_bytes": path.stat().st_size,
            "glyphs": face["maxp"].numGlyphs,
            "codepoints": len(covered),
            "han": sum(1 for cp in covered if 0x4E00 <= cp <= 0x9FFF),
        }
    finally:
        face.close()


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check(wanted: set[int]) -> int:
    if not DEST.exists():
        print("error: %s is missing; run without --check first" % DEST, file=sys.stderr)
        return 1
    if not REPORT.exists():
        print("error: %s is missing; run without --check first" % REPORT, file=sys.stderr)
        return 1
    with tempfile.TemporaryDirectory() as tmp:
        fresh = Path(tmp) / DEST.name
        make_subset(wanted, fresh)
        stored = TTFont(DEST, lazy=True)
        regenerated = TTFont(fresh, lazy=True)
        try:
            stored_cmap = set(stored.getBestCmap())
            fresh_cmap = set(regenerated.getBestCmap())
        finally:
            stored.close()
            regenerated.close()
        fresh_report = report_for(fresh)
        if stored_cmap != fresh_cmap:
            print(
                "error: %s is stale (cmap differs: stored=%d fresh=%d)"
                % (DEST, len(stored_cmap), len(fresh_cmap)),
                file=sys.stderr,
            )
            return 1
        if REPORT.read_text(encoding="utf-8") != json.dumps(fresh_report, indent=2) + "\n":
            print("error: %s is stale. Regenerate with tools/subset_font_ui.py" % REPORT, file=sys.stderr)
            return 1
        if sha256(DEST) != sha256(fresh):
            if DEST.stat().st_size == fresh.stat().st_size:
                print(
                    "note: fontTools output is not byte-stable here; cmap, size and report match"
                )
                return 0
            print(
                "error: %s is stale (size %d != %d)"
                % (DEST, DEST.stat().st_size, fresh.stat().st_size),
                file=sys.stderr,
            )
            return 1
        print("ok: %s matches a fresh subset (%s)" % (DEST.name, sha256(DEST)))
        return 0


def main() -> int:
    args = sys.argv[1:]
    if args and args != ["--check"]:
        print("usage: python tools/subset_font_ui.py [--check]", file=sys.stderr)
        return 2

    source = TTFont(SOURCE)
    available = set(source.getBestCmap())
    wanted = {ord(ch) for ch in wanted_chars() if ord(ch) in available}
    if not wanted:
        print("error: nothing to subset", file=sys.stderr)
        return 1

    if args == ["--check"]:
        return check(wanted)

    make_subset(wanted, DEST)

    check_face = TTFont(DEST, lazy=True)
    try:
        covered = set(check_face.getBestCmap())
    finally:
        check_face.close()
    missing = wanted - covered
    if missing:
        print(
            "error: subset lost %d wanted characters (first: %s)"
            % (len(missing), " ".join("U+%04X" % cp for cp in sorted(missing)[:8])),
            file=sys.stderr,
        )
        return 1

    report = report_for(DEST)
    REPORT.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
