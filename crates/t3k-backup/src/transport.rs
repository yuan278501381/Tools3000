//! 本地同步盘目录 / WebDAV / S3 多态传输策略抽象（DIP WinHTTP 接口 + 离线 Mock 可测）。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use std::time::UNIX_EPOCH;

use t3k_system::atomic_write_str;

use crate::constants::{
    BACKUP_FILE_EXTENSION, BACKUP_FILE_PREFIX, ENCRYPTED_BACKUP_FILE_EXTENSION,
    HTTP_CONNECT_TIMEOUT_MS, HTTP_REQUEST_TIMEOUT_MS, LEGACY_BACKUP_FILE_EXTENSION,
    LEGACY_ENCRYPTED_BACKUP_FILE_EXTENSION, MAX_BACKUP_WIRE_BYTES,
};
use crate::crypto::{
    S3SigV4Params, base64_encode, build_s3_sigv4_headers, format_unix_as_amz_date, sha256_hex,
    uri_encode,
};
use crate::package::{BackupProviderType, BackupSnapshotEntry, ResolvedBackupConfig};

/// 安全备份文件名校验（严防路径穿越、`..`、驱动器前缀与控制字符）。
pub fn is_safe_backup_file_name(file_name: &str) -> bool {
    if file_name.is_empty() || file_name.len() > 180 {
        return false;
    }
    if file_name.contains("..") || file_name.contains(['/', '\\', ':', '\0']) {
        return false;
    }
    file_name
        .bytes()
        .all(|b| b >= 0x20 && !matches!(b, b'<' | b'>' | b'"' | b'|' | b'?' | b'*'))
}

/// 校验本地导入/导出备份文件路径安全性（拒绝空路径、相对路径、UNC/设备路径与不可信重解析点）。
pub fn is_safe_backup_local_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() || !path.is_absolute() {
        return false;
    }
    if t3k_system::is_unc_or_device_path(trimmed) {
        return false;
    }
    if let Some(parent) = path.parent()
        && parent.exists()
        && t3k_system::path_contains_reparse_point(parent)
    {
        return false;
    }
    if path.exists() && t3k_system::path_contains_reparse_point(path) {
        return false;
    }
    true
}

/// 判断文件名是否为受管备份快照（强制校验 `tools3000-backup-` 前缀，防止 `keep_count` 裁剪误删用户自有 `.json`）。
pub fn is_managed_backup_file_name(file_name: &str) -> bool {
    if !is_safe_backup_file_name(file_name) {
        return false;
    }
    let low = file_name.to_ascii_lowercase();
    if !low.starts_with(BACKUP_FILE_PREFIX) {
        return false;
    }
    low.ends_with(BACKUP_FILE_EXTENSION)
        || low.ends_with(ENCRYPTED_BACKUP_FILE_EXTENSION)
        || low.ends_with(LEGACY_BACKUP_FILE_EXTENSION)
        || low.ends_with(LEGACY_ENCRYPTED_BACKUP_FILE_EXTENSION)
        || low.ends_with(".json")
}

/// 判断文件名后缀是否标识为端到端加密备份快照。
pub fn is_encrypted_backup_file_name(file_name: &str) -> bool {
    let low = file_name.to_ascii_lowercase();
    low.ends_with(ENCRYPTED_BACKUP_FILE_EXTENSION)
        || low.ends_with(LEGACY_ENCRYPTED_BACKUP_FILE_EXTENSION)
        || low.ends_with(".enc.json")
}

fn format_unix_to_utc_iso(unix_secs: i64) -> String {
    let amz = format_unix_as_amz_date(unix_secs);
    if amz.len() >= 15 {
        format!(
            "{}-{}-{}T{}:{}:{}Z",
            &amz[0..4],
            &amz[4..6],
            &amz[6..8],
            &amz[9..11],
            &amz[11..13],
            &amz[13..15]
        )
    } else {
        String::new()
    }
}

fn sniff_file_encrypted_envelope(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 256];
    let Ok(n) = f.read(&mut head) else {
        return false;
    };
    let text = String::from_utf8_lossy(&head[..n]);
    text.contains("\"encrypted\":true") || text.contains("\"encrypted\": true")
}

