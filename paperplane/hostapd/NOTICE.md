# Bundled hostapd (PaperPlane Wi-Fi hotspot)

PaperPlane's `wpa_supplicant` is built without `CONFIG_AP`/`CONFIG_P2P` and its
rootfs has no `hostapd`, so linkSlot ships the Debian 13 (trixie) arm64
`hostapd` together with the shared libraries it links, on the card under
`System/linkSlot/hostapd/` (`sbin/hostapd`, `lib/`).  `linkslot-link.sh` runs
it with `LD_LIBRARY_PATH` pointing at that `lib/`, so the PaperPlane rootfs
needs nothing extra.

| Package | Version | Upstream source | SHA-256 of the .deb |
|---|---|---|---|
| hostapd | 2.10-24+deb13u1 | https://deb.debian.org/debian/pool/main/w/wpa/hostapd_2.10-24+deb13u1_arm64.deb | 02738fe63b14cd30487aed10390f94c89e9a1b40cbf41f8f1ae88976b3da8cb3 |
| libnl-3-200 | 3.7.0-2 | https://deb.debian.org/debian/pool/main/libn/libnl3/libnl-3-200_3.7.0-2_arm64.deb | 0489548a052d64b1acf7f61b0f08fd2da954b6fd6b9c729a4e740d7d39652d00 |
| libnl-genl-3-200 | 3.7.0-2 | https://deb.debian.org/debian/pool/main/libn/libnl3/libnl-genl-3-200_3.7.0-2_arm64.deb | 5455099e4ae9a013a44bce245678b50c84b93f9983cd3005f49e6a94d14e30ee |
| libnl-route-3-200 | 3.7.0-2 | https://deb.debian.org/debian/pool/main/libn/libnl3/libnl-route-3-200_3.7.0-2_arm64.deb | 86cd5b58c83cd70a834625f112a6c30da249bb842c4ac4daa44fd4c08298b7be |
| libssl3t64 | 3.5.10-1~deb13u1 | https://deb.debian.org/debian-security/pool/updates/main/o/openssl/libssl3t64_3.5.10-1~deb13u1_arm64.deb | 4b4eaf64e5c5eccbbd561f30620f4e37e66b32de0cde5f90c7c44f5c2a42fc56 |

Licences: hostapd BSD-3-Clause; libnl LGPL-2.1-or-later (libnl-3,
libnl-genl-3; libnl-route-3 LGPL-2.1); OpenSSL Apache-2.0.  The full Debian
copyright files are in `licenses/`.

Files: `sbin/hostapd` (from hostapd), `lib/libnl-3.so.200`,
`lib/libnl-genl-3.so.200`, `lib/libnl-route-3.so.200`, `lib/libssl.so.3`,
`lib/libcrypto.so.3`.  `build/dist.sh` and `build/aarch64-linux.sh` copy this
directory to `System/linkSlot/hostapd/` on the card.
