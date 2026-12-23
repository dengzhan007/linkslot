#!/usr/bin/env python3
"""Build linkSlot's PaperPlane kernel boot logo (design §4.9).

PaperPlane draws the boot picture from the kernel's built-in CLUT224 logo:
`drivers/video/logo/logo_paperplane_clut224.ppm` is added by
`packages/linux/patches/0003-video-logo-the-paperplane-logo-as-a-file.patch`
and turned into `logo_linux_clut224.c` by the kernel's logo Makefile; fbcon
then centres it (`fbcon=logo-pos:center,logo-count:1`).

    python3 paperplane/scripts/make-kernel-logo.py \
        [--bmp card/System/linkSlot/assets/bootlogo.bmp] \
        [--height 200] [--out logo.ppm] \
        [--paperplane PATH]

--out writes the PPM (P3, maxval 255).  --paperplane PATH rewrites that
checkout's logo patch so its next kernel build shows the linkSlot logo; the
logo is scaled with nearest-neighbour and mapped to a 6x6x6 (216 colour)
palette, which always fits CLUT224's 224-entry table.
"""

import argparse
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DEFAULT_BMP = os.path.join(ROOT, "card", "System", "linkSlot", "assets", "bootlogo.bmp")
LOGO_REL = "drivers/video/logo/logo_paperplane_clut224.ppm"
PATCH_REL = "packages/linux/patches/0003-video-logo-the-paperplane-logo-as-a-file.patch"
MAX_COLOURS = 224


def die(msg):
    print(f"make-kernel-logo: {msg}", file=sys.stderr)
    sys.exit(1)


def read_bmp(path):
    """Decode a 24-bit uncompressed BMP into (width, height, [(r, g, b), ...])."""
    with open(path, "rb") as fh:
        data = fh.read()
    if data[:2] != b"BM" or len(data) < 54:
        die(f"{path}: not a BMP file")
    offset = int.from_bytes(data[10:14], "little")
    width = int.from_bytes(data[18:22], "little", signed=True)
    height = int.from_bytes(data[22:26], "little", signed=True)
    bpp = int.from_bytes(data[28:30], "little")
    compression = int.from_bytes(data[30:34], "little")
    if bpp != 24 or compression != 0:
        die(f"{path}: need a 24-bit uncompressed BMP (got {bpp} bpp, compression {compression})")
    top_down = height < 0
    height = abs(height)
    stride = (width * 3 + 3) & ~3
    if offset + stride * height > len(data) or width <= 0:
        die(f"{path}: truncated BMP")
    pixels = []
    for y in range(height):
        row = y if top_down else height - 1 - y
        base = offset + row * stride
        for x in range(width):
            b, g, r = data[base + x * 3 : base + x * 3 + 3]
            pixels.append((r, g, b))
    return width, height, pixels


def fit_height(width, height, target_h):
    target_h = max(8, min(target_h, height))
    target_w = max(1, round(width * target_h / height))
    return target_w, target_h


def scale_nearest(pixels, w, h, tw, th):
    out = []
    for y in range(th):
        sy = min(h - 1, y * h // th)
        row = sy * w
        for x in range(tw):
            sx = min(w - 1, x * w // tw)
            out.append(pixels[row + sx])
    return out


def quantize_6(pixels):
    """Map every channel to the nearest of 6 levels (0, 51, ..., 255)."""
    levels = [round(i * 255 / 5) for i in range(6)]
    table = {}
    out = []
    for rgb in pixels:
        q = tuple(min(levels, key=lambda lv: abs(lv - c)) for c in rgb)
        if q not in table:
            table[q] = True
        out.append(q)
    if len(table) > MAX_COLOURS:
        die(f"quantisation produced {len(table)} colours (CLUT224 allows {MAX_COLOURS})")
    return out


def ppm_text(width, height, pixels):
    values = []
    for r, g, b in pixels:
        values.extend((str(r), str(g), str(b)))
    lines = ["P3", f"{width} {height}", "255"]
    for i in range(0, len(values), 80):
        lines.append(" ".join(values[i : i + 80]))
    return "\n".join(lines) + "\n"


def convert_bmp(bmp_path, target_height):
    width, height, pixels = read_bmp(bmp_path)
    tw, th = fit_height(width, height, target_height)
    scaled = scale_nearest(pixels, width, height, tw, th)
    quantized = quantize_6(scaled)
    return tw, th, quantized


def rewrite_logo_patch(patch_path, ppm):
    with open(patch_path, encoding="utf-8") as fh:
        lines = fh.read().splitlines()
    try:
        start = next(i for i, l in enumerate(lines) if l.startswith(f"+++ b/{LOGO_REL}"))
    except StopIteration:
        die(f"{patch_path}: no hunk for {LOGO_REL}")
    hunk = start + 1
    if not lines[hunk].startswith("@@ -0,0 +1,"):
        die(f"{patch_path}: unexpected hunk header {lines[hunk]!r}")
    end = hunk + 1
    while end < len(lines) and lines[end].startswith("+"):
        end += 1
    new_lines = ppm.splitlines()
    header = f"@@ -0,0 +1,{len(new_lines)} @@"
    out = lines[:start] + [lines[start], header] + ["+" + l for l in new_lines] + lines[end:]
    with open(patch_path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(out) + "\n")
    return len(new_lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bmp", default=DEFAULT_BMP)
    ap.add_argument("--height", type=int, default=200,
                    help="logo height in pixels, kept with the bitmap's aspect (default 200)")
    ap.add_argument("--out", help="write the P3 PPM here")
    ap.add_argument("--paperplane", help="PaperPlane checkout whose logo patch to rewrite")
    args = ap.parse_args()

    tw, th, pixels = convert_bmp(args.bmp, args.height)
    ppm = ppm_text(tw, th, pixels)
    if args.out:
        with open(args.out, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(ppm)
    if args.paperplane:
        patch = os.path.join(args.paperplane, PATCH_REL)
        if not os.path.isfile(patch):
            die(f"{patch} not found")
        n = rewrite_logo_patch(patch, ppm)
        print(f"rewrote {patch} ({n} lines, {tw}x{th})")
        print("Rebuild the kernel (tools/build_kernel.sh h700 h1) so the image uses the new logo.")
    if not args.out and not args.paperplane:
        sys.stdout.write(ppm)


if __name__ == "__main__":
    main()
