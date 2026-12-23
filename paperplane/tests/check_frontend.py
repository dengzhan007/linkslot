#!/usr/bin/env python3
"""Validate linkSlot's PaperPlane frontend folder.

    python3 paperplane/tests/check_frontend.py [PAPERPLANE_CHECKOUT]

Without a checkout the structural rules from PaperPlane's docs/frontends.md are
checked directly.  With a checkout (or PAPERPLANE_BASE) PaperPlane's own
`image/common.py::load_frontend` and `check_game_dirs` are imported and run on
the folder, so the builder's contract is what is tested.
"""

import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FRONTEND = os.path.join(ROOT, "paperplane", "frontend")
LAUNCH = os.path.join(ROOT, "card", "System", "linkSlot", "shell", "launch.sh")


def fail(msg):
    print(f"check_frontend: {msg}", file=sys.stderr)
    sys.exit(1)


def bare_checks():
    spec_path = os.path.join(FRONTEND, "frontend.json")
    if not os.path.isfile(spec_path):
        fail(f"{spec_path} is missing")
    with open(spec_path, encoding="utf-8") as fh:
        spec = json.load(fh)
    if spec.get("format", 1) != 1:
        fail("frontend.json format must be 1")
    name = spec.get("name", "")
    if not name or name in ("base", "diag") or not all(
        c.islower() or c.isdigit() or c in "_-" for c in name
    ):
        fail(f"bad frontend name {name!r}")
    prefix = spec.get("build_prefix", "f1")
    if len(prefix) != 2 or not prefix[0].islower() or not (prefix[1].islower() or prefix[1].isdigit()):
        fail(f"bad build_prefix {prefix!r}")
    overlay = spec.get("overlay", "overlay")
    start = os.path.join(FRONTEND, overlay, "frontend", name, "start.sh")
    if not os.path.isfile(start):
        fail(f"{start} must exist")
    if not os.access(start, os.X_OK):
        fail(f"{start} must be executable")
    if spec.get("logo", "on") not in ("on", "off"):
        fail("logo must be on or off")
    if "release" in spec:
        fail("this frontend ships no release zip: the app stays on GAMES")
    dirs = spec.get("game_partition_dirs", [])
    if not isinstance(dirs, list):
        fail("game_partition_dirs must be a list")
    seen = set()
    for d in dirs:
        if not isinstance(d, str) or not d or d.startswith("/") or ":" in d or "\\" in d:
            fail(f"bad game_partition_dirs entry {d!r}")
        if d.lower() in seen:
            fail(f"game_partition_dirs {d!r} twice")
        parent = d.rsplit("/", 1)[0] if "/" in d else None
        if parent and parent.lower() not in seen:
            fail(f"game_partition_dirs {d!r} before its parent")
        seen.add(d.lower())
    for required in ("System", "System/linkSlot", "linkSlot", "Games"):
        if required.lower() not in seen:
            fail(f"game_partition_dirs misses {required!r}")
    if spec.get("wifi_sleep_hook") is not True:
        # linkSlot never suspends (no /sys/power/state write): the hook is
        # therefore satisfied and ppwifi is allowed to turn Wi-Fi on.
        fail("wifi_sleep_hook must be true (linkSlot performs no suspend)")
    return spec, start, overlay


def shell_syntax(path):
    try:
        proc = subprocess.run(["sh", "-n", path], capture_output=True, text=True)
    except FileNotFoundError:
        return
    if proc.returncode != 0:
        fail(f"sh -n {path}: {proc.stderr.strip()}")


def paperplane_checks(checkout):
    if not os.path.isfile(os.path.join(checkout, "image", "common.py")):
        fail(f"{checkout} is not a paperplane checkout (missing image/common.py)")
    sys.path.insert(0, os.path.join(checkout, "tools"))
    sys.path.insert(0, checkout)
    try:
        import image.common as common  # noqa: E402
    except Exception as exc:  # pragma: no cover - environment dependent
        fail(f"cannot import PaperPlane image/common.py: {exc}")
    spec, directory = common.load_frontend(FRONTEND)
    if spec["name"] != "linkslot" or directory != FRONTEND:
        fail(f"load_frontend returned unexpected {spec!r}, {directory!r}")
    common.check_game_dirs(spec.get("game_partition_dirs", []))
    print("PaperPlane load_frontend + check_game_dirs: ok")


def main():
    checkout = None
    args = [a for a in sys.argv[1:] if not a.startswith("-")]
    if args:
        checkout = args[0]
    else:
        checkout = os.environ.get("PAPERPLANE_BASE")
    spec, start, _ = bare_checks()
    shell_syntax(start)
    shell_syntax(LAUNCH)
    if checkout:
        paperplane_checks(os.path.abspath(checkout))
    else:
        print("no PaperPlane checkout given: structural checks only")
    print(f"check_frontend: ok ({spec['name']}, {len(spec['game_partition_dirs'])} GAMES dirs)")


if __name__ == "__main__":
    main()
