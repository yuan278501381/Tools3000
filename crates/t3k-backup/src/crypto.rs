//! Windows DPAPI 凭据保护 + 纯 Rust AES-256-GCM / PBKDF2-HMAC-SHA256 零知识端到端加密信封 + AWS S3 SigV4 签名算法。

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine as _;
use hmac::{Hmac, KeyInit as HmacKeyInit, Mac};
use pbkdf2::pbkdf2_hmac_array;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::constants::{
    APP_SECRET_DPAPI_PREFIX, BACKUP_ENVELOPE_FORMAT, BACKUP_SCHEMA_VERSION, DPAPI_PREFIX,
    MAX_BACKUP_PAYLOAD_BYTES, MAX_BACKUP_WIRE_BYTES, MAX_PBKDF2_ITERATIONS, MIN_PBKDF2_ITERATIONS,
    PBKDF2_ITERATIONS,
};

type HmacSha256 = Hmac<Sha256>;

/// AWS S3 Signature Version 4 签名输入参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3SigV4Params {
    pub method: String,
    pub host: String,
    pub canonical_uri: String,
    pub canonical_query: String,
    pub region: String,
    pub service: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub payload_sha256_hex: String,
    /// `YYYYMMDDTHHMMSSZ`；为空时自动取当前 UTC 时间。
    pub amz_date_utc: String,
    pub content_type: String,
}

/// AWS S3 SigV4 生成的请求头。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3SigV4Headers {
    pub amz_date: String,
    pub payload_sha256: String,
    pub authorization: String,
    pub signed_headers: String,
}

/// 标准 Base64 编码。
pub fn base64_encode(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// 标准 Base64 解码（自动忽略空白字符）。
pub fn base64_decode(input: &str) -> Result<Vec<u8>, &'static str> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let clean: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .map_err(|_| "invalid_base64")
}

/// 计算 64 位小写 SHA-256 十六进制摘要。
pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// 计算 HMAC-SHA256 原始 32 字节摘要。
pub fn hmac_sha256_raw(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as HmacKeyInit>::new_from_slice(key)
        .expect("HMAC-SHA256 accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// 计算 HMAC-SHA256 64 位小写十六进制摘要。
pub fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    hex::encode(hmac_sha256_raw(key, data))
}

/// 使用系统 CSPRNG 填充密码学安全随机字节。
pub fn generate_random_bytes(out: &mut [u8]) -> Result<(), &'static str> {
    if out.is_empty() {
        return Err("empty_random_buffer");
    }
    getrandom::fill(out).map_err(|_| "rng_failed")
}

/// 直接由系统 CSPRNG 生成 128-bit（32 位小写十六进制）随机令牌，零中间零数组字面量。
pub fn generate_random_hex_128() -> Result<String, &'static str> {
    let hi = getrandom::u64().map_err(|_| "rng_failed")?;
    let lo = getrandom::u64().map_err(|_| "rng_failed")?;
    Ok(format!("{hi:016x}{lo:016x}"))
}

/// Windows DPAPI 当前登录用户加密（输出 `"dpapi:v1:<base64>"`）。
#[cfg(windows)]
pub fn dpapi_protect_utf8(plaintext: &str) -> Result<String, &'static str> {
    dpapi_protect_with_prefix(plaintext, DPAPI_PREFIX, "Tools3000BackupCredential")
}

/// Windows DPAPI 当前登录用户解密（严格校验 `"dpapi:v1:"` 前缀）。
#[cfg(windows)]
pub fn dpapi_unprotect_utf8(protected: &str) -> Result<String, &'static str> {
    if protected.is_empty() {
        return Ok(String::new());
    }
    let Some(b64) = protected.strip_prefix(DPAPI_PREFIX) else {
        return Err("missing_dpapi_v1_prefix");
    };
    let raw = base64_decode(b64)?;
    if raw.is_empty() {
        return Err("empty_dpapi_payload");
    }
    dpapi_unprotect_raw(&raw)
}

/// 兼容应用级 `"dpapi:<base64>"` 凭据加密（与 `t3k-translate` 字节级互通）。
#[cfg(windows)]
pub fn protect_app_secret_dpapi(plaintext: &str) -> Result<String, &'static str> {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.starts_with(APP_SECRET_DPAPI_PREFIX) {
        return Ok(trimmed.to_string());
    }
    dpapi_protect_with_prefix(trimmed, APP_SECRET_DPAPI_PREFIX, "Tools3000.TranslateKey")
}

/// 兼容应用级 `"dpapi:<base64>"` 与 `"dpapi:v1:<base64>"` 凭据解密。
#[cfg(windows)]
pub fn unprotect_app_secret_dpapi(stored: &str) -> Result<String, &'static str> {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.starts_with(DPAPI_PREFIX) {
        return dpapi_unprotect_utf8(trimmed);
    }
    let Some(b64) = trimmed.strip_prefix(APP_SECRET_DPAPI_PREFIX) else {
        return Ok(trimmed.to_string());
    };
    let raw = base64_decode(b64)?;
    if raw.is_empty() {
        return Err("empty_dpapi_payload");
    }
    dpapi_unprotect_raw(&raw)
}

