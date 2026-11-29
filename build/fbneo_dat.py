#!/usr/bin/env python3
"""把 FBNeo 的 ClrMamePro XML DAT 转成 linkSlot 的 DAT JSON。

用法：
    python3 build/fbneo_dat.py \\
        --dat "target/fbneo-dat/<commit>/dats/FinalBurn Neo (ClrMame Pro XML, Arcade only).dat" \\
        --platform arcade \\
        --drivers vendor/fbneo-src.tar.gz \\
        --out dist/platforms/arcade.dat.json

- `--platform arcade`：排除 `sourcefile` 以 `neogeo/` 开头的条目（那 708 个属
  NeoGeo 包），其余全部保留；
- `--platform neogeo`：只保留 `neogeo/*`；
- **BIOS 与 clone 一律保留**：`is_bios` / `parent` 写进 JSON，过滤是扫描器的职责。
  在 DAT 阶段就把它们删掉，用户装了一个只含 clone 的库就再也看不到任何提示。
- 输出按 set 名升序，紧凑 JSON（这张表要装到卡上，不追求好看）。

`players` / `orientation`：FBNeo 的 ClrMamePro DAT 里**没有**这两个字段，所以只有
传入 `--drivers`（FBNeo 源码包或源码目录）时才从驱动表补出来——驱动表里的
`BDF_ORIENTATION_VERTICAL` 和 `Players` 就是这两项的真值。不传时保持旧输出
（读端缺省 1 / Horizontal），这样只改扫描逻辑的场合不必依赖源码包。

两者都只写"非缺省值"，让卡上的 JSON 保持紧凑：
- `orientation` 只在竖板写 `"vertical"`（缺省即横板）；
- `players` 只在多人时写（缺省 1）。
"""

import argparse
import json
import re
import sys
import tarfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path


# 精确到源文件：同一驱动前缀下这几套板子的身份差别必须保留。
SYSTEM_BY_FILE = {
    "cps3/d_cps3.cpp": "CPS-3",
    "capcom/d_cps1.cpp": "CPS-1",
    "capcom/d_cps2.cpp": "CPS-2",
    "capcom/d_cps2_custom.cpp": "CPS-2",
    "capcom/d_mitchell.cpp": "Mitchell",
}

# 其余按驱动目录归组；没列到的（pre90s、pst90s、nes、megadrive、d_parent.cpp…）
# 都算通用街机。
SYSTEM_BY_PREFIX = {
    "capcom": "Capcom",
    "neogeo": "NEOGEO",
    "konami": "Konami",
    "sega": "Sega",
    "taito": "Taito",
    "irem": "Irem",
    "dataeast": "Data East",
    "cave": "CAVE",
    "toaplan": "Toaplan",
    "psikyo": "Psikyo",
    "atari": "Atari",
    "midway": "Midway",
    "galaxian": "Galaxian",
    "pgm": "PGM",
    "pgm2": "PGM2",
}

NEOGEO_PREFIX = "neogeo/"


def system_for(sourcefile: str) -> str:
    """驱动源文件 → 展示用的机板名（读端只用它做副标题）。"""
    if sourcefile in SYSTEM_BY_FILE:
        return SYSTEM_BY_FILE[sourcefile]
    prefix = sourcefile.split("/", 1)[0]
    return SYSTEM_BY_PREFIX.get(prefix, "Arcade")


def is_neogeo(sourcefile: str) -> bool:
    return sourcefile.startswith(NEOGEO_PREFIX)


def games(path: Path):
    """流式产出 (set, title, system, year, parent, is_bios, sourcefile)。

    `iterparse` + `element.clear()`：14 MB / 8747 个 game 的整棵树没必要驻留内存。
    """
    for _, element in ET.iterparse(path, events=("end",)):
        if element.tag != "game":
            continue
        set_name = (element.get("name") or "").strip()
        sourcefile = (element.get("sourcefile") or "").strip()
        description = ""
        year = ""
        for child in element:
            if child.tag == "description" and not description:
                description = (child.text or "").strip()
            elif child.tag == "year" and not year:
                year = (child.text or "").strip()
        parent = (element.get("cloneof") or "").strip()
        is_bios = (element.get("isbios") or "").strip().lower() == "yes"
        yield {
            "set": set_name,
            "title": description or set_name,
            "system": system_for(sourcefile),
            "year": year,
            "parent": parent,
            "is_bios": is_bios,
        }, sourcefile
        element.clear()


def header_version(path: Path) -> str:
    """读 `<header><version>`；只解析头部，不建整棵树。"""
    for _, element in ET.iterparse(path, events=("start", "end")):
        if element.tag == "version" and element.text:
            return element.text.strip()
        # game 一开始就说明头部结束了。
        if element.tag == "game":
            break
    return ""


# ---- 驱动表（可选）：DAT 没有的 orientation / players 的真值 -----------------

DRIVER_ENTRY = re.compile(r"struct\s+BurnDriver\s+\w+\s*=\s*\{", re.M)
INT_TOKEN = re.compile(r"^(?:0[xX][0-9a-fA-F]+|\d+)$")


def split_fields(body: str) -> list[str]:
    """按顶层逗号切一个 C 初始化列表（字符串/括号里的逗号不算）。"""
    fields: list[str] = []
    current: list[str] = []
    depth = 0
    in_string = False
    i = 0
    while i < len(body):
        ch = body[i]
        if in_string:
            current.append(ch)
            if ch == "\\" and i + 1 < len(body):
                current.append(body[i + 1])
                i += 2
                continue
            if ch == '"':
                in_string = False
            i += 1
            continue
        if ch == '"':
            in_string = True
            current.append(ch)
        elif ch in "([{":
            depth += 1
            current.append(ch)
        elif ch in ")]}":
            depth -= 1
            current.append(ch)
        elif ch == "," and depth == 0:
            fields.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
        i += 1
    if "".join(current).strip():
        fields.append("".join(current).strip())
    return fields


