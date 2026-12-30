//! `app.json`（schema 1）：应用卡带清单的解析与校验。
//!
//! 所有规则都是纯函数：不读环境、不碰文件系统。写入端（打包脚本 / Web 上传）
//! 与读取端（货架扫描 / 监督进程）共用同一套校验，避免"装得上但启动不了"。

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;
pub const MANIFEST_FILE: &str = "app.json";
/// `app.json` 的最大字节数；超过就拒绝，防止把整包塞进清单。
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

pub const MAX_ID_CHARS: usize = 32;
pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_VERSION_CHARS: usize = 32;
pub const MAX_AUTHOR_CHARS: usize = 64;
pub const MAX_DESCRIPTION_CHARS: usize = 256;
pub const MAX_ARGS: usize = 16;
pub const MAX_ARG_CHARS: usize = 256;
pub const MAX_PATH_CHARS: usize = 240;

pub const DEFAULT_LAUNCH_BUDGET_MS: u32 = 10_000;
pub const MIN_LAUNCH_BUDGET_MS: u32 = 2_000;
pub const MAX_LAUNCH_BUDGET_MS: u32 = 30_000;

pub const DEFAULT_COVER: &str = "cover.png";

/// 清单声明的权限。v1 只用于安装确认与 Web 展示，不构成沙箱。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    Display,
    Input,
    Audio,
    Storage,
}

impl Permission {
    pub const ALL: [Permission; 4] = [
        Permission::Display,
        Permission::Input,
        Permission::Audio,
        Permission::Storage,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Display => "display",
            Permission::Input => "input",
            Permission::Audio => "audio",
            Permission::Storage => "storage",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "display" => Some(Permission::Display),
            "input" => Some(Permission::Input),
            "audio" => Some(Permission::Audio),
            "storage" => Some(Permission::Storage),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// 校验通过的 `app.json`。字段按固定顺序序列化，供 Web / 日志复用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppManifest {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub cover: Option<String>,
    /// 可选：应用内置的 Web 配置页，必须位于 `web/` 下（如 `web/config.html`）。
    pub config_page: Option<String>,
    pub entry: Entry,
    pub permissions: Vec<Permission>,
    pub min_app_version: Option<String>,
    pub launch_budget_ms: Option<u32>,
    pub size_bytes: Option<u64>,
}

#[derive(Deserialize)]
struct RawEntry {
    #[serde(default)]
    program: String,
    #[serde(default)]
    args: Vec<String>,
}

#[derive(Deserialize)]
struct RawManifest {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    config_page: Option<String>,
    #[serde(default)]
    entry: Option<RawEntry>,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    min_app_version: Option<String>,
    #[serde(default)]
    launch_budget_ms: Option<u32>,
    #[serde(default)]
    size_bytes: Option<u64>,
}

impl AppManifest {
    /// 从字节解析并校验。`bytes` 超过 [`MAX_MANIFEST_BYTES`] 直接拒绝。
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(format!(
                "app.json 超过 {} KiB 限制",
                MAX_MANIFEST_BYTES / 1024
            ));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "app.json 不是 UTF-8 文本".to_string())?;
        let raw: RawManifest =
            serde_json::from_str(text).map_err(|e| format!("app.json 不是有效的 JSON：{e}"))?;

        if raw.schema != SCHEMA {
            return Err(format!(
                "app.json 的 schema 必须为 {SCHEMA}（当前为 {}）",
                raw.schema
            ));
        }

        validate_id(raw.id.trim())?;
        let id = raw.id.trim().to_string();

        let name = raw.name.trim().to_string();
        if name.is_empty() {
            return Err("name 不能为空".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!("name 不能超过 {MAX_NAME_CHARS} 个字符"));
        }
        if name.chars().any(|c| c.is_control()) {
            return Err("name 不能包含控制字符".into());
        }

        let version = raw.version.trim().to_string();
        if version.is_empty() || version.chars().count() > MAX_VERSION_CHARS {
            return Err(format!(
                "version 不能为空且不超过 {MAX_VERSION_CHARS} 个字符"
            ));
        }
        if !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        {
            return Err("version 只能包含字母、数字和 . _ + -".into());
        }