#[cfg(windows)]
fn dpapi_protect_with_prefix(
    plaintext: &str,
    prefix: &str,
    description: &str,
) -> Result<String, &'static str> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    use windows::core::PCWSTR;

    if plaintext.is_empty() {
        return Ok(String::new());
    }

    let mut plain_bytes = plaintext.as_bytes().to_vec();
    let desc_wide: Vec<u16> = description.encode_utf16().chain(std::iter::once(0)).collect();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plain_bytes.len()).map_err(|_| "payload_too_large")?,
        pbData: plain_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: in_blob 指向有效的 plain_bytes 缓冲区，desc_wide 以 NUL 结尾，
    // 返回的 out_blob.pbData 由 Windows LocalAlloc 分配并在下方清零后 LocalFree 释放。
    let call_res = unsafe {
        CryptProtectData(
            &in_blob,
            PCWSTR(desc_wide.as_ptr()),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    plain_bytes.zeroize();

    if call_res.is_err() || out_blob.pbData.is_null() || out_blob.cbData == 0 {
        return Err("dpapi_protect_failed");
    }

    let encoded = unsafe {
        let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
        let enc = format!("{prefix}{}", base64_encode(slice));
        slice.zeroize();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        enc
    };
    Ok(encoded)
}

#[cfg(windows)]
fn dpapi_unprotect_raw(cipher_bytes: &[u8]) -> Result<String, &'static str> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let mut raw = cipher_bytes.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(raw.len()).map_err(|_| "payload_too_large")?,
        pbData: raw.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    // SAFETY: in_blob 指向有效的密文缓冲区；解密输出的 out_blob.pbData 在复制并清零后 LocalFree。
    let call_res = unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if call_res.is_err() || out_blob.pbData.is_null() {
        return Err("dpapi_unprotect_failed");
    }

    unsafe {
        let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
        let text = String::from_utf8(slice.to_vec()).map_err(|_| "invalid_utf8_secret");
        slice.zeroize();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        text
    }
}

/// 纯 Rust AES-256-GCM + PBKDF2-HMAC-SHA256 零知识端到端加密信封（100% 兼容 C++ `.enc.t3kpack` 契约）。
pub fn encrypt_envelope(plaintext_utf8: &str, passphrase_utf8: &str) -> Result<String, &'static str> {
    if passphrase_utf8.is_empty() {
        return Err("empty_passphrase");
    }
    if plaintext_utf8.len() > MAX_BACKUP_PAYLOAD_BYTES {
        return Err("payload_too_large");
    }

    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    generate_random_bytes(&mut salt)?;
    generate_random_bytes(&mut nonce_bytes)?;

    let key_bytes = Zeroizing::new(pbkdf2_hmac_array::<Sha256, 32>(
        passphrase_utf8.as_bytes(),
        &salt,
        PBKDF2_ITERATIONS,
    ));

    let key = Key::<Aes256Gcm>::from(*key_bytes);
    let cipher = Aes256Gcm::new(&key);
    drop(key_bytes);

    let nonce = Nonce::from(nonce_bytes);
    let combined = cipher
        .encrypt(&nonce, plaintext_utf8.as_bytes())
        .map_err(|_| "aes_encrypt_failed")?;
    if combined.len() < 16 {
        return Err("aes_encrypt_failed");
    }
    let split_at = combined.len() - 16;
    let ciphertext = &combined[..split_at];
    let tag = &combined[split_at..];

    let env = json!({
        "format": BACKUP_ENVELOPE_FORMAT,
        "schemaVersion": BACKUP_SCHEMA_VERSION,
        "encrypted": true,
        "cipher": "aes-256-gcm",
        "kdf": "pbkdf2-hmac-sha256",
        "iterations": PBKDF2_ITERATIONS,
        "salt": base64_encode(&salt),
        "nonce": base64_encode(&nonce_bytes),
        "tag": base64_encode(tag),
        "ciphertext": base64_encode(ciphertext),
    });
    serde_json::to_string(&env).map_err(|_| "envelope_serialize_failed")
}

