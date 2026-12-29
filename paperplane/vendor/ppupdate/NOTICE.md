# Vendored PaperPlane update tooling

This directory vendors upstream PaperPlane's update packager unchanged so linkSlot OS
can build signed `*.update` L1 payloads from the exact same rootfs partition that is
flashed in `linkslotOS-<device>-<version>.img.xz`.

- Upstream project: PaperPlane OS (`PaperPlane` system firmware for Anbernic RG34XX / H700)
- Upstream release tag: `v0.1.0` (package `ppupdate`, base `paperplane-rg34xx-0.1.0.img`)
- Original upstream path: `tools/make_update.py` -> `paperplane/vendor/ppupdate/make_update.py`
- License: GNU General Public License v3.0 (`LICENSE` copied verbatim from upstream)
- `make_update.py` SHA-256 (byte-identical to upstream v0.1.0):
  `adfe0548781bdd0c6df5389fecaba086efff57e35c1e95854b383fdfcb4991ad`

## Compatibility without Python 3.14 `compression.zstd`

Upstream `make_update.py` targets Python 3.14's standard-library `compression.zstd`.
Our packaging container (`rg34xx-inject-helper:local`) uses Python 3.12, which has
`libzstd.so.1` (1.5.7) via `ctypes` instead.

`paperplane/scripts/build-os-update.py` installs `paperplane/scripts/zstd_compat.py`
as `compression.zstd` in `sys.modules` *before* loading this vendored file, and then
calls the upstream module's own:

- `make_update.image_facts()` (partition constants, ext4 superblock, label, build id,
  `paperplane-release`, boot entry checks)
- `make_update.build()` (header assembly, role check against `keys_json`, Ed25519 sign)
- `make_update.verify()` (trusted key lookup, signature check, window check <= 2**26,
  full payload SHA-256 and decompressed ext4 SHA-256 readback)

`make_update.py` itself is NEVER patched on disk. `build-os-update.py` also verifies the
vendored file's SHA-256 before importing it.