        let author = raw.author.trim().to_string();
        if author.chars().count() > MAX_AUTHOR_CHARS {
            return Err(format!("author 不能超过 {MAX_AUTHOR_CHARS} 个字符"));
        }
        if author.chars().any(|c| c.is_control()) {
            return Err("author 不能包含控制字符".into());
        }

        let description = raw.description.trim().to_string();
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            return Err(format!(
                "description 不能超过 {MAX_DESCRIPTION_CHARS} 个字符"
            ));
        }
        if description.chars().any(|c| c.is_control()) {
            return Err("description 不能包含控制字符".into());
        }

        let cover = match raw.cover {
            None => None,
            Some(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    None
                } else {
                    validate_rel_path(&text).map_err(|e| format!("cover：{e}"))?;
                    Some(text)
                }
            }
        };

        let config_page = match raw.config_page {
            None => None,
            Some(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    None
                } else {
                    validate_rel_path(&text).map_err(|e| format!("config_page：{e}"))?;
                    if !text.starts_with("web/") {
                        return Err(
                            "config_page 必须位于 web/ 目录下（例如 web/config.html）".into()
                        );
                    }
                    Some(text)
                }
            }
        };

        let raw_entry = raw.entry.ok_or_else(|| "缺少 entry".to_string())?;
        let program = raw_entry.program.trim().to_string();
        if program.is_empty() {
            return Err("entry.program 不能为空".into());
        }
        validate_rel_path(&program).map_err(|e| format!("entry.program：{e}"))?;
        if raw_entry.args.len() > MAX_ARGS {
            return Err(format!("entry.args 最多 {MAX_ARGS} 个"));
        }
        let mut args = Vec::with_capacity(raw_entry.args.len());
        for arg in &raw_entry.args {
            if arg.chars().count() > MAX_ARG_CHARS {
                return Err(format!("entry.args 单项不能超过 {MAX_ARG_CHARS} 个字符"));
            }
            if arg.contains('\0') {
                return Err("entry.args 不能包含 NUL".into());
            }
            args.push(arg.clone());
        }

        let mut permissions = Vec::with_capacity(raw.permissions.len());
        for perm in &raw.permissions {
            let Some(parsed) = Permission::parse(perm) else {
                return Err(format!(
                    "未知权限 \"{}\"（只允许 display / input / audio / storage）",
                    perm.trim()
                ));
            };
            if !permissions.contains(&parsed) {
                permissions.push(parsed);
            }
        }

        let min_app_version = match raw.min_app_version {
            None => None,
            Some(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    None
                } else {
                    if version_parts(&text).is_none() {
                        return Err(format!("min_app_version 格式错误：{text}（应为 x.y.z）"));
                    }
                    Some(text)
                }
            }
        };

        Ok(AppManifest {
            schema: SCHEMA,
            id,
            name,
            version,
            author,
            description,
            cover,
            config_page,
            entry: Entry { program, args },
            permissions,
            min_app_version,
            launch_budget_ms: raw.launch_budget_ms,
            size_bytes: raw.size_bytes,
        })
    }

    /// 启动预算（毫秒）：缺省 10 s，钳制在 2..30 s。
    pub fn launch_budget_ms(&self) -> u32 {
        self.launch_budget_ms
            .unwrap_or(DEFAULT_LAUNCH_BUDGET_MS)
            .clamp(MIN_LAUNCH_BUDGET_MS, MAX_LAUNCH_BUDGET_MS)
    }

    /// 封面相对路径：清单给的值，缺省 `cover.png`。
    pub fn cover_rel(&self) -> &str {
        self.cover.as_deref().unwrap_or(DEFAULT_COVER)
    }

    /// 清单声明了封面文件（区别于"默认找 cover.png"）。
    pub fn declares_cover(&self) -> bool {
        self.cover.is_some()
    }

    /// 可选 Web 配置页相对路径（位于应用目录 `web/` 下）。
    pub fn config_page_rel(&self) -> Option<&str> {
        self.config_page.as_deref()
    }

    /// `min_app_version` 是否要求比 `current_version` 更新的 linkSlot。
    /// 无法解析任一侧时按"不拦截"处理并返回 `false`。
    pub fn needs_newer_app(&self, current_version: &str) -> bool {
        let Some(required) = self.min_app_version.as_deref() else {
            return false;
        };
        match (version_parts(required), version_parts(current_version)) {
            (Some(required), Some(current)) => required > current,
            _ => false,
        }
    }
}

