//! 轻量级动态 WinHTTP 客户端 (`http_client.rs`)。
//!
//! 严守 P1 冷启动 0 静态导入与 0 重型 DLL 红线：
//! - 仅在实际发起按需联网请求时通过 `LoadLibraryExW("winhttp.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)`
//!   动态解析 WinHTTP 符号，冷启动零额外 PE 静态导入；
//! - 原生支持 HTTP/HTTPS、自定义请求头、超时控制与大文件分块流式 `.part` 原子下载；
//! - 同时兼容 x64 与 ARM64 Windows。

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR};

pub const DEFAULT_HTTP_TIMEOUT_MS: i32 = 15_000;
pub const MAX_HTTP_MEMORY_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_DOWNLOAD_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status_code: u16,
    pub body: Vec<u8>,
}

/// 扩展 HTTP 请求选项（支持自定义超时、User-Agent 与代理设置）。
#[derive(Debug, Clone)]
pub struct HttpRequestOptions {
    pub timeout_ms: i32,
    pub user_agent: Option<String>,
    pub proxy_url: Option<String>,
    pub max_response_bytes: usize,
}

impl Default for HttpRequestOptions {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_HTTP_TIMEOUT_MS,
            user_agent: None,
            proxy_url: None,
            max_response_bytes: MAX_HTTP_MEMORY_BODY_BYTES,
        }
    }
}

/// 完整 HTTP 响应（含多条 `Set-Cookie` 与 `Content-Type` 响应头）。
#[derive(Debug, Clone, Default)]
pub struct HttpFullResponse {
    pub status_code: u16,
    pub body: Vec<u8>,
    pub set_cookies: Vec<String>,
    pub content_type: String,
}

/// 扩展 HTTP 响应（含重定向 `Location` 与自定义响应头，供更新网关与降级探测使用）。
#[derive(Debug, Clone, Default)]
pub struct HttpExtendedResponse {
    pub status_code: u16,
    pub body: Vec<u8>,
    pub content_type: String,
    pub location: String,
    pub headers: HashMap<String, String>,
}

/// 线程安全的句柄级下载取消令牌：
/// `cancel()` 原子置位并逆序调用 `WinHttpCloseHandle` 强拆所有活跃 WinHTTP 句柄（<50ms 瞬时打断阻塞 I/O）。
pub struct DownloadCancelToken {
    cancelled: AtomicBool,
    active_handles: Mutex<Vec<usize>>,
}

impl Default for DownloadCancelToken {
    fn default() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            active_handles: Mutex::new(Vec::new()),
        }
    }
}

impl DownloadCancelToken {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn reset(&self) {
        let _guard = self.active_handles.lock().unwrap_or_else(|p| p.into_inner());
        self.cancelled.store(false, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        let handles_to_close = {
            let mut guard = self.active_handles.lock().unwrap_or_else(|p| p.into_inner());
            self.cancelled.store(true, Ordering::Release);
            std::mem::take(&mut *guard)
        };
        #[cfg(windows)]
        {
            // 逆序关闭（先关 Request 再关 Connect 再关 Session），立即打断阻塞中的 WinHTTP I/O
            for raw in handles_to_close.into_iter().rev() {
                if raw != 0 {
                    winhttp_dyn::close_raw_handle(raw);
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = handles_to_close;
        }
    }

    pub(crate) fn register_active_handle(&self, raw: usize) -> bool {
        if raw == 0 {
            return false;
        }
        let mut guard = self.active_handles.lock().unwrap_or_else(|p| p.into_inner());
        if self.cancelled.load(Ordering::Acquire) {
            return false;
        }
        guard.push(raw);
        true
    }

    pub(crate) fn detach_active_handle(&self, raw: usize) -> Option<usize> {
        if raw == 0 {
            return None;
        }
        let mut guard = self.active_handles.lock().unwrap_or_else(|p| p.into_inner());
        let pos = guard.iter().position(|&h| h == raw)?;
        guard.remove(pos);
        Some(raw)
    }
}

impl Drop for DownloadCancelToken {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// 韧性下载单次尝试的连接超时与续传参数。
#[derive(Debug, Clone)]
pub struct ResilientAttemptConfig<'a> {
    pub url: &'a str,
    pub user_agent: &'a str,
    pub proxy_url: Option<&'a str>,
    pub range_start: Option<u64>,
    pub resolve_timeout_ms: i32,
    pub connect_timeout_ms: i32,
    pub send_timeout_ms: i32,
    pub receive_timeout_ms: i32,
    pub require_https: bool,
}

/// 韧性下载单次尝试的响应头元信息。
#[derive(Debug, Clone, Default)]
pub struct ResilientResponseHeaders {
    pub status_code: u16,
    pub content_type: String,
    pub content_length: Option<u64>,
    pub content_range: String,
}

/// 检测 `Content-Type` 是否为网页劫持/404 HTML 页。
pub fn is_html_content_type(content_type: &str) -> bool {
    content_type.to_ascii_lowercase().contains("text/html")
}

/// SSE 流式 POST 响应元信息（非 2xx 时附带受限错误体）。
#[derive(Debug, Clone, Default)]
pub struct HttpSseOutcome {
    pub status_code: u16,
    pub content_type: String,
    pub error_body: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_http_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("unsupported URL scheme: {trimmed}"));
    };

    let (authority, path_and_query) = match rest.find(['/', '?']) {
        Some(idx) => {
            if rest.as_bytes()[idx] == b'?' {
                (&rest[..idx], format!("/{}", &rest[idx..]))
            } else {
                (&rest[..idx], rest[idx..].to_string())
            }
        }
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err("empty URL host".to_string());
    }

    let (host, port) = if authority.starts_with('[') {
        if let Some(end_bracket) = authority.find(']') {
            let h = &authority[1..end_bracket];
            let tail = &authority[end_bracket + 1..];
            let p = if let Some(port_str) = tail.strip_prefix(':') {
                port_str
                    .parse::<u16>()
                    .map_err(|_| format!("invalid port in URL: {trimmed}"))?
            } else if is_https {
                443
            } else {
                80
            };
            (h.to_string(), p)
        } else {
            return Err(format!("malformed IPv6 host: {trimmed}"));
        }
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        let p = port_str
            .parse::<u16>()
            .map_err(|_| format!("invalid port in URL: {trimmed}"))?;
        (h.to_string(), p)
    } else {
        (authority.to_string(), if is_https { 443 } else { 80 })
    };