def drivers_in(text: str):
    """产出驱动文件里的 (set, vertical, players)。"""
    for match in DRIVER_ENTRY.finditer(text):
        brace = text.find("{", match.start())
        depth, i = 0, brace
        while i < len(text):
            if text[i] == "{":
                depth += 1
            elif text[i] == "}":
                depth -= 1
                if depth == 0:
                    break
            i += 1
        fields = split_fields(text[brace + 1 : i])
        if len(fields) < 15 or not fields[0].startswith('"'):
            continue
        set_name = fields[0].split('"')[1].split("\\0")[0].strip()
        if not set_name or " " in set_name or "(" in set_name:
            continue
        flags = next((field for field in fields if "BDF_" in field), "")
        vertical = "BDF_ORIENTATION_VERTICAL" in flags
        # Flags 后面紧挨着的就是 Players（见 burnint.h 的 BurnDriver）。
        players = 1
        if "BDF_" in flags:
            at = fields.index(flags)
            if at + 1 < len(fields) and INT_TOKEN.match(fields[at + 1].strip()):
                players = int(fields[at + 1], 0)
        yield set_name, vertical, players


def driver_table(source: Path) -> tuple[dict, str]:
    """读 FBNeo 源码（.tar.gz 或解出来的目录）→ ({set: (vertical, players)}, commit)。

    只读 `src/burn/drv/**/*.cpp`：驱动定义就在那里，别的文件里的
    `struct BurnDriver` 都是引用。
    """
    table: dict = {}
    commit = ""
    if source.is_dir():
        for path in source.rglob("*.cpp"):
            if "/drv/" not in path.as_posix() and "\\drv\\" not in str(path):
                continue
            with path.open("r", encoding="utf-8", errors="replace") as fh:
                for row in drivers_in(fh.read()):
                    table[row[0]] = (row[1], row[2])
        for part in source.parts:
            if part.startswith("FBNeo-") and len(part) > 8:
                commit = part.split("-", 1)[1]
        return table, commit

    with tarfile.open(source, "r:gz") as tar:
        for member in tar:
            if not member.isfile() or not member.name.endswith(".cpp"):
                continue
            if "/src/burn/drv/" not in member.name:
                continue
            handle = tar.extractfile(member)
            if handle is None:
                continue
            text = handle.read().decode("utf-8", "replace")
            for row in drivers_in(text):
                table[row[0]] = (row[1], row[2])
        first = tar.getnames()[0] if tar.getnames() else ""
        if first.startswith("FBNeo-"):
            commit = first.split("/", 1)[0].split("-", 1)[1]
    return table, commit


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Convert a ClrMamePro DAT to linkSlot JSON")
    parser.add_argument("--dat", required=True, help="ClrMamePro XML DAT")
    parser.add_argument("--platform", required=True, choices=["arcade", "neogeo"])
    parser.add_argument(
        "--drivers",
        help="FBNeo 源码包（.tar.gz）或源码目录；给出时从驱动表补 orientation/players",
    )
    parser.add_argument("--out", required=True)
    args = parser.parse_args(argv)

    dat_path = Path(args.dat)
    if not dat_path.is_file():
        raise SystemExit(f"找不到 DAT：{dat_path}")

    drivers: dict = {}
    driver_commit = ""
    if args.drivers:
        source = Path(args.drivers)
        if not source.exists():
            raise SystemExit(f"找不到 FBNeo 源码：{source}")
        drivers, driver_commit = driver_table(source)
        print(f"drivers: {len(drivers)} sets", file=sys.stderr)

    started = time.monotonic()
    version = header_version(dat_path)
    sets = []
    skipped_platform = 0
    vertical = 0
    multiplayer = 0
    for entry, sourcefile in games(dat_path):
        if not entry["set"]:
            continue
        wants = is_neogeo(sourcefile)
        if (args.platform == "neogeo") != wants:
            skipped_platform += 1
            continue
        info = drivers.get(entry["set"])
        if info is not None:
            is_vertical, players = info
            if is_vertical:
                entry["orientation"] = "vertical"
                vertical += 1
            if players > 1:
                entry["players"] = players
                multiplayer += 1
        sets.append(entry)
    sets.sort(key=lambda entry: entry["set"])

    generated_from = {"dat": dat_path.name, "version": version}
    if args.drivers:
        generated_from["drivers"] = Path(args.drivers).name
        if driver_commit:
            generated_from["drivers_commit"] = driver_commit

    document = {
        "schema": 1,
        "platform": args.platform,
        "generated_from": generated_from,
        "sets": sets,
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(document, ensure_ascii=False, separators=(",", ":"))
    out.write_text(payload + "\n", encoding="utf-8", newline="\n")
    elapsed_ms = (time.monotonic() - started) * 1000

    bios = sum(1 for entry in sets if entry["is_bios"])
    clones = sum(1 for entry in sets if entry["parent"])
    extra = f", {vertical} vertical, {multiplayer} 2P+" if args.drivers else ""
    print(
        f"{out.name}: {len(sets)} sets ({bios} bios, {clones} clones, "
        f"{skipped_platform} filtered{extra}) {out.stat().st_size} B  {elapsed_ms:.0f} ms",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
