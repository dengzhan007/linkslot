#!/usr/bin/env python3
"""把扩展包元数据和文件打成 `.lsp`（ZIP 容器）。

用法：
    python3 build/pack_lsp.py \\
        --meta packs/supafaust/pack.json \\
        --payload System/linkSlot/cores/supafaust/supafaust_libretro.so=vendor/supafaust_libretro.so \\
        --out dist/packs/linkslot-pack-supafaust-v1.0.0.lsp

- `--payload` 可以重复，格式是「卡内相对路径=本地文件」；平台包（schema 2）
  需要多份 payload（核心 + DAT + 可选资产）；
- `--bios-dir` 可以把 FBNeo 的 BIOS 目录一次收进 `BIOS/fbneo/`（`BIOS/*.zip`
  与 `BIOS/fbneo/**`），不必逐个写 `--payload`；
- `pack.json` 里的 `files` 由脚本按实际文件计算（大小 + sha256）；
- ZIP 内层就是卡内目标路径，安装器只接受白名单目录；
- 时间戳跟随 `SOURCE_DATE_EPOCH`，同样的输入产生同样的包。
"""

import argparse
import datetime
import json
import os
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EPOCH = int(os.environ.get("SOURCE_DATE_EPOCH", "0") or "0")
CORE_PREFIX = "System/linkSlot/cores/"
# 核心 id 与动态库文件名前缀不同的条目（与 crates/slot-model/src/core.rs 同步）。
CORE_DYLIBS = {"arqgba": "arq_gba"}


def zip_time() -> tuple:
    if EPOCH <= 0:
        return (1980, 1, 1, 0, 0, 0)
    moment = datetime.datetime.fromtimestamp(EPOCH, datetime.timezone.utc)
    return (max(moment.year, 1980), moment.month, moment.day, moment.hour, moment.minute, moment.second)


def sha256(data: bytes) -> str:
    import hashlib

    return hashlib.sha256(data).hexdigest()


PLATFORM_PREFIX = "System/linkSlot/extensions/platforms/"
ASSET_EXTENSIONS = (".png", ".jpg", ".jpeg", ".webp")
# 街机运行依赖：FBNeo 的 system 目录（`BIOS/fbneo/`）。
BIOS_PREFIX = "BIOS/fbneo/"
BIOS_EXTENSIONS = (".zip", ".dat", ".nv", ".fs", ".xml", ".ips", ".wav", ".bin", ".json")
MAX_BIOS_BYTES = 16 * 1024 * 1024


def check_platform_path(meta: dict, card_path: str) -> None:
    """平台包的轻量白名单（真校验在 app 里，这里只挡住明显的错）。

    四类：核心 `.so`、`metadata/`（`<platform>.dat.json`、`arcade-link.json`、
    `arcade-titles.zh-CN.json`）、`assets/` 下的图片，以及 `BIOS/fbneo/` 下
    FBNeo 的 BIOS/依赖文件。脚本不做 schema 全面校验——那是
    `packs.rs::validate_platform_pack` 的事，两边重复实现只会让两边一起漂移。
    """
    pack_id = str(meta.get("id") or "")
    cores = [str(core.get("id") or "") for core in meta.get("cores") or []]
    platforms = [str(decl.get("id") or "") for decl in meta.get("platforms") or []]

    for core in cores:
        if card_path == f"{CORE_PREFIX}{core}/{core}_libretro.so":
            return
    if card_path.startswith(BIOS_PREFIX):
        rest = card_path[len(BIOS_PREFIX):]
        if rest and rest.count("/") <= 3 and rest.lower().endswith(BIOS_EXTENSIONS):
            return
        raise SystemExit(
            f"平台包 BIOS 只接受 {BIOS_PREFIX}<1–4 层>/{BIOS_EXTENSIONS}：{card_path}"
        )
    own_prefix = f"{PLATFORM_PREFIX}{pack_id}/"
    if card_path.startswith(f"{own_prefix}metadata/"):
        name = card_path[len(f"{own_prefix}metadata/"):]
        if name.endswith(".dat.json") and name[: -len(".dat.json")] in platforms:
            return
        # The arcade link whitelist ships with the platform pack so the list
        # and the FBNeo core it was measured against update together.
        if name == "arcade-link.json":
            return
        # The Chinese marquee table is pack data for the same reason: a title
        # fix must not need a new app build.
        if name == "arcade-titles.zh-CN.json":
            return
        raise SystemExit(
            "平台包 metadata 只接受 <platform>.dat.json、arcade-link.json "
            f"和 arcade-titles.zh-CN.json：{card_path}"
        )
    if card_path.startswith(f"{own_prefix}assets/"):
        rest = card_path[len(f"{own_prefix}assets/"):]
        if rest.count("/") <= 3 and rest.lower().endswith(ASSET_EXTENSIONS):
            return
        raise SystemExit(f"平台包 assets 只接受 1–4 层、{ASSET_EXTENSIONS} 图片：{card_path}")
    raise SystemExit(
        f"平台包只允许核心库、{own_prefix}metadata/、{own_prefix}assets/ 与 {BIOS_PREFIX}：{card_path}"
    )


def load_payloads(specs: list[str]) -> dict[str, bytes]:
    payloads: dict[str, bytes] = {}
    for spec in specs:
        if "=" not in spec:
            raise SystemExit(f"--payload 需要 卡内路径=本地文件：{spec}")
        card_path, local_path = spec.split("=", 1)
        card_path = card_path.strip().strip("/")
        if card_path in payloads:
            raise SystemExit(f"重复的目标路径：{card_path}")
        source = Path(local_path)
        if not source.is_file():
            raise SystemExit(f"找不到文件：{source}")
        payloads[card_path] = source.read_bytes()
    if not payloads:
        raise SystemExit("至少需要一个 --payload")
    return payloads


