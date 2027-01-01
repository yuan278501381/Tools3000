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

/// 综合宿主状态、目标状态与可选签名者 SHA-256 指纹裁决 Authenticode 单调等级（纯函数，便于单测）。
pub(crate) fn classify_authenticode_pair(
    host_status: u32,
    host_signer_sha256: Option<&str>,
    target_status: u32,
    target_signer_sha256: Option<&str>,
) -> AuthenticodePolicyInspection {
    let mut out = AuthenticodePolicyInspection {
        host_status,
        target_status,
        host_thumb_prefix: host_signer_sha256.map(thumb_prefix_8).unwrap_or_default(),
        target_thumb_prefix: target_signer_sha256.map(thumb_prefix_8).unwrap_or_default(),
        ..Default::default()
    };

    out.host_tier = if host_status == ERROR_SUCCESS_U32 {
        HostAuthenticodeTier::PublicCaTrusted
    } else if is_untrusted_root_only_status(host_status)
        && host_signer_sha256.is_some_and(|s| s.len() == 64)
    {
        HostAuthenticodeTier::SelfSigned
    } else {
        HostAuthenticodeTier::Unsigned
    };

    if target_status == ERROR_SUCCESS_U32 {
        out.target_state = TargetAuthenticodeState::PublicCaTrusted;
        out.reason = "trusted_ca".to_string();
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
    let Some(target_fp) = target_signer_sha256.filter(|s| s.len() == 64) else {
        out.target_state = TargetAuthenticodeState::TamperedOrInvalid;
        out.reason = "target_signature_invalid".to_string();
        return out;
    };

    if out.host_tier == HostAuthenticodeTier::SelfSigned
        && let Some(host_fp) = host_signer_sha256
        && constant_time_ascii_eq(target_fp, host_fp)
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
    type CertFreeCertificateContextFn = unsafe extern "system" fn(*const c_void) -> i32;
    type CertCloseStoreFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
    type CryptMsgCloseFn = unsafe extern "system" fn(*mut c_void) -> i32;

    const WTD_UI_NONE: u32 = 2;
    const WTD_REVOKE_NONE: u32 = 0;
    const WTD_CHOICE_FILE: u32 = 1;
    const WTD_STATEACTION_VERIFY: u32 = 1;
    const WTD_STATEACTION_CLOSE: u32 = 2;
    const WTD_REVOCATION_CHECK_NONE: u32 = 0x0000_0010;
    const WTD_CACHE_ONLY_URL_RETRIEVAL: u32 = 0x0000_1000;

    const CERT_QUERY_OBJECT_FILE: u32 = 1;
    const CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED: u32 = 1 << 10;
    const CERT_QUERY_FORMAT_FLAG_BINARY: u32 = 1 << 1;
    const CMSG_SIGNER_INFO_PARAM: u32 = 6;
    const X509_ASN_ENCODING: u32 = 0x0000_0001;
    const PKCS_7_ASN_ENCODING: u32 = 0x0001_0000;
    const CERT_FIND_SUBJECT_CERT: u32 = 0x000B_0000;
    const CERT_SHA256_HASH_PROP_ID: u32 = 107;

    #[repr(C)]
    struct CryptoApiBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[repr(C)]
    struct CmsgSignerInfoPrefix {
        dw_version: u32,
        issuer: CryptoApiBlob,
        serial_number: CryptoApiBlob,
    }

    #[repr(C)]
    struct CertInfoMinimal {
        dw_version: u32,
        serial_number: CryptoApiBlob,
        signature_algorithm: [usize; 3],
        issuer: CryptoApiBlob,
    }

    fn to_wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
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
        let proc = unsafe { GetProcAddress(module, PCSTR(c"WinVerifyTrust".as_ptr().cast())) };
        let Some(sym) = proc else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return TRUST_E_NOSIGNATURE_U32;
        };
        let win_verify_trust: WinVerifyTrustFn = unsafe { std::mem::transmute(sym) };

        let wide_path = to_wide_path(path);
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
            fdw_revocation_checks: WTD_REVOKE_NONE,
            dw_union_choice: WTD_CHOICE_FILE,
            p_file: &mut file_info,
            dw_state_action: WTD_STATEACTION_VERIFY,
            h_wvt_state_data: std::ptr::null_mut(),
            pwsz_url_reference: std::ptr::null(),
            // 离线缓存模式：绝不因吊销列表拉取阻塞在断网/被墙环境
            dw_prov_flags: WTD_REVOCATION_CHECK_NONE | WTD_CACHE_ONLY_URL_RETRIEVAL,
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
            let _ = FreeLibrary(module);
        }
        hr as u32
    }

    pub(super) fn extract_embedded_signer_sha256_hex(path: &Path) -> Option<String> {
        if !path.is_file() {
            return None;
        }
        let crypt32 = HSTRING::from("crypt32.dll");
        let module =
            unsafe { LoadLibraryExW(&crypt32, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
        let out = (|| -> Option<String> {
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
                if ok == 0 || h_store.is_null() || h_msg.is_null() {
                    if !h_store.is_null() {
                        let _ = cert_close_store(h_store, 0);
                    }
                    if !h_msg.is_null() {
                        let _ = crypt_msg_close(h_msg);
                    }
                    return None;
                }

                let mut signer_len = 0u32;
                let mut result = None;
                if crypt_msg_get_param(
                    h_msg,
                    CMSG_SIGNER_INFO_PARAM,
                    0,
                    std::ptr::null_mut(),
                    &mut signer_len,
                ) != 0
                    && signer_len as usize >= std::mem::size_of::<CmsgSignerInfoPrefix>()
                {
                    let mut buf = vec![0u8; signer_len as usize];
                    if crypt_msg_get_param(
                        h_msg,
                        CMSG_SIGNER_INFO_PARAM,
                        0,
                        buf.as_mut_ptr().cast(),
                        &mut signer_len,
                    ) != 0
                    {
                        let signer = &*(buf.as_ptr().cast::<CmsgSignerInfoPrefix>());
                        let mut cert_info = CertInfoMinimal {
                            dw_version: 0,
                            serial_number: CryptoApiBlob {
                                cb_data: signer.serial_number.cb_data,
                                pb_data: signer.serial_number.pb_data,
                            },
                            signature_algorithm: [0; 3],
                            issuer: CryptoApiBlob {
                                cb_data: signer.issuer.cb_data,
                                pb_data: signer.issuer.pb_data,
                            },
                        };
                        let cert_ctx = cert_find(
                            h_store,
                            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                            0,
                            CERT_FIND_SUBJECT_CERT,
                            (&raw mut cert_info).cast(),
                            std::ptr::null(),
                        );
                        if !cert_ctx.is_null() {
                            let mut hash = [0u8; 32];
                            let mut hash_len = hash.len() as u32;
                            if cert_get_prop(
                                cert_ctx,
                                CERT_SHA256_HASH_PROP_ID,
                                hash.as_mut_ptr().cast(),
                                &mut hash_len,
                            ) != 0
                                && hash_len == 32
                            {
                                let mut hex = String::with_capacity(64);
                                for b in hash {
                                    hex.push_str(&format!("{b:02x}"));
                                }
                                result = Some(hex);
                            }
                            let _ = cert_free(cert_ctx);
                        }
                    }
                }

                let _ = cert_close_store(h_store, 0);
                let _ = crypt_msg_close(h_msg);
                result
            }
        })();
        unsafe {
            let _ = FreeLibrary(module);
        }
        out
    }
}