/// `id` 规则：`[a-z0-9][a-z0-9-]{0,31}`，且等于安装目录名。
pub fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("id 不能为空".into());
    }
    if id.chars().count() > MAX_ID_CHARS {
        return Err(format!("id 不能超过 {MAX_ID_CHARS} 个字符"));
    }
    let mut chars = id.chars();
    let first = chars.next().unwrap_or('\0');
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err("id 必须以小写字母或数字开头".into());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("id 只允许小写字母、数字和 -".into());
    }
    Ok(())
}

/// 应用目录内相对路径校验（文件路径，不含结尾 `/`）。
///
/// 拒绝绝对路径、反斜杠、`..` / `.` 段、以 `.` 开头的隐藏段、控制字符以及
/// FAT/exFAT 不允许的 `<>:"|?*` 字符。
pub fn validate_rel_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("路径为空".into());
    }
    if path.chars().count() > MAX_PATH_CHARS {
        return Err(format!("路径超过 {MAX_PATH_CHARS} 个字符：{path}"));
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err(format!("路径不能以 / 开头或结尾：{path}"));
    }
    if path.contains('\\') {
        return Err(format!("路径不能包含反斜杠：{path}"));
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return Err(format!("路径包含空段：{path}"));
        }
        if segment == "." || segment == ".." {
            return Err(format!("路径不能包含 . 或 ..：{path}"));
        }
        if segment.starts_with('.') {
            return Err(format!("路径不能包含以 . 开头的隐藏段：{path}"));
        }
        if segment.chars().any(|c| c.is_control()) {
            return Err(format!("路径包含控制字符：{path}"));
        }
        if segment
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            return Err(format!("路径包含文件系统不允许的字符：{path}"));
        }
    }
    Ok(())
}

