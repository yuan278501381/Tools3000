//! Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) 按需延迟加载封装。
//!
//! 严守冷启动 0 额外 PE 静态导入红线：仅在实际加解密密钥字段时通过 `LoadLibraryExW("crypt32.dll")`
//! 与 `GetProcAddress` 动态解析，并配对 `LocalFree` 释放内核分配缓冲区。

use std::ffi::c_void;

/// 纯 Rust Base64 编码器（零外部依赖，专用于 DPAPI 密文信封）。
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 { chunk[1] as usize } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as usize } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3f] as char);
        out.push(TABLE[(triple >> 12) & 0x3f] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) & 0x3f] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple & 0x3f] as char
        } else {
            '='
        });
    }
    out
}

/// 纯 Rust Base64 解码器。
pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if !cleaned.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_string());
    }
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    let (chunks, _) = cleaned.as_chunks::<4>();
    for chunk in chunks {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        let v2 = if pad2 { 0 } else { b64_val(chunk[2])? };
        let v3 = if pad3 { 0 } else { b64_val(chunk[3])? };
        if pad2 && !pad3 {
            return Err("invalid base64 padding".to_string());
        }
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xff) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

fn b64_val(b: u8) -> Result<u32, String> {
    match b {
        b'A'..=b'Z' => Ok(u32::from(b - b'A')),
        b'a'..=b'z' => Ok(u32::from(b - b'a') + 26),
        b'0'..=b'9' => Ok(u32::from(b - b'0') + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(format!("invalid base64 byte: 0x{b:02x}")),
    }
}

#[cfg(windows)]
mod win_dpapi {
    use super::*;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{HLOCAL, HMODULE, LocalFree};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{PCSTR, PCWSTR};

    #[repr(C)]
    #[derive(Default)]
    struct CryptDataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    type CryptProtectDataFn = unsafe extern "system" fn(
        p_data_in: *const CryptDataBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const CryptDataBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *mut c_void,
        dw_flags: u32,
        p_data_out: *mut CryptDataBlob,
    ) -> i32;

    type CryptUnprotectDataFn = unsafe extern "system" fn(
        p_data_in: *const CryptDataBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const CryptDataBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *mut c_void,
        dw_flags: u32,
        p_data_out: *mut CryptDataBlob,
    ) -> i32;

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    struct Crypt32Api {
        _module_raw: usize,
        protect: CryptProtectDataFn,
        unprotect: CryptUnprotectDataFn,
    }

    unsafe impl Send for Crypt32Api {}
    unsafe impl Sync for Crypt32Api {}

    fn api() -> Result<&'static Crypt32Api, String> {
        static API: OnceLock<Result<Crypt32Api, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let dll: Vec<u16> = "crypt32.dll\0".encode_utf16().collect();
            let hmod: HMODULE =
                LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                    .map_err(|e| format!("LoadLibraryExW(crypt32.dll) failed: {e}"))?;
            let p_protect = GetProcAddress(hmod, PCSTR(c"CryptProtectData".as_ptr().cast()))
                .ok_or_else(|| "GetProcAddress(CryptProtectData) failed".to_string())?;
            let p_unprotect = GetProcAddress(hmod, PCSTR(c"CryptUnprotectData".as_ptr().cast()))
                .ok_or_else(|| "GetProcAddress(CryptUnprotectData) failed".to_string())?;
            Ok(Crypt32Api {
                _module_raw: hmod.0 as usize,
                protect: std::mem::transmute::<unsafe extern "system" fn() -> isize, CryptProtectDataFn>(
                    p_protect,
                ),
                unprotect: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    CryptUnprotectDataFn,
                >(p_unprotect),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    pub fn protect(plaintext: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let api = api()?;
        let in_blob = CryptDataBlob {
            cb_data: u32::try_from(plaintext.len()).map_err(|_| "plaintext too large".to_string())?,
            pb_data: plaintext.as_ptr() as *mut u8,
        };
        let entropy_blob = entropy.map(|e| CryptDataBlob {
            cb_data: e.len() as u32,
            pb_data: e.as_ptr() as *mut u8,
        });
        let entropy_ptr = entropy_blob
            .as_ref()
            .map_or(std::ptr::null(), |b| b as *const CryptDataBlob);

        let mut out_blob = CryptDataBlob::default();
        let ok = unsafe {
            (api.protect)(
                &in_blob,
                std::ptr::null(),
                entropy_ptr,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err("CryptProtectData failed".to_string());
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out_blob.pb_data.cast())));
        }
        Ok(bytes)
    }

    pub fn unprotect(ciphertext: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let api = api()?;
        let in_blob = CryptDataBlob {
            cb_data: u32::try_from(ciphertext.len())
                .map_err(|_| "ciphertext too large".to_string())?,
            pb_data: ciphertext.as_ptr() as *mut u8,
        };
        let entropy_blob = entropy.map(|e| CryptDataBlob {
            cb_data: e.len() as u32,
            pb_data: e.as_ptr() as *mut u8,
        });
        let entropy_ptr = entropy_blob
            .as_ref()
            .map_or(std::ptr::null(), |b| b as *const CryptDataBlob);

        let mut out_blob = CryptDataBlob::default();
        let ok = unsafe {
            (api.unprotect)(
                &in_blob,
                std::ptr::null_mut(),
                entropy_ptr,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err("CryptUnprotectData failed".to_string());
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out_blob.pb_data.cast())));
        }
        Ok(bytes)
    }
}

/// 使用当前 Windows 用户 DPAPI 加密字节切片。
pub fn dpapi_protect(plaintext: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        win_dpapi::protect(plaintext, entropy)
    }
    #[cfg(not(windows))]
    {
        let _ = (plaintext, entropy);
        Err("DPAPI is only supported on Windows".to_string())
    }
}

/// 使用当前 Windows 用户 DPAPI 解密字节切片。
pub fn dpapi_unprotect(ciphertext: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        win_dpapi::unprotect(ciphertext, entropy)
    }
    #[cfg(not(windows))]
    {
        let _ = (ciphertext, entropy);
        Err("DPAPI is only supported on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_and_real_windows_dpapi_roundtrip() {
        let b64 = encode_base64(b"tools3000-secret");
        assert_eq!(decode_base64(&b64).unwrap(), b"tools3000-secret");

        let plain = concat!("sk-", "test-dpapi-credential-2026").as_bytes();
        let cipher = dpapi_protect(plain, Some(b"t3k-scope")).expect("DPAPI protect");
        assert_ne!(cipher.as_slice(), plain);
        let recovered = dpapi_unprotect(&cipher, Some(b"t3k-scope")).expect("DPAPI unprotect");
        assert_eq!(recovered.as_slice(), plain);
        // 错 entropy 必须解密失败
        assert!(dpapi_unprotect(&cipher, Some(b"wrong-scope")).is_err());
    }
}