/// 探测当前宿主可执行文件与目标 `.exe` 更新包的 Authenticode 状态（严格防降级棘轮）。
pub fn inspect_authenticode_for_update_policy(
    target_path: &Path,
    reference_host_path: Option<&Path>,
) -> AuthenticodePolicyInspection {
    #[cfg(windows)]
    {
        let host_buf = reference_host_path
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_exe().ok());
        let (host_status, host_fp) = match host_buf.as_deref() {
            Some(hp) if hp.is_file() => {
                let st = win_impl::verify_authenticode_trust_status(hp);
                let fp = if st == ERROR_SUCCESS_U32 || is_untrusted_root_only_status(st) {
                    win_impl::extract_embedded_signer_sha256_hex(hp)
                } else {
                    None
                };
                (st, fp)
            }
            _ => (TRUST_E_NOSIGNATURE_U32, None),
        };

        let target_status = win_impl::verify_authenticode_trust_status(target_path);
        let target_fp =
            if target_status == ERROR_SUCCESS_U32 || is_untrusted_root_only_status(target_status) {
                win_impl::extract_embedded_signer_sha256_hex(target_path)
            } else {
                None
            };

        classify_authenticode_pair(
            host_status,
            host_fp.as_deref(),
            target_status,
            target_fp.as_deref(),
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

        let pub_to_pub =
            classify_authenticode_pair(ERROR_SUCCESS_U32, Some(fp_a), ERROR_SUCCESS_U32, Some(fp_b));
        assert_eq!(pub_to_pub.host_tier, HostAuthenticodeTier::PublicCaTrusted);
        assert_eq!(
            pub_to_pub.target_state,
            TargetAuthenticodeState::PublicCaTrusted
        );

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
    }
}
