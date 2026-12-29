# Bundled bluetoothctl (PaperPlane Bluetooth)

PaperPlane's rootfs ships BlueZ `bluetoothd` and `bluealsad` (staged by
`packages/debian-sets/bt-libs.json`) but deliberately leaves out
`bluetoothctl`; its `ppbt` / `ppbt-agent` control path is the only client in
the image.  linkSlot's Bluetooth menu still drives the adapter through
`bluetoothctl` (`slot-bt.sh`), so the card carries the Debian 13 (trixie)
arm64 `bluetoothctl` from the same BlueZ package/version as PaperPlane's
`bluetoothd`, under `System/linkSlot/bluez/bin/bluetoothctl`.  The script
prefers the rootfs `/usr/bin/bluetoothctl` when present and otherwise falls
back to this bundled copy, so the PaperPlane rootfs needs nothing extra.

`bluetoothctl` links only against libraries the PaperPlane rootfs already
provides: `libglib-2.0.so.0` and `libdbus-1.so.3` (BlueZ libs set),
`libreadline.so.8` (ports libs set, with `libtinfo.so.6`), and glibc 2.41
(the binary needs at most `GLIBC_2.38`).  No shared libraries are bundled.

| Package | Version | Upstream source | SHA-256 of the .deb |
|---|---|---|---|
| bluez | 5.82-1.1 | https://snapshot.debian.org/archive/debian/20261101T000000Z/pool/main/b/bluez/bluez_5.82-1.1_arm64.deb | be1d24dd87fd6cd1b45431cd517bf103fffec026aee42fbeab3533633b546ac4 |

Licence: BlueZ is GPL-2.0-or-later (some helper libraries LGPL-2.1-or-later);
the full Debian copyright file is in `licenses/bluez.copyright`.

Files: `bin/bluetoothctl` (SHA-256
`ddf9221d38e287bc0e85083d77bb91f86b1c31f55bbef9ae767d8161d6b93380`, from the
`bluez` package above).  `build/dist.sh` copies this directory to
`System/linkSlot/bluez/` on the card.
