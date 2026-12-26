"""Add Japanese kana to the card's full UI face, without touching boot assets.

The device boots with the narrow embedded `SlotSimplifiedChinese-ui.ttf`
(ASCII + fixed UI text).  After the first frame, a low-priority worker loads
`SlotSimplifiedChinese.ttf` from the card so dynamic titles and descriptions
can use a wider font.  Both faces came from Noto Sans SC, which has no
hiragana and only a few katakana glyphs, so Japanese game descriptions show
tofu boxes for kana even after the full face is ready.

This script adds the missing hiragana/katakana to the *full* TTF only.  The
source is the already-bundled `SlotSimplifiedChinese.otf` (Noto Sans CJK SC
subset, same 1000-unit em square), whose CFF outlines are converted to
TrueType quadratic outlines.  The embedded UI subset and its generator's
input repertoire stay unchanged.

    python tools/augment_full_font_ja.py
    python tools/augment_full_font_ja.py --check

Run it again only if the full TTF is replaced by a fresh Noto Sans SC face;
the script is idempotent and reports how many kana were already present.
"""

import argparse
from pathlib import Path
import os
import tempfile

from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
FULL = ROOT / "crates/slot-ui/assets/SlotSimplifiedChinese.ttf"
KANA_SOURCE = ROOT / "crates/slot-ui/assets/SlotSimplifiedChinese.otf"

# Hiragana, Katakana, Katakana Phonetic Extensions and halfwidth katakana.
KANA_RANGES = (
    (0x3040, 0x30A0),
    (0x30A0, 0x3100),
    (0x31F0, 0x3200),
    (0xFF65, 0xFFA0),
)

# One font unit at 1000 upm: invisible at the 20 px description size.
MAX_ERR = 1.0


def source_kana(source_cmap):
    return sorted(
        cp
        for cp in source_cmap
        if any(start <= cp < end for start, end in KANA_RANGES)
    )


def missing_kana(target_path=FULL, source_path=KANA_SOURCE):
    target = TTFont(target_path, lazy=True)
    try:
        target_cmap = target.getBestCmap()
    finally:
        target.close()
    source = TTFont(source_path, lazy=True)
    try:
        source_cmap = source.getBestCmap()
    finally:
        source.close()
    wanted = source_kana(source_cmap)
    return wanted, [cp for cp in wanted if cp not in target_cmap]


def unique_name(cp, used):
    name = "uni%04X" % cp
    if name in used:
        name = "slotja%05X" % cp
    return name


def augment(target_path=FULL, source_path=KANA_SOURCE):
    target_path = Path(target_path)
    wanted, missing = missing_kana(target_path, source_path)
    if not missing:
        print(
            "ok: full face already covers all %d kana codepoints from %s"
            % (len(wanted), Path(source_path).name)
        )
        return 0

    bytes_before = target_path.stat().st_size
    # Keep head.modified (and therefore the output hash) deterministic.
    target = TTFont(target_path, recalcTimestamp=False)
    source = TTFont(source_path)
    source_cmap = source.getBestCmap()
    source_glyphs = source.getGlyphSet()
    source_hmtx = source["hmtx"].metrics
    source_vmtx = source["vmtx"].metrics if "vmtx" in source else None
    target_glyphs = target["glyf"]
    target_hmtx = target["hmtx"].metrics
    target_vmtx = target["vmtx"].metrics if "vmtx" in target else None

    order = target.getGlyphOrder()
    glyphs_before = len(order)
    used = set(order)
    converted = {}
    additions = []
    for cp in missing:
        src_name = source_cmap[cp]
        new_name = converted.get(src_name)
        if new_name is None:
            new_name = unique_name(cp, used)
            pen = TTGlyphPen(None)
            source_glyphs[src_name].draw(
                Cu2QuPen(pen, MAX_ERR, reverse_direction=True)
            )
            glyph = pen.glyph()
            target_glyphs[new_name] = glyph
            glyph.recalcBounds(target_glyphs)
            if glyph.numberOfContours == 0 or glyph.xMax <= glyph.xMin:
                raise RuntimeError(
                    "converted glyph %s has no outline" % new_name
                )
            advance = int(source_hmtx[src_name][0])
            target_hmtx[new_name] = (advance, int(glyph.xMin))
            if source_vmtx is not None and target_vmtx is not None:
                v_advance, top_bearing = source_vmtx[src_name]
                target_vmtx[new_name] = (v_advance, top_bearing)
            used.add(new_name)
            # glyf.__setitem__ appends a previously unseen glyph to the shared
            # glyphOrder list (which is the same list as `order`).
            assert order[-1] == new_name
            converted[src_name] = new_name
            additions.append(new_name)
        for table in target["cmap"].tables:
            if not table.isUnicode():
                continue
            if cp > 0xFFFF and table.format not in (12, 13):
                continue
            table.cmap[cp] = new_name

    target.setGlyphOrder(order)
    target["maxp"].numGlyphs = len(order)
    target["hhea"].numberOfHMetrics = len(target_hmtx)
    if target_vmtx is not None:
        target["vhea"].numberOfVMetrics = len(target_vmtx)
    os2 = target["OS/2"]
    # Hiragana (bit 49) and Katakana (bit 50) live in ulUnicodeRange2.
    os2.ulUnicodeRange2 |= (1 << (49 - 32)) | (1 << (50 - 32))

    # Write beside the asset and replace atomically; keep the old face intact
    # if compiling the merged font fails.
    fd, temp_name = tempfile.mkstemp(
        prefix=".slot-full-ja-", suffix=".ttf", dir=str(target_path.parent)
    )
    os.close(fd)
    temp_path = Path(temp_name)
    try:
        target.save(temp_path)
        target.close()
        source.close()
        os.replace(temp_path, target_path)
    finally:
        if temp_path.exists():
            temp_path.unlink()

    bytes_after = target_path.stat().st_size
    print(
        "ok: added %d kana codepoints (%d glyphs); full face %d -> %d glyphs, "
        "%d -> %d bytes"
        % (
            len(missing),
            len(additions),
            glyphs_before,
            len(order),
            bytes_before,
            bytes_after,
        )
    )
    return 0


def check(target_path=FULL, source_path=KANA_SOURCE):
    wanted, missing = missing_kana(target_path, source_path)
    if missing:
        print(
            "error: full face is missing %d kana codepoints, first: %s"
            % (
                len(missing),
                " ".join("U+%04X" % cp for cp in missing[:12]),
            )
        )
        return 1
    print(
        "ok: full face covers all %d kana codepoints from %s"
        % (len(wanted), Path(source_path).name)
    )
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="only verify coverage; do not rewrite the font",
    )
    args = parser.parse_args()
    return check() if args.check else augment()


if __name__ == "__main__":
    raise SystemExit(main())
