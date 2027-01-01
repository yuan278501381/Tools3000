//! 更新包 Windows Authenticode 签名状态探测（纯动态加载 `wintrust.dll` / `crypt32.dll`）。
//!
//! 严格遵守 P1 冷启动 0 静态重型 DLL 红线：
//! - 仅在校验 `.exe` 更新包时通过 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` 按需解析符号；
//! - 1:1 对齐 `v1.7.25` 的 `WinUtils::inspectAuthenticodeForUpdatePolicy` 单调防降级棘轮状态分类；
//! - 同时兼容 x64 与 ARM64 Windows。

use std::path::Path;

use t3k_update::trust_policy::{HostAuthenticodeTier, TargetAuthenticodeState};

/// 宿主与目标 `.exe` 的 Authenticode 探测聚合结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthenticodePolicyInspection {
    pub host_tier: HostAuthenticodeTier,
    pub target_state: TargetAuthenticodeState,
    pub target_status: u32,
    pub host_status: u32,
    pub reason: String,
    pub target_thumb_prefix: String,
    pub host_thumb_prefix: String,
}

const ERROR_SUCCESS_U32: u32 = 0x0000_0000;
const TRUST_E_NOSIGNATURE_U32: u32 = 0x800B_0100;
const TRUST_E_SUBJECT_FORM_UNKNOWN_U32: u32 = 0x800B_0003;
const CERT_E_EXPIRED_U32: u32 = 0x800B_0101;
const CERT_E_UNTRUSTEDROOT_U32: u32 = 0x800B_0109;
const CERT_E_CHAINING_U32: u32 = 0x800B_010A;
const CERT_E_REVOKED_U32: u32 = 0x800B_010C;
const CERT_E_UNTRUSTEDTESTROOT_U32: u32 = 0x800B_0112;
const TRUST_E_EXPLICIT_DISTRUST_U32: u32 = 0x800B_0111;
const TRUST_E_BAD_DIGEST_U32: u32 = 0x8009_6010;
const CRYPT_E_NO_REVOCATION_CHECK_U32: u32 = 0x8009_2012;
const CRYPT_E_REVOCATION_OFFLINE_U32: u32 = 0x8009_2013;
const CERT_E_REVOCATION_FAILURE_U32: u32 = 0x800B_010E;

/// 官方 Tools3000 公信 CA 证书签名者指纹允许名单（64 位小写 SHA-256；可随证书轮换追加）。
const OFFICIAL_TOOLS3000_CERT_THUMBPRINTS: &[&str] = &[];

/// 嵌入 PKCS#7 签名者证书身份信息（指纹 + Subject 字段）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EmbeddedSignerIdentity {
    pub sha256_hex: String,
    pub subject_cn: Option<String>,
    pub subject_org: Option<String>,
    pub simple_name: Option<String>,
    pub subject_dn: Option<String>,
}

pub(crate) fn is_revocation_offline_or_uncached_status(status: u32) -> bool {
    matches!(
        status,
        CRYPT_E_NO_REVOCATION_CHECK_U32
            | CRYPT_E_REVOCATION_OFFLINE_U32
            | CERT_E_REVOCATION_FAILURE_U32
    )
}

pub(crate) fn is_untrusted_root_only_status(status: u32) -> bool {
    matches!(
        status,
        CERT_E_UNTRUSTEDROOT_U32 | CERT_E_CHAINING_U32 | CERT_E_UNTRUSTEDTESTROOT_U32
    )
}

pub(crate) fn describe_rejected_trust_status(prefix: &str, status: u32) -> String {
    let suffix = match status {
        TRUST_E_NOSIGNATURE_U32 | TRUST_E_SUBJECT_FORM_UNKNOWN_U32 => "no_signature",
        TRUST_E_BAD_DIGEST_U32 => "bad_digest",
        CERT_E_EXPIRED_U32 => "expired",
        CERT_E_REVOKED_U32 => "revoked",
        TRUST_E_EXPLICIT_DISTRUST_U32 => "explicit_distrust",
        _ => "signature_invalid",
    };
    format!("{prefix}{suffix}")
}

