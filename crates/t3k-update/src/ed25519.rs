//! RFC 8032 纯 Rust Ed25519 清单签名严验与 SHA-256 资产校验器。
//!
//! 职责：
//! 1. 使用 `ed25519-dalek` 执行 RFC 8032 严格校验（先验 `0 <= S < L` 防签名延展性，
//!    再执行 `VerifyingKey::verify_strict` 杜绝小阶点与非规范编码）；
//! 2. 内置 `t3k-rel-2026` 官方发布公钥轮换表验证 `SHA256SUMS.txt.sig`；
//! 3. 使用 `sha2` 计算内存/文件 SHA-256 摘要并从 `SHA256SUMS.txt` 精确提取目标资产预期哈希。

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::constants::{
    ED25519_GROUP_ORDER_L_LE, ED25519_SIGNATURE_SCHEME, OFFICIAL_RELEASE_ED25519_KEYS,
    OfficialReleaseEd25519Key,
};

/// `SHA256SUMS.txt.sig` 解析结果（格式：`tools3000-ed25519-v1 <keyId> <base64-64-bytes>`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseManifestSignature {
    pub scheme: String,
    pub key_id: String,
    pub signature_bytes: [u8; 64],
}

/// 严格检查 RFC 8032 §5.1.7 标量边界：`0 <= S < L`（防止签名延展性攻击）。
pub fn is_canonical_scalar(s_le: &[u8; 32]) -> bool {
    for i in (0..32).rev() {
        if s_le[i] < ED25519_GROUP_ORDER_L_LE[i] {
            return true;
        }
        if s_le[i] > ED25519_GROUP_ORDER_L_LE[i] {
            return false;
        }
    }
    false
}

/// 验证原始 RFC 8032 Ed25519 签名（双重防线：显式 `S < L` + `verify_strict`）。
pub fn verify_ed25519_signature(
    message: &[u8],
    signature: &[u8; 64],
    public_key: &[u8; 32],
) -> bool {
    let mut s_le = [0u8; 32];
    s_le.copy_from_slice(&signature[32..64]);
    if !is_canonical_scalar(&s_le) {
        return false;
    }

    let Ok(verifying_key) = VerifyingKey::from_bytes(public_key) else {
        return false;
    };
    let sig = Signature::from_bytes(signature);
    verifying_key.verify_strict(message, &sig).is_ok()
}

/// 将 64 位十六进制公钥字符串解析为 32 字节原始公钥。
pub fn decode_hex_32(hex_str: &str) -> Option<[u8; 32]> {
    let trimmed = hex_str.trim();
    if trimmed.len() != 64 {
        return None;
    }
    let decoded = hex::decode(trimmed).ok()?;
    let bytes: [u8; 32] = decoded.try_into().ok()?;
    Some(bytes)
}