/// 版本号分段（与 `slot-card-ops::packs::parse_version` 同一规则：2–4 段纯数字）。
pub fn version_parts(text: &str) -> Option<Vec<u64>> {
    let parts: Vec<&str> = text.trim().split('.').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return None;
    }
    parts
        .iter()
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                None
            } else {
                part.parse().ok()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_json() -> serde_json::Value {
        serde_json::json!({
            "schema": 1,
            "id": "sanguo",
            "name": "时空三国",
            "version": "1.0.4",
            "author": "demo",
            "description": "Ruffle flash collection",
            "cover": "cover.png",
            "entry": { "program": "bin/sanguo", "args": ["--fullscreen"] },
            "permissions": ["display", "input", "audio", "storage"],
            "min_app_version": "1.5.0",
            "launch_budget_ms": 10000
        })
    }

    fn parse(value: &serde_json::Value) -> Result<AppManifest, String> {
        AppManifest::parse(value.to_string().as_bytes())
    }

    #[test]
    fn parses_a_valid_manifest() {
        let manifest = parse(&valid_json()).expect("valid manifest");
        assert_eq!(manifest.id, "sanguo");
        assert_eq!(manifest.name, "时空三国");
        assert_eq!(manifest.entry.program, "bin/sanguo");
        assert_eq!(manifest.entry.args, vec!["--fullscreen"]);
        assert_eq!(
            manifest.permissions,
            vec![
                Permission::Display,
                Permission::Input,
                Permission::Audio,
                Permission::Storage
            ]
        );
        assert_eq!(manifest.cover_rel(), "cover.png");
        assert_eq!(manifest.launch_budget_ms(), 10_000);
        assert!(!manifest.needs_newer_app("1.5.0"));
        assert!(!manifest.needs_newer_app("1.6.0"));
        assert!(manifest.needs_newer_app("1.4.9"));
    }

    #[test]
    fn minimal_manifest_gets_defaults() {
        let value = serde_json::json!({
            "schema": 1,
            "id": "a1",
            "name": "Demo",
            "version": "1",
            "entry": { "program": "bin/demo" }
        });
        let manifest = parse(&value).expect("minimal");
        assert!(manifest.author.is_empty());
        assert_eq!(manifest.cover, None);
        assert_eq!(manifest.cover_rel(), "cover.png");
        assert!(!manifest.declares_cover());
        assert_eq!(manifest.config_page_rel(), None);
        assert_eq!(manifest.launch_budget_ms(), DEFAULT_LAUNCH_BUDGET_MS);
        assert!(manifest.permissions.is_empty());
        assert!(manifest.min_app_version.is_none());
    }

    #[test]
    fn rejects_wrong_schema_and_bad_json() {
        let mut value = valid_json();
        value["schema"] = serde_json::json!(2);
        assert!(parse(&value).unwrap_err().contains("schema"));
        let missing = serde_json::json!({ "id": "x", "name": "x", "version": "1" });
        assert!(parse(&missing).unwrap_err().contains("schema"));
        assert!(AppManifest::parse(b"not json").is_err());
    }

    #[test]
    fn rejects_bad_ids_and_names() {
        for id in ["", "UPPER", "-lead", "has space", "slash/id", "a".repeat(33).as_str()] {
            let mut value = valid_json();
            value["id"] = serde_json::json!(id);
            assert!(parse(&value).is_err(), "id {id:?} should fail");
        }
        let mut ok = valid_json();
        ok["id"] = serde_json::json!("game-2");
        assert!(parse(&ok).is_ok());

        let mut blank_name = valid_json();
        blank_name["name"] = serde_json::json!("   ");
        assert!(parse(&blank_name).is_err());

        let mut long_name = valid_json();
        long_name["name"] = serde_json::json!("x".repeat(65));
        assert!(parse(&long_name).is_err());
    }

    #[test]
    fn rejects_path_traversal_entries() {
        for program in [
            "/bin/app",
            "../bin/app",
            "bin/../../app",
            "bin/app/",
            "bin\\app",
            "bin/./app",
            ".hidden/app",
            "bin/app\0",
            "bin/ap:pa",
        ] {
            let mut value = valid_json();
            value["entry"]["program"] = serde_json::json!(program);
            assert!(parse(&value).is_err(), "program {program:?} should fail");
        }
        let mut bad_cover = valid_json();
        bad_cover["cover"] = serde_json::json!("../cover.png");
        assert!(parse(&bad_cover).is_err());
    }

    #[test]
    fn config_page_is_optional_and_must_live_under_web() {
        let mut value = valid_json();
        value["config_page"] = serde_json::json!("web/config.html");
        let manifest = parse(&value).expect("config page under web/");
        assert_eq!(manifest.config_page_rel(), Some("web/config.html"));

        let mut blank = valid_json();
        blank["config_page"] = serde_json::json!("  ");
        assert_eq!(parse(&blank).unwrap().config_page_rel(), None);

        for bad in [
            "config.html",
            "web",
            "web/",
            "/web/config.html",
            "web/../config.html",
            "res/config.html",
            "web\\config.html",
            "web/.hidden.html",
        ] {
            let mut value = valid_json();
            value["config_page"] = serde_json::json!(bad);
            assert!(parse(&value).is_err(), "config_page {bad:?} should fail");
        }
    }

    #[test]
    fn rejects_unknown_permission_and_bad_min_version() {
        let mut value = valid_json();
        value["permissions"] = serde_json::json!(["display", "telepathy"]);
        assert!(parse(&value).unwrap_err().contains("未知权限"));

        let mut value = valid_json();
        value["min_app_version"] = serde_json::json!("1");
        assert!(parse(&value).unwrap_err().contains("min_app_version"));
        let mut value = valid_json();
        value["min_app_version"] = serde_json::json!("1.5");
        assert!(parse(&value).is_ok());

        let mut value = valid_json();
        value["min_app_version"] = serde_json::json!("1.5.0-beta");
        assert!(parse(&value).is_err());
    }

    #[test]
    fn budget_is_clamped() {
        let mut value = valid_json();
        value["launch_budget_ms"] = serde_json::json!(100);
        assert_eq!(parse(&value).unwrap().launch_budget_ms(), MIN_LAUNCH_BUDGET_MS);
        value["launch_budget_ms"] = serde_json::json!(999_999);
        assert_eq!(parse(&value).unwrap().launch_budget_ms(), MAX_LAUNCH_BUDGET_MS);
    }

    #[test]
    fn args_are_bounded() {
        let mut value = valid_json();
        value["entry"]["args"] = serde_json::json!(vec!["a"; MAX_ARGS + 1]);
        assert!(parse(&value).is_err());
        let mut value = valid_json();
        value["entry"]["args"] = serde_json::json!(["a".repeat(MAX_ARG_CHARS + 1)]);
        assert!(parse(&value).is_err());
    }
}