    if host.is_empty() {
        return Err("empty URL host".to_string());
    }

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
mod winhttp_dyn {
    use super::*;

    type HInternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_NAMED_PROXY: u32 = 3;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
    const WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP: u32 = 1;
    const WINHTTP_QUERY_CONTENT_TYPE: u32 = 1;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_LOCATION: u32 = 33;
    const WINHTTP_QUERY_SET_COOKIE: u32 = 43;
    const WINHTTP_QUERY_CONTENT_RANGE: u32 = 53;
    const WINHTTP_QUERY_CUSTOM: u32 = 65535;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const ERROR_WINHTTP_HEADER_NOT_FOUND: u32 = 12150;

    type WinHttpOpenFn =
        unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> HInternet;
    type WinHttpConnectFn =
        unsafe extern "system" fn(HInternet, *const u16, u16, u32) -> HInternet;
    type WinHttpOpenRequestFn = unsafe extern "system" fn(
        HInternet,
        *const u16,
        *const u16,
        *const u16,
        *const u16,
        *const *const u16,
        u32,
    ) -> HInternet;
    type WinHttpSetTimeoutsFn =
        unsafe extern "system" fn(HInternet, i32, i32, i32, i32) -> i32;
    type WinHttpSetOptionFn =
        unsafe extern "system" fn(HInternet, u32, *const c_void, u32) -> i32;
    type WinHttpAddRequestHeadersFn =
        unsafe extern "system" fn(HInternet, *const u16, u32, u32) -> i32;
    type WinHttpSendRequestFn =
        unsafe extern "system" fn(HInternet, *const u16, u32, *const c_void, u32, u32, usize) -> i32;
    type WinHttpReceiveResponseFn = unsafe extern "system" fn(HInternet, *mut c_void) -> i32;
    type WinHttpQueryHeadersFn = unsafe extern "system" fn(
        HInternet,
        u32,
        *const u16,
        *mut c_void,
        *mut u32,
        *mut u32,
    ) -> i32;
    type WinHttpQueryDataAvailableFn = unsafe extern "system" fn(HInternet, *mut u32) -> i32;
    type WinHttpReadDataFn =
        unsafe extern "system" fn(HInternet, *mut c_void, u32, *mut u32) -> i32;
    type WinHttpCloseHandleFn = unsafe extern "system" fn(HInternet) -> i32;

    struct WinHttpApi {
        _module: usize,
        open: WinHttpOpenFn,
        connect: WinHttpConnectFn,
        open_request: WinHttpOpenRequestFn,
        set_timeouts: WinHttpSetTimeoutsFn,
        set_option: WinHttpSetOptionFn,
        add_headers: WinHttpAddRequestHeadersFn,
        send_request: WinHttpSendRequestFn,
        receive_response: WinHttpReceiveResponseFn,
        query_headers: WinHttpQueryHeadersFn,
        query_data_available: WinHttpQueryDataAvailableFn,
        read_data: WinHttpReadDataFn,
        close_handle: WinHttpCloseHandleFn,
    }

    unsafe impl Send for WinHttpApi {}
    unsafe impl Sync for WinHttpApi {}

    unsafe fn resolve_fn<T>(hmod: HMODULE, name: &std::ffi::CStr) -> Result<T, String> {
        let proc = unsafe { GetProcAddress(hmod, PCSTR(name.as_ptr().cast())) }
            .ok_or_else(|| format!("GetProcAddress({name:?}) failed"))?;
        Ok(unsafe { std::mem::transmute_copy(&proc) })
    }

    fn api() -> Result<&'static WinHttpApi, String> {
        static API: OnceLock<Result<WinHttpApi, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let dll = to_wide_null("winhttp.dll");
            let hmod = LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|e| format!("LoadLibraryExW(winhttp.dll) failed: {e}"))?;
            Ok(WinHttpApi {
                _module: hmod.0 as usize,
                open: resolve_fn(hmod, c"WinHttpOpen")?,
                connect: resolve_fn(hmod, c"WinHttpConnect")?,
                open_request: resolve_fn(hmod, c"WinHttpOpenRequest")?,
                set_timeouts: resolve_fn(hmod, c"WinHttpSetTimeouts")?,
                set_option: resolve_fn(hmod, c"WinHttpSetOption")?,
                add_headers: resolve_fn(hmod, c"WinHttpAddRequestHeaders")?,
                send_request: resolve_fn(hmod, c"WinHttpSendRequest")?,
                receive_response: resolve_fn(hmod, c"WinHttpReceiveResponse")?,
                query_headers: resolve_fn(hmod, c"WinHttpQueryHeaders")?,
                query_data_available: resolve_fn(hmod, c"WinHttpQueryDataAvailable")?,
                read_data: resolve_fn(hmod, c"WinHttpReadData")?,
                close_handle: resolve_fn(hmod, c"WinHttpCloseHandle")?,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    pub(super) fn close_raw_handle(raw: usize) {
        if raw == 0 {
            return;
        }
        if let Ok(a) = api() {
            unsafe {
                let _ = (a.close_handle)(raw as HInternet);
            }
        }
    }

    struct HandleGuard(&'static WinHttpApi, HInternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.1.is_null() {
                unsafe {
                    let _ = (self.0.close_handle)(self.1);
                }
            }
        }
    }

    struct TrackedHandle {
        api: &'static WinHttpApi,
        handle: HInternet,
        token: Option<Arc<DownloadCancelToken>>,
    }

    impl TrackedHandle {
        fn new(
            api: &'static WinHttpApi,
            handle: HInternet,
            token: Option<&Arc<DownloadCancelToken>>,
        ) -> Self {
            if handle.is_null() {
                return Self {
                    api,
                    handle: std::ptr::null_mut(),
                    token: None,
                };
            }
            if let Some(tok) = token {
                if !tok.register_active_handle(handle as usize) {
                    unsafe {
                        let _ = (api.close_handle)(handle);
                    }
                    return Self {
                        api,
                        handle: std::ptr::null_mut(),
                        token: None,
                    };
                }
                return Self {
                    api,
                    handle,
                    token: Some(Arc::clone(tok)),
                };
            }
            Self {
                api,
                handle,
                token: None,
            }
        }

