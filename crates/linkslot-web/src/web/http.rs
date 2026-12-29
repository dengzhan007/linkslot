//! Minimal HTTP/1.1 request parser and response writer.
//!
//! The Slot device serves a single-purpose LAN page, so the server implements
//! only what that page needs: one request per connection (`Connection: close`),
//! `Content-Length` bodies, and a hard cap on header/body sizes.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::web::util;

/// Request-line + headers may not exceed this many bytes.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Default per-request upload cap; the Web settings page can raise it.
#[cfg(test)]
pub const DEFAULT_BODY_BYTES: usize = 32 * 1024 * 1024;
pub use crate::limits::{MAX_APP_SPOOL_BYTES, MAX_BODY_BYTES, PACK_BODY_BYTES};
#[cfg(test)]
pub use crate::limits::MAX_SPOOL_BYTES;
/// A request target longer than this is rejected before decoding.
const MAX_TARGET_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Put,
    Post,
    Head,
    Other,
}

impl Method {
    fn parse(token: &str) -> Method {
        match token {
            "GET" => Method::Get,
            "PUT" => Method::Put,
            "POST" => Method::Post,
            "HEAD" => Method::Head,
            _ => Method::Other,
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub method: Method,
    /// Percent-decoded path with the query stripped, e.g. `/api/status`.
    pub path: String,
    /// Raw query string (still percent-encoded), e.g. `path=States%2F...`.
    pub query: String,
    /// Header names are stored lower-case.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// Large upgrade uploads are already on disk; normal requests keep their
    /// body in memory and leave this `None`.
    pub(crate) body_file: Option<PathBuf>,
}

impl Drop for Request {
    fn drop(&mut self) {
        if let Some(path) = self.body_file.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct HttpError {
    pub status: u16,
    pub message: String,
}

impl HttpError {
    pub fn new(status: u16, message: impl Into<String>) -> HttpError {
        HttpError {
            status,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

impl Response {
    pub fn new(status: u16, content_type: impl Into<String>, body: Vec<u8>) -> Response {
        Response {
            status,
            content_type: content_type.into(),
            body,
            headers: Vec::new(),
        }
    }

    pub fn text(status: u16, content_type: impl Into<String>, body: impl Into<String>) -> Response {
        Response::new(status, content_type, body.into().into_bytes())
    }

    pub fn json(status: u16, value: serde_json::Value) -> Response {
        let body = serde_json::to_vec(&value)
            .unwrap_or_else(|_| "{\"error\":\"JSON 序列化失败\"}".as_bytes().to_vec());
        Response::new(status, "application/json; charset=utf-8", body)
    }

    /// Uniform JSON error body: `{"error": "..."}`.
    pub fn error(status: u16, message: impl Into<String>) -> Response {
        Response::json(status, serde_json::json!({ "error": message.into() }))
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Response {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Parse one request with the default 32 MiB body cap.
#[cfg(test)]
pub fn read_request<R: Read>(reader: &mut R) -> Result<Request, HttpError> {
    read_request_with_limit(reader, DEFAULT_BODY_BYTES)
}

/// Parse one complete in-memory request. Kept for unit tests and small-body
/// callers; production uses [`read_request_with_spools`].
#[cfg(test)]
pub fn read_request_with_limit<R: Read>(
    reader: &mut R,
    limit: usize,
) -> Result<Request, HttpError> {
    read_request_inner(reader, limit, &[])
}

/// One streaming-upload route: POST `route` bodies up to `limit` bytes are
/// written to a temp file under `dir` instead of being kept in memory.
#[derive(Clone, Copy)]
pub struct SpoolRoute<'a> {
    pub route: &'a str,
    pub limit: usize,
    pub dir: &'a Path,
}

struct SpoolPlan<'a> {
    limit: usize,
    dir: &'a Path,
}

/// Parse a request, streaming `POST spool_route` bodies (up to
/// `spool_limit`, capped at [`MAX_APP_SPOOL_BYTES`]) into a temporary file below
/// `spool_dir`. The file is owned by the returned [`Request`] and removed on
/// drop. All other routes keep the in-memory [`MAX_BODY_BYTES`] ceiling.
#[cfg(test)]
pub fn read_request_with_spool<R: Read>(
    reader: &mut R,
    memory_limit: usize,
    spool_limit: usize,
    spool_route: &str,
    spool_dir: &Path,
) -> Result<Request, HttpError> {
    let routes = [SpoolRoute {
        route: spool_route,
        limit: spool_limit,
        dir: spool_dir,
    }];
    read_request_with_spools(reader, memory_limit, &routes)
}

/// Like [`read_request_with_spool`] but with several streaming-upload routes
/// (upgrade package + `.lsa` app packages), each with its own cap and spool
/// directory.
pub fn read_request_with_spools<R: Read>(
    reader: &mut R,
    memory_limit: usize,
    routes: &[SpoolRoute<'_>],
) -> Result<Request, HttpError> {
    read_request_inner(reader, memory_limit, routes)
}

fn read_request_inner<R: Read>(
    reader: &mut R,
    memory_limit: usize,
    spool_routes: &[SpoolRoute<'_>],
) -> Result<Request, HttpError> {
    let memory_limit = memory_limit.clamp(1024 * 1024, MAX_BODY_BYTES);
    let mut buffer: Vec<u8> = Vec::with_capacity(2048);
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position;
        }
        if buffer.len() >= MAX_HEADER_BYTES {
            return Err(HttpError::new(413, "请求头超过 16KB 限制"));
        }
        let mut chunk = [0u8; 4096];
        let read = reader
            .read(&mut chunk)
            .map_err(|_| HttpError::new(400, "读取请求失败"))?;
        if read == 0 {
            return Err(HttpError::new(400, "请求不完整"));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > MAX_HEADER_BYTES && find_header_end(&buffer).is_none() {
            return Err(HttpError::new(413, "请求头超过 16KB 限制"));
        }
    };

    let header_bytes = buffer[..header_end].to_vec();
    let trailing = buffer[header_end + 4..].to_vec();
    drop(buffer);

    let head = String::from_utf8(header_bytes)
        .map_err(|_| HttpError::new(400, "请求头不是合法 UTF-8"))?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or_else(|| HttpError::new(400, "缺少请求行"))?;
    let mut parts = request_line.split(' ');
    let method = parts
        .next()
        .ok_or_else(|| HttpError::new(400, "缺少请求方法"))?;
    let target = parts
        .next()
        .ok_or_else(|| HttpError::new(400, "缺少请求路径"))?;
    let version = parts
        .next()
        .ok_or_else(|| HttpError::new(400, "缺少 HTTP 版本"))?;
    if parts.next().is_some() {
        return Err(HttpError::new(400, "请求行格式错误"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(HttpError::new(400, "仅支持 HTTP/1.1"));
    }
    if target.len() > MAX_TARGET_BYTES {
        return Err(HttpError::new(400, request_too_long()));
    }

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(HttpError::new(400, "不支持折行的请求头"));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(HttpError::new(400, "请求头格式错误"));
        };
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(HttpError::new(400, "请求头名称不合法"));
        }
        headers.insert(name, value.trim().to_string());
    }

    let (raw_path, query) = match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    };
    let path = crate::web::paths::percent_decode(raw_path)
        .map_err(|_| HttpError::new(400, "请求路径编码不合法"))?;
    let method = Method::parse(method);
    let spool = spool_routes
        .iter()
        .find(|plan| method == Method::Post && path == plan.route)
        .map(|plan| SpoolPlan {
            limit: plan.limit,
            dir: plan.dir,
        });
    let limit = match &spool {
        Some(plan) => plan.limit.clamp(1024 * 1024, MAX_APP_SPOOL_BYTES),
        None => memory_limit,
    };

    let content_length = match headers.get("content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| HttpError::new(400, "Content-Length 不合法"))?,
        None => 0,
    };
    if content_length > limit {
        let mb = (limit / (1024 * 1024)).max(1);
        return Err(HttpError::new(413, format!("上传内容超过 {mb}MB 限制")));
    }
    // `Transfer-Encoding` (chunked) is intentionally unsupported on the LAN page.
    if headers.contains_key("transfer-encoding") {
        return Err(HttpError::new(400, "不支持 Transfer-Encoding"));
    }

    let take = trailing.len().min(content_length);
    let mut remaining = content_length - take;
    let mut chunk = [0u8; 8192];
    if let Some(plan) = spool {
        std::fs::create_dir_all(plan.dir)
            .map_err(|error| HttpError::new(500, format!("创建升级包临时目录失败：{error}")))?;
        let spool_path = unique_spool_path(plan.dir);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&spool_path)
            .map_err(|error| HttpError::new(500, format!("创建升级包临时文件失败：{error}")))?;
        let write_result = (|| -> Result<(), HttpError> {
            file.write_all(&trailing[..take])
                .map_err(|error| HttpError::new(500, format!("写入升级包临时文件失败：{error}")))?;
            while remaining > 0 {
                let want = remaining.min(chunk.len());
                let read = reader
                    .read(&mut chunk[..want])
                    .map_err(|_| HttpError::new(400, "读取升级包上传失败"))?;
                if read == 0 {
                    return Err(HttpError::new(400, "升级包上传不完整"));
                }
                file.write_all(&chunk[..read]).map_err(|error| {
                    HttpError::new(500, format!("写入升级包临时文件失败：{error}"))
                })?;
                remaining -= read;
            }
            file.flush()
                .map_err(|error| HttpError::new(500, format!("写入升级包临时文件失败：{error}")))
        })();
        drop(file);
        if let Err(error) = write_result {
            let _ = std::fs::remove_file(&spool_path);
            return Err(error);
        }
        return Ok(Request {
            method,
            path,
            query: query.to_string(),
            headers,
            body: Vec::new(),
            body_file: Some(spool_path),
        });
    }
    let mut body = Vec::with_capacity(content_length.min(1024 * 1024));
    body.extend_from_slice(&trailing[..take]);
    while remaining > 0 {
        let want = remaining.min(chunk.len());
        let read = reader
            .read(&mut chunk[..want])
            .map_err(|_| HttpError::new(400, "读取请求体失败"))?;
        if read == 0 {
            return Err(HttpError::new(400, "请求体不完整"));
        }
        body.extend_from_slice(&chunk[..read]);
        remaining -= read;
    }

    Ok(Request {
        method,
        path,
        query: query.to_string(),
        headers,
        body,
        body_file: None,
    })
}

static SPOOL_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_spool_path(dir: &Path) -> PathBuf {
    let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    dir.join(format!(
        ".upgrade-upload-{}-{nanos}-{seq}.part",
        std::process::id()
    ))
}

fn request_too_long() -> &'static str {
    "请求路径过长"
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
}

/// Serialise and write `response` to the socket.  `head_only` drops the body
/// (used for `HEAD` requests).
pub fn write_response(stream: &mut TcpStream, response: &Response, head_only: bool) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(256 + response.body.len());
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", response.status, reason(response.status)).as_bytes());
    out.extend_from_slice(format!("Content-Type: {}\r\n", response.content_type).as_bytes());
    out.extend_from_slice(format!("Content-Length: {}\r\n", response.body.len()).as_bytes());
    out.extend_from_slice(b"Connection: close\r\n");
    out.extend_from_slice(b"X-Content-Type-Options: nosniff\r\n");
    for (name, value) in &response.headers {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    stream.write_all(&out)?;
    if !head_only {
        stream.write_all(&response.body)?;
    }
    stream.flush()
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// Serialise a response into bytes (test helper).
#[cfg(test)]
pub fn response_bytes(response: &Response, head_only: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", response.status, reason(response.status)).as_bytes());
    out.extend_from_slice(format!("Content-Type: {}\r\n", response.content_type).as_bytes());
    out.extend_from_slice(format!("Content-Length: {}\r\n", response.body.len()).as_bytes());
    out.extend_from_slice(b"Connection: close\r\n");
    out.extend_from_slice(b"X-Content-Type-Options: nosniff\r\n");
    for (name, value) in &response.headers {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    if !head_only {
        out.extend_from_slice(&response.body);
    }
    out
}

/// Convenience for the connection-limit 503: no body needed by clients.
pub fn write_busy(stream: &mut TcpStream) {
    let response = Response::error(503, "Web 服务连接数过多，请稍后重试");
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(2)));
    let _ = write_response(stream, &response, false);
}

/// Decode the (first) `name` query parameter of a request.
pub fn query_param<'a>(request: &'a Request, name: &str) -> Result<Option<String>, HttpError> {
    for pair in request.query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, raw_value) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        let key = crate::web::paths::percent_decode(key)
            .map_err(|_| HttpError::new(400, "查询参数编码不合法"))?;
        if key != name {
            continue;
        }
        // Query values use form semantics: `+` means a space.
        let form = raw_value.replace('+', " ");
        let value = crate::web::paths::percent_decode(&form)
            .map_err(|_| HttpError::new(400, "查询参数编码不合法"))?;
        return Ok(Some(value));
    }
    Ok(None)
}

/// Extract the body of a JSON request, mapping parse failures to a 400.
pub fn json_body(request: &Request) -> Result<serde_json::Value, HttpError> {
    if request.body.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let value: serde_json::Value = serde_json::from_slice(&request.body)
        .map_err(|_| HttpError::new(400, "请求 JSON 不合法"))?;
    if !value.is_object() {
        return Err(HttpError::new(400, "请求 JSON 必须是对象"));
    }
    Ok(value)
}

/// Small helper used by API handlers to read a required string field.
pub fn json_string(value: &serde_json::Value, key: &str) -> Option<String> {
    value.get(key).and_then(|field| field.as_str()).map(str::to_string)
}

/// Small helper used by API handlers to read a boolean field with a default.
pub fn json_bool(value: &serde_json::Value, key: &str, default: bool) -> bool {
    value
        .get(key)
        .and_then(|field| field.as_bool())
        .unwrap_or(default)
}

/// Build the `Content-Disposition` value for a download.
pub fn content_disposition(kind: &str, file_name: &str) -> String {
    format!(
        "{kind}; filename=\"{}\"; filename*=UTF-8''{}",
        util::ascii_filename(file_name),
        util::encode_rfc5987(file_name)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn parse(raw: &str) -> Result<Request, HttpError> {
        read_request(&mut Cursor::new(raw.as_bytes().to_vec()))
    }

    #[test]
    fn parses_get_with_query() {
        let request = parse("GET /api/status?x=1 HTTP/1.1\r\nHost: slot\r\nX-Slot-Web: 1\r\n\r\n").unwrap();
        assert_eq!(request.method, Method::Get);
        assert_eq!(request.path, "/api/status");
        assert_eq!(request.query, "x=1");
        assert_eq!(request.header("x-slot-web"), Some("1"));
        assert!(request.body.is_empty());
    }

    #[test]
    fn parses_put_body_and_content_length() {
        let request = parse("PUT /api/file?path=a HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello").unwrap();
        assert_eq!(request.method, Method::Put);
        assert_eq!(request.body, b"hello");
    }

    #[test]
    fn rejects_oversized_content_length_with_413() {
        let raw = format!("PUT /api/file HTTP/1.1\r\nContent-Length: {}\r\n\r\n", MAX_BODY_BYTES + 1);
        let err = parse(&raw).unwrap_err();
        assert_eq!(err.status, 413);
    }

    #[test]
    fn only_the_upgrade_route_accepts_a_spooled_body_above_the_memory_ceiling() {
        let dir = tempfile::tempdir().unwrap();
        let over = format!(
            "POST /api/upgrade HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_SPOOL_BYTES + 1
        );
        let err = read_request_with_spool(
            &mut Cursor::new(over.into_bytes()),
            MAX_BODY_BYTES,
            MAX_SPOOL_BYTES,
            "/api/upgrade",
            dir.path(),
        )
        .unwrap_err();
        assert_eq!(err.status, 413);
        assert!(err.message.contains("1024MB"), "{}", err.message);

        // Exactly 1024 MiB passes the size gate; this empty reader then fails
        // as an incomplete body (400), not as oversized (413).
        let at_cap =
            format!("POST /api/upgrade HTTP/1.1\r\nContent-Length: {MAX_SPOOL_BYTES}\r\n\r\n");
        let err = read_request_with_spool(
            &mut Cursor::new(at_cap.into_bytes()),
            MAX_BODY_BYTES,
            MAX_SPOOL_BYTES,
            "/api/upgrade",
            dir.path(),
        )
        .unwrap_err();
        assert_eq!(err.status, 400, "{}", err.message);

        // The very same Content-Length on another route still hits the
        // ordinary 256 MiB in-memory limit.
        let other = format!("PUT /api/file HTTP/1.1\r\nContent-Length: {MAX_SPOOL_BYTES}\r\n\r\n");
        let err = read_request_with_spool(
            &mut Cursor::new(other.into_bytes()),
            MAX_BODY_BYTES,
            MAX_SPOOL_BYTES,
            "/api/upgrade",
            dir.path(),
        )
        .unwrap_err();
        assert_eq!(err.status, 413, "{}", err.message);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "rejected/incomplete requests must not leave spool files"
        );
    }

    #[test]
    fn the_app_install_route_accepts_up_to_two_gib_and_rejects_more() {
        let dir = tempfile::tempdir().unwrap();
        let routes = [SpoolRoute {
            route: "/api/apps/install",
            limit: MAX_APP_SPOOL_BYTES,
            dir: dir.path(),
        }];
        let over = format!(
            "POST /api/apps/install HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_APP_SPOOL_BYTES + 1
        );
        let err = read_request_with_spools(
            &mut Cursor::new(over.into_bytes()),
            MAX_BODY_BYTES,
            &routes,
        )
        .unwrap_err();
        assert_eq!(err.status, 413);
        assert!(err.message.contains("2048MB"), "{}", err.message);

        // Exactly 2 GiB passes the size gate; the empty body then fails as an
        // incomplete upload (400), not as oversized (413), and leaves no spool.
        let at_cap = format!(
            "POST /api/apps/install HTTP/1.1\r\nContent-Length: {MAX_APP_SPOOL_BYTES}\r\n\r\n"
        );
        let err = read_request_with_spools(
            &mut Cursor::new(at_cap.into_bytes()),
            MAX_BODY_BYTES,
            &routes,
        )
        .unwrap_err();
        assert_eq!(err.status, 400, "{}", err.message);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        // The upgrade route keeps its own independent 1 GiB hard cap.
        assert_eq!(MAX_SPOOL_BYTES, 1024 * 1024 * 1024);
        assert_eq!(MAX_APP_SPOOL_BYTES, 2 * 1024 * 1024 * 1024);
    }

    #[test]
    fn an_upgrade_body_is_streamed_to_disk_and_owned_by_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let payload: Vec<u8> = (0..(2 * 1024 * 1024 + 37))
            .map(|index| (index % 251) as u8)
            .collect();
        let mut raw = format!(
            "POST /api/upgrade HTTP/1.1\r\nX-Slot-Web: 1\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        )
        .into_bytes();
        raw.extend_from_slice(&payload);
        let request = read_request_with_spool(
            &mut Cursor::new(raw),
            32 * 1024 * 1024,
            MAX_SPOOL_BYTES,
            "/api/upgrade",
            dir.path(),
        )
        .unwrap();
        assert!(
            request.body.is_empty(),
            "the 2 MiB body must not be copied into RAM"
        );
        let spool = request.body_file.clone().expect("spooled request path");
        assert_eq!(spool.parent(), Some(dir.path()));
        assert_eq!(std::fs::read(&spool).unwrap(), payload);
        assert_eq!(request.path, "/api/upgrade");
        drop(request);
        assert!(
            !spool.exists(),
            "dropping Request removes the temporary upload"
        );

        let truncated = "POST /api/upgrade HTTP/1.1\r\nContent-Length: 100\r\n\r\nshort";
        let err = read_request_with_spool(
            &mut Cursor::new(truncated.as_bytes().to_vec()),
            MAX_BODY_BYTES,
            MAX_SPOOL_BYTES,
            "/api/upgrade",
            dir.path(),
        )
        .unwrap_err();
        assert_eq!(err.status, 400);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn rejects_oversized_headers() {
        let mut raw = String::from("GET / HTTP/1.1\r\n");
        while raw.len() < MAX_HEADER_BYTES + 16 {
            raw.push_str("X-Pad: 0123456789012345678901234567890123456789\r\n");
        }
        raw.push_str("\r\n");
        let err = parse(&raw).unwrap_err();
        assert_eq!(err.status, 413);
    }

    #[test]
    fn rejects_bad_request_line() {
        assert_eq!(parse("GET / HTTP/9.9\r\n\r\n").unwrap_err().status, 400);
        assert_eq!(parse("GET\r\n\r\n").unwrap_err().status, 400);
        assert_eq!(parse("").unwrap_err().status, 400);
    }

    #[test]
    fn rejects_truncated_body() {
        let err = parse("PUT /x HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort").unwrap_err();
        assert_eq!(err.status, 400);
    }

    #[test]
    fn rejects_bad_header_name() {
        assert_eq!(parse("GET / HTTP/1.1\r\nBad Header: 1\r\n\r\n").unwrap_err().status, 400);
    }

    #[test]
    fn decodes_query_form_semantics() {
        let request = parse("GET /api/file?path=States%2FGBA%2Fa+b.state HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!(
            query_param(&request, "path").unwrap().as_deref(),
            Some("States/GBA/a b.state")
        );
        assert_eq!(query_param(&request, "missing").unwrap(), None);
    }

    #[test]
    fn response_bytes_are_well_formed() {
        let response = Response::error(403, "缺少请求头").with_header("Cache-Control", "no-cache");
        let bytes = response_bytes(&response, false);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert!(text.contains("Content-Length: "));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.ends_with("缺少请求头\"}"));
    }

    #[test]
    fn content_disposition_escapes_chinese() {
        let value = content_disposition("attachment", "宝可梦.sav");
        assert!(value.starts_with("attachment; filename=\""));
        assert!(value.contains("filename*=UTF-8''%E5%AE%9D%E5%8F%AF%E6%A2%A6.sav"));
    }
}