/// 标准化 HTTP 请求载荷（供 WebDAV 与 S3 策略共享，DIP 可替换 WinHTTP 或离线 Mock）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupHttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub connect_timeout_ms: u32,
    pub request_timeout_ms: u32,
}

/// 标准化 HTTP 响应载荷。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupHttpResponse {
    pub status_code: u16,
    pub body: Vec<u8>,
}

/// 抽象 HTTP 客户端（生产实现委托原生 WinHTTP；单测使用 `MockHttpClient` 100% 离线验证）。
pub trait BackupHttpClient: Send + Sync {
    fn execute(&self, request: &BackupHttpRequest) -> Result<BackupHttpResponse, String>;
}

/// 原生 Windows WinHTTP 同步/有界超时客户端（支持系统代理与 HTTPS TLS）。
#[derive(Debug, Default)]
pub struct WinHttpBackupClient;

impl BackupHttpClient for WinHttpBackupClient {
    fn execute(&self, request: &BackupHttpRequest) -> Result<BackupHttpResponse, String> {
        winhttp_execute_request(request)
    }
}

#[cfg(windows)]
fn winhttp_execute_request(request: &BackupHttpRequest) -> Result<BackupHttpResponse, String> {
    use windows::Win32::Networking::WinHttp::{
        URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_INTERNET_SCHEME_HTTP, WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetTimeouts,
    };
    use windows::core::PCWSTR;

    struct HandleGuard(*mut core::ffi::c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 句柄由对应 WinHttp* API 返回并归属当前守卫释放。
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let url_wide: Vec<u16> = request.url.encode_utf16().collect();
    let mut host_buf = [0u16; 256];
    let mut path_buf = [0u16; 2048];
    let mut uc = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        ..Default::default()
    };

    // SAFETY: url_wide 与固定长度 host_buf/path_buf 有效。
    unsafe {
        WinHttpCrackUrl(&url_wide, 0, &mut uc).map_err(|e| format!("invalid_url: {e}"))?;
    }
    if uc.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS && uc.nScheme != WINHTTP_INTERNET_SCHEME_HTTP {
        return Err("unsupported_url_scheme".to_string());
    }

    let host_wide: Vec<u16> = host_buf[..uc.dwHostNameLength as usize]
        .iter()
        .copied()
        .chain(std::iter::once(0))
        .collect();
    let path_wide: Vec<u16> = if uc.dwUrlPathLength > 0 {
        path_buf[..uc.dwUrlPathLength as usize]
            .iter()
            .copied()
            .chain(std::iter::once(0))
            .collect()
    } else {
        vec![b'/' as u16, 0]
    };

    let ua: Vec<u16> = "Tools3000-Backup/2.0"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let session = unsafe {
        WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("winhttp_open_failed".to_string());
    }
    let _session_guard = HandleGuard(session);

    let connect_ms = request.connect_timeout_ms.max(1_000) as i32;
    let req_ms = request.request_timeout_ms.max(1_000) as i32;
    unsafe {
        let _ = WinHttpSetTimeouts(session, connect_ms, connect_ms, req_ms, req_ms);
    }

    let conn = unsafe { WinHttpConnect(session, PCWSTR(host_wide.as_ptr()), uc.nPort, 0) };
    if conn.is_null() {
        return Err("winhttp_connect_failed".to_string());
    }
    let _conn_guard = HandleGuard(conn);

    let method_wide: Vec<u16> = request
        .method
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let flags = if uc.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let req = unsafe {
        WinHttpOpenRequest(
            conn,
            PCWSTR(method_wide.as_ptr()),
            PCWSTR(path_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    };
    if req.is_null() {
        return Err("winhttp_open_request_failed".to_string());
    }
    let _req_guard = HandleGuard(req);

    let header_str: String = request
        .headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    let headers_wide: Vec<u16> = header_str.encode_utf16().collect();
    let header_slice = if headers_wide.is_empty() {
        None
    } else {
        Some(headers_wide.as_slice())
    };
    let body_ptr = if request.body.is_empty() {
        None
    } else {
        Some(request.body.as_ptr().cast())
    };
    let body_len = u32::try_from(request.body.len()).map_err(|_| "payload_too_large".to_string())?;

    unsafe {
        WinHttpSendRequest(req, header_slice, body_ptr, body_len, body_len, 0)
            .map_err(|e| format!("winhttp_send_failed: {e}"))?;
        WinHttpReceiveResponse(req, std::ptr::null_mut())
            .map_err(|e| format!("winhttp_receive_failed: {e}"))?;
    }

    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("winhttp_status_failed: {e}"))?;
    }

    let mut body = Vec::new();
    loop {
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(req, &mut avail)
                .map_err(|e| format!("winhttp_query_avail_failed: {e}"))?;
        }
        if avail == 0 {
            break;
        }
        if body.len().saturating_add(avail as usize) > MAX_BACKUP_WIRE_BYTES {
            return Err("response_too_large".to_string());
        }
        let mut chunk = vec![0u8; avail as usize];
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(req, chunk.as_mut_ptr().cast(), avail, &mut read)
                .map_err(|e| format!("winhttp_read_failed: {e}"))?;
        }
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }

    Ok(BackupHttpResponse {
        status_code: status_code as u16,
        body,
    })
}