        fn is_null(&self) -> bool {
            self.handle.is_null()
        }

        fn get(&self) -> HInternet {
            self.handle
        }
    }

    impl Drop for TrackedHandle {
        fn drop(&mut self) {
            if self.handle.is_null() {
                return;
            }
            let h = self.handle;
            self.handle = std::ptr::null_mut();
            let to_close = if let Some(ref tok) = self.token {
                tok.detach_active_handle(h as usize)
                    .map(|raw| raw as HInternet)
            } else {
                Some(h)
            };
            if let Some(valid) = to_close
                && !valid.is_null()
            {
                unsafe {
                    let _ = (self.api.close_handle)(valid);
                }
            }
        }
    }

    fn apply_redirect_policy(api: &'static WinHttpApi, session: HInternet, follow_redirects: bool) {
        let policy: u32 = if follow_redirects {
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
        } else {
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER
        };
        unsafe {
            let _ = (api.set_option)(
                session,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&policy as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    fn query_custom_string_header(
        api: &'static WinHttpApi,
        req: HInternet,
        header_name: &str,
    ) -> String {
        let name_w = to_wide_null(header_name);
        let mut buf_bytes: u32 = 0;
        let mut idx: u32 = 0;
        let _ = unsafe {
            (api.query_headers)(
                req,
                WINHTTP_QUERY_CUSTOM,
                name_w.as_ptr(),
                std::ptr::null_mut(),
                &mut buf_bytes,
                &mut idx,
            )
        };
        let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
        if err != ERROR_INSUFFICIENT_BUFFER || buf_bytes < 2 {
            return String::new();
        }
        let mut wide = vec![0u16; (buf_bytes as usize) / 2 + 1];
        let mut actual_bytes = (wide.len() * 2) as u32;
        if unsafe {
            (api.query_headers)(
                req,
                WINHTTP_QUERY_CUSTOM,
                name_w.as_ptr(),
                wide.as_mut_ptr().cast(),
                &mut actual_bytes,
                &mut idx,
            )
        } == 0
        {
            return String::new();
        }
        let char_len = (actual_bytes as usize) / 2;
        String::from_utf16_lossy(&wide[..char_len.min(wide.len())])
            .trim_end_matches('\0')
            .to_string()
    }

    fn open_session(
        api: &'static WinHttpApi,
        user_agent: &str,
        proxy_url: Option<&str>,
    ) -> HInternet {
        let ua_w = to_wide_null(user_agent);
        let proxy_spec = proxy_url.and_then(normalize_proxy_spec);
        if let Some(ref p) = proxy_spec {
            let proxy_w = to_wide_null(p);
            unsafe {
                (api.open)(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    proxy_w.as_ptr(),
                    std::ptr::null(),
                    0,
                )
            }
        } else {
            let auto_s = unsafe {
                (api.open)(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                )
            };
            if auto_s.is_null() {
                unsafe {
                    (api.open)(
                        ua_w.as_ptr(),
                        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                        std::ptr::null(),
                        std::ptr::null(),
                        0,
                    )
                }
            } else {
                auto_s
            }
        }
    }

    fn normalize_proxy_spec(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("direct") {
            return None;
        }
        let stripped = trimmed
            .strip_prefix("http://")
            .or_else(|| trimmed.strip_prefix("https://"))
            .unwrap_or(trimmed)
            .trim_end_matches('/');
        if stripped.is_empty() {
            None
        } else {
            Some(stripped.to_string())
        }
    }

    fn query_single_string_header(
        api: &'static WinHttpApi,
        req: HInternet,
        query_flag: u32,
    ) -> String {
        let mut buf_bytes: u32 = 0;
        let mut idx: u32 = 0;
        let _ = unsafe {
            (api.query_headers)(
                req,
                query_flag,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut buf_bytes,
                &mut idx,
            )
        };
        let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
        if err != ERROR_INSUFFICIENT_BUFFER || buf_bytes < 2 {
            return String::new();
        }
        let mut wide = vec![0u16; (buf_bytes as usize) / 2 + 1];
        let mut actual_bytes = (wide.len() * 2) as u32;
        if unsafe {
            (api.query_headers)(
                req,
                query_flag,
                std::ptr::null(),
                wide.as_mut_ptr().cast(),
                &mut actual_bytes,
                &mut idx,
            )
        } == 0
        {
            return String::new();
        }
        let char_len = (actual_bytes as usize) / 2;
        String::from_utf16_lossy(&wide[..char_len.min(wide.len())])
            .trim_end_matches('\0')
            .to_string()
    }

    fn query_all_set_cookies(api: &'static WinHttpApi, req: HInternet) -> Vec<String> {
        let mut cookies = Vec::new();
        let mut dw_index: u32 = 0;
        for _ in 0..64 {
            let mut buf_bytes: u32 = 0;
            let mut probe_idx = dw_index;
            let _ = unsafe {
                (api.query_headers)(
                    req,
                    WINHTTP_QUERY_SET_COOKIE,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    &mut buf_bytes,
                    &mut probe_idx,
                )
            };
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            if err == ERROR_WINHTTP_HEADER_NOT_FOUND
                || err != ERROR_INSUFFICIENT_BUFFER
                || buf_bytes < 2
            {
                break;
            }
            let mut wide = vec![0u16; (buf_bytes as usize) / 2 + 1];
            let mut actual_bytes = (wide.len() * 2) as u32;
            let ok = unsafe {
                (api.query_headers)(
                    req,
                    WINHTTP_QUERY_SET_COOKIE,
                    std::ptr::null(),
                    wide.as_mut_ptr().cast(),
                    &mut actual_bytes,
                    &mut dw_index,
                )
            };
            if ok == 0 {
                break;
            }
            let char_len = (actual_bytes as usize) / 2;
            let val = String::from_utf16_lossy(&wide[..char_len.min(wide.len())])
                .trim_end_matches('\0')
                .to_string();
            if !val.is_empty() {
                cookies.push(val);
            }
        }
        cookies
    }

    pub struct ResponseMeta {
        pub status_code: u16,
        pub set_cookies: Vec<String>,
        pub content_type: String,
        #[allow(dead_code)]
        pub content_length: Option<u64>,
    }

    pub fn execute_request_streaming_with_cancel<F>(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        options: &HttpRequestOptions,
        cancel_flag: Option<&AtomicBool>,
        mut on_chunk: F,
    ) -> Result<ResponseMeta, String>
    where
        F: FnMut(u16, &str, Option<u64>, &[u8]) -> Result<(), String>,
    {
        if cancel_flag.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err("cancelled".to_string());
        }
        let api = api()?;
        let parsed = parse_http_url(url)?;
        let ua_str = options
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Tools3000/1.7 (Windows)");
        let ua_w = to_wide_null(ua_str);

        let proxy_spec = options
            .proxy_url
            .as_deref()
            .and_then(normalize_proxy_spec);
        let session = if let Some(ref p) = proxy_spec {
            let proxy_w = to_wide_null(p);
            unsafe {
                (api.open)(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    proxy_w.as_ptr(),
                    std::ptr::null(),
                    0,
                )
            }
        } else {
            let auto_s = unsafe {
                (api.open)(
                    ua_w.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                )
            };
            if auto_s.is_null() {
                unsafe {
                    (api.open)(
                        ua_w.as_ptr(),
                        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                        std::ptr::null(),
                        std::ptr::null(),
                        0,
                    )
                }
            } else {
                auto_s
            }
        };
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let _s_guard = HandleGuard(api, session);

        let t_ms = options.timeout_ms.clamp(1_000, 120_000);
        unsafe {
            let _ = (api.set_timeouts)(session, t_ms, t_ms, t_ms, t_ms);
        }
        // 严禁 HTTPS -> HTTP 降级重定向
        apply_redirect_policy(api, session, true);

        let host_w = to_wide_null(&parsed.host);
        let conn = unsafe { (api.connect)(session, host_w.as_ptr(), parsed.port, 0) };
        if conn.is_null() {
            return Err(format!("WinHttpConnect failed for {}", parsed.host));
        }
        let _c_guard = HandleGuard(api, conn);

        let method_w = to_wide_null(method);
        let path_w = to_wide_null(&parsed.path_and_query);
        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = unsafe {
            (api.open_request)(
                conn,
                method_w.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                flags,
            )
        };
        if req.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }
        let _r_guard = HandleGuard(api, req);

        if !headers.is_empty() {
            let mut joined = String::new();
            for (k, v) in headers {
                joined.push_str(k);
                joined.push_str(": ");
                joined.push_str(v);
                joined.push_str("\r\n");
            }
            let hdr_w = to_wide_null(&joined);
            let _ = unsafe {
                (api.add_headers)(
                    req,
                    hdr_w.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
            };
        }

        let body_slice = body.unwrap_or(&[]);
        let body_len = u32::try_from(body_slice.len())
            .map_err(|_| "HTTP request body exceeds 4GiB".to_string())?;
        let body_ptr = if body_len == 0 {
            std::ptr::null()
        } else {
            body_slice.as_ptr().cast()
        };

        let send_ok = unsafe {
            (api.send_request)(req, std::ptr::null(), 0, body_ptr, body_len, body_len, 0)
        };
        if send_ok == 0 {
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            return Err(format!("WinHttpSendRequest failed ({err}) for {url}"));
        }

        let recv_ok = unsafe { (api.receive_response)(req, std::ptr::null_mut()) };
        if recv_ok == 0 {
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            return Err(format!("WinHttpReceiveResponse failed ({err}) for {url}"));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        let q_ok = unsafe {
            (api.query_headers)(
                req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status_code as *mut u32).cast(),
                &mut status_size,
                std::ptr::null_mut(),
            )
        };
        if q_ok == 0 {
            return Err("WinHttpQueryHeaders(STATUS_CODE) failed".to_string());
        }

        let set_cookies = query_all_set_cookies(api, req);
        let content_type = query_single_string_header(api, req, WINHTTP_QUERY_CONTENT_TYPE);
        let content_length = query_single_string_header(api, req, WINHTTP_QUERY_CONTENT_LENGTH)
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&n| n > 0);
        let status_u16 = status_code as u16;

        let mut buf = [0u8; 64 * 1024];
        loop {
            if cancel_flag.is_some_and(|c| c.load(Ordering::Acquire)) {
                return Err("cancelled".to_string());
            }
            let mut avail: u32 = 0;
            if unsafe { (api.query_data_available)(req, &mut avail) } == 0 {
                let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
                return Err(format!("WinHttpQueryDataAvailable failed ({err})"));
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(buf.len()) as u32;
            let mut read_bytes: u32 = 0;
            if unsafe {
                (api.read_data)(req, buf.as_mut_ptr().cast(), to_read, &mut read_bytes)
            } == 0
            {
                let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
                return Err(format!("WinHttpReadData failed ({err})"));
            }
            if read_bytes == 0 {
                break;
            }
            on_chunk(
                status_u16,
                &content_type,
                content_length,
                &buf[..read_bytes as usize],
            )?;
        }

        Ok(ResponseMeta {
            status_code: status_u16,
            set_cookies,
            content_type,
            content_length,
        })
    }

    pub fn execute_request_streaming<F>(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        options: &HttpRequestOptions,
        mut on_chunk: F,
    ) -> Result<ResponseMeta, String>
    where
        F: FnMut(u16, &str, &[u8]) -> Result<(), String>,
    {
        execute_request_streaming_with_cancel(
            method,
            url,
            headers,
            body,
            options,
            None,
            |status, ct, _cl, chunk| on_chunk(status, ct, chunk),
        )
    }

    pub fn execute_request_extended(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        options: &HttpRequestOptions,
        follow_redirects: bool,
        query_header_names: &[&str],
    ) -> Result<HttpExtendedResponse, String> {
        let api = api()?;
        let parsed = parse_http_url(url)?;
        let ua_str = options
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Tools3000/1.7 (Windows)");
        let session = open_session(api, ua_str, options.proxy_url.as_deref());
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let _s_guard = HandleGuard(api, session);

        let t_ms = options.timeout_ms.clamp(1_000, 120_000);
        unsafe {
            let _ = (api.set_timeouts)(session, t_ms, t_ms, t_ms, t_ms);
        }
        apply_redirect_policy(api, session, follow_redirects);

        let host_w = to_wide_null(&parsed.host);
        let conn = unsafe { (api.connect)(session, host_w.as_ptr(), parsed.port, 0) };
        if conn.is_null() {
            return Err(format!("WinHttpConnect failed for {}", parsed.host));
        }
        let _c_guard = HandleGuard(api, conn);

        let method_w = to_wide_null(method);
        let path_w = to_wide_null(&parsed.path_and_query);
        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = unsafe {
            (api.open_request)(
                conn,
                method_w.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                flags,
            )
        };
        if req.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }
        let _r_guard = HandleGuard(api, req);

        if !headers.is_empty() {
            let mut joined = String::new();
            for (k, v) in headers {
                joined.push_str(k);
                joined.push_str(": ");
                joined.push_str(v);
                joined.push_str("\r\n");
            }
            let hdr_w = to_wide_null(&joined);
            let _ = unsafe {
                (api.add_headers)(
                    req,
                    hdr_w.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
            };
        }

        let body_slice = body.unwrap_or(&[]);
        let body_len = u32::try_from(body_slice.len())
            .map_err(|_| "HTTP request body exceeds 4GiB".to_string())?;
        let body_ptr = if body_len == 0 {
            std::ptr::null()
        } else {
            body_slice.as_ptr().cast()
        };

        if unsafe { (api.send_request)(req, std::ptr::null(), 0, body_ptr, body_len, body_len, 0) }
            == 0
        {
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            return Err(format!("WinHttpSendRequest failed ({err}) for {url}"));
        }
        if unsafe { (api.receive_response)(req, std::ptr::null_mut()) } == 0 {
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            return Err(format!("WinHttpReceiveResponse failed ({err}) for {url}"));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if unsafe {
            (api.query_headers)(
                req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status_code as *mut u32).cast(),
                &mut status_size,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err("WinHttpQueryHeaders(STATUS_CODE) failed".to_string());
        }

        let content_type = query_single_string_header(api, req, WINHTTP_QUERY_CONTENT_TYPE);
        let location = query_single_string_header(api, req, WINHTTP_QUERY_LOCATION);
        let mut extra_headers = HashMap::new();
        for &hname in query_header_names {
            let val = query_custom_string_header(api, req, hname);
            if !val.is_empty() {
                extra_headers.insert(hname.to_ascii_lowercase(), val);
            }
        }

        let cap = options
            .max_response_bytes
            .clamp(1024, MAX_HTTP_MEMORY_BODY_BYTES);
        let mut out = Vec::new();
        if !method.eq_ignore_ascii_case("HEAD") {
            let mut buf = [0u8; 64 * 1024];
            loop {
                let mut avail: u32 = 0;
                if unsafe { (api.query_data_available)(req, &mut avail) } == 0 {
                    break;
                }
                if avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(buf.len()) as u32;
                let mut read_bytes: u32 = 0;
                if unsafe {
                    (api.read_data)(req, buf.as_mut_ptr().cast(), to_read, &mut read_bytes)
                } == 0
                    || read_bytes == 0
                {
                    break;
                }
                if out.len().saturating_add(read_bytes as usize) > cap {
                    return Err(format!("HTTP response exceeds {cap} bytes"));
                }
                out.extend_from_slice(&buf[..read_bytes as usize]);
            }
        }

        Ok(HttpExtendedResponse {
            status_code: status_code as u16,
            body: out,
            content_type,
            location,
            headers: extra_headers,
        })
    }

    pub fn probe_range_zero(
        url: &str,
        user_agent: &str,
        timeout_ms: u32,
        proxy_url: Option<&str>,
        require_https: bool,
        cancel_token: Option<&Arc<DownloadCancelToken>>,
    ) -> bool {
        if cancel_token.is_some_and(|t| t.is_cancelled()) {
            return false;
        }
        let Ok(api) = api() else {
            return false;
        };
        let Ok(parsed) = parse_http_url(url) else {
            return false;
        };
        if require_https && !parsed.is_https {
            return false;
        }
        let sess = TrackedHandle::new(api, open_session(api, user_agent, proxy_url), cancel_token);
        if sess.is_null() {
            return false;
        }
        let probe_ms = timeout_ms.clamp(800, 15_000) as i32;
        unsafe {
            let _ = (api.set_timeouts)(sess.get(), probe_ms, probe_ms, probe_ms, probe_ms);
        }
        apply_redirect_policy(api, sess.get(), true);

        let host_w = to_wide_null(&parsed.host);
        let conn = TrackedHandle::new(
            api,
            unsafe { (api.connect)(sess.get(), host_w.as_ptr(), parsed.port, 0) },
            cancel_token,
        );
        if conn.is_null() {
            return false;
        }
        let method_w = to_wide_null("GET");
        let path_w = to_wide_null(&parsed.path_and_query);
        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = TrackedHandle::new(
            api,
            unsafe {
                (api.open_request)(
                    conn.get(),
                    method_w.as_ptr(),
                    path_w.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    flags,
                )
            },
            cancel_token,
        );
        if req.is_null() {
            return false;
        }
        let range_hdr = to_wide_null("Range: bytes=0-0\r\n");
        if unsafe {
            (api.send_request)(
                req.get(),
                range_hdr.as_ptr(),
                u32::MAX,
                std::ptr::null(),
                0,
                0,
                0,
            )
        } == 0
        {
            return false;
        }
        if unsafe { (api.receive_response)(req.get(), std::ptr::null_mut()) } == 0 {
            return false;
        }
        if cancel_token.is_some_and(|t| t.is_cancelled()) {
            return false;
        }
        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if unsafe {
            (api.query_headers)(
                req.get(),
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status_code as *mut u32).cast(),
                &mut status_size,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return false;
        }
        let ct = query_single_string_header(api, req.get(), WINHTTP_QUERY_CONTENT_TYPE);
        (status_code == 200 || status_code == 206) && !is_html_content_type(&ct)
    }

    pub fn execute_resilient_get_stream<H, C>(
        cfg: &ResilientAttemptConfig<'_>,
        cancel_token: Option<&Arc<DownloadCancelToken>>,
        mut on_headers: H,
        mut on_chunk: C,
    ) -> Result<ResilientResponseHeaders, String>
    where
        H: FnMut(&ResilientResponseHeaders) -> Result<bool, String>,
        C: FnMut(&[u8]) -> Result<(), String>,
    {
        if cancel_token.is_some_and(|t| t.is_cancelled()) {
            return Err("cancelled".to_string());
        }
        let api = api()?;
        let parsed = parse_http_url(cfg.url)?;
        if cfg.require_https && !parsed.is_https {
            return Err(format!("invalid HTTPS URL: {}", cfg.url));
        }

        let sess = TrackedHandle::new(
            api,
            open_session(api, cfg.user_agent, cfg.proxy_url),
            cancel_token,
        );
        if sess.is_null() {
            return Err(if cancel_token.is_some_and(|t| t.is_cancelled()) {
                "cancelled".to_string()
            } else {
                "WinHttpOpen failed".to_string()
            });
        }

        unsafe {
            let _ = (api.set_timeouts)(
                sess.get(),
                cfg.resolve_timeout_ms.clamp(500, 60_000),
                cfg.connect_timeout_ms.clamp(500, 60_000),
                cfg.send_timeout_ms.clamp(500, 60_000),
                cfg.receive_timeout_ms.clamp(500, 60_000),
            );
        }
        apply_redirect_policy(api, sess.get(), true);

        let host_w = to_wide_null(&parsed.host);
        let conn = TrackedHandle::new(
            api,
            unsafe { (api.connect)(sess.get(), host_w.as_ptr(), parsed.port, 0) },
            cancel_token,
        );
        if conn.is_null() {
            return Err(if cancel_token.is_some_and(|t| t.is_cancelled()) {
                "cancelled".to_string()
            } else {
                format!("WinHttpConnect failed for {}", parsed.host)
            });
        }

        let method_w = to_wide_null("GET");
        let path_w = to_wide_null(&parsed.path_and_query);
        let flags = if parsed.is_https { WINHTTP_FLAG_SECURE } else { 0 };
        let req = TrackedHandle::new(
            api,
            unsafe {
                (api.open_request)(
                    conn.get(),
                    method_w.as_ptr(),
                    path_w.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    flags,
                )
            },
            cancel_token,
        );
        if req.is_null() {
            return Err(if cancel_token.is_some_and(|t| t.is_cancelled()) {
                "cancelled".to_string()
            } else {
                "WinHttpOpenRequest failed".to_string()
            });
        }

        let extra_hdr_w = cfg
            .range_start
            .filter(|&off| off > 0)
            .map(|off| to_wide_null(&format!("Range: bytes={off}-\r\n")));
        let (hdr_ptr, hdr_len) = match extra_hdr_w.as_ref() {
            Some(w) => (w.as_ptr(), u32::MAX),
            None => (std::ptr::null(), 0),
        };

        if unsafe { (api.send_request)(req.get(), hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0) }
            == 0
        {
            if cancel_token.is_some_and(|t| t.is_cancelled()) {
                return Err("cancelled".to_string());
            }
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            return Err(format!("WinHttpSendRequest failed ({err})"));
        }
        if unsafe { (api.receive_response)(req.get(), std::ptr::null_mut()) } == 0 {
            if cancel_token.is_some_and(|t| t.is_cancelled()) {
                return Err("cancelled".to_string());
            }
            let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
            return Err(format!("WinHttpReceiveResponse failed ({err})"));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        if unsafe {
            (api.query_headers)(
                req.get(),
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status_code as *mut u32).cast(),
                &mut status_size,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err("missing HTTP status".to_string());
        }

        let content_type = query_single_string_header(api, req.get(), WINHTTP_QUERY_CONTENT_TYPE);
        let content_length = query_single_string_header(api, req.get(), WINHTTP_QUERY_CONTENT_LENGTH)
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&n| n > 0);
        let content_range = query_single_string_header(api, req.get(), WINHTTP_QUERY_CONTENT_RANGE);
        let headers = ResilientResponseHeaders {
            status_code: status_code as u16,
            content_type,
            content_length,
            content_range,
        };

        let should_read_body = on_headers(&headers)?;
        if !should_read_body {
            return Ok(headers);
        }

        let mut buf = [0u8; 64 * 1024];
        loop {
            if cancel_token.is_some_and(|t| t.is_cancelled()) {
                return Err("cancelled".to_string());
            }
            let mut avail: u32 = 0;
            if unsafe { (api.query_data_available)(req.get(), &mut avail) } == 0 {
                if cancel_token.is_some_and(|t| t.is_cancelled()) {
                    return Err("cancelled".to_string());
                }
                let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
                return Err(format!("WinHttpQueryDataAvailable failed ({err})"));
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(buf.len()) as u32;
            let mut read_bytes: u32 = 0;
            if unsafe {
                (api.read_data)(req.get(), buf.as_mut_ptr().cast(), to_read, &mut read_bytes)
            } == 0
            {
                if cancel_token.is_some_and(|t| t.is_cancelled()) {
                    return Err("cancelled".to_string());
                }
                let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
                return Err(format!("WinHttpReadData failed ({err})"));
            }
            if read_bytes == 0 {
                break;
            }
            on_chunk(&buf[..read_bytes as usize])?;
        }

        Ok(headers)
    }
}

/// 发起带扩展响应头与可选禁止重定向的同步 HTTP/HTTPS 请求（严禁 HTTPS->HTTP 降级重定向）。
pub fn http_request_extended(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    options: &HttpRequestOptions,
    follow_redirects: bool,
    query_header_names: &[&str],
) -> Result<HttpExtendedResponse, String> {
    #[cfg(windows)]
    {
        winhttp_dyn::execute_request_extended(
            method,
            url,
            headers,
            body,
            options,
            follow_redirects,
            query_header_names,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (
            method,
            url,
            headers,
            body,
            options,
            follow_redirects,
            query_header_names,
        );
        Err("WinHTTP client is only supported on Windows".to_string())
    }
}

/// 轻探针：发送 `GET` + `Range: bytes=0-0` 校验端点可用性（支持句柄级取消，拒 `text/html` 劫持页）。
pub fn probe_range_zero(
    url: &str,
    user_agent: &str,
    timeout_ms: u32,
    proxy_url: Option<&str>,
    require_https: bool,
    cancel_token: Option<&Arc<DownloadCancelToken>>,
) -> bool {
    #[cfg(windows)]
    {
        winhttp_dyn::probe_range_zero(
            url,
            user_agent,
            timeout_ms,
            proxy_url,
            require_https,
            cancel_token,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (
            url,
            user_agent,
            timeout_ms,
            proxy_url,
            require_https,
            cancel_token,
        );
        false
    }
}

/// 韧性下载底层流式原语（支持独立四段超时、Range 续传、句柄级取消与头/块回调）。
pub fn execute_resilient_get_stream<H, C>(
    cfg: &ResilientAttemptConfig<'_>,
    cancel_token: Option<&Arc<DownloadCancelToken>>,
    on_headers: H,
    on_chunk: C,
) -> Result<ResilientResponseHeaders, String>
where
    H: FnMut(&ResilientResponseHeaders) -> Result<bool, String>,
    C: FnMut(&[u8]) -> Result<(), String>,
{
    #[cfg(windows)]
    {
        winhttp_dyn::execute_resilient_get_stream(cfg, cancel_token, on_headers, on_chunk)
    }
    #[cfg(not(windows))]
    {
        let _ = (cfg, cancel_token, on_headers, on_chunk);
        Err("WinHTTP download is only supported on Windows".to_string())
    }
}

/// 发起带完整选项的同步 HTTP/HTTPS 请求并采集全部 `Set-Cookie` 与响应元信息。
pub fn http_request_with_options(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    options: &HttpRequestOptions,
) -> Result<HttpFullResponse, String> {
    #[cfg(windows)]
    {
        let cap = options
            .max_response_bytes
            .clamp(1024, MAX_HTTP_MEMORY_BODY_BYTES);
        let mut out = Vec::new();
        let meta = winhttp_dyn::execute_request_streaming(
            method,
            url,
            headers,
            body,
            options,
            |_status, _ct, chunk| {
                if out.len().saturating_add(chunk.len()) > cap {
                    return Err(format!("HTTP response exceeds {cap} bytes"));
                }
                out.extend_from_slice(chunk);
                Ok(())
            },
        )?;
        Ok(HttpFullResponse {
            status_code: meta.status_code,
            body: out,
            set_cookies: meta.set_cookies,
            content_type: meta.content_type,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (method, url, headers, body, options);
        Err("WinHTTP client is only supported on Windows".to_string())
    }
}

/// 流式 POST SSE/NDJSON 逐行回调请求（`2xx` 逐行回调 `on_line`；非 `2xx` 采集错误响应体至 `HttpSseOutcome`）。
pub fn http_post_sse_stream<F>(
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    options: &HttpRequestOptions,
    mut on_line: F,
) -> Result<HttpSseOutcome, String>
where
    F: FnMut(&str) -> Result<(), String>,
{
    #[cfg(windows)]
    {
        let cap = options
            .max_response_bytes
            .clamp(1024, MAX_HTTP_MEMORY_BODY_BYTES);
        let mut line_buf: Vec<u8> = Vec::new();
        let mut err_buf: Vec<u8> = Vec::new();
        let mut total_seen = 0usize;

        let meta = winhttp_dyn::execute_request_streaming(
            "POST",
            url,
            headers,
            Some(body),
            options,
            |status, _ct, chunk| {
                total_seen = total_seen.saturating_add(chunk.len());
                if total_seen > cap {
                    return Err(format!("HTTP stream exceeds {cap} bytes"));
                }
                if !(200..300).contains(&status) {
                    if err_buf.len() < 64 * 1024 {
                        let take = (64 * 1024 - err_buf.len()).min(chunk.len());
                        err_buf.extend_from_slice(&chunk[..take]);
                    }
                    return Ok(());
                }
                line_buf.extend_from_slice(chunk);
                while let Some(nl_pos) = line_buf.iter().position(|&b| b == b'\n') {
                    let raw_line = String::from_utf8_lossy(&line_buf[..nl_pos])
                        .trim_end_matches('\r')
                        .to_string();
                    line_buf.drain(..=nl_pos);
                    on_line(&raw_line)?;
                }
                Ok(())
            },
        )?;

        if (200..300).contains(&meta.status_code) && !line_buf.is_empty() {
            let tail = String::from_utf8_lossy(&line_buf)
                .trim_end_matches('\r')
                .to_string();
            on_line(&tail)?;
        }

        let error_body = if !(200..300).contains(&meta.status_code) {
            Some(String::from_utf8_lossy(&err_buf).into_owned())
        } else {
            None
        };

        Ok(HttpSseOutcome {
            status_code: meta.status_code,
            content_type: meta.content_type,
            error_body,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (url, headers, body, options, &mut on_line);
        Err("WinHTTP SSE stream is only supported on Windows".to_string())
    }
}

/// 发起同步 HTTP/HTTPS 请求并读取完整响应体（上限 `max_response_bytes`）。
pub fn http_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout_ms: i32,
    max_response_bytes: usize,
) -> Result<HttpResponse, String> {
    let full = http_request_with_options(
        method,
        url,
        headers,
        body,
        &HttpRequestOptions {
            timeout_ms,
            max_response_bytes,
            ..Default::default()
        },
    )?;
    Ok(HttpResponse {
        status_code: full.status_code,
        body: full.body,
    })
}

/// 流式下载 HTTP/HTTPS 资源至临时 `.part` 文件并在 HTTP 2xx 时原子落盘至 `dest_path`（支持实时取消与字节进度回调）。
#[allow(clippy::too_many_arguments)]
pub fn download_to_file_with_progress<F>(
    url: &str,
    dest_path: &Path,
    timeout_ms: i32,
    max_bytes: u64,
    user_agent: Option<&str>,
    proxy_url: Option<String>,
    cancel_flag: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<(u64, u16), String>
where
    F: FnMut(u64, Option<u64>),
{
    #[cfg(windows)]
    {
        if cancel_flag.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err("cancelled".to_string());
        }
        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create download parent dir failed: {e}"))?;
        }
        let part_path = dest_path.with_extension(format!(
            "{}.part",
            dest_path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("tmp")
        ));
        let mut file = File::create(&part_path)
            .map_err(|e| format!("create part file '{}' failed: {e}", part_path.display()))?;
        let mut written = 0u64;
        let cap = max_bytes.min(MAX_DOWNLOAD_FILE_BYTES);
        let opts = HttpRequestOptions {
            timeout_ms,
            user_agent: user_agent.map(str::to_string),
            proxy_url,
            ..Default::default()
        };

        let meta_res = winhttp_dyn::execute_request_streaming_with_cancel(
            "GET",
            url,
            &[],
            None,
            &opts,
            cancel_flag,
            |status, ct, content_len, chunk| {
                if !(200..300).contains(&status) {
                    return Ok(());
                }
                if is_html_content_type(ct) {
                    return Err(format!("rejected text/html response downloading {url}"));
                }
                written = written.saturating_add(chunk.len() as u64);
                if written > cap {
                    return Err(format!("download exceeds limit {cap} bytes"));
                }
                file.write_all(chunk)
                    .map_err(|e| format!("write part file failed: {e}"))?;
                on_progress(written, content_len);
                Ok(())
            },
        );

        drop(file);
        let meta = match meta_res {
            Ok(m) => m,
            Err(e) => {
                let _ = std::fs::remove_file(&part_path);
                return Err(e);
            }
        };
        let status = meta.status_code;

        if !(200..300).contains(&status) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("HTTP {status} downloading {url}"));
        }
        if is_html_content_type(&meta.content_type) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("rejected text/html response downloading {url}"));
        }
        if let Some(expected_len) = meta.content_length
            && expected_len > 0
            && written != expected_len
        {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!(
                "truncated download: got {written} bytes, expected {expected_len} bytes"
            ));
        }

        let _ = std::fs::remove_file(dest_path);
        std::fs::rename(&part_path, dest_path)
            .map_err(|e| format!("rename downloaded file failed: {e}"))?;
        Ok((written, status))
    }
    #[cfg(not(windows))]
    {
        let _ = (
            url,
            dest_path,
            timeout_ms,
            max_bytes,
            user_agent,
            proxy_url,
            cancel_flag,
            &mut on_progress,
        );
        Err("WinHTTP download is only supported on Windows".to_string())
    }
}

/// 流式下载 HTTP/HTTPS 资源至临时 `.part` 文件并在 HTTP 2xx 时原子落盘至 `dest_path`。
pub fn download_to_file(
    url: &str,
    dest_path: &Path,
    timeout_ms: i32,
    max_bytes: u64,
) -> Result<(u64, u16), String> {
    download_to_file_with_progress(url, dest_path, timeout_ms, max_bytes, None, None, None, |_, _| {})
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn winhttp_client_requests_and_downloads_against_real_loopback_server() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let srv = thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf);
                let (status, body) = if idx == 0 {
                    ("200 OK", b"{\"ok\":true,\"model\":\"vlm-test\"}".as_slice())
                } else {
                    ("200 OK", b"BINARY_MODEL_PAYLOAD_0123456789".as_slice())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });

        let api_url = format!("http://{addr}/v1/models");
        let resp = http_request("GET", &api_url, &[("Accept", "application/json")], None, 5000, 65536)
            .expect("http_request");
        assert_eq!(resp.status_code, 200);
        assert!(String::from_utf8_lossy(&resp.body).contains("vlm-test"));

        let tmp = std::env::temp_dir().join(format!("t3k_http_dl_{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let dl_url = format!("http://{addr}/model.onnx");
        let (bytes, code) = download_to_file(&dl_url, &tmp, 5000, 1024 * 1024).expect("download");
        assert_eq!(code, 200);
        assert_eq!(bytes, b"BINARY_MODEL_PAYLOAD_0123456789".len() as u64);
        assert_eq!(std::fs::read(&tmp).unwrap(), b"BINARY_MODEL_PAYLOAD_0123456789");
        let _ = std::fs::remove_file(&tmp);

        srv.join().unwrap();
    }

    #[test]
    fn winhttp_multi_set_cookie_and_sse_streaming_work_against_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let srv = thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut req_buf = Vec::new();
                let mut tmp = [0u8; 2048];
                let mut expected_total = None;
                while let Ok(n) = stream.read(&mut tmp) {
                    if n == 0 {
                        break;
                    }
                    req_buf.extend_from_slice(&tmp[..n]);
                    if expected_total.is_none()
                        && let Some(hdr_end) = String::from_utf8_lossy(&req_buf).find("\r\n\r\n")
                    {
                        let hdr = String::from_utf8_lossy(&req_buf[..hdr_end]);
                        let cl = hdr
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.trim().eq_ignore_ascii_case("Content-Length") {
                                    v.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        expected_total = Some(hdr_end + 4 + cl);
                    }
                    if let Some(total) = expected_total
                        && req_buf.len() >= total
                    {
                        break;
                    }
                }
                if idx == 0 {
                    let body = b"OK_COOKIES";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nSet-Cookie: MUID=abc123; Path=/\r\nSet-Cookie: SRCHUID=V=2&GUID=999; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                    stream.write_all(body).unwrap();
                } else {
                    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Rust\"}}]}\n\ndata: [DONE]\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                    stream.write_all(body.as_bytes()).unwrap();
                }
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });

        let cookie_url = format!("http://{addr}/translator");
        let full = http_request_with_options(
            "GET",
            &cookie_url,
            &[],
            None,
            &HttpRequestOptions {
                timeout_ms: 5_000,
                user_agent: Some("Tools3000-Test/1.0".to_string()),
                ..Default::default()
            },
        )
        .expect("cookie request");
        assert_eq!(full.status_code, 200);
        assert_eq!(full.set_cookies.len(), 2);
        assert!(full.set_cookies.iter().any(|c| c.starts_with("MUID=abc123")));
        assert!(full.set_cookies.iter().any(|c| c.starts_with("SRCHUID=")));
        assert_eq!(full.content_type, "text/plain");

        let sse_url = format!("http://{addr}/v1/chat/completions");
        let mut lines = Vec::new();
        let sse = http_post_sse_stream(
            &sse_url,
            &[("Content-Type", "application/json")],
            b"{\"stream\":true}",
            &HttpRequestOptions::default(),
            |line| {
                if !line.is_empty() {
                    lines.push(line.to_string());
                }
                Ok(())
            },
        )
        .expect("sse stream");
        assert_eq!(sse.status_code, 200);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].contains("[DONE]"));

        srv.join().unwrap();
    }
}
