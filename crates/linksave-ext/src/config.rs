//! Read-only configuration view for the extension.
//!
//! LinkSave owns `config.toml`; the extension asks for it with
//! `linksave config show --json` and never parses the file itself.

use serde_json::Value;

use crate::error::{LinkError, Result};
use crate::transport::Endpoint;

/// One sync method (`storages.toml` entry, or the synthetic `default`).
#[derive(Clone, Debug)]
pub struct StorageConfig {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub url: String,
    pub remote_root: String,
    pub username: String,
    pub password: String,
    pub ca_cert: String,
    pub insecure: bool,
}

/// The `[sync]` section (only what the extension uses).
#[derive(Clone, Copy, Debug)]
pub struct SyncConfig {
    pub timeout_secs: u64,
    pub retries: u32,
}

#[derive(Clone, Debug)]
pub struct Config {
    webdav: StorageConfig,
    storages: Vec<StorageConfig>,
    active: String,
    sync: SyncConfig,
    endpoint: Endpoint,
    device_id: String,
}

impl Config {
    /// Build from `linksave config show --json`'s `data` object.
    pub fn from_show(data: &Value) -> Result<Config> {
        let webdav = storage_from_json(&data["webdav"], "default", "默认")?;
        let storages: Vec<StorageConfig> = data["storages"]
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| storage_from_json(entry, "default", "默认"))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?
            .unwrap_or_else(|| vec![webdav.clone()]);
        let active = data["active"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| "default".to_string());
        let sync = SyncConfig {
            timeout_secs: data["sync"]["timeout_secs"].as_u64().unwrap_or(30).max(1),
            retries: data["sync"]["retries"]
                .as_u64()
                .map(|value| value.min(u32::MAX as u64) as u32)
                .unwrap_or(1),
        };
        let endpoint = parse_endpoint(&webdav.url)?;
        Ok(Config {
            webdav,
            storages,
            active,
            sync,
            endpoint,
            device_id: data["device_id"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// A config with no WebDAV server: LAN-only mods still work.
    pub fn placeholder() -> Config {
        let webdav = StorageConfig {
            id: "default".to_string(),
            name: "默认".to_string(),
            kind: "webdav".to_string(),
            url: String::new(),
            remote_root: "/linkSlot".to_string(),
            username: String::new(),
            password: String::new(),
            ca_cert: String::new(),
            insecure: false,
        };
        Config {
            webdav: webdav.clone(),
            storages: vec![webdav],
            active: "default".to_string(),
            sync: SyncConfig {
                timeout_secs: 30,
                retries: 1,
            },
            endpoint: parse_endpoint("").expect("placeholder endpoint"),
            device_id: String::new(),
        }
    }

    pub fn webdav(&self) -> &StorageConfig {
        &self.webdav
    }

    pub fn sync_cfg(&self) -> &SyncConfig {
        &self.sync
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Every configured sync method (never empty).
    pub fn all_storages(&self) -> Vec<StorageConfig> {
        self.storages.clone()
    }

    /// Stable per-device id used by playtime/mod hooks.
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn active_storage_id(&self) -> String {
        if self.storages.iter().any(|entry| entry.id == self.active) {
            self.active.clone()
        } else {
            "default".to_string()
        }
    }
}

fn storage_from_json(
    value: &Value,
    fallback_id: &str,
    fallback_name: &str,
) -> Result<StorageConfig> {
    if !value.is_object() {
        return Err(LinkError::config("配置里缺少 webdav 段"));
    }
    Ok(StorageConfig {
        id: value["id"].as_str().unwrap_or(fallback_id).to_string(),
        name: value["name"].as_str().unwrap_or(fallback_name).to_string(),
        kind: value["kind"].as_str().unwrap_or("webdav").to_string(),
        url: value["url"].as_str().unwrap_or_default().to_string(),
        remote_root: value["remote_root"]
            .as_str()
            .unwrap_or("/linkSlot")
            .to_string(),
        username: value["username"].as_str().unwrap_or_default().to_string(),
        // `config show` never returns the password; it is only flagged.
        password: String::new(),
        ca_cert: value["ca_cert"].as_str().unwrap_or_default().to_string(),
        insecure: value["insecure"].as_bool().unwrap_or(false),
    })
}

fn parse_endpoint(url: &str) -> Result<Endpoint> {
    if url.trim().is_empty() {
        return Endpoint::parse("http://placeholder.invalid");
    }
    Endpoint::parse(url)
}

/// `/a/b` -> `["a", "b"]` (the same normalisation LinkSave uses).
pub fn split_remote_root(raw: &str) -> Vec<String> {
    raw.trim()
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_the_config_show_payload() {
        let data = json!({
            "webdav": {"url":"https://dav.example.com/dav","remote_root":"/linkSlot",
                       "username":"me","password_set":true,"ca_cert":"","insecure":false},
            "storages":[
                {"id":"default","name":"默认","kind":"webdav","url":"https://dav.example.com/dav",
                 "remote_root":"/linkSlot","username":"me","password_set":true,"active":true}
            ],
            "active":"default",
            "sync":{"timeout_secs":12,"retries":2}
        });
        let config = Config::from_show(&data).unwrap();
        assert_eq!(config.active_storage_id(), "default");
        assert_eq!(config.sync_cfg().timeout_secs, 12);
        assert_eq!(config.sync_cfg().retries, 2);
        assert_eq!(config.all_storages().len(), 1);
        assert_eq!(config.webdav().remote_root, "/linkSlot");
        assert!(config.webdav().password.is_empty());
    }

    #[test]
    fn remote_root_splits_like_linksave() {
        assert_eq!(split_remote_root("/a/b/"), ["a", "b"]);
        assert!(split_remote_root("").is_empty());
    }
}