/// 多态云备份传输策略 Trait（Strategy Pattern）。
pub trait BackupTransport: Send + Sync {
    fn test_connection(&self) -> Result<String, String>;
    fn upload_snapshot(&self, file_name: &str, payload_utf8: &str) -> Result<(), String>;
    fn list_snapshots(&self) -> Result<Vec<BackupSnapshotEntry>, String>;
    fn download_snapshot(&self, snapshot_id: &str) -> Result<String, String>;
    fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), String>;
}

/// 策略 1：本地同步盘目录传输（OneDrive / Google Drive / Dropbox / 任意本地目录）。
pub struct FolderBackupTransport {
    root_dir: PathBuf,
}

impl FolderBackupTransport {
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }
}

impl BackupTransport for FolderBackupTransport {
    fn test_connection(&self) -> Result<String, String> {
        if self.root_dir.as_os_str().is_empty() {
            return Err("missing_folder_path".to_string());
        }
        fs::create_dir_all(&self.root_dir).map_err(|e| format!("create_dir_failed: {e}"))?;
        let probe = self.root_dir.join(".t3k-write-probe.tmp");
        atomic_write_str(&probe, "ok").map_err(|e| format!("folder_not_writable: {e}"))?;
        let _ = fs::remove_file(&probe);
        Ok(self.root_dir.to_string_lossy().to_string())
    }

    fn upload_snapshot(&self, file_name: &str, payload_utf8: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(file_name) {
            return Err("unsafe_file_name".to_string());
        }
        fs::create_dir_all(&self.root_dir).map_err(|e| format!("create_dir_failed: {e}"))?;
        let target = self.root_dir.join(file_name);
        atomic_write_str(&target, payload_utf8).map_err(|e| format!("write_failed: {e}"))
    }

    fn list_snapshots(&self) -> Result<Vec<BackupSnapshotEntry>, String> {
        if !self.root_dir.exists() {
            return Ok(Vec::new());
        }
        let mut entries = Vec::new();
        let rd = fs::read_dir(&self.root_dir).map_err(|e| format!("read_dir_failed: {e}"))?;
        for item in rd.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_managed_backup_file_name(name) {
                continue;
            }
            let meta = item.metadata().ok();
            let size_bytes = meta.as_ref().map_or(0, fs::Metadata::len);
            let modified_at_iso = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| format_unix_to_utc_iso(d.as_secs() as i64))
                .unwrap_or_default();
            let encrypted =
                is_encrypted_backup_file_name(name) || sniff_file_encrypted_envelope(&path);
            entries.push(BackupSnapshotEntry {
                id: name.to_string(),
                file_name: name.to_string(),
                size_bytes,
                modified_at_iso,
                encrypted,
            });
        }
        entries.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(entries)
    }

    fn download_snapshot(&self, snapshot_id: &str) -> Result<String, String> {
        if !is_safe_backup_file_name(snapshot_id) {
            return Err("unsafe_snapshot_id".to_string());
        }
        let target = self.root_dir.join(snapshot_id);
        let bytes = fs::read(&target).map_err(|e| format!("read_failed: {e}"))?;
        if bytes.len() > MAX_BACKUP_WIRE_BYTES {
            return Err("payload_too_large".to_string());
        }
        String::from_utf8(bytes).map_err(|_| "invalid_utf8_snapshot".to_string())
    }

    fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(snapshot_id) {
            return Err("unsafe_snapshot_id".to_string());
        }
        let target = self.root_dir.join(snapshot_id);
        if target.exists() {
            fs::remove_file(&target).map_err(|e| format!("delete_failed: {e}"))?;
        }
        Ok(())
    }
}

