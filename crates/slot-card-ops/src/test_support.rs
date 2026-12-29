//! Test fixture helpers exported for other workspace test crates.
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

pub use crate::packs::tests::{platform_pack, platform_pack_with_dat};
pub use crate::upgrade::tests::valid_package;

pub fn valid_os_package(version: &str) -> Vec<u8> {
    valid_os_zip(version, "1.5.2", "1.5.2", "rg34xx", "h700")
}

/// Build a minimal OS update zip that passes `os_upgrade::stage_file_in` structural
/// checks (fake `.update` payload with a valid `PPUPDATE 1` text header; signature
/// verification happens in real `ppupdate`, not at stage time).
pub fn valid_os_zip(
    version: &str,
    min_baseline: &str,
    app_os_min: &str,
    device: &str,
    chip: &str,
) -> Vec<u8> {
    let seq = slot_device::paperplane::version_sequence(version).expect("valid test version");
    let l1_rel = format!("system/paperplane-{device}-{version}.update");
    let payload = b"pretend-zstd-payload".to_vec();
    let header = format!(
        "PPUPDATE 1\nformat=1\nversion={version}\nsequence={seq}\ndevices={device}\nchip={chip}\nlayout=1\nloader=ppslot\ncompression=zstd\npayload_bytes={}\npayload_sha256={}\nsystem_bytes=4096\nsystem_sha256={}\nbuild_id=linkslot-{version}-test\nsig={} {}\n\n",
        payload.len(),
        sha256_hex(&payload),
        sha256_hex(b"ext4fake"),
        "a".repeat(64),
        "b".repeat(128)
    );
    let mut l1_data = header.into_bytes();
    l1_data.extend_from_slice(&payload);

    let app_files = vec![
        ("System/linkSlot/bin/linkslot".to_string(), b"bin-linkslot".to_vec()),
        ("System/linkSlot/bin/linksave".to_string(), b"bin-linksave".to_vec()),
        ("System/linkSlot/bin/linksave_ext".to_string(), b"bin-linksave-ext".to_vec()),
        ("System/linkSlot/shell/launch.sh".to_string(), b"#!/bin/sh\n".to_vec()),
        ("System/linkSlot/shell/linkslot.sh".to_string(), b"#!/bin/sh\n".to_vec()),
    ];
    let mut files_map = serde_json::Map::new();
    let mut l2_bytes = 0u64;
    for (name, data) in &app_files {
        files_map.insert(
            name.clone(),
            serde_json::Value::String(format!("sha256:{}", sha256_hex(data))),
        );
        l2_bytes += data.len() as u64;
    }
    let vj = serde_json::json!({
        "schema": 1,
        "product": "linkslot",
        "version": version,
        "build": "test-build",
        "os_min": app_os_min,
        "files": files_map,
    });
    let vj_bytes = serde_json::to_vec(&vj).unwrap();
    let manifest = serde_json::json!({
        "schema": 1,
        "product": "linkslot-os-update",
        "version": version,
        "sequence": seq,
        "device": device,
        "chip": chip,
        "os_min": app_os_min,
        "min_baseline": min_baseline,
        "l1": {
            "path": l1_rel,
            "bytes": l1_data.len(),
            "sha256": sha256_hex(&l1_data),
        },
        "l2": {
            "dir": "app",
            "manifest_sha256": sha256_hex(&vj_bytes),
            "files_count": app_files.len(),
            "bytes": l2_bytes,
        }
    });
    let mut entries = vec![
        ("linkslot-os-update.json".to_string(), serde_json::to_vec(&manifest).unwrap()),
        (l1_rel, l1_data),
        ("app/linkSlot/version.json".to_string(), vj_bytes),
    ];
    for (name, data) in &app_files {
        entries.push((format!("app/{name}"), data.clone()));
    }
    store_zip(&entries)
}

/// Create a fake rootfs tree (`etc/linkslot-os-release` + `etc/paperplane-release`)
/// matching a self-signed linkSlot OS installation at `version`.
pub fn write_test_rootfs(rootfs: &Path, version: &str) {
    let seq = slot_device::paperplane::version_sequence(version).expect("valid test version");
    let etc = rootfs.join("etc");
    fs::create_dir_all(&etc).unwrap();
    fs::write(
        etc.join("linkslot-os-release"),
        format!(
            "OS=linkslot\nVERSION={version}\nSEQUENCE={seq}\nDEVICE=rg34xx\nCHIP=h700\nLAYOUT=1\nLOADER=ppslot\nMIN_APP=1.5.2\nFRONTEND_PROTOCOL=1\n"
        ),
    )
    .unwrap();
    fs::write(
        etc.join("paperplane-release"),
        format!(
            "PRODUCT=PaperPlane\nVERSION={version}\nSEQUENCE={seq}\nDEVICE=rg34xx\nCHIP=h700\nLAYOUT=1\nLOADER=ppslot\nBUILD_ID=linkslot-{version}-test\nUPDATE_INDEX=https://updates.linkslot.invalid/index.json\nUPDATE_FILES=https://updates.linkslot.invalid/files\nUPDATE_KEYRING=https://updates.linkslot.invalid/keyring.json\n"
        ),
    )
    .unwrap();
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

fn store_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(data);
        let name_bytes = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x0021u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x0021u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
