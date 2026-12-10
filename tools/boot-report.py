#!/usr/bin/env python3
"""Print the boot timeline of a linkSlot `slot.log`.

Usage:
    python3 tools/boot-report.py linkSlot/Logs/slot.log
    python3 tools/boot-report.py rg34xx_20261210232558_log.zip      # reads slot.log + slot.log.1
    python3 tools/boot-report.py slot.log --baseline old-slot.log    # deltas for shared phases

The script is read-only and only understands the lines the boot code writes:
`slot: boot: <phase> at <ms> ms (uptime <s>s)` plus a few scan/cache/font
one-liners.  Times are app-internal (first column) and kernel uptime.
"""

from __future__ import annotations

import argparse
import re
import sys
import zipfile
from pathlib import Path

MARK = re.compile(r"slot: boot: (.+?) at ([0-9.]+) ms \(uptime ([0-9.]+)s\)")
VERSION = re.compile(r"slot: version: (.+)")
GL_CACHE = re.compile(r"slot: gl cache: (.+)")
SCAN_HIT = re.compile(r"slot: scan: cache hit \((.+)\)")
SCAN_SPLIT = re.compile(r"slot: scan: cache split: (.+)")
SCAN_REPORT = re.compile(r"slot: scan: report (.+)")
AUDIO = re.compile(r"slot: audio: opened in (.+)")
FONT_FULL = re.compile(r"slot: font: full face installed")


def log_text(path: Path) -> str:
    if path.suffix.lower() == ".zip":
        with zipfile.ZipFile(path) as archive:
            name = next(
                (n for n in ("linkSlot/Logs/slot.log", "slot.log") if n in archive.namelist()),
                None,
            )
            if name is None:
                raise SystemExit(f"{path}: no linkSlot/Logs/slot.log inside")
            return archive.read(name).decode("utf-8", "replace")
    return path.read_text(encoding="utf-8", errors="replace")


def parse(text: str):
    marks: list[tuple[str, float, float]] = []
    notes: list[str] = []
    for line in text.splitlines():
        m = MARK.search(line)
        if m:
            marks.append((m.group(1), float(m.group(2)), float(m.group(3))))
            continue
        for regex, label in (
            (VERSION, "version"),
            (GL_CACHE, "gl cache"),
            (SCAN_HIT, "scan hit"),
            (SCAN_SPLIT, "scan split"),
            (SCAN_REPORT, "scan report"),
            (AUDIO, "audio"),
        ):
            m = regex.search(line)
            if m:
                notes.append(f"{label}: {m.group(1).strip()}")
                break
        else:
            if FONT_FULL.search(line):
                notes.append("font: full face installed")
    return marks, notes


def by_name(marks):
    return {phase: (ms, uptime) for phase, ms, uptime in marks}


def gap(marks, first, second):
    table = by_name(marks)
    if first not in table or second not in table:
        return None
    return table[second][0] - table[first][0]


GAPS = [
    ("warm", "warm start", "warm done"),
    ("scan prefetch -> thread start", "scan prefetch", "scan thread start"),
    ("scan start -> list (App wait)", "scan start", "scan: list"),
    ("surface -> compositor", "surface", "compositor"),
    ("root ready -> root/theme", "root ready", "root and theme"),
    ("boot faces", "boot faces start", "shelf faces"),
    ("first advance -> first render", "first advance", "first render"),
    ("deferred spawn", "deferred faces start", "deferred faces spawned"),
    ("deferred total", "deferred faces start", "deferred faces"),
    ("ui faces bake", "ui face build started", "ui faces baked"),
    ("boot start -> font switched", "start", "font switched"),
]


def report(path: Path, baseline: Path | None) -> None:
    text = log_text(path)
    marks, notes = parse(text)
    if not marks:
        raise SystemExit(f"{path}: no boot marks found")
    print(f"# {path.name}")
    for note in notes:
        print(f"# {note}")
    print(f"{'phase':38s} {'app ms':>10s} {'kernel s':>10s}")
    for phase, ms, uptime in marks:
        print(f"{phase:38s} {ms:10.1f} {uptime:10.2f}")

    computed = []
    for label, first, second in GAPS:
        value = gap(marks, first, second)
        if value is not None:
            computed.append((label, value))
    if computed:
        print("\n# derived (ms)")
        for label, value in computed:
            print(f"{label:38s} {value:10.1f}")

    if baseline is not None:
        base_marks, _ = parse(log_text(baseline))
        base = by_name(base_marks)
        other = by_name(marks)
        shared = [p for p in other if p in base]
        if shared:
            print(f"\n# delta vs {baseline.name} (ms)")
            for phase in shared:
                print(f"{phase:38s} {other[phase][0] - base[phase][0]:+10.1f}")
        else:
            print("\n# no shared boot phases to compare")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Print a linkSlot boot timeline.")
    parser.add_argument("log", type=Path)
    parser.add_argument("--baseline", type=Path, default=None)
    args = parser.parse_args(argv[1:])
    if not args.log.exists():
        raise SystemExit(f"error: {args.log} does not exist")
    report(args.log, args.baseline)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
