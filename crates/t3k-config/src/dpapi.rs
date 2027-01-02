//! Windows DPAPI (`dpapi:v1:<base64>`) 配置密钥/凭证静态加密封装。
//!
//! 仅用于备份密码、AI API Key、剪贴板敏感缓存等凭证字段，依托 `t3k-system::dpapi`
//! 按需加载 `crypt32.dll` 执行当前用户态加密。

use t3k_system::dpapi::{decode_base64, dpapi_protect, dpapi_unprotect, encode_base64};

use crate::constants::{DPAPI_CONFIG_ENTROPY, DPAPI_ENVELOPE_PREFIX};

/// 判断存储的字符串是否已为 DPAPI 加密信封。
#[inline]
pub fn is_dpapi_protected(stored: &str) -> bool {
    stored.trim().starts_with(DPAPI_ENVELOPE_PREFIX)
}

/// 使用 Windows DPAPI 对明文密钥加密，输出 `"dpapi:v1:<base64>"` 信封文本。
pub fn protect_secret_value(plaintext: &str) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    if is_dpapi_protected(plaintext) {
        return Ok(plaintext.trim().to_string());
    }
    let cipher = dpapi_protect(plaintext.as_bytes(), Some(DPAPI_CONFIG_ENTROPY))?;
    Ok(format!("{DPAPI_ENVELOPE_PREFIX}{}", encode_base64(&cipher)))
}

/// 解密 DPAPI 信封文本；若传入尚未加密的历史明文则原样返回以兼容平滑迁移。
pub fn unprotect_secret_value(stored: &str) -> Result<String, String> {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let Some(b64) = trimmed.strip_prefix(DPAPI_ENVELOPE_PREFIX) else {
        return Ok(stored.to_string());
    };
    let cipher = decode_base64(b64)?;
    let plain = dpapi_unprotect(&cipher, Some(DPAPI_CONFIG_ENTROPY))?;
    String::from_utf8(plain).map_err(|e| format!("DPAPI decrypted secret is not valid UTF-8: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_config_secret_envelope_roundtrip_and_legacy_plaintext_compat() {
        let sample_key = concat!("sk-", "live-enterprise-key-2026");
        let protected = protect_secret_value(sample_key).expect("protect");
        assert!(is_dpapi_protected(&protected));
        assert!(!protected.contains(sample_key));

        let restored = unprotect_secret_value(&protected).expect("unprotect");
        assert_eq!(restored, sample_key);

        // 幂等保护：已加密串不二次套娃
        assert_eq!(protect_secret_value(&protected).unwrap(), protected);

        // 历史明文兼容直接透传
        assert_eq!(
            unprotect_secret_value("legacy-plain-token").unwrap(),
            "legacy-plain-token"
        );
    }
}
