//! 轻量级动态 WinHTTP 客户端 (`http_client.rs`)。
//!
//! 严守 P1 冷启动 0 静态导入与 0 重型 DLL 红线：
//! - 仅在实际发起按需联网请求时通过 `LoadLibraryExW("winhttp.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)`
//!   动态解析 WinHTTP 符号，冷启动零额外 PE 静态导入；
//! - 原生支持 HTTP/HTTPS、自定义请求头、超时控制与大文件分块流式 `.part` 原子下载；
//! - 同时兼容 x64 与 ARM64 Windows。

use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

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

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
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
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;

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

    pub fn execute_request_streaming<F>(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        timeout_ms: i32,
        mut on_chunk: F,
    ) -> Result<u16, String>
    where
        F: FnMut(&[u8]) -> Result<(), String>,
    {
        let api = api()?;
        let parsed = parse_http_url(url)?;
        let ua_w = to_wide_null("Tools3000/1.7 (Windows)");
        let session = unsafe {
            (api.open)(
                ua_w.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let _s_guard = HandleGuard(api, session);

        let t_ms = timeout_ms.clamp(1_000, 120_000);
        unsafe {
            let _ = (api.set_timeouts)(session, t_ms, t_ms, t_ms, t_ms);
        }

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
            return Err(format!("WinHttpSendRequest failed for {url}"));
        }

        let recv_ok = unsafe { (api.receive_response)(req, std::ptr::null_mut()) };
        if recv_ok == 0 {
            return Err(format!("WinHttpReceiveResponse failed for {url}"));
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

        let mut buf = [0u8; 64 * 1024];
        loop {
            let mut avail: u32 = 0;
            if unsafe { (api.query_data_available)(req, &mut avail) } == 0 {
                return Err("WinHttpQueryDataAvailable failed".to_string());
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
                return Err("WinHttpReadData failed".to_string());
            }
            if read_bytes == 0 {
                break;
            }
            on_chunk(&buf[..read_bytes as usize])?;
        }

        Ok(status_code as u16)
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
    #[cfg(windows)]
    {
        let cap = max_response_bytes.clamp(1024, MAX_HTTP_MEMORY_BODY_BYTES);
        let mut out = Vec::new();
        let status = winhttp_dyn::execute_request_streaming(
            method,
            url,
            headers,
            body,
            timeout_ms,
            |chunk| {
                if out.len().saturating_add(chunk.len()) > cap {
                    return Err(format!("HTTP response exceeds {cap} bytes"));
                }
                out.extend_from_slice(chunk);
                Ok(())
            },
        )?;
        Ok(HttpResponse {
            status_code: status,
            body: out,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (method, url, headers, body, timeout_ms, max_response_bytes);
        Err("WinHTTP client is only supported on Windows".to_string())
    }
}

/// 流式下载 HTTP/HTTPS 资源至临时 `.part` 文件并在 HTTP 2xx 时原子落盘至 `dest_path`。
pub fn download_to_file(
    url: &str,
    dest_path: &Path,
    timeout_ms: i32,
    max_bytes: u64,
) -> Result<(u64, u16), String> {
    #[cfg(windows)]
    {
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

        let status_res = winhttp_dyn::execute_request_streaming(
            "GET",
            url,
            &[],
            None,
            timeout_ms,
            |chunk| {
                written = written.saturating_add(chunk.len() as u64);
                if written > cap {
                    return Err(format!("download exceeds limit {cap} bytes"));
                }
                file.write_all(chunk)
                    .map_err(|e| format!("write part file failed: {e}"))?;
                Ok(())
            },
        );

        drop(file);
        let status = match status_res {
            Ok(st) => st,
            Err(e) => {
                let _ = std::fs::remove_file(&part_path);
                return Err(e);
            }
        };

        if !(200..300).contains(&status) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!("HTTP {status} downloading {url}"));
        }

        let _ = std::fs::remove_file(dest_path);
        std::fs::rename(&part_path, dest_path)
            .map_err(|e| format!("rename downloaded file failed: {e}"))?;
        Ok((written, status))
    }
    #[cfg(not(windows))]
    {
        let _ = (url, dest_path, timeout_ms, max_bytes);
        Err("WinHTTP download is only supported on Windows".to_string())
    }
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
}
