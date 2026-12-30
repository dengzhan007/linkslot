#!/usr/bin/env python3
"""Print the boot timeline of a linkSlot `slot.log`.

Usage:
    python3 tools/boot-report.py linkSlot/Logs/slot.log
    python3 tools/boot-report.py rg34xx_20261210235847_log.zip      # slot.log + startup trace
    python3 tools/boot-report.py slot.log --baseline old-slot.log    # deltas for shared phases
    python3 tools/boot-report.py rg34xx_log.zip --all                # both boots in the zip
    python3 tools/boot-report.py rg34xx_log.zip --all --baseos       # plus BaseOS evidence

The script is read-only and only understands the lines the boot code writes:
`slot: boot: <phase> at <ms> ms (uptime <s>s)` plus a few scan/cache/font
one-liners, and the launcher's `slot-startup-r2.log` (`uptime=<s> launcher: ...`).
Times are app-internal (first column) and kernel uptime.

Newer archives also carry optional `baseos/` entries captured at export:
release, BaseOS boot log, handoff markers and the kernel ring buffer. Use
`--baseos` to print a compact summary of those entries.
"""

from __future__ import annotations

import argparse
import re
import sys
import zipfile
from pathlib import Path

MARK = re.compile(r"slot: boot: (.+?) at ([0-9.]+) ms \(uptime ([0-9.]+)s\)")
VERSION = re.compile(r"slot: version: (.+)")
BOOT_ID = re.compile(r"slot: boot-id: (\S+)")
BOOT_BASEOS = re.compile(r"slot: boot-baseos: (.+)")
BOOT_NOTE = re.compile(r"slot: boot-info: (.+)")
GL_CACHE = re.compile(r"slot: gl cache: (.+)")
SCAN_HIT = re.compile(r"slot: scan: cache hit \((.+)\)")
SCAN_SPLIT = re.compile(r"slot: scan: cache split: (.+)")
SCAN_REPORT = re.compile(r"slot: scan: report (.+)")
AUDIO = re.compile(r"slot: audio: opened in (.+)")
FONT_FULL = re.compile(r"slot: font: full face installed")
LAUNCHER = re.compile(r"uptime=([0-9.]+) launcher: (.+)")
ENV_LINE = re.compile(
    r"^(root=|Linux |lrwxrwxrwx |-rwx|cpus=|boot_id=|baseos-release:|"
    r"boot-frontend-exec:|boot-clock-handoff:|cmdline:|marker-(present|absent):)"
)


def zip_entry(path: Path, names: tuple[str, ...]) -> str | None:
    with zipfile.ZipFile(path) as archive:
        for name in names:
            if name in archive.namelist():
                return archive.read(name).decode("utf-8", "replace")
    return None


def log_text(path: Path, name: str = "slot.log") -> str:
    if path.suffix.lower() == ".zip":
        text = zip_entry(path, (f"linkSlot/Logs/{name}", name))
        if text is None:
            if name == "slot.log":
                raise SystemExit(f"{path}: no linkSlot/Logs/slot.log inside")
            return ""
        return text
    return path.read_text(encoding="utf-8", errors="replace")


def startup_text(path: Path) -> str | None:
    if path.suffix.lower() == ".zip":
        return zip_entry(
            path, ("linkSlot/Logs/slot-startup-r2.log", "slot-startup-r2.log")
        )
    if "startup" in path.name:
        return path.read_text(encoding="utf-8", errors="replace")
    return None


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
            (BOOT_ID, "boot id"),
            (BOOT_BASEOS, "BaseOS"),
            (BOOT_NOTE, "boot info"),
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


def print_timeline(path: Path, baseline: Path | None, name: str = "slot.log") -> None:
    text = log_text(path, name)
    if not text:
        return
    marks, notes = parse(text)
    if not marks:
        if name == "slot.log":
            raise SystemExit(f"{path}: no boot marks found")
        return
    print(f"# {path.name} ({name})")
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


def print_startup(path: Path) -> None:
    text = startup_text(path)
    if text is None:
        return
    lines = text.splitlines()
    print("\n# launcher trace")
    for line in lines:
        m = LAUNCHER.search(line)
        if m:
            print(f"{float(m.group(1)):8.2f}s  {m.group(2)}")
    env = [line for line in lines if ENV_LINE.match(line)]
    if env:
        print("\n# environment")
        for line in env:
            print(line)


def print_baseos(path: Path) -> None:
    """Print the BaseOS evidence added to newer export zips, if present."""
    if path.suffix.lower() != ".zip":
        return
    with zipfile.ZipFile(path) as archive:
        names = set(archive.namelist())
        wanted = [
            "baseos/runtime.txt",
            "baseos/baseos-release.txt",
            "baseos/baseos-boot.log",
            "baseos/baseos-boot.data.log",
            "baseos/baseos-boot.tmp.log",
        ]
        present = [name for name in wanted if name in names]
        if not present:
            return
        print("\n# BaseOS evidence")
        for name in present:
            print(f"## {name}")
            text = archive.read(name).decode("utf-8", "replace")
            if name == "baseos/baseos-boot.log":
                lines = text.splitlines()
                # Persistent logs accumulate across boots; the newest entry is
                # at the tail. Keep the output bounded for quick inspection.
                for line in lines[-40:]:
                    print(line)
            else:
                print(text.rstrip())
        if "baseos/dmesg.log" in names:
            print("\n## baseos/dmesg.log (first 40 lines; full copy is in the zip)")
            text = archive.read("baseos/dmesg.log").decode("utf-8", "replace")
            for line in text.splitlines()[:40]:
                print(line)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Print a linkSlot boot timeline.")
    parser.add_argument("log", type=Path)
    parser.add_argument("--baseline", type=Path, default=None)
    parser.add_argument(
        "--all", action="store_true", help="also print slot.log.1 from a log zip"
    )
    parser.add_argument(
        "--baseos",
        action="store_true",
        help="also print BaseOS evidence bundled in a newer log zip",
    )
    args = parser.parse_args(argv[1:])
    if not args.log.exists():
        raise SystemExit(f"error: {args.log} does not exist")
    print_timeline(args.log, args.baseline)
    if args.all and args.log.suffix.lower() == ".zip":
        print_timeline(args.log, None, "slot.log.1")
    print_startup(args.log)
    if args.baseos:
        print_baseos(args.log)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