fn constant_time_ascii_eq(lhs: &str, rhs: &str) -> bool {
    let lb = lhs.as_bytes();
    let rb = rhs.as_bytes();
    if lb.is_empty() || lb.len() != rb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in lb.iter().zip(rb.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn thumb_prefix_8(hex: &str) -> String {
    hex.chars().take(8).collect()
}

fn normalize_publisher_token(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_ascii_lowercase()
}

fn is_official_publisher_token(raw: &str) -> bool {
    let norm = normalize_publisher_token(raw);
    matches!(
        norm.as_str(),
        "signpath foundation"
            | "yy1"
            | "yy1 (yuan278501381)"
            | "yuan278501381"
            | "tools3000"
            | "tools3000 foundation"
            | "tools3000 contributors"
    )
}

pub(crate) fn is_official_tools3000_publisher(identity: &EmbeddedSignerIdentity) -> bool {
    if identity.sha256_hex.len() == 64
        && OFFICIAL_TOOLS3000_CERT_THUMBPRINTS
            .iter()
            .any(|fp| constant_time_ascii_eq(&identity.sha256_hex, fp))
    {
        return true;
    }

    if identity
        .subject_cn
        .as_deref()
        .is_some_and(is_official_publisher_token)
        || identity
            .simple_name
            .as_deref()
            .is_some_and(is_official_publisher_token)
    {
        return true;
    }

    // SignPath Foundation 签发证书可能以 O="SignPath Foundation" + CN 含项目标识呈现
    if let Some(org) = identity.subject_org.as_deref()
        && is_official_publisher_token(org)
    {
        let cn_or_simple = identity
            .subject_cn
            .as_deref()
            .or(identity.simple_name.as_deref())
            .map(normalize_publisher_token)
            .unwrap_or_default();
        if cn_or_simple.is_empty()
            || is_official_publisher_token(&cn_or_simple)
            || cn_or_simple.contains("tools3000")
            || cn_or_simple.contains("yuan278501381")
        {
            return true;
        }
    }

    false
}

fn normalized_opt(opt: Option<&str>) -> Option<String> {
    opt.map(normalize_publisher_token).filter(|s| !s.is_empty())
}

pub(crate) fn public_ca_publisher_matches(
    host: Option<&EmbeddedSignerIdentity>,
    target: &EmbeddedSignerIdentity,
) -> bool {
    if target.sha256_hex.len() != 64 {
        return false;
    }
    if is_official_tools3000_publisher(target) {
        return true;
    }
    let Some(host_id) = host else {
        return false;
    };
    if host_id.sha256_hex.len() == 64
        && constant_time_ascii_eq(&host_id.sha256_hex, &target.sha256_hex)
    {
        return true;
    }

    // 同一公信发布者在证书轮换（如短期云签名证书）下 Subject DN 或 (CN, O) 保持一致
    if let (Some(hdn), Some(tdn)) = (
        normalized_opt(host_id.subject_dn.as_deref()),
        normalized_opt(target.subject_dn.as_deref()),
    ) && hdn == tdn
    {
        return true;
    }
    if let (Some(hcn), Some(tcn)) = (
        normalized_opt(host_id.subject_cn.as_deref()),
        normalized_opt(target.subject_cn.as_deref()),
    ) && hcn == tcn
    {
        let horg = normalized_opt(host_id.subject_org.as_deref());
        let torg = normalized_opt(target.subject_org.as_deref());
        if horg == torg {
            return true;
        }
    }
    false
}

/// 综合宿主状态、目标状态与签名者身份（指纹 + Subject）裁决 Authenticode 单调等级（纯函数，便于单测）。
pub(crate) fn classify_authenticode_pair_with_identity(
    host_status: u32,
    host_identity: Option<&EmbeddedSignerIdentity>,
    target_status: u32,
    target_identity: Option<&EmbeddedSignerIdentity>,
) -> AuthenticodePolicyInspection {
    let host_fp = host_identity.map(|i| i.sha256_hex.as_str()).filter(|s| !s.is_empty());
    let target_fp = target_identity.map(|i| i.sha256_hex.as_str()).filter(|s| !s.is_empty());
    let mut out = AuthenticodePolicyInspection {
        host_status,
        target_status,
        host_thumb_prefix: host_fp.map(thumb_prefix_8).unwrap_or_default(),
        target_thumb_prefix: target_fp.map(thumb_prefix_8).unwrap_or_default(),
        ..Default::default()
    };

    out.host_tier = if host_status == ERROR_SUCCESS_U32 {
        HostAuthenticodeTier::PublicCaTrusted
    } else if is_untrusted_root_only_status(host_status)
        && host_fp.is_some_and(|s| s.len() == 64)
    {
        HostAuthenticodeTier::SelfSigned
    } else {
        HostAuthenticodeTier::Unsigned
    };

    if target_status == ERROR_SUCCESS_U32 {
        let host_pub_id = (out.host_tier == HostAuthenticodeTier::PublicCaTrusted)
            .then_some(host_identity)
            .flatten();
        if let Some(t_id) = target_identity
            && public_ca_publisher_matches(host_pub_id, t_id)
        {
            out.target_state = TargetAuthenticodeState::PublicCaTrusted;
            out.reason = "trusted_ca".to_string();
        } else {
            out.target_state = TargetAuthenticodeState::TamperedOrInvalid;
            out.reason = "target_publisher_mismatch".to_string();
        }
        return out;
    }

    if matches!(
        target_status,
        TRUST_E_NOSIGNATURE_U32 | TRUST_E_SUBJECT_FORM_UNKNOWN_U32
    ) {
        out.target_state = TargetAuthenticodeState::Unsigned;
        out.reason = "target_no_signature".to_string();
        return out;
    }

    if !is_untrusted_root_only_status(target_status) {
        out.target_state = TargetAuthenticodeState::TamperedOrInvalid;
        out.reason = describe_rejected_trust_status("target_", target_status);
        return out;
    }

    // 根证书不受系统信任但摘要未被 WinVerifyTrust 判为 BAD_DIGEST：核对签名者指纹
    let Some(tfp) = target_fp.filter(|s| s.len() == 64) else {
        out.target_state = TargetAuthenticodeState::TamperedOrInvalid;
        out.reason = "target_signature_invalid".to_string();
        return out;
    };

    if out.host_tier == HostAuthenticodeTier::SelfSigned
        && let Some(hfp) = host_fp
        && constant_time_ascii_eq(tfp, hfp)
    {
        out.target_state = TargetAuthenticodeState::SelfSignedMatchedHost;
        out.reason = "matched_host_signer".to_string();
        return out;
    }

    out.target_state = TargetAuthenticodeState::SelfSignedMismatch;
    out.reason = match out.host_tier {
        HostAuthenticodeTier::PublicCaTrusted => "host_trusted_downgrade_blocked".to_string(),
        HostAuthenticodeTier::Unsigned => "host_no_signature".to_string(),
        HostAuthenticodeTier::SelfSigned => "signer_mismatch".to_string(),
    };
    out
}

/// 兼容仅传入指纹的调用方的纯函数封装。
#[cfg(test)]
pub(crate) fn classify_authenticode_pair(
    host_status: u32,
    host_signer_sha256: Option<&str>,
    target_status: u32,
    target_signer_sha256: Option<&str>,
) -> AuthenticodePolicyInspection {
    let host_id = host_signer_sha256.map(|fp| EmbeddedSignerIdentity {
        sha256_hex: fp.to_string(),
        ..Default::default()
    });
    let target_id = target_signer_sha256.map(|fp| EmbeddedSignerIdentity {
        sha256_hex: fp.to_string(),
        ..Default::default()
    });
    classify_authenticode_pair_with_identity(
        host_status,
        host_id.as_ref(),
        target_status,
        target_id.as_ref(),
    )
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{GUID, HSTRING, PCSTR};

    #[repr(C)]
    struct WinTrustFileInfo {
        cb_struct: u32,
        pcwsz_file_path: *const u16,
        h_file: *mut c_void,
        pg_known_subject: *const c_void,
    }

    #[repr(C)]
    struct WinTrustData {
        cb_struct: u32,
        p_policy_callback_data: *mut c_void,
        p_sip_client_data: *mut c_void,
        dw_ui_choice: u32,
        fdw_revocation_checks: u32,
        dw_union_choice: u32,
        p_file: *mut WinTrustFileInfo,
        dw_state_action: u32,
        h_wvt_state_data: *mut c_void,
        pwsz_url_reference: *const u16,
        dw_prov_flags: u32,
        dw_ui_context: u32,
        p_signature_settings: *mut c_void,
    }

    type WinVerifyTrustFn =
        unsafe extern "system" fn(*mut c_void, *mut GUID, *mut c_void) -> i32;

    type CryptQueryObjectFn = unsafe extern "system" fn(
        u32,
        *const c_void,
        u32,
        u32,
        u32,
        *mut u32,
        *mut u32,
        *mut u32,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut *const c_void,
    ) -> i32;
    type CryptMsgGetParamFn =
        unsafe extern "system" fn(*mut c_void, u32, u32, *mut c_void, *mut u32) -> i32;
    type CertFindCertificateInStoreFn = unsafe extern "system" fn(
        *mut c_void,
        u32,
        u32,
        u32,
        *const c_void,
        *const c_void,
    ) -> *const c_void;
    type CertGetCertificateContextPropertyFn =
        unsafe extern "system" fn(*const c_void, u32, *mut c_void, *mut u32) -> i32;
    type CertGetNameStringWFn =
        unsafe extern "system" fn(*const c_void, u32, u32, *const c_void, *mut u16, u32) -> u32;
    type CertFreeCertificateContextFn = unsafe extern "system" fn(*const c_void) -> i32;
    type CertCloseStoreFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
    type CryptMsgCloseFn = unsafe extern "system" fn(*mut c_void) -> i32;

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_REVOKE_WHOLECHAIN: u32 = 1;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_REVOCATION_CHECK_NONE: u32 = 0x0000_0010;
    const WTD_REVOCATION_CHECK_CHAIN: u32 = 0x0000_0040;
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x0000_1000;

    const CERT_QUERY_OBJECT_FILE: u32 = 1;
    const CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED: u32 = 1 << 10;
    const CERT_QUERY_FORMAT_FLAG_BINARY: u32 = 1 << 1;
    const CMSG_SIGNER_INFO_PARAM: u32 = 6;
    const X509_ASN_ENCODING: u32 = 0x0000_0001;
    const PKCS_7_ASN_ENCODING: u32 = 0x0001_0000;
    const CERT_FIND_SUBJECT_CERT: u32 = 0x000B_0000;
    const CERT_SHA256_HASH_PROP_ID: u32 = 107;
    const CERT_NAME_RDN_TYPE: u32 = 2;
    const CERT_NAME_ATTR_TYPE: u32 = 3;
    const CERT_NAME_SIMPLE_DISPLAY_TYPE: u32 = 4;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTimeRaw {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CryptoApiBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CryptBitBlob {
        cb_data: u32,
        pb_data: *mut u8,
        c_unused_bits: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CryptAlgorithmIdentifier {
        psz_obj_id: *mut u8,
        parameters: CryptoApiBlob,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CertPublicKeyInfo {
        algorithm: CryptAlgorithmIdentifier,
        public_key: CryptBitBlob,
    }

    #[repr(C)]
    struct CmsgSignerInfoPrefix {
        dw_version: u32,
        issuer: CryptoApiBlob,
        serial_number: CryptoApiBlob,
    }

    #[repr(C)]
    struct CertInfo {
        dw_version: u32,
        serial_number: CryptoApiBlob,
        signature_algorithm: CryptAlgorithmIdentifier,
        issuer: CryptoApiBlob,
        not_before: FileTimeRaw,
        not_after: FileTimeRaw,
        subject: CryptoApiBlob,
        subject_public_key_info: CertPublicKeyInfo,
        issuer_unique_id: CryptBitBlob,
        subject_unique_id: CryptBitBlob,
        c_extension: u32,
        rg_extension: *mut c_void,
    }

    fn to_wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    unsafe fn run_winverifytrust_once(
        win_verify_trust: WinVerifyTrustFn,
        wide_path: &[u16],
        fdw_revocation_checks: u32,
        dw_prov_flags: u32,
    ) -> u32 {
        let mut file_info = WinTrustFileInfo {
            cb_struct: std::mem::size_of::<WinTrustFileInfo>() as u32,
            pcwsz_file_path: wide_path.as_ptr(),
            h_file: std::ptr::null_mut(),
            pg_known_subject: std::ptr::null(),
        };
        let mut wtd = WinTrustData {
            cb_struct: std::mem::size_of::<WinTrustData>() as u32,
            p_policy_callback_data: std::ptr::null_mut(),
            p_sip_client_data: std::ptr::null_mut(),
            dw_ui_choice: WTD_UI_NONE,
            fdw_revocation_checks,
            dw_union_choice: WTD_CHOICE_FILE,
            p_file: &mut file_info,
            dw_state_action: WTD_STATEACTION_VERIFY,
            h_wvt_state_data: std::ptr::null_mut(),
            pwsz_url_reference: std::ptr::null(),
            dw_prov_flags,
            dw_ui_context: 0,
            p_signature_settings: std::ptr::null_mut(),
        };
        let mut action = GUID::from_values(
            0x00aa_c56b,
            0xcd44,
            0x11d0,
            [0x8c, 0xc2, 0x00, 0xc0, 0x4f, 0xc2, 0x95, 0xee],
        );

        let hr = unsafe {
            win_verify_trust(
                std::ptr::null_mut(),
                &mut action,
                (&raw mut wtd).cast::<c_void>(),
            )
        };
        wtd.dw_state_action = WTD_STATEACTION_CLOSE;
        unsafe {
            let _ = win_verify_trust(
                std::ptr::null_mut(),
                &mut action,
                (&raw mut wtd).cast::<c_void>(),
            );
        }
        hr as u32
    }

    pub(super) fn verify_authenticode_trust_status(path: &Path) -> u32 {
        if !path.is_file() {
            return TRUST_E_NOSIGNATURE_U32;
        }
        let wintrust = HSTRING::from("wintrust.dll");
        let Ok(module) = (unsafe { LoadLibraryExW(&wintrust, None, LOAD_LIBRARY_SEARCH_SYSTEM32) })
        else {
            return TRUST_E_NOSIGNATURE_U32;
        };
        struct LibGuard(windows::Win32::Foundation::HMODULE);
        impl Drop for LibGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = FreeLibrary(self.0);
                }
            }
        }
        let _lib_guard = LibGuard(module);

        let proc = unsafe { GetProcAddress(module, PCSTR(c"WinVerifyTrust".as_ptr().cast())) };
        let Some(sym) = proc else {
            return TRUST_E_NOSIGNATURE_U32;
        };
        let win_verify_trust: WinVerifyTrustFn = unsafe { std::mem::transmute(sym) };

        let wide_path = to_wide_path(path);
        // 首轮启用全链吊销校验（仅消费系统缓存 CRL/OCSP，绝不阻塞断网环境）：
        // - 明确吊销 `CERT_E_REVOKED` (0x800B010C) 立即硬拒绝；
        // - 未缓存/离线吊销错误 (0x80092012 / 0x80092013 / 0x800B010E) 回退无吊销复核链完整性与发布者身份。
        let status = unsafe {
            run_winverifytrust_once(
                win_verify_trust,
                &wide_path,
                WTD_REVOKE_WHOLECHAIN,
                WTD_REVOCATION_CHECK_CHAIN | WTD_CACHE_ONLY_URL_RETRIEVAL,
            )
        };
        if status == CERT_E_REVOKED_U32 {
            return CERT_E_REVOKED_U32;
        }
        if is_revocation_offline_or_uncached_status(status) {
            return unsafe {
                run_winverifytrust_once(
                    win_verify_trust,
                    &wide_path,
                    WTD_REVOKE_NONE,
                    WTD_REVOCATION_CHECK_NONE | WTD_CACHE_ONLY_URL_RETRIEVAL,
                )
            };
        }
        status
    }

    pub(super) fn extract_embedded_signer_identity(path: &Path) -> Option<EmbeddedSignerIdentity> {
        if !path.is_file() {
            return None;
        }
        let crypt32 = HSTRING::from("crypt32.dll");
        let module =
            unsafe { LoadLibraryExW(&crypt32, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
        struct LibGuard(windows::Win32::Foundation::HMODULE);
        impl Drop for LibGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = FreeLibrary(self.0);
                }
            }
        }
        let _lib_guard = LibGuard(module);

        unsafe {
            let crypt_query_object: CryptQueryObjectFn = std::mem::transmute(
                GetProcAddress(module, PCSTR(c"CryptQueryObject".as_ptr().cast()))?,
            );
            let crypt_msg_get_param: CryptMsgGetParamFn = std::mem::transmute(
                GetProcAddress(module, PCSTR(c"CryptMsgGetParam".as_ptr().cast()))?,
            );
            let cert_find: CertFindCertificateInStoreFn = std::mem::transmute(
                GetProcAddress(module, PCSTR(c"CertFindCertificateInStore".as_ptr().cast()))?,
            );
            let cert_get_prop: CertGetCertificateContextPropertyFn = std::mem::transmute(
                GetProcAddress(
                    module,
                    PCSTR(c"CertGetCertificateContextProperty".as_ptr().cast()),
                )?,
            );
            let cert_get_name_w: CertGetNameStringWFn = std::mem::transmute(
                GetProcAddress(module, PCSTR(c"CertGetNameStringW".as_ptr().cast()))?,
            );
            let cert_free: CertFreeCertificateContextFn = std::mem::transmute(
                GetProcAddress(
                    module,
                    PCSTR(c"CertFreeCertificateContext".as_ptr().cast()),
                )?,
            );
            let cert_close_store: CertCloseStoreFn = std::mem::transmute(
                GetProcAddress(module, PCSTR(c"CertCloseStore".as_ptr().cast()))?,
            );
            let crypt_msg_close: CryptMsgCloseFn = std::mem::transmute(
                GetProcAddress(module, PCSTR(c"CryptMsgClose".as_ptr().cast()))?,
            );

            let wide = to_wide_path(path);
            let mut encoding = 0u32;
            let mut content_type = 0u32;
            let mut format_type = 0u32;
            let mut h_store: *mut c_void = std::ptr::null_mut();
            let mut h_msg: *mut c_void = std::ptr::null_mut();
            let ok = crypt_query_object(
                CERT_QUERY_OBJECT_FILE,
                wide.as_ptr().cast(),
                CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
                CERT_QUERY_FORMAT_FLAG_BINARY,
                0,
                &mut encoding,
                &mut content_type,
                &mut format_type,
                &mut h_store,
                &mut h_msg,
                std::ptr::null_mut(),
            );

            struct CryptoHandles {
                store: *mut c_void,
                msg: *mut c_void,
                cert: *const c_void,
                cert_free: CertFreeCertificateContextFn,
                cert_close_store: CertCloseStoreFn,
                crypt_msg_close: CryptMsgCloseFn,
            }
            impl Drop for CryptoHandles {
                fn drop(&mut self) {
                    unsafe {
                        if !self.cert.is_null() {
                            let _ = (self.cert_free)(self.cert);
                        }
                        if !self.store.is_null() {
                            let _ = (self.cert_close_store)(self.store, 0);
                        }
                        if !self.msg.is_null() {
                            let _ = (self.crypt_msg_close)(self.msg);
                        }
                    }
                }
            }
            let mut handles = CryptoHandles {
                store: h_store,
                msg: h_msg,
                cert: std::ptr::null(),
                cert_free,
                cert_close_store,
                crypt_msg_close,
            };

            if ok == 0 || handles.store.is_null() || handles.msg.is_null() {
                return None;
            }

            let mut signer_len = 0u32;
            if crypt_msg_get_param(
                handles.msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                std::ptr::null_mut(),
                &mut signer_len,
            ) == 0
                || (signer_len as usize) < std::mem::size_of::<CmsgSignerInfoPrefix>()
            {
                return None;
            }
            let mut buf = vec![0u8; signer_len as usize];
            if crypt_msg_get_param(
                handles.msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                buf.as_mut_ptr().cast(),
                &mut signer_len,
            ) == 0
            {
                return None;
            }
            let signer = std::ptr::read_unaligned(buf.as_ptr().cast::<CmsgSignerInfoPrefix>());
            let mut cert_info: CertInfo = std::mem::zeroed();
            cert_info.serial_number = signer.serial_number;
            cert_info.issuer = signer.issuer;
            let cert_ctx = cert_find(
                handles.store,
                X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                0,
                CERT_FIND_SUBJECT_CERT,
                (&raw mut cert_info).cast(),
                std::ptr::null(),
            );
            if cert_ctx.is_null() {
                return None;
            }
            handles.cert = cert_ctx;

            let mut hash = [0u8; 32];
            let mut hash_len = hash.len() as u32;
            if cert_get_prop(
                cert_ctx,
                CERT_SHA256_HASH_PROP_ID,
                hash.as_mut_ptr().cast(),
                &mut hash_len,
            ) == 0
                || hash_len != 32
            {
                return None;
            }
            let mut sha256_hex = String::with_capacity(64);
            for b in hash {
                sha256_hex.push_str(&format!("{b:02x}"));
            }

            let read_name = |dw_type: u32, para: *const c_void| -> Option<String> {
                let mut name_buf = [0u16; 512];
                let chars = cert_get_name_w(
                    cert_ctx,
                    dw_type,
                    0,
                    para,
                    name_buf.as_mut_ptr(),
                    name_buf.len() as u32,
                );
                if chars <= 1 {
                    return None;
                }
                let len = (chars as usize - 1).min(name_buf.len());
                let s = String::from_utf16_lossy(&name_buf[..len]);
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            };

            let simple_name = read_name(CERT_NAME_SIMPLE_DISPLAY_TYPE, std::ptr::null());
            let subject_cn = read_name(CERT_NAME_ATTR_TYPE, c"2.5.4.3".as_ptr().cast());
            let subject_org = read_name(CERT_NAME_ATTR_TYPE, c"2.5.4.10".as_ptr().cast());
            let subject_dn = read_name(CERT_NAME_RDN_TYPE, std::ptr::null());

            Some(EmbeddedSignerIdentity {
                sha256_hex,
                subject_cn,
                subject_org,
                simple_name,
                subject_dn,
            })
        }
    }
}

/// 探测当前宿主可执行文件与目标 `.exe` 更新包的 Authenticode 状态（严格防降级棘轮 + 吊销/发布者校验）。
pub fn inspect_authenticode_for_update_policy(
    target_path: &Path,
    reference_host_path: Option<&Path>,
) -> AuthenticodePolicyInspection {
    #[cfg(windows)]
    {
        let host_buf = reference_host_path
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_exe().ok());
        let (host_status, host_identity) = match host_buf.as_deref() {
            Some(hp) if hp.is_file() => {
                let st = win_impl::verify_authenticode_trust_status(hp);
                let id = if st == ERROR_SUCCESS_U32 || is_untrusted_root_only_status(st) {
                    win_impl::extract_embedded_signer_identity(hp)
                } else {
                    None
                };
                (st, id)
            }
            _ => (TRUST_E_NOSIGNATURE_U32, None),
        };

        let target_status = win_impl::verify_authenticode_trust_status(target_path);
        let target_identity =
            if target_status == ERROR_SUCCESS_U32 || is_untrusted_root_only_status(target_status) {
                win_impl::extract_embedded_signer_identity(target_path)
            } else {
                None
            };

        classify_authenticode_pair_with_identity(
            host_status,
            host_identity.as_ref(),
            target_status,
            target_identity.as_ref(),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (target_path, reference_host_path);
        AuthenticodePolicyInspection {
            host_tier: HostAuthenticodeTier::Unsigned,
            target_state: TargetAuthenticodeState::Unsigned,
            reason: "target_no_signature".to_string(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_authenticode_pair_enforces_monotonic_trust_and_tamper_rejection() {
        let fp_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let fp_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

        // 1. 同一证书或同一官方发布者轮换证书 -> PublicCaTrusted
        let same_cert =
            classify_authenticode_pair(ERROR_SUCCESS_U32, Some(fp_a), ERROR_SUCCESS_U32, Some(fp_a));
        assert_eq!(same_cert.host_tier, HostAuthenticodeTier::PublicCaTrusted);
        assert_eq!(
            same_cert.target_state,
            TargetAuthenticodeState::PublicCaTrusted
        );

        let rotated_official = classify_authenticode_pair_with_identity(
            ERROR_SUCCESS_U32,
            Some(&EmbeddedSignerIdentity {
                sha256_hex: fp_a.to_string(),
                subject_cn: Some("Tools3000".to_string()),
                subject_org: Some("SignPath Foundation".to_string()),
                ..Default::default()
            }),
            ERROR_SUCCESS_U32,
            Some(&EmbeddedSignerIdentity {
                sha256_hex: fp_b.to_string(),
                subject_cn: Some("Tools3000".to_string()),
                subject_org: Some("SignPath Foundation".to_string()),
                ..Default::default()
            }),
        );
        assert_eq!(
            rotated_official.target_state,
            TargetAuthenticodeState::PublicCaTrusted
        );

        // 2. 任意第三方公信 CA 冒充（指纹与 Subject 均不匹配且非 Tools3000 官方发布者）-> 必须拒绝
        let spoof_third_party_ca = classify_authenticode_pair_with_identity(
            ERROR_SUCCESS_U32,
            Some(&EmbeddedSignerIdentity {
                sha256_hex: fp_a.to_string(),
                subject_cn: Some("Tools3000".to_string()),
                subject_org: Some("SignPath Foundation".to_string()),
                ..Default::default()
            }),
            ERROR_SUCCESS_U32,
            Some(&EmbeddedSignerIdentity {
                sha256_hex: fp_b.to_string(),
                subject_cn: Some("Unrelated Evil Publisher".to_string()),
                subject_org: Some("Evil Corp".to_string()),
                ..Default::default()
            }),
        );
        assert_eq!(
            spoof_third_party_ca.target_state,
            TargetAuthenticodeState::TamperedOrInvalid
        );
        assert_eq!(spoof_third_party_ca.reason, "target_publisher_mismatch");

        // 无签名宿主遇到非官方第三方公信 CA 同样必须拒绝
        let unsigned_host_third_party_ca = classify_authenticode_pair_with_identity(
            TRUST_E_NOSIGNATURE_U32,
            None,
            ERROR_SUCCESS_U32,
            Some(&EmbeddedSignerIdentity {
                sha256_hex: fp_b.to_string(),
                subject_cn: Some("Random Signed App".to_string()),
                subject_org: Some("Other Org".to_string()),
                ..Default::default()
            }),
        );
        assert_eq!(
            unsigned_host_third_party_ca.target_state,
            TargetAuthenticodeState::TamperedOrInvalid
        );
        assert_eq!(
            unsigned_host_third_party_ca.reason,
            "target_publisher_mismatch"
        );

        // 3. PublicCA 宿主严禁降级至自签证书
        let pub_to_self = classify_authenticode_pair(
            ERROR_SUCCESS_U32,
            Some(fp_a),
            CERT_E_UNTRUSTEDROOT_U32,
            Some(fp_a),
        );
        assert_eq!(
            pub_to_self.target_state,
            TargetAuthenticodeState::SelfSignedMismatch
        );
        assert_eq!(pub_to_self.reason, "host_trusted_downgrade_blocked");

        // 4. 自签宿主匹配同源签名者指纹
        let self_match = classify_authenticode_pair(
            CERT_E_UNTRUSTEDROOT_U32,
            Some(fp_a),
            CERT_E_UNTRUSTEDROOT_U32,
            Some(fp_a),
        );
        assert_eq!(self_match.host_tier, HostAuthenticodeTier::SelfSigned);
        assert_eq!(
            self_match.target_state,
            TargetAuthenticodeState::SelfSignedMatchedHost
        );

        // 5. 篡改与吊销状态分类（区分 CERT_E_REVOKED 与离线/未缓存 CRL 错误）
        let tampered = classify_authenticode_pair(
            TRUST_E_NOSIGNATURE_U32,
            None,
            TRUST_E_BAD_DIGEST_U32,
            None,
        );
        assert_eq!(
            tampered.target_state,
            TargetAuthenticodeState::TamperedOrInvalid
        );
        assert_eq!(tampered.reason, "target_bad_digest");

        let revoked = classify_authenticode_pair(
            TRUST_E_NOSIGNATURE_U32,
            None,
            CERT_E_REVOKED_U32,
            None,
        );
        assert_eq!(
            revoked.target_state,
            TargetAuthenticodeState::TamperedOrInvalid
        );
        assert_eq!(revoked.reason, "target_revoked");
        assert!(!is_revocation_offline_or_uncached_status(CERT_E_REVOKED_U32));
        assert!(is_revocation_offline_or_uncached_status(
            CRYPT_E_NO_REVOCATION_CHECK_U32
        ));
        assert!(is_revocation_offline_or_uncached_status(
            CRYPT_E_REVOCATION_OFFLINE_U32
        ));
        assert!(is_revocation_offline_or_uncached_status(
            CERT_E_REVOCATION_FAILURE_U32
        ));
    }

    #[cfg(windows)]
    #[test]
    fn real_winverifytrust_recognizes_unsigned_file_and_microsoft_signed_binary() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_auth_unsigned_{}.exe",
            std::process::id()
        ));
        std::fs::write(&tmp, b"MZ_FAKE_UNSIGNED_PAYLOAD").expect("write tmp");
        let insp = inspect_authenticode_for_update_policy(&tmp, Some(&tmp));
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(insp.host_tier, HostAuthenticodeTier::Unsigned);
        assert_eq!(insp.target_state, TargetAuthenticodeState::Unsigned);

        let sys_bin = Path::new(r"C:\Windows\System32\kernel32.dll");
        if sys_bin.is_file() {
            let sys_insp = inspect_authenticode_for_update_policy(sys_bin, Some(sys_bin));
            assert!(matches!(
                sys_insp.target_state,
                TargetAuthenticodeState::PublicCaTrusted | TargetAuthenticodeState::Unsigned
            ));
        }

        // 若存在微软内嵌签名的可执行文件（如 pwsh.exe），同源对照必须为 PublicCaTrusted（验证吊销检查与证书提取均正常），
        // 而以无签名宿主对照非 Tools3000 官方发布者时必须拒绝冒充（target_publisher_mismatch）。
        for cand in [
            r"C:\Program Files\PowerShell\7\pwsh.exe",
            r"C:\Program Files\Git\cmd\git.exe",
        ] {
            let p = Path::new(cand);
            if p.is_file() {
                let self_insp = inspect_authenticode_for_update_policy(p, Some(p));
                if self_insp.target_state == TargetAuthenticodeState::PublicCaTrusted {
                    std::fs::write(&tmp, b"MZ_FAKE_UNSIGNED_HOST").expect("write tmp");
                    let spoof_insp = inspect_authenticode_for_update_policy(p, Some(&tmp));
                    let _ = std::fs::remove_file(&tmp);
                    assert_eq!(
                        spoof_insp.target_state,
                        TargetAuthenticodeState::TamperedOrInvalid
                    );
                    assert_eq!(spoof_insp.reason, "target_publisher_mismatch");
                    break;
                }
            }
        }
    }
}