fn base64_char_value(ch: u8) -> Option<u32> {
    match ch {
        b'A'..=b'Z' => Some(u32::from(ch - b'A')),
        b'a'..=b'z' => Some(u32::from(ch - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(ch - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// 严格解码 64 字节签名 Base64（允许 88 字符带 `==` 或 86 字符无填充，且严格要求末尾填充位为 0）。
pub fn decode_base64_exact_64(b64: &str) -> Option<[u8; 64]> {
    let mut clean: Vec<u8> = b64
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() == 86 {
        clean.extend_from_slice(b"==");
    }
    if clean.len() != 88 || clean[86] != b'=' || clean[87] != b'=' {
        return None;
    }

    let mut out = [0u8; 64];
    let mut out_idx = 0usize;
    let mut i = 0usize;
    while i < 88 {
        let v0 = base64_char_value(clean[i])?;
        let v1 = base64_char_value(clean[i + 1])?;
        let pad2 = clean[i + 2] == b'=';
        let pad3 = clean[i + 3] == b'=';
        if pad2 && !pad3 {
            return None;
        }
        if (pad2 || pad3) && i != 84 {
            return None;
        }
        let v2 = if pad2 {
            0
        } else {
            base64_char_value(clean[i + 2])?
        };
        let v3 = if pad3 {
            0
        } else {
            base64_char_value(clean[i + 3])?
        };
        // 严格防非规范 Base64 尾比特非零篡改
        if pad2 && (v1 & 0x0F) != 0 {
            return None;
        }

        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        if out_idx < 64 {
            out[out_idx] = ((triple >> 16) & 0xFF) as u8;
            out_idx += 1;
        }
        if !pad2 && out_idx < 64 {
            out[out_idx] = ((triple >> 8) & 0xFF) as u8;
            out_idx += 1;
        }
        if !pad3 && out_idx < 64 {
            out[out_idx] = (triple & 0xFF) as u8;
            out_idx += 1;
        }
        i += 4;
    }

    if out_idx == 64 { Some(out) } else { None }
}

/// 解析 `SHA256SUMS.txt.sig` 文本载荷。
pub fn parse_release_manifest_signature(
    sig_file_text: &str,
) -> Result<ReleaseManifestSignature, &'static str> {
    let stripped = sig_file_text.strip_prefix('\u{feff}').unwrap_or(sig_file_text);

    let first_line = stripped
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'));

    let Some(line) = first_line else {
        return Err("ed25519_sig_empty");
    };

    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() != 3 {
        return Err("ed25519_sig_malformed");
    }
    if tokens[0] != ED25519_SIGNATURE_SCHEME {
        return Err("ed25519_scheme_unsupported");
    }
    if tokens[1].is_empty() || tokens[1].len() > 64 {
        return Err("ed25519_key_invalid");
    }
    let Some(signature_bytes) = decode_base64_exact_64(tokens[2]) else {
        return Err("ed25519_sig_decode_failed");
    };

    Ok(ReleaseManifestSignature {
        scheme: tokens[0].to_string(),
        key_id: tokens[1].to_string(),
        signature_bytes,
    })
}

/// 使用显式指定的 `(key_id, public_key_hex)` 校验清单签名（供轮换验证与单元测试复用）。
pub fn verify_release_manifest_with_key(
    manifest_bytes: &[u8],
    sig_file_text: &str,
    expected_key_id: &str,
    public_key_hex: &str,
) -> Result<(), &'static str> {
    if manifest_bytes.is_empty() {
        return Err("ed25519_manifest_empty");
    }
    let parsed = parse_release_manifest_signature(sig_file_text)?;
    if !expected_key_id.is_empty() && parsed.key_id != expected_key_id {
        return Err("ed25519_key_unknown");
    }
    let Some(pub_bytes) = decode_hex_32(public_key_hex) else {
        return Err("ed25519_pubkey_invalid");
    };
    if !verify_ed25519_signature(manifest_bytes, &parsed.signature_bytes, &pub_bytes) {
        return Err("ed25519_invalid");
    }
    Ok(())
}

/// 使用指定公钥轮换表校验 `SHA256SUMS.txt` 原始字节流与 `.sig` 文本，成功返回命中的 `key_id`。
pub fn verify_release_manifest_with_keyring(
    manifest_bytes: &[u8],
    sig_file_text: &str,
    keyring: &[OfficialReleaseEd25519Key],
) -> Result<String, &'static str> {
    if manifest_bytes.is_empty() {
        return Err("ed25519_manifest_empty");
    }
    let parsed = parse_release_manifest_signature(sig_file_text)?;
    for entry in keyring {
        if entry.key_id == parsed.key_id {
            let Some(pub_bytes) = decode_hex_32(entry.public_key_hex) else {
                return Err("ed25519_pubkey_invalid");
            };
            if verify_ed25519_signature(manifest_bytes, &parsed.signature_bytes, &pub_bytes) {
                return Ok(parsed.key_id);
            }
            return Err("ed25519_invalid");
        }
    }
    Err("ed25519_key_unknown")
}

/// 使用内置官方发布公钥轮换表 (`t3k-rel-2026`) 校验 `SHA256SUMS.txt` 与 `.sig`。
pub fn verify_official_release_manifest(
    manifest_bytes: &[u8],
    sig_file_text: &str,
) -> Result<String, &'static str> {
    verify_release_manifest_with_keyring(
        manifest_bytes,
        sig_file_text,
        OFFICIAL_RELEASE_ED25519_KEYS,
    )
}

/// 计算字节切片的 64 位小写 SHA-256 十六进制摘要。
pub fn compute_sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    hex::encode(digest)
}

/// 流式计算磁盘文件的 64 位小写 SHA-256 十六进制摘要（64 KiB 分块低内存占用）。
pub fn compute_file_sha256_hex(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 从 `SHA256SUMS.txt` 清单正文中提取指定资产文件名的 64 位小写 SHA-256。
pub fn extract_expected_sha256_for_asset(sums_body: &str, asset_name: &str) -> Option<String> {
    let target_low = asset_name.trim().to_ascii_lowercase();
    if target_low.is_empty() {
        return None;
    }

    for raw_line in sums_body.lines() {
        let line = raw_line.trim();
        if line.len() < 66 {
            continue;
        }
        let Some(sp) = line.find([' ', '\t']) else {
            continue;
        };
        if sp != 64 {
            continue;
        }
        let hash = line[..64].to_ascii_lowercase();
        if !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let mut file_token = line[sp + 1..].trim();
        if let Some(stripped) = file_token.strip_prefix('*') {
            file_token = stripped;
        }
        if let Some(idx) = file_token.rfind(['/', '\\']) {
            file_token = &file_token[idx + 1..];
        }
        if file_token.to_ascii_lowercase() == target_low {
            return Some(hash);
        }
    }
    None
}

/// 格式化单行标准 `SHA256SUMS.txt.sig` 文本（供工具与测试签发使用）。
pub fn format_release_manifest_signature(key_id: &str, signature_bytes: &[u8; 64]) -> String {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(signature_bytes);
    format!("{ED25519_SIGNATURE_SCHEME} {key_id} {b64}")
}
