"""Build the UI label face: Noto Sans SC subset to what the app can draw.

The embedded label font used to be the full 7.4 MB face; parsing it costs
~1.7 s on the H700 before any label can be laid out.  The UI only draws:
ASCII, the GB2312 repertoire (game names are Simplified Chinese), the
characters that appear in the Rust sources / translations, and the common
punctuation ranges.  This script regenerates the subset from the full face.

    python tools/subset_font_ui.py

The result is `crates/slot-ui/assets/SlotSimplifiedChinese-ui.ttf`; the full
face stays in the repo as the source (and for a future full-coverage fallback).
A theme-pack font still overrides both at runtime.
"""

from pathlib import Path
import json
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/slot-ui/assets/SlotSimplifiedChinese.ttf"
DEST = ROOT / "crates/slot-ui/assets/SlotSimplifiedChinese-ui.ttf"
REPORT = ROOT / "FONT-SUBSET-UI.json"


def wanted_chars() -> set[str]:
    chars = {chr(i) for i in range(0x20, 0x7F)}
    # GB2312: the common Simplified Chinese repertoire used by game names.
    for high in range(0xA1, 0xF8):
        for low in range(0xA1, 0xFF):
            try:
                chars.update(bytes([high, low]).decode("gb2312"))
            except UnicodeDecodeError:
                pass
    # Anything the app itself can put on screen: source strings, translations.
    for pattern in ("crates/**/*.rs", "translations/*.json"):
        for path in ROOT.glob(pattern):
            chars.update(ch for ch in path.read_text("utf-8", errors="ignore") if ord(ch) > 127)
    # Punctuation the label code draws (quotes, dashes, bullets, arrows, CJK).
    for start, end in ((0x2000, 0x2070), (0x3000, 0x3040)):
        chars.update(chr(i) for i in range(start, end))
    return chars


def main() -> int:
    source = TTFont(SOURCE)
    available = set(source.getBestCmap())
    wanted = {ch for ch in wanted_chars() if ord(ch) in available}
    if not wanted:
        print("error: nothing to subset", file=sys.stderr)
        return 1

    options = subset.Options()
    options.layout_features = []  # fontdue does no shaping; drop GSUB/GPOS
    options.name_IDs = ["*"]
    options.name_legacy = True
    options.name_languages = ["*"]
    options.glyph_names = False

    face = TTFont(SOURCE, recalcTimestamp=False)
    subsetter = subset.Subsetter(options=options)
    subsetter.populate(unicodes={ord(ch) for ch in wanted})
    subsetter.subset(face)
    face.save(DEST)

    check = TTFont(DEST, lazy=True)
    covered = set(check.getBestCmap())
    missing = {ord(ch) for ch in wanted} - covered
    if missing:
        print(
            "error: subset lost %d wanted characters (first: %s)"
            % (len(missing), " ".join("U+%04X" % cp for cp in sorted(missing)[:8])),
            file=sys.stderr,
        )
        return 1

    report = {
        "original_bytes": SOURCE.stat().st_size,
        "subset_bytes": DEST.stat().st_size,
        "glyphs": check["maxp"].numGlyphs,
        "codepoints": len(covered),
        "gb2312": sum(1 for ch in wanted if 0x4E00 <= ord(ch) <= 0x9FFF),
    }
    REPORT.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