/// 策略 2：WebDAV 传输（坚果云 / Nextcloud / NAS，通过 DIP `BackupHttpClient` 可离线单测）。
pub struct WebDavBackupTransport<C: BackupHttpClient = WinHttpBackupClient> {
    base_url: String,
    username: String,
    password: String,
    client: C,
}

impl<C: BackupHttpClient> WebDavBackupTransport<C> {
    pub fn new(base_url: String, username: String, password: String, client: C) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            username,
            password,
            client,
        }
    }

    fn auth_header(&self) -> Option<(String, String)> {
        if self.username.is_empty() && self.password.is_empty() {
            return None;
        }
        let token = base64_encode(format!("{}:{}", self.username, self.password).as_bytes());
        Some(("Authorization".to_string(), format!("Basic {token}")))
    }

    fn build_request(&self, method: &str, url: String, extra: Vec<(String, String)>, body: Vec<u8>) -> BackupHttpRequest {
        let mut headers = extra;
        if let Some(auth) = self.auth_header() {
            headers.push(auth);
        }
        BackupHttpRequest {
            method: method.to_string(),
            url,
            headers,
            body,
            connect_timeout_ms: HTTP_CONNECT_TIMEOUT_MS,
            request_timeout_ms: HTTP_REQUEST_TIMEOUT_MS,
        }
    }
    fn ensure_remote_directory(&self) -> Result<(), String> {
        let req = self.build_request("MKCOL", format!("{}/", self.base_url), Vec::new(), Vec::new());
        let resp = self.client.execute(&req)?;
        if resp.status_code == 401 || resp.status_code == 403 {
            return Err("webdav_auth_failed".to_string());
        }
        // 200..299=新建成功，405/301/302/409=目录已存在或父路径已就绪
        if (200..300).contains(&resp.status_code)
            || matches!(resp.status_code, 301 | 302 | 405 | 409)
        {
            Ok(())
        } else {
            Err(format!("webdav_mkcol_http_{}", resp.status_code))
        }
    }
}

impl<C: BackupHttpClient> BackupTransport for WebDavBackupTransport<C> {
    fn test_connection(&self) -> Result<String, String> {
        if self.base_url.is_empty() {
            return Err("missing_webdav_url".to_string());
        }
        self.ensure_remote_directory()?;
        let req = self.build_request(
            "PROPFIND",
            format!("{}/", self.base_url),
            vec![("Depth".to_string(), "0".to_string())],
            Vec::new(),
        );
        let resp = self.client.execute(&req)?;
        if resp.status_code == 401 || resp.status_code == 403 {
            return Err("webdav_auth_failed".to_string());
        }
        if (200..300).contains(&resp.status_code) || resp.status_code == 207 {
            Ok(format!("http_{}", resp.status_code))
        } else {
            Err(format!("webdav_http_{}", resp.status_code))
        }
    }

    fn upload_snapshot(&self, file_name: &str, payload_utf8: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(file_name) {
            return Err("unsafe_file_name".to_string());
        }
        self.ensure_remote_directory()?;
        let req = self.build_request(
            "PUT",
            format!("{}/{}", self.base_url, uri_encode(file_name, true)),
            vec![(
                "Content-Type".to_string(),
                "application/json; charset=utf-8".to_string(),
            )],
            payload_utf8.as_bytes().to_vec(),
        );
        let resp = self.client.execute(&req)?;
        if resp.status_code == 401 || resp.status_code == 403 {
            return Err("webdav_auth_failed".to_string());
        }
        if (200..300).contains(&resp.status_code) {
            Ok(())
        } else {
            Err(format!("webdav_put_http_{}", resp.status_code))
        }
    }

