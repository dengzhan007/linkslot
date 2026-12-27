#!/usr/bin/env python3
"""Report the on-disk size breakdown of an ELF64 little-endian executable.

Used by the device build to make binary-budget regressions visible.  This is a
small standalone parser so it also works on Windows where `readelf` may not be
installed.
"""

from __future__ import annotations

import argparse
import struct
import sys
from pathlib import Path

SHT_SYMTAB = 2
SHT_STRTAB = 3


def section_name(table: bytes, offset: int) -> str:
    end = table.find(b"\0", offset)
    if end < 0:
        end = len(table)
    return table[offset:end].decode("utf-8", errors="replace")


def read_sections(data: bytes) -> list[dict]:
    if data[:4] != b"\x7fELF":
        raise ValueError("not an ELF file")
    if data[4] != 2 or data[5] != 1:
        raise ValueError("expected ELF64 little-endian")
    (shoff,) = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 0x3A)
    if shoff == 0 or shnum == 0:
        return []
    if shentsize < 64 or shoff + shentsize * shnum > len(data):
        raise ValueError("invalid section header table")
    raw = []
    for index in range(shnum):
        fields = struct.unpack_from("<IIQQQQIIQQ", data, shoff + index * shentsize)
        raw.append(fields)
    shstr = b""
    if shstrndx < len(raw):
        header = raw[shstrndx]
        start, size = header[4], header[5]
        if header[1] != SHT_STRTAB or start + size > len(data):
            raise ValueError("invalid section-name table")
        shstr = data[start : start + size]
    sections = []
    for fields in raw:
        sh_name, sh_type, sh_flags, _, sh_offset, sh_size, _, _, _, sh_entsize = fields
        sections.append(
            {
                "name": section_name(shstr, sh_name) if shstr else "",
                "type": sh_type,
                "flags": sh_flags,
                "offset": sh_offset,
                "size": sh_size,
                "entsize": sh_entsize,
            }
        )
    return sections


def fmt_bytes(value: int) -> str:
    return f"{value:,} B ({value / 1_000_000:.2f} MB)"


def report(path: Path) -> dict:
    data = path.read_bytes()
    sections = read_sections(data)
    by_name = {section["name"]: section for section in sections}
    alloc = sum(section["size"] for section in sections if section["flags"] & 0x2)
    symbols = sum(
        section["size"]
        for section in sections
        if section["name"] in (".symtab", ".strtab", ".shstrtab") or section["type"] == SHT_SYMTAB
    )
    symtab = by_name.get(".symtab")
    print(f"{path}: {fmt_bytes(len(data))}")
    for name in (".text", ".rodata", ".data", ".symtab", ".strtab"):
        section = by_name.get(name)
        if section and section["size"]:
            print(f"  {name:<10} {section['size']:>12,} B")
    print(f"  {'ALLOC':<10} {alloc:>12,} B")
    print(f"  {'symbols':<10} {symbols:>12,} B")
    print(f"  {'stripped':<10} {'yes' if symtab is None else 'no'}")
    return {"file_size": len(data), "alloc": alloc, "symbols": symbols, "stripped": symtab is None}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("paths", nargs="+", type=Path)
    parser.add_argument("--assert-stripped", action="store_true")
    args = parser.parse_args(argv[1:])
    failed = False
    for index, path in enumerate(args.paths):
        if index:
            print()
        try:
            result = report(path)
        except (OSError, ValueError, struct.error) as error:
            print(f"{path}: {error}", file=sys.stderr)
            return 2
        if args.assert_stripped and not result["stripped"]:
            print(f"{path}: 内部符号表未剥离（.symtab 仍存在）", file=sys.stderr)
            failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
