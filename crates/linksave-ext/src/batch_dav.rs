//! A `DavClient`-shaped facade over `linksave remote batch`.
//!
//! Mods code was written against a direct WebDAV client; this adapter keeps
//! that shape while every operation is executed by LinkSave, so the extension
//! still never speaks a storage protocol itself.

use serde_json::json;

use crate::client::{
    delete_op, get_op, list_op, mkdir_op, move_op, put_op, stat_op, Client, Entry,
};
use crate::error::{ErrorKind, LinkError, Result};
use crate::output::Reporter;
use crate::transport::{DavEntry, MoveOutcome};

pub struct BatchDav {
    client: Client,
    storage: Option<String>,
}

impl BatchDav {
    pub fn new(client: Client, storage: Option<String>) -> BatchDav {
        BatchDav { client, storage }
    }

    fn path(rel: &[&str]) -> String {
        rel.join("/")
    }

    fn call(&self, op: serde_json::Value) -> Result<Entry> {
        self.client.call_one(op, self.storage.as_deref())
    }

    pub fn get_limited(
        &self,
        _rep: &mut Reporter,
        rel: &[&str],
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>> {
        let mut op = get_op(&Self::path(rel));
        op["max_bytes"] = json!(max_bytes);
        let entry = self.call(op)?;
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!("读取 {} 失败：{}", Self::path(rel), entry.message()),
            ));
        }
        Ok(if entry.missing {
            None
        } else {
            entry.body.clone()
        })
    }

    pub fn put(&self, _rep: &mut Reporter, rel: &[&str], bytes: &[u8]) -> Result<()> {
        let entry = self.call(put_op(&Self::path(rel), bytes))?;
        if entry.ok {
            Ok(())
        } else {
            Err(LinkError::new(
                ErrorKind::Server,
                format!("写入 {} 失败：{}", Self::path(rel), entry.message()),
            ))
        }
    }

    pub fn delete(&self, _rep: &mut Reporter, rel: &[&str]) -> Result<bool> {
        let entry = self.call(delete_op(&Self::path(rel)))?;
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!("删除 {} 失败：{}", Self::path(rel), entry.message()),
            ));
        }
        Ok(entry.raw["deleted"].as_bool().unwrap_or(false))
    }

    /// MKCOL; an existing collection counts as success (LinkSave does that).
    pub fn ensure_dir(&self, _rep: &mut Reporter, rel: &[&str]) -> Result<()> {
        let entry = self.call(mkdir_op(&Self::path(rel)))?;
        if entry.ok {
            Ok(())
        } else {
            Err(LinkError::new(
                ErrorKind::Server,
                format!("创建目录 {} 失败：{}", Self::path(rel), entry.message()),
            ))
        }
    }

    pub fn move_to(&self, _rep: &mut Reporter, from: &[&str], to: &[&str]) -> Result<MoveOutcome> {
        let entry = self.call(move_op(&Self::path(from), &Self::path(to)))?;
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!(
                    "移动 {} -> {} 失败：{}",
                    Self::path(from),
                    Self::path(to),
                    entry.message()
                ),
            ));
        }
        Ok(match entry.raw["outcome"].as_str().unwrap_or("moved") {
            "unsupported" => MoveOutcome::Unsupported,
            "conflict" => MoveOutcome::Conflict,
            _ => MoveOutcome::Moved,
        })
    }

    pub fn list(&self, _rep: &mut Reporter, rel: &[&str]) -> Result<Option<Vec<DavEntry>>> {
        let entry = self.call(list_op(&Self::path(rel)))?;
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!("列出 {} 失败：{}", Self::path(rel), entry.message()),
            ));
        }
        if entry.missing {
            return Ok(None);
        }
        let entries = entry.raw["entries"]
            .as_array()
            .map(|entries| entries.iter().map(entry_from_json).collect())
            .unwrap_or_default();
        Ok(Some(entries))
    }

    pub fn stat(&self, _rep: &mut Reporter, rel: &[&str]) -> Result<Option<DavEntry>> {
        let entry = self.call(stat_op(&Self::path(rel)))?;
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!("读取 {} 属性失败：{}", Self::path(rel), entry.message()),
            ));
        }
        if entry.missing {
            return Ok(None);
        }
        Ok(Some(entry_from_json(&entry.raw["entry"])))
    }
}

fn entry_from_json(value: &serde_json::Value) -> DavEntry {
    DavEntry {
        name: value["name"].as_str().unwrap_or_default().to_string(),
        is_dir: value["is_dir"].as_bool().unwrap_or(false),
        size: value["size"].as_u64().unwrap_or(0),
        modified: value["modified"].as_str().map(str::to_string),
    }
}