    fn list_snapshots(&self) -> Result<Vec<BackupSnapshotEntry>, String> {
        const PROPFIND_BODY: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;
        let req = self.build_request(
            "PROPFIND",
            format!("{}/", self.base_url),
            vec![
                ("Depth".to_string(), "1".to_string()),
                (
                    "Content-Type".to_string(),
                    "application/xml; charset=utf-8".to_string(),
                ),
            ],
            PROPFIND_BODY.to_vec(),
        );
        let resp = self.client.execute(&req)?;
        if resp.status_code == 404 {
            return Ok(Vec::new());
        }
        if resp.status_code == 401 || resp.status_code == 403 {
            return Err("webdav_auth_failed".to_string());
        }
        if !(200..300).contains(&resp.status_code) && resp.status_code != 207 {
            return Err(format!("webdav_list_http_{}", resp.status_code));
        }
        let xml = String::from_utf8_lossy(&resp.body);
        Ok(parse_webdav_href_snapshots(&xml))
    }

    fn download_snapshot(&self, snapshot_id: &str) -> Result<String, String> {
        if !is_safe_backup_file_name(snapshot_id) {
            return Err("unsafe_snapshot_id".to_string());
        }
        let req = self.build_request(
            "GET",
            format!("{}/{}", self.base_url, uri_encode(snapshot_id, true)),
            Vec::new(),
            Vec::new(),
        );
        let resp = self.client.execute(&req)?;
        if !(200..300).contains(&resp.status_code) {
            return Err(format!("webdav_get_http_{}", resp.status_code));
        }
        String::from_utf8(resp.body).map_err(|_| "invalid_utf8_snapshot".to_string())
    }

    fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(snapshot_id) {
            return Err("unsafe_snapshot_id".to_string());
        }
        let req = self.build_request(
            "DELETE",
            format!("{}/{}", self.base_url, uri_encode(snapshot_id, true)),
            Vec::new(),
            Vec::new(),
        );
        let resp = self.client.execute(&req)?;
        if (200..300).contains(&resp.status_code) || resp.status_code == 404 {
            Ok(())
        } else {
            Err(format!("webdav_delete_http_{}", resp.status_code))
        }
    }
}

/// 策略 3：S3 兼容对象存储传输（Cloudflare R2 / AWS S3 / MinIO，内置纯 Rust AWS SigV4 签名）。
pub struct S3BackupTransport<C: BackupHttpClient = WinHttpBackupClient> {
    endpoint: String,
    region: String,
    bucket: String,
    prefix: String,
    access_key_id: String,
    secret_access_key: String,
    force_path_style: bool,
    client: C,
}