def load_bios_payloads(source: Path) -> dict[str, bytes]:
    """把 FBNeo 的 BIOS 目录收进 `BIOS/fbneo/`。

    - `BIOS/*.zip`（`neogeo.zip` / `pgm.zip`）→ `BIOS/fbneo/<name>.zip`；
    - `BIOS/fbneo/**` 原样保留（`hiscore.dat`、`cheats/`、`samples/`、DAT …）。

    其它目录（例如给 GBA 用的 `BIOS/gba_bios.bin`）不会被打进街机包。
    """
    if not source.is_dir():
        raise SystemExit(f"--bios-dir 不是目录：{source}")
    payloads: dict[str, bytes] = {}
    for path in sorted(source.rglob("*")):
        if not path.is_file():
            continue
        relative = path.relative_to(source)
        parts = relative.parts
        if parts[0].lower() == "fbneo" and len(parts) >= 2:
            card_path = BIOS_PREFIX + "/".join(parts[1:])
        elif len(parts) == 1 and path.suffix.lower() == ".zip":
            card_path = BIOS_PREFIX + path.name
        else:
            continue
        if path.suffix.lower() not in BIOS_EXTENSIONS:
            raise SystemExit(f"BIOS 目录里有不支持的扩展名：{path}")
        data = path.read_bytes()
        if len(data) > MAX_BIOS_BYTES:
            raise SystemExit(f"平台包 BIOS 文件超过 {MAX_BIOS_BYTES // (1024 * 1024)} MiB：{path}")
        payloads[card_path] = data
    if not payloads:
        raise SystemExit(f"{source} 里没有可打包的 BIOS/依赖文件")
    return payloads


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Build a .lsp extension pack")
    parser.add_argument("--meta", required=True, help="pack.json 模板")
    parser.add_argument("--payload", action="append", default=[], help="卡内路径=本地文件")
    parser.add_argument(
        "--bios-dir",
        help="从 FBNeo 的 BIOS 目录收集依赖：BIOS/*.zip 与 BIOS/fbneo/** → BIOS/fbneo/",
    )
    parser.add_argument("--out", required=True)
    args = parser.parse_args(argv)

    meta = json.loads(Path(args.meta).read_text(encoding="utf-8"))
    kind = meta.get("kind")
    if kind not in ("core", "achievements", "platform"):
        raise SystemExit(f"不支持的扩展包类型：{kind}")
    # 平台包是新格式（多文件 + 模板声明），用 schema 2；旧包仍是 1。
    expected_schema = 2 if kind == "platform" else 1
    if meta.get("schema") != expected_schema:
        raise SystemExit(f"{kind} 包的 schema 必须是 {expected_schema}")
    pack_id = str(meta.get("id") or "")
    if not pack_id:
        raise SystemExit("pack.json 缺少 id")

    payloads = load_payloads(args.payload)
    if args.bios_dir:
        if kind != "platform":
            raise SystemExit("--bios-dir 只适用于平台包")
        for card_path, data in load_bios_payloads(Path(args.bios_dir)).items():
            if card_path in payloads:
                raise SystemExit(f"重复的目标路径：{card_path}")
            payloads[card_path] = data
    files = []
    for card_path, data in sorted(payloads.items()):
        if kind == "core":
            expected_prefix = f"{CORE_PREFIX}{pack_id}/"
            if not card_path.startswith(expected_prefix):
                raise SystemExit(f"核心包路径必须在 {expected_prefix} 下：{card_path}")
            # 核心 id 与动态库文件名不一定相同（例如 arqGBA 的 id 是
            # `arqgba`，库文件是 `arq_gba_libretro.so`）；与 slot-model
            # 的核心表保持一致。
            dylib = CORE_DYLIBS.get(pack_id, pack_id)
            expected_name = f"{dylib}_libretro.so"
            if card_path != f"{expected_prefix}{expected_name}":
                raise SystemExit(
                    f"核心文件必须是 {expected_prefix}{expected_name}：{card_path}"
                )
        elif kind == "platform":
            check_platform_path(meta, card_path)
            if card_path.startswith(BIOS_PREFIX) and len(data) > MAX_BIOS_BYTES:
                raise SystemExit(
                    f"平台包 BIOS 文件超过 {MAX_BIOS_BYTES // (1024 * 1024)} MiB：{card_path}"
                )
        else:
            if not card_path.startswith("linkSlot/Achievements/"):
                raise SystemExit(
                    f"成就包路径必须在 linkSlot/Achievements/ 下：{card_path}"
                )
            if not card_path.endswith((".json", ".png")):
                raise SystemExit(f"成就包只接受 .json/.png：{card_path}")
        files.append({"path": card_path, "size": len(data), "sha256": sha256(data)})
    if kind == "platform" and not any(
        card_path.endswith("_libretro.so") for card_path in payloads
    ):
        raise SystemExit("平台包必须带核心：缺少 <core>_libretro.so")
    meta["files"] = files

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    manifest = (json.dumps(meta, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    stamp = zip_time()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
        info = zipfile.ZipInfo("pack.json", date_time=stamp)
        info.compress_type = zipfile.ZIP_DEFLATED
        archive.writestr(info, manifest)
        for card_path, data in sorted(payloads.items()):
            info = zipfile.ZipInfo(card_path, date_time=stamp)
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)
    digest = sha256(out.read_bytes())
    print(f"{out.name}  {out.stat().st_size} B  {digest}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