/// 纯 Rust 解密并严格认证端到端加密信封（任何 1 字节篡改或错误口令立即失败）。
pub fn decrypt_envelope(envelope_json: &str, passphrase_utf8: &str) -> Result<String, &'static str> {
    if passphrase_utf8.is_empty() {
        return Err("passphrase_required");
    }
    if envelope_json.len() > MAX_BACKUP_WIRE_BYTES {
        return Err("payload_too_large");
    }

    let env: Value = serde_json::from_str(envelope_json).map_err(|_| "invalid_envelope_json")?;
    let Some(obj) = env.as_object() else {
        return Err("invalid_envelope_json");
    };
    if !obj
        .get("encrypted")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err("not_encrypted_envelope");
    }

    let iterations = obj
        .get("iterations")
        .and_then(Value::as_u64)
        .unwrap_or(u64::from(PBKDF2_ITERATIONS));
    if iterations < u64::from(MIN_PBKDF2_ITERATIONS)
        || iterations > u64::from(MAX_PBKDF2_ITERATIONS)
    {
        return Err("invalid_kdf_iterations");
    }

    let salt = base64_decode(obj.get("salt").and_then(Value::as_str).unwrap_or_default())
        .map_err(|_| "corrupted_envelope_fields")?;
    let nonce_vec = base64_decode(obj.get("nonce").and_then(Value::as_str).unwrap_or_default())
        .map_err(|_| "corrupted_envelope_fields")?;
    let tag_vec = base64_decode(obj.get("tag").and_then(Value::as_str).unwrap_or_default())
        .map_err(|_| "corrupted_envelope_fields")?;
    let ciphertext = base64_decode(
        obj.get("ciphertext")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
    .map_err(|_| "corrupted_envelope_fields")?;

    if salt.len() < 8 || nonce_vec.len() != 12 || tag_vec.len() != 16 {
        return Err("corrupted_envelope_fields");
    }

    let key_bytes = Zeroizing::new(pbkdf2_hmac_array::<Sha256, 32>(
        passphrase_utf8.as_bytes(),
        &salt,
        iterations as u32,
    ));
    let key = Key::<Aes256Gcm>::from(*key_bytes);
    let cipher = Aes256Gcm::new(&key);
    drop(key_bytes);

    let mut nonce_arr = [0u8; 12];
    nonce_arr.copy_from_slice(&nonce_vec);
    let nonce = Nonce::from(nonce_arr);

    let mut combined = Vec::with_capacity(ciphertext.len() + tag_vec.len());
    combined.extend_from_slice(&ciphertext);
    combined.extend_from_slice(&tag_vec);

    let mut plain = cipher
        .decrypt(&nonce, combined.as_slice())
        .map_err(|_| "decrypt_auth_failed")?;
    let text = String::from_utf8(plain.clone()).map_err(|_| "invalid_utf8_plaintext");
    plain.zeroize();
    text
}

/// 按 RFC 3986 编码 URI 路径段或查询参数（`encode_slash == false` 时保留 `/`）。
pub fn uri_encode(raw: &str, encode_slash: bool) -> String {
    const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len() + 16);
    for b in raw.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'~' | b'.');
        if unreserved || (!encode_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[((b >> 4) & 0x0F) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// 格式化当前 UTC 时间为 AWS SigV4 `YYYYMMDDTHHMMSSZ`。
pub fn current_utc_amz_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_unix_as_amz_date(secs)
}

/// 将 Unix 秒格式化为 AWS SigV4 `YYYYMMDDTHHMMSSZ`。
pub fn format_unix_as_amz_date(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// 按 AWS Signature Version 4 规范生成完整 S3 请求签名头（纯算法，零 IO）。
pub fn build_s3_sigv4_headers(params: &S3SigV4Params) -> S3SigV4Headers {
    let amz_date = if params.amz_date_utc.is_empty() {
        current_utc_amz_date()
    } else {
        params.amz_date_utc.clone()
    };
    let payload_sha256 = if params.payload_sha256_hex.is_empty() {
        sha256_hex(b"")
    } else {
        params.payload_sha256_hex.clone()
    };

    let date_stamp = if amz_date.len() >= 8 {
        &amz_date[..8]
    } else {
        "19700101"
    };
    let region = if params.region.is_empty() {
        "auto"
    } else {
        params.region.as_str()
    };
    let service = if params.service.is_empty() {
        "s3"
    } else {
        params.service.as_str()
    };

    let mut canonical_map: BTreeMap<&str, &str> = BTreeMap::new();
    canonical_map.insert("host", params.host.as_str());
    canonical_map.insert("x-amz-content-sha256", payload_sha256.as_str());
    canonical_map.insert("x-amz-date", amz_date.as_str());
    if !params.content_type.is_empty() {
        canonical_map.insert("content-type", params.content_type.as_str());
    }

    let mut canonical_headers = String::new();
    let mut signed_headers = String::new();
    for (k, v) in &canonical_map {
        canonical_headers.push_str(k);
        canonical_headers.push(':');
        canonical_headers.push_str(v);
        canonical_headers.push('\n');
        if !signed_headers.is_empty() {
            signed_headers.push(';');
        }
        signed_headers.push_str(k);
    }

    let canonical_uri = if params.canonical_uri.is_empty() {
        "/"
    } else {
        params.canonical_uri.as_str()
    };

    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        params.method,
        canonical_uri,
        params.canonical_query,
        canonical_headers,
        signed_headers,
        payload_sha256
    );

    let credential_scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_secret = format!("AWS4{}", params.secret_access_key);
    let k_date = hmac_sha256_raw(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256_raw(&k_date, region.as_bytes());
    let k_service = hmac_sha256_raw(&k_region, service.as_bytes());
    let k_signing = hmac_sha256_raw(&k_service, b"aws4_request");
    let signature = hmac_sha256_hex(&k_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        params.access_key_id
    );

    S3SigV4Headers {
        amz_date,
        payload_sha256,
        authorization,
        signed_headers,
    }
}