impl<C: BackupHttpClient> S3BackupTransport<C> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        endpoint: String,
        region: String,
        bucket: String,
        prefix: String,
        access_key_id: String,
        secret_access_key: String,
        force_path_style: bool,
        client: C,
    ) -> Self {
        Self {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            region: if region.trim().is_empty() {
                "auto".to_string()
            } else {
                region.trim().to_string()
            },
            bucket: bucket.trim().to_string(),
            prefix: prefix.trim_matches('/').to_string(),
            access_key_id: access_key_id.trim().to_string(),
            secret_access_key,
            force_path_style,
            client,
        }
    }

    fn object_key(&self, file_name: &str) -> String {
        if self.prefix.is_empty() {
            file_name.to_string()
        } else {
            format!("{}/{file_name}", self.prefix)
        }
    }

    fn signed_request(
        &self,
        method: &str,
        key: Option<&str>,
        canonical_query: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<BackupHttpRequest, String> {
        let stripped = self
            .endpoint
            .strip_prefix("https://")
            .or_else(|| self.endpoint.strip_prefix("http://"))
            .ok_or_else(|| "invalid_s3_endpoint".to_string())?;
        let scheme = if self.endpoint.starts_with("http://") {
            "http"
        } else {
            "https"
        };
        let base_host = stripped.split('/').next().unwrap_or_default();
        if base_host.is_empty() || self.bucket.is_empty() {
            return Err("incomplete_s3_config".to_string());
        }

        let (host, canonical_uri) = if self.force_path_style {
            let uri = match key {
                Some(k) => format!(
                    "/{}/{}",
                    uri_encode(&self.bucket, true),
                    uri_encode(k, false)
                ),
                None => format!("/{}", uri_encode(&self.bucket, true)),
            };
            (base_host.to_string(), uri)
        } else {
            let vhost = format!("{}.{base_host}", self.bucket);
            let uri = match key {
                Some(k) => format!("/{}", uri_encode(k, false)),
                None => "/".to_string(),
            };
            (vhost, uri)
        };

        let payload_hash = sha256_hex(&body);
        let sig = build_s3_sigv4_headers(&S3SigV4Params {
            method: method.to_string(),
            host: host.clone(),
            canonical_uri: canonical_uri.clone(),
            canonical_query: canonical_query.to_string(),
            region: self.region.clone(),
            service: "s3".to_string(),
            access_key_id: self.access_key_id.clone(),
            secret_access_key: self.secret_access_key.clone(),
            payload_sha256_hex: payload_hash,
            amz_date_utc: String::new(),
            content_type: content_type.to_string(),
        });

        let url = if canonical_query.is_empty() {
            format!("{scheme}://{host}{canonical_uri}")
        } else {
            format!("{scheme}://{host}{canonical_uri}?{canonical_query}")
        };

        let mut headers = vec![
            ("Host".to_string(), host),
            ("x-amz-date".to_string(), sig.amz_date),
            ("x-amz-content-sha256".to_string(), sig.payload_sha256),
            ("Authorization".to_string(), sig.authorization),
        ];
        if !content_type.is_empty() {
            headers.push(("Content-Type".to_string(), content_type.to_string()));
        }

        Ok(BackupHttpRequest {
            method: method.to_string(),
            url,
            headers,
            body,
            connect_timeout_ms: HTTP_CONNECT_TIMEOUT_MS,
            request_timeout_ms: HTTP_REQUEST_TIMEOUT_MS,
        })
    }
}

impl<C: BackupHttpClient> BackupTransport for S3BackupTransport<C> {
    fn test_connection(&self) -> Result<String, String> {
        let req = self.signed_request("GET", None, "list-type=2&max-keys=1", "", Vec::new())?;
        let resp = self.client.execute(&req)?;
        if (200..300).contains(&resp.status_code) {
            Ok(format!("s3_http_{}", resp.status_code))
        } else {
            Err(format!("s3_http_{}", resp.status_code))
        }
    }

    fn upload_snapshot(&self, file_name: &str, payload_utf8: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(file_name) {
            return Err("unsafe_file_name".to_string());
        }
        let key = self.object_key(file_name);
        let req = self.signed_request(
            "PUT",
            Some(&key),
            "",
            "application/json",
            payload_utf8.as_bytes().to_vec(),
        )?;
        let resp = self.client.execute(&req)?;
        if (200..300).contains(&resp.status_code) {
            Ok(())
        } else {
            Err(format!("s3_put_http_{}", resp.status_code))
        }
    }

    fn list_snapshots(&self) -> Result<Vec<BackupSnapshotEntry>, String> {
        let query = if self.prefix.is_empty() {
            "list-type=2".to_string()
        } else {
            format!("list-type=2&prefix={}", uri_encode(&self.prefix, true))
        };
        let req = self.signed_request("GET", None, &query, "", Vec::new())?;
        let resp = self.client.execute(&req)?;
        if !(200..300).contains(&resp.status_code) {
            return Err(format!("s3_list_http_{}", resp.status_code));
        }
        let xml = String::from_utf8_lossy(&resp.body);
        Ok(parse_s3_list_xml_snapshots(&xml))
    }

    fn download_snapshot(&self, snapshot_id: &str) -> Result<String, String> {
        if !is_safe_backup_file_name(snapshot_id) {
            return Err("unsafe_snapshot_id".to_string());
        }
        let key = self.object_key(snapshot_id);
        let req = self.signed_request("GET", Some(&key), "", "", Vec::new())?;
        let resp = self.client.execute(&req)?;
        if !(200..300).contains(&resp.status_code) {
            return Err(format!("s3_get_http_{}", resp.status_code));
        }
        String::from_utf8(resp.body).map_err(|_| "invalid_utf8_snapshot".to_string())
    }

    fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(snapshot_id) {
            return Err("unsafe_snapshot_id".to_string());
        }
        let key = self.object_key(snapshot_id);
        let req = self.signed_request("DELETE", Some(&key), "", "", Vec::new())?;
        let resp = self.client.execute(&req)?;
        if (200..300).contains(&resp.status_code) || resp.status_code == 404 {
            Ok(())
        } else {
            Err(format!("s3_delete_http_{}", resp.status_code))
        }
    }
}

/// 内存离线 Mock 传输实现（供全链路离线单测使用）。
#[derive(Debug, Default, Clone)]
pub struct InMemoryMockTransport {
    snapshots: Arc<Mutex<BTreeMap<String, String>>>,
}

impl InMemoryMockTransport {
    pub fn new() -> Self {
        Self::default()
    }
}

impl BackupTransport for InMemoryMockTransport {
    fn test_connection(&self) -> Result<String, String> {
        Ok("mock_ok".to_string())
    }

    fn upload_snapshot(&self, file_name: &str, payload_utf8: &str) -> Result<(), String> {
        if !is_safe_backup_file_name(file_name) {
            return Err("unsafe_file_name".to_string());
        }
        let mut map = match self.snapshots.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.insert(file_name.to_string(), payload_utf8.to_string());
        Ok(())
    }

    fn list_snapshots(&self) -> Result<Vec<BackupSnapshotEntry>, String> {
        let map = match self.snapshots.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let mut list: Vec<BackupSnapshotEntry> = map
            .iter()
            .filter(|(k, _)| is_managed_backup_file_name(k))
            .map(|(k, v)| BackupSnapshotEntry {
                id: k.clone(),
                file_name: k.clone(),
                size_bytes: v.len() as u64,
                modified_at_iso: String::new(),
                encrypted: is_encrypted_backup_file_name(k),
            })
            .collect();
        list.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(list)
    }

    fn download_snapshot(&self, snapshot_id: &str) -> Result<String, String> {
        let map = match self.snapshots.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.get(snapshot_id)
            .cloned()
            .ok_or_else(|| "snapshot_not_found".to_string())
    }

    fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), String> {
        let mut map = match self.snapshots.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.remove(snapshot_id);
        Ok(())
    }
}

/// 策略分发工厂：按配置创建对应的 Folder / WebDAV / S3 传输实例。
pub fn create_backup_transport(
    config: &ResolvedBackupConfig,
) -> Result<Box<dyn BackupTransport>, String> {
    match config.settings.provider {
        BackupProviderType::Folder => {
            if config.settings.folder_path.trim().is_empty() {
                return Err("missing_folder_path".to_string());
            }
            Ok(Box::new(FolderBackupTransport::new(
                config.settings.folder_path.trim(),
            )))
        }
        BackupProviderType::WebDav => {
            if config.settings.webdav_url.trim().is_empty() {
                return Err("missing_webdav_url".to_string());
            }
            Ok(Box::new(WebDavBackupTransport::new(
                config.settings.webdav_url.clone(),
                config.settings.webdav_username.clone(),
                config.webdav_password.clone(),
                WinHttpBackupClient,
            )))
        }
        BackupProviderType::S3 => {
            if config.settings.s3_endpoint.trim().is_empty()
                || config.settings.s3_bucket.trim().is_empty()
                || config.settings.s3_access_key_id.trim().is_empty()
                || config.s3_secret_key.is_empty()
            {
                return Err("incomplete_s3_config".to_string());
            }
            Ok(Box::new(S3BackupTransport::new(
                config.settings.s3_endpoint.clone(),
                config.settings.s3_region.clone(),
                config.settings.s3_bucket.clone(),
                config.settings.s3_prefix.clone(),
                config.settings.s3_access_key_id.clone(),
                config.s3_secret_key.clone(),
                config.settings.s3_force_path_style,
                WinHttpBackupClient,
            )))
        }
        BackupProviderType::None => Err("backup_provider_disabled".to_string()),
    }
}

fn xml_decode_basic(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn url_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn extract_xml_blocks_by_local_tag<'a>(xml: &'a str, local_tag: &str) -> Vec<&'a str> {
    let lower = xml.to_ascii_lowercase();
    let tag_low = local_tag.to_ascii_lowercase();
    let mut blocks = Vec::new();
    let mut cursor = 0usize;

    while cursor < lower.len() {
        let Some(lt_rel) = lower[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + lt_rel;
        if lower[open_pos..].starts_with("</") {
            cursor = open_pos + 2;
            continue;
        }
        let Some(gt_rel) = lower[open_pos..].find('>') else {
            break;
        };
        let open_end = open_pos + gt_rel;
        let header = lower[open_pos + 1..open_end].trim();
        let name_tok = header.split_whitespace().next().unwrap_or("");
        let local = name_tok.rsplit(':').next().unwrap_or(name_tok);
        if local != tag_low || header.ends_with('/') {
            cursor = open_end + 1;
            continue;
        }
        let content_start = open_end + 1;
        let mut search = content_start;
        let mut found_end = None;
        while let Some(cl_rel) = lower[search..].find("</") {
            let cl_pos = search + cl_rel;
            let Some(cl_gt_rel) = lower[cl_pos..].find('>') else {
                break;
            };
            let cl_name = lower[cl_pos + 2..cl_pos + cl_gt_rel].trim();
            let cl_local = cl_name.rsplit(':').next().unwrap_or(cl_name);
            if cl_local == tag_low {
                found_end = Some((cl_pos, cl_pos + cl_gt_rel + 1));
                break;
            }
            search = cl_pos + cl_gt_rel + 1;
        }
        if let Some((content_end, next_cursor)) = found_end {
            blocks.push(&xml[content_start..content_end]);
            cursor = next_cursor;
        } else {
            break;
        }
    }
    blocks
}

fn extract_first_xml_value(block: &str, local_tag: &str) -> String {
    extract_xml_blocks_by_local_tag(block, local_tag)
        .into_iter()
        .next()
        .map(|s| xml_decode_basic(s.trim()))
        .unwrap_or_default()
}

fn parse_webdav_href_snapshots(xml: &str) -> Vec<BackupSnapshotEntry> {
    let mut entries = Vec::new();
    let responses = extract_xml_blocks_by_local_tag(xml, "response");
    for block in responses {
        let href = extract_first_xml_value(block, "href");
        let trimmed = href.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let raw_leaf = trimmed.rsplit('/').next().unwrap_or(trimmed);
        let leaf = url_decode_simple(raw_leaf);
        if !is_managed_backup_file_name(&leaf)
            || entries.iter().any(|e: &BackupSnapshotEntry| e.id == leaf)
        {
            continue;
        }
        let size_bytes = extract_first_xml_value(block, "getcontentlength")
            .parse::<u64>()
            .unwrap_or(0);
        let modified_at_iso = extract_first_xml_value(block, "getlastmodified");
        entries.push(BackupSnapshotEntry {
            id: leaf.clone(),
            file_name: leaf.clone(),
            size_bytes,
            modified_at_iso,
            encrypted: is_encrypted_backup_file_name(&leaf),
        });
    }
    entries.sort_by(|a, b| b.id.cmp(&a.id));
    entries
}

fn parse_s3_list_xml_snapshots(xml: &str) -> Vec<BackupSnapshotEntry> {
    let mut entries = Vec::new();
    for block in extract_xml_blocks_by_local_tag(xml, "Contents") {
        let key = extract_first_xml_value(block, "Key");
        let leaf = key.rsplit('/').next().unwrap_or(&key).trim();
        if !is_managed_backup_file_name(leaf)
            || entries.iter().any(|e: &BackupSnapshotEntry| e.id == leaf)
        {
            continue;
        }
        let size_bytes = extract_first_xml_value(block, "Size")
            .parse::<u64>()
            .unwrap_or(0);
        let modified_at_iso = extract_first_xml_value(block, "LastModified");
        entries.push(BackupSnapshotEntry {
            id: leaf.to_string(),
            file_name: leaf.to_string(),
            size_bytes,
            modified_at_iso,
            encrypted: is_encrypted_backup_file_name(leaf),
        });
    }
    entries.sort_by(|a, b| b.id.cmp(&a.id));
    entries
}
