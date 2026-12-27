//! 纯 Rust 16+ 翻译引擎协议编解码、签名原语、响应解析与敏感凭据脱敏器。
//!
//! 本模块不直接发起网络 I/O（传输层由 `t3k-app::translate_gateway` 经动态 `winhttp.dll` 执行），
//! 确保 100% 离线确定性单元测试、x64/ARM64 全兼容与零新增外部 crate 依赖。

use std::collections::BTreeMap;

use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use md5::{Digest as _, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::constants::{
    DEFAULT_ALI_TRANSLATE_BASE_URL, DEFAULT_AZURE_TRANSLATOR_BASE_URL, DEFAULT_BAIDU_BASE_URL, DEFAULT_GEMINI_BASE_URL, DEFAULT_GOOGLE_API_BASE_URL,
    DEFAULT_NIUTRANS_BASE_URL, DEFAULT_OLLAMA_BASE_URL, DEFAULT_TENCENT_TMT_BASE_URL,
    DEFAULT_TENCENT_TMT_REGION, DEFAULT_VOLC_TRANSLATE_BASE_URL, DEFAULT_VOLC_TRANSLATE_REGION,
    DEFAULT_YOUDAO_BASE_URL, GOOGLE_FREE_BATCH_SENTINEL, GOOGLE_FREE_BATCH_SENTINEL_CORE,
    MAX_TIMEOUT_MS, MIN_TIMEOUT_MS, PROVIDER_ALI_TRANSLATE, PROVIDER_AZURE_TRANSLATOR,
    PROVIDER_BAIDU, PROVIDER_NIUTRANS, PROVIDER_TENCENT_TMT, PROVIDER_VOLC_TRANSLATE,
    PROVIDER_YOUDAO,
};
use crate::llm_client::extract_json_payload;
use crate::policy::{canonicalize_language_code, is_loopback_http_url};
use crate::profiles::TranslationProfile;

type HmacSha256 = Hmac<Sha256>;

const TENCENT_TMT_SERVICE: &str = "tmt";
const TENCENT_TMT_VERSION: &str = "2018-03-21";
const VOLC_TRANSLATE_SERVICE: &str = "translate";
const VOLC_TRANSLATE_VERSION: &str = "2020-06-01";
const VOLC_TRANSLATE_ACTION: &str = "TranslateText";
const ALI_TRANSLATE_VERSION: &str = "2018-10-12";
const ALI_TRANSLATE_ACTION: &str = "TranslateGeneral";
const AZURE_API_VERSION: &str = "3.0";

#[inline]
fn p_err(code: &str, detail: impl Into<String>) -> (String, String) {
    (code.to_string(), detail.into())
}

fn form_headers() -> Vec<(String, String)> {
    vec![
        ("Content-Type".into(), "application/x-www-form-urlencoded; charset=utf-8".into()),
        ("Accept".into(), "application/json".into()),
    ]
}

fn json_headers() -> Vec<(String, String)> {
    vec![
        ("Content-Type".into(), "application/json; charset=utf-8".into()),
        ("Accept".into(), "application/json".into()),
    ]
}

/// 统一标准化 HTTP 请求描述（供各引擎签名构造与 WinHTTP 执行器/单元测试共享）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub timeout_ms: i32,
}

/// Edge/Bing 响应解析结果（区分成功译文与 205 Token 失效）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeParseOutcome {
    Ok {
        translations: Vec<String>,
        detected_lang: String,
    },
    TokenExpired,
    Invalid(String),
}

// ── 密码学原语（纯 Rust SHA-1 / HMAC-SHA1 + 已锁定 MD5 / SHA256 / HMAC-SHA256）──

/// 纯 Rust FIPS 180-4 SHA-1 摘要（零外部 `sha1` crate，专供阿里云 POP HMAC-SHA1 签名）。
pub fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// 纯 Rust RFC 2104 HMAC-SHA1。
pub fn hmac_sha1_bytes(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha1_digest(key);
        k_block[..20].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut o_pad = [0x5Cu8; 64];
    let mut i_pad = [0x36u8; 64];
    for i in 0..64 {
        o_pad[i] ^= k_block[i];
        i_pad[i] ^= k_block[i];
    }

    let mut inner = Vec::with_capacity(64 + data.len());
    inner.extend_from_slice(&i_pad);
    inner.extend_from_slice(data);
    let inner_hash = sha1_digest(&inner);

    let mut outer = Vec::with_capacity(64 + 20);
    outer.extend_from_slice(&o_pad);
    outer.extend_from_slice(&inner_hash);
    sha1_digest(&outer)
}

pub fn md5_hex_lower(data: &[u8]) -> String {
    let mut hasher = Md5::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn sha256_hex_lower(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn hmac_sha256_bytes(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC-SHA256 accepts any key length");
    mac.update(data);
    let bytes = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    out
}

pub fn hmac_sha256_hex_lower(key: &[u8], data: &[u8]) -> String {
    hex::encode(hmac_sha256_bytes(key, data))
}

/// 将 Unix 秒级时间戳转换为 UTC `(year, month, day, hour, minute, second)`。
pub fn unix_to_utc_components(unix_secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400) as u32;
    let hour = secs_of_day / 3_600;
    let min = (secs_of_day % 3_600) / 60;
    let sec = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d, hour, min, sec)
}

pub fn format_utc_date_iso(unix_secs: i64) -> String {
    let (y, m, d, _, _, _) = unix_to_utc_components(unix_secs);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn format_utc_basic_date(unix_secs: i64) -> String {
    let (y, m, d, _, _, _) = unix_to_utc_components(unix_secs);
    format!("{y:04}{m:02}{d:02}")
}

pub fn format_utc_basic_datetime(unix_secs: i64) -> String {
    let (y, m, d, hh, mm, ss) = unix_to_utc_components(unix_secs);
    format!("{y:04}{m:02}{d:02}T{hh:02}{mm:02}{ss:02}Z")
}

pub fn format_utc_iso_datetime(unix_secs: i64) -> String {
    let (y, m, d, hh, mm, ss) = unix_to_utc_components(unix_secs);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

// ── 凭据脱敏与安全 URL/编码工具 ────────────────────────────────────────────────

/// 剥离并脱敏异常与日志文本中的 `api_key`/`secret`/`token` 等敏感凭据（严防泄露至 UI 或磁盘日志）。
pub fn redact_sensitive_text(input: &str, extra_secrets: &[&str]) -> String {
    let mut out = input.to_string();

    // 1. 先按长度降序脱敏已知明文密钥及其 URL 编码形式
    let mut secrets: Vec<String> = extra_secrets
        .iter()
        .map(|s| s.trim())
        .filter(|s| s.len() >= 4)
        .flat_map(|s| {
            let encoded = percent_encode_utf8(s);
            if encoded != s {
                vec![s.to_string(), encoded]
            } else {
                vec![s.to_string()]
            }
        })
        .collect();
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    secrets.dedup();
    for sec in &secrets {
        if out.contains(sec.as_str()) {
            out = out.replace(sec.as_str(), "[REDACTED]");
        }
    }

    // 2. 脱敏常见查询参数（?key=... / &api_key=... / &token=... / &secret=... / &Signature=...）
    for param in [
        "key=",
        "api_key=",
        "apikey=",
        "token=",
        "access_token=",
        "secret=",
        "Signature=",
        "signature=",
        "sign=",
        "appKey=",
        "appid=",
    ] {
        out = redact_kv_segments(&out, param, &['&', ' ', '\r', '\n', '"', '\'', ')', '}']);
    }

    // 3. 脱敏常见认证头前缀
    for prefix in [
        "Bearer ",
        "DeepL-Auth-Key ",
        "x-api-key: ",
        "x-goog-api-key: ",
        "Ocp-Apim-Subscription-Key: ",
    ] {
        out = redact_kv_segments(&out, prefix, &[' ', '\r', '\n', '"', '\'', ',', ';', '}']);
    }

    // 4. 脱敏 JSON 明文键值
    for json_key in [
        "\"apiKey\":\"",
        "\"apikey\":\"",
        "\"api_key\":\"",
        "\"secret\":\"",
        "\"secretKey\":\"",
        "\"token\":\"",
    ] {
        out = redact_kv_segments(&out, json_key, &['"']);
    }

    out
}

fn redact_kv_segments(text: &str, needle: &str, terminators: &[char]) -> String {
    let lower_needle = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < text.len() {
        let lower_rest = text[cursor..].to_ascii_lowercase();
        let Some(rel_pos) = lower_rest.find(&lower_needle) else {
            out.push_str(&text[cursor..]);
            break;
        };
        let match_start = cursor + rel_pos;
        let val_start = match_start + needle.len();
        // 避免误伤如 "public_key=" 这类带下划线前缀的普通字段（当 needle 以字母开头且前接字母数字时跳过，但 JSON/Bearer 前缀直接匹配）
        let is_query_param = needle.ends_with('=');
        if is_query_param && match_start > 0 {
            let prev = text.as_bytes()[match_start - 1];
            if prev != b'?' && prev != b'&' && prev != b' ' {
                out.push_str(&text[cursor..val_start]);
                cursor = val_start;
                continue;
            }
        }
        out.push_str(&text[cursor..val_start]);
        let val_end_rel = text[val_start..]
            .find(|c| terminators.contains(&c))
            .unwrap_or(text.len() - val_start);
        if val_end_rel > 0 {
            out.push_str("[REDACTED]");
        }
        cursor = val_start + val_end_rel;
    }
    out
}

/// RFC 3986 UTF-8 百分号编码。
pub fn percent_encode_utf8(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// 解析 URL 为 `(is_https, host_lower, host_header_value, canonical_path, query)`，拒绝 userinfo 与控制字符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHttpEndpoint {
    pub is_https: bool,
    pub host_lower: String,
    pub host_header_value: String,
    pub canonical_path: String,
    pub query: String,
    pub normalized_url: String,
}

pub fn parse_safe_endpoint_url(
    raw_url: &str,
    allow_loopback_http: bool,
) -> Result<ParsedHttpEndpoint, String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7F)
    {
        return Err("invalid_endpoint_chars".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let (is_https, rest) = if let Some(r) = lower.strip_prefix("https://") {
        let orig_rest = &trimmed[8..];
        let _ = r;
        (true, orig_rest)
    } else if let Some(r) = lower.strip_prefix("http://") {
        let orig_rest = &trimmed[7..];
        let _ = r;
        (false, orig_rest)
    } else {
        return Err("unsupported_scheme".to_string());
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

    if authority.is_empty() || authority.contains('@') {
        return Err("invalid_authority_or_userinfo".to_string());
    }

    let (host_lower, port_opt) = if authority.starts_with('[') {
        let Some(end_b) = authority.find(']') else {
            return Err("malformed_ipv6_host".to_string());
        };
        let host = authority[..=end_b].to_ascii_lowercase();
        let tail = &authority[end_b + 1..];
        let port = if let Some(p_str) = tail.strip_prefix(':') {
            Some(p_str.parse::<u16>().map_err(|_| "invalid_port".to_string())?)
        } else if tail.is_empty() {
            None
        } else {
            return Err("invalid_authority_tail".to_string());
        };
        (host, port)
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let port = p_str
            .parse::<u16>()
            .map_err(|_| "invalid_port".to_string())?;
        (h.to_ascii_lowercase(), Some(port))
    } else {
        (authority.to_ascii_lowercase(), None)
    };

    if is_blocked_ssrf_host(&host_lower) {
        return Err("blocked_ssrf_host".to_string());
    }
    if !is_https && (!allow_loopback_http || !is_loopback_http_url(trimmed)) {
        return Err("https_required_for_remote_endpoint".to_string());
    }

    let default_port = if is_https { 443 } else { 80 };
    let host_header_value = match port_opt {
        Some(p) if p != default_port => format!("{host_lower}:{p}"),
        _ => host_lower.clone(),
    };

    let (canonical_path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (
            if p.is_empty() { "/".to_string() } else { p.to_string() },
            q.to_string(),
        ),
        None => (path_and_query, String::new()),
    };

    Ok(ParsedHttpEndpoint {
        is_https,
        host_lower,
        host_header_value,
        canonical_path,
        query,
        normalized_url: trimmed.to_string(),
    })
}

fn is_blocked_ssrf_host(host_lower: &str) -> bool {
    host_lower.is_empty()
        || host_lower == "0.0.0.0"
        || host_lower == "metadata.google.internal"
        || host_lower == "metadata"
        || host_lower == "169.254.169.254"
        || host_lower.starts_with("169.254.")
        || host_lower.starts_with("fe80:")
        || host_lower.starts_with("[fe80:")
}

/// 将长文本按段落/句子/空白边界切分为不超过 `max_chars` Unicode 字符的安全分块。
pub fn split_long_text_into_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let cap = max_chars.max(64);
    if text.chars().count() <= cap {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;

    for para in text.split_inclusive('\n') {
        let para_chars = para.chars().count();
        if current_chars + para_chars <= cap {
            current.push_str(para);
            current_chars += para_chars;
            continue;
        }
        if !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        if para_chars <= cap {
            current.push_str(para);
            current_chars = para_chars;
            continue;
        }
        // 单段落超过上限，按句末/空格/硬切分拆
        let mut slice_start = 0usize;
        while slice_start < para.len() {
            let mut last_break = None;
            let mut hard_end = para.len();
            for (count, (rel_idx, ch)) in para[slice_start..].char_indices().enumerate() {
                if count >= cap {
                    hard_end = slice_start + rel_idx;
                    break;
                }
                if matches!(ch, '.' | '!' | '?' | '。' | '！' | '？' | ';' | '；' | ' ' | '\t')
                    && count >= cap / 2
                {
                    last_break = Some(slice_start + rel_idx + ch.len_utf8());
                }
            }
            let cut = if hard_end == para.len() {
                para.len()
            } else {
                last_break.unwrap_or(hard_end)
            };
            chunks.push(para[slice_start..cut].to_string());
            slice_start = cut;
        }
    }

    if !current.is_empty() {
        chunks.push(current);
    }
    if chunks.is_empty() {
        chunks.push(text.to_string());
    }
    chunks
}

// ── 16 语种统一映射表 ────────────────────────────────────────────────────────

pub fn to_edge_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" | "auto" => "zh-Hans".to_string(),
        "zh-TW" => "zh-Hant".to_string(),
        "pt-BR" => "pt".to_string(),
        other => other.to_string(),
    }
}

pub fn to_google_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "pt-BR" => "pt".to_string(),
        "auto" => "zh-CN".to_string(),
        other => other.to_string(),
    }
}

pub fn to_deepl_target_lang_code(canonical_lang: &str) -> &'static str {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "ZH-HANS",
        "zh-TW" => "ZH-HANT",
        "en" => "EN-US",
        "ja" => "JA",
        "ko" => "KO",
        "ru" => "RU",
        "pt-BR" => "PT-BR",
        "es" => "ES",
        "fr" => "FR",
        "de" => "DE",
        "pl" => "PL",
        "tr" => "TR",
        "vi" => "VI",
        "it" => "IT",
        "id" => "ID",
        "ar" => "AR",
        _ => "ZH-HANS",
    }
}

pub fn to_deepl_source_lang_code(canonical_lang: &str) -> &'static str {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" | "zh-TW" => "ZH",
        "en" => "EN",
        "ja" => "JA",
        "ko" => "KO",
        "ru" => "RU",
        "pt-BR" => "PT",
        "es" => "ES",
        "fr" => "FR",
        "de" => "DE",
        "pl" => "PL",
        "tr" => "TR",
        "vi" => "VI",
        "it" => "IT",
        "id" => "ID",
        "ar" => "AR",
        _ => "",
    }
}

pub fn to_niutrans_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh".to_string(),
        "zh-TW" => "cht".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_baidu_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh".to_string(),
        "zh-TW" => "cht".to_string(),
        "ja" => "jp".to_string(),
        "ko" => "kor".to_string(),
        "fr" => "fra".to_string(),
        "es" => "spa".to_string(),
        "vi" => "vie".to_string(),
        "ar" => "ara".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_youdao_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh-CHS".to_string(),
        "zh-TW" => "zh-CHT".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_tencent_tmt_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh".to_string(),
        "zh-TW" => "zh-TW".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_volc_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh".to_string(),
        "zh-TW" => "zh-Hant".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_ali_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh".to_string(),
        "zh-TW" => "zh-tw".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_azure_lang_code(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "zh-Hans".to_string(),
        "zh-TW" => "zh-Hant".to_string(),
        "pt-BR" => "pt".to_string(),
        "auto" => "auto".to_string(),
        other => other.to_string(),
    }
}

pub fn to_human_language_name(canonical_lang: &str) -> String {
    match canonicalize_language_code(canonical_lang).as_str() {
        "zh-CN" => "Simplified Chinese".to_string(),
        "zh-TW" => "Traditional Chinese".to_string(),
        "en" => "English".to_string(),
        "ja" => "Japanese".to_string(),
        "ko" => "Korean".to_string(),
        "ru" => "Russian".to_string(),
        "pt-BR" => "Brazilian Portuguese".to_string(),
        "es" => "Spanish".to_string(),
        "fr" => "French".to_string(),
        "de" => "German".to_string(),
        "pl" => "Polish".to_string(),
        "tr" => "Turkish".to_string(),
        "vi" => "Vietnamese".to_string(),
        "it" => "Italian".to_string(),
        "id" => "Indonesian".to_string(),
        "ar" => "Arabic".to_string(),
        other => other.to_string(),
    }
}

// ── 1. Edge/Bing Free ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BingTranslatorCreds {
    pub ig: String,
    pub iid: String,
    pub key: String,
    pub token: String,
}

/// 从 Bing/Edge 翻译页 HTML 提取 `IG`、`IID`、`key`、`token`。
pub fn parse_bing_translator_credentials(html_body: &str) -> Option<BingTranslatorCreds> {
    let ig_pos = html_body.find("IG:\"")?;
    let ig_start = ig_pos + 4;
    let ig_end = html_body[ig_start..].find('"')? + ig_start;
    let ig = html_body[ig_start..ig_end].trim();
    if ig.is_empty() || ig.len() > 64 {
        return None;
    }

    let iid = if let Some(iid_pos) = html_body.find("data-iid=\"") {
        let s = iid_pos + 10;
        if let Some(e_rel) = html_body[s..].find('"')
            && e_rel > 0
            && e_rel <= 64
        {
            html_body[s..s + e_rel].to_string()
        } else {
            "translator.5023".to_string()
        }
    } else {
        "translator.5023".to_string()
    };

    let helper_pos = html_body.find("params_AbusePreventionHelper")?;
    let lb_rel = html_body[helper_pos..].find('[')?;
    let lb = helper_pos + lb_rel;
    let comma_rel = html_body[lb + 1..].find(',')?;
    let comma = lb + 1 + comma_rel;
    let key = html_body[lb + 1..comma].trim();
    if key.is_empty() || key.len() > 32 || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let q1_rel = html_body[comma + 1..].find('"')?;
    let q1 = comma + 1 + q1_rel;
    let q2_rel = html_body[q1 + 1..].find('"')?;
    if q2_rel == 0 || q2_rel > 256 {
        return None;
    }
    let token = &html_body[q1 + 1..q1 + 1 + q2_rel];

    Some(BingTranslatorCreds {
        ig: ig.to_string(),
        iid,
        key: key.to_string(),
        token: token.to_string(),
    })
}

/// 合并既有 `Cookie` 请求头与多条响应 `Set-Cookie` 头（去重同名 Cookie）。
pub fn merge_cookie_header(existing_cookie_header: &str, set_cookies: &[String]) -> String {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut upsert = |kv_raw: &str| {
        let kv = kv_raw.trim();
        let Some((k, v)) = kv.split_once('=') else {
            return;
        };
        let name = k.trim();
        let val = v.trim();
        if name.is_empty() {
            return;
        }
        if let Some(existing) = pairs.iter_mut().find(|(n, _)| n == name) {
            existing.1 = val.to_string();
        } else {
            pairs.push((name.to_string(), val.to_string()));
        }
    };

    for seg in existing_cookie_header.split(';') {
        upsert(seg);
    }
    for cookie_line in set_cookies {
        let first_part = cookie_line.split(';').next().unwrap_or(cookie_line);
        upsert(first_part);
    }

    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// 构造 Edge/Bing `ttranslatev3` POST 请求（支持自定义 `base_origin` 供本地 loopback mock 测试）。
#[allow(clippy::too_many_arguments)]
pub fn build_edge_translate_request(
    base_origin_or_host: &str,
    creds: &BingTranslatorCreds,
    req_seq: u32,
    cookie_header: &str,
    text: &str,
    source_lang: &str,
    target_lang: &str,
    timeout_ms: i32,
) -> ProviderHttpRequest {
    let origin = if base_origin_or_host.starts_with("http://")
        || base_origin_or_host.starts_with("https://")
    {
        base_origin_or_host.trim_end_matches('/').to_string()
    } else {
        format!("https://{}", base_origin_or_host.trim_end_matches('/'))
    };
    let from_lang = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto-detect".to_string()
    } else {
        to_edge_lang_code(source_lang)
    };
    let to_lang = to_edge_lang_code(target_lang);

    let url = format!(
        "{origin}/ttranslatev3?isVertical=1&IG={}&IID={}.{}",
        percent_encode_utf8(&creds.ig),
        percent_encode_utf8(&creds.iid),
        req_seq.max(1)
    );
    let body = format!(
        "fromLang={}&to={}&text={}&token={}&key={}",
        percent_encode_utf8(&from_lang),
        percent_encode_utf8(&to_lang),
        percent_encode_utf8(text),
        percent_encode_utf8(&creds.token),
        percent_encode_utf8(&creds.key)
    );

    let mut headers = vec![
        (
            "Content-Type".to_string(),
            "application/x-www-form-urlencoded; charset=utf-8".to_string(),
        ),
        ("Accept".to_string(), "*/*".to_string()),
        ("Referer".to_string(), format!("{origin}/translator")),
        ("Origin".to_string(), origin),
    ];
    if !cookie_header.trim().is_empty() {
        headers.push(("Cookie".to_string(), cookie_header.trim().to_string()));
    }

    ProviderHttpRequest {
        method: "POST".to_string(),
        url,
        headers,
        body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    }
}

pub fn parse_edge_translate_response(body: &str, expected_count: usize) -> EdgeParseOutcome {
    let Ok(doc) = serde_json::from_str::<Value>(body) else {
        return EdgeParseOutcome::Invalid("edge_invalid_json".to_string());
    };
    if let Some(obj) = doc.as_object() {
        if obj.get("statusCode").and_then(Value::as_i64) == Some(205) {
            return EdgeParseOutcome::TokenExpired;
        }
        return EdgeParseOutcome::Invalid("edge_unexpected_object".to_string());
    }
    let Some(arr) = doc.as_array() else {
        return EdgeParseOutcome::Invalid("edge_invalid_root".to_string());
    };
    if arr.len() != expected_count {
        return EdgeParseOutcome::Invalid("edge_count_mismatch".to_string());
    }
    let mut translations = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for entry in arr {
        if detected.is_empty()
            && let Some(lang) = entry
                .pointer("/detectedLanguage/language")
                .and_then(Value::as_str)
        {
            detected = canonicalize_language_code(lang);
        }
        let Some(text) = entry
            .pointer("/translations/0/text")
            .and_then(Value::as_str)
        else {
            return EdgeParseOutcome::Invalid("edge_missing_text".to_string());
        };
        translations.push(text.to_string());
    }
    EdgeParseOutcome::Ok {
        translations,
        detected_lang: detected,
    }
}

// ── 2. Google Free (gtx) & 3. Google Cloud Translation API v2 ────────────────

pub fn build_google_free_request(
    base_url_override: Option<&str>,
    text: &str,
    source_lang: &str,
    target_lang: &str,
    timeout_ms: i32,
) -> ProviderHttpRequest {
    let sl = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_google_lang_code(source_lang)
    };
    let tl = to_google_lang_code(target_lang);
    let base = base_url_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/'))
        .unwrap_or("https://translate.googleapis.com/translate_a/single");

    let url = format!(
        "{base}?client=gtx&sl={}&tl={}&dt=t&q={}",
        percent_encode_utf8(&sl),
        percent_encode_utf8(&tl),
        percent_encode_utf8(text)
    );
    ProviderHttpRequest {
        method: "GET".to_string(),
        url,
        headers: vec![("Accept".to_string(), "application/json".to_string())],
        body: String::new(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    }
}

/// 切分 Google Free `[[T3K_SEG_91827]]` 哨兵分段输出（兼容翻译引擎附带额外空格/全角括号）。
pub fn split_google_sentinel_parts(merged: &str) -> Vec<String> {
    if !merged.contains(GOOGLE_FREE_BATCH_SENTINEL_CORE) {
        return vec![merged.to_string()];
    }
    let mut parts = Vec::new();
    let mut rest = merged;
    while let Some(core_pos) = rest.find(GOOGLE_FREE_BATCH_SENTINEL_CORE) {
        let mut left_cut = core_pos;
        let bytes = rest.as_bytes();
        while left_cut > 0 && matches!(bytes[left_cut - 1], b'[' | b' ' | b'\r' | b'\n') {
            left_cut -= 1;
        }
        parts.push(rest[..left_cut].trim().to_string());

        let mut right_start = core_pos + GOOGLE_FREE_BATCH_SENTINEL_CORE.len();
        while right_start < bytes.len() && matches!(bytes[right_start], b']' | b' ' | b'\r' | b'\n')
        {
            right_start += 1;
        }
        rest = &rest[right_start..];
    }
    parts.push(rest.trim().to_string());
    parts
}

pub fn join_google_sentinel_segments(segments: &[&str]) -> String {
    segments.join(GOOGLE_FREE_BATCH_SENTINEL)
}

pub fn parse_google_translate_response(body: &str) -> Result<(String, String), String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "google_invalid_json".to_string())?;
    let Some(outer) = doc.as_array() else {
        return Err("google_invalid_root".to_string());
    };
    let Some(segs) = outer.first().and_then(Value::as_array) else {
        return Err("google_missing_segments".to_string());
    };
    let mut merged = String::new();
    for seg in segs {
        if let Some(piece) = seg.as_array().and_then(|a| a.first()).and_then(Value::as_str) {
            merged.push_str(piece);
        }
    }
    if merged.is_empty() {
        return Err("google_empty_translation".to_string());
    }
    let detected = outer
        .get(2)
        .and_then(Value::as_str)
        .map(canonicalize_language_code)
        .unwrap_or_default();
    Ok((merged, detected))
}

pub fn build_google_api_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let api_key = profile.api_key.trim();
    if api_key.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Google Translation API key is required".to_string(),
        ));
    }
    let base = if profile.base_url.trim().is_empty() {
        DEFAULT_GOOGLE_API_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let ep = parse_safe_endpoint_url(base, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    let sep = if ep.normalized_url.contains('?') { '&' } else { '?' };
    let url = format!(
        "{}{}key={}",
        ep.normalized_url,
        sep,
        percent_encode_utf8(api_key)
    );

    let dst = to_google_lang_code(target_lang);
    let mut payload = json!({
        "q": texts,
        "target": dst,
        "format": "text",
    });
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        payload["source"] = json!(to_google_lang_code(source_lang));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url,
        headers: vec![
            (
                "Content-Type".to_string(),
                "application/json; charset=utf-8".to_string(),
            ),
            ("Accept".to_string(), "application/json".to_string()),
        ],
        body: payload.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_google_api_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "google_api_invalid_json"))?;
    if let Some(err_obj) = doc.get("error").and_then(Value::as_object) {
        let code = err_obj.get("code").and_then(Value::as_i64).unwrap_or(500);
        let msg = err_obj.get("message").and_then(Value::as_str).unwrap_or("google_api_error");
        let err_code = match code {
            401 | 403 => "auth_failed",
            429 => "rate_limited",
            400 if msg.to_ascii_lowercase().contains("language") => "unsupported_language",
            _ => "http_error",
        };
        return Err(p_err(err_code, format!("google_api_{code}: {msg}")));
    }
    let arr = doc.pointer("/data/translations").and_then(Value::as_array)
        .ok_or_else(|| p_err("invalid_response", "google_api_missing_translations"))?;
    if arr.len() != expected_count {
        return Err(p_err("invalid_response", "google_api_count_mismatch"));
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for item in arr {
        let txt = item.get("translatedText").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "google_api_missing_text"))?;
        if detected.is_empty()
            && let Some(src) = item.get("detectedSourceLanguage").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 4. DeepL ─────────────────────────────────────────────────────────────────

pub fn build_deepl_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    custom_base_url: &str,
    api_key: &str,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let key = api_key.trim();
    let full_url = crate::policy::normalize_deepl_url(custom_base_url, key).ok_or_else(|| {
        (
            "invalid_endpoint".to_string(),
            "Invalid DeepL endpoint URL".to_string(),
        )
    })?;
    parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    if key.is_empty() && !is_loopback_http_url(&full_url) {
        return Err((
            "missing_api_key".to_string(),
            "DeepL API key is required".to_string(),
        ));
    }

    let mut payload = json!({
        "text": texts,
        "target_lang": to_deepl_target_lang_code(target_lang),
    });
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        let src_code = to_deepl_source_lang_code(source_lang);
        if !src_code.is_empty() {
            payload["source_lang"] = json!(src_code);
        }
    }

    let mut headers = vec![(
        "Content-Type".to_string(),
        "application/json; charset=utf-8".to_string(),
    )];
    if !key.is_empty() {
        headers.push(("Authorization".to_string(), format!("DeepL-Auth-Key {key}")));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: full_url,
        headers,
        body: payload.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_deepl_translate_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "deepl_invalid_json".to_string())?;
    let Some(arr) = doc.get("translations").and_then(Value::as_array) else {
        return Err("deepl_missing_translations".to_string());
    };
    if arr.len() != expected_count {
        return Err("deepl_count_mismatch".to_string());
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for item in arr {
        if detected.is_empty()
            && let Some(src) = item.get("detected_source_language").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        let Some(txt) = item.get("text").and_then(Value::as_str) else {
            return Err("deepl_missing_text".to_string());
        };
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 5. 百度翻译 (MD5) ────────────────────────────────────────────────────────

pub fn compute_baidu_sign(app_id: &str, query: &str, salt: &str, secret_key: &str) -> String {
    let raw = format!("{app_id}{query}{salt}{secret_key}");
    md5_hex_lower(raw.as_bytes())
}

pub fn build_baidu_request(
    query: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    salt: &str,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let (app_id, secret_key) = (profile.app_id.trim(), profile.api_key.trim());
    if app_id.is_empty() || secret_key.is_empty() {
        return Err(p_err("missing_api_key", "Baidu Translate requires both AppID and SecretKey"));
    }
    let base = if profile.base_url.trim().is_empty() { DEFAULT_BAIDU_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;
    let from_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_baidu_lang_code(source_lang)
    };
    let to_code = to_baidu_lang_code(target_lang);
    let sign = compute_baidu_sign(app_id, query, salt, secret_key);
    let body = format!(
        "q={}&from={}&to={}&appid={}&salt={}&sign={}",
        percent_encode_utf8(query), percent_encode_utf8(&from_code), percent_encode_utf8(&to_code),
        percent_encode_utf8(app_id), percent_encode_utf8(salt), sign
    );
    Ok(ProviderHttpRequest {
        method: "POST".into(),
        url: ep.normalized_url,
        headers: form_headers(),
        body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_baidu_response(body: &str) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "baidu_invalid_json"))?;
    if let Some(code_val) = doc.get("error_code").filter(|v| !v.is_null()) {
        let code = code_val.as_str().map(str::to_string).unwrap_or_else(|| code_val.to_string());
        if !code.is_empty() && code != "52000" {
            let err_code = match code.as_str() {
                "54003" | "54005" => "rate_limited",
                "52003" | "54000" | "54001" | "54004" | "58000" | "58002" => "auth_failed",
                "58001" => "unsupported_language",
                _ => "http_error",
            };
            return Err(p_err(err_code, format!("baidu_err_{code}")));
        }
    }
    let arr = doc.get("trans_result").and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| p_err("invalid_response", "baidu_missing_trans_result"))?;
    let detected = doc.get("from").and_then(Value::as_str).map(canonicalize_language_code).unwrap_or_default();
    let mut lines = Vec::with_capacity(arr.len());
    for item in arr {
        let dst = item.get("dst").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "baidu_invalid_item"))?;
        lines.push(dst.to_string());
    }
    Ok((lines, detected))
}

// ── 6. 有道智云 v3 (SHA256) ──────────────────────────────────────────────────

/// 计算有道 v3 `input` 摘要字段（超过 20 字符取首 10 + 字符长度 + 尾 10）。
pub fn compute_youdao_input(q: &str) -> String {
    let chars: Vec<char> = q.chars().collect();
    if chars.len() <= 20 {
        q.to_string()
    } else {
        let head: String = chars[..10].iter().collect();
        let tail: String = chars[chars.len() - 10..].iter().collect();
        format!("{head}{}{tail}", chars.len())
    }
}

/// 计算有道 v3 SHA256 签名：`SHA256(appKey + input + salt + curtime + appSecret)`。
pub fn compute_youdao_sign(
    app_key: &str,
    q: &str,
    salt: &str,
    curtime: &str,
    app_secret: &str,
) -> String {
    let input = compute_youdao_input(q);
    let raw = format!("{app_key}{input}{salt}{curtime}{app_secret}");
    sha256_hex_lower(raw.as_bytes())
}

pub fn build_youdao_request(
    query: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    salt: &str,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let (app_key, app_secret) = (profile.app_id.trim(), profile.api_key.trim());
    if app_key.is_empty() || app_secret.is_empty() {
        return Err(p_err("missing_api_key", "Youdao Translate requires both appKey and appSecret"));
    }
    let base = if profile.base_url.trim().is_empty() { DEFAULT_YOUDAO_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;
    let from_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_youdao_lang_code(source_lang)
    };
    let to_code = to_youdao_lang_code(target_lang);
    let curtime = unix_timestamp.to_string();
    let sign = compute_youdao_sign(app_key, query, salt, &curtime, app_secret);
    let body = format!(
        "q={}&from={}&to={}&appKey={}&salt={}&sign={}&signType=v3&curtime={}",
        percent_encode_utf8(query), percent_encode_utf8(&from_code), percent_encode_utf8(&to_code),
        percent_encode_utf8(app_key), percent_encode_utf8(salt), sign, curtime
    );
    Ok(ProviderHttpRequest {
        method: "POST".into(),
        url: ep.normalized_url,
        headers: form_headers(),
        body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_youdao_response(body: &str) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "youdao_invalid_json"))?;
    let code = doc
        .get("errorCode")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
        .unwrap_or_default();
    if !code.is_empty() && code != "0" {
        let err_code = match code.as_str() {
            "108" | "110" | "202" | "401" => "auth_failed",
            "207" | "411" | "412" => "rate_limited",
            "102" => "unsupported_language",
            _ => "http_error",
        };
        return Err(p_err(err_code, format!("youdao_err_{code}")));
    }
    let arr = doc.get("translation").and_then(Value::as_array)
        .ok_or_else(|| p_err("invalid_response", "youdao_missing_translation"))?;
    let out: Vec<String> = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
    if out.is_empty() {
        return Err(p_err("invalid_response", "youdao_empty_translation"));
    }
    let detected = doc.get("l").and_then(Value::as_str)
        .and_then(|l| l.split('2').next())
        .map(canonicalize_language_code)
        .unwrap_or_default();
    Ok((out, detected))
}

// ── 7. 腾讯云 TMT (TC3-HMAC-SHA256) ─────────────────────────────────────────

pub fn build_tencent_tmt_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let (secret_id, secret_key) = (profile.app_id.trim(), profile.api_key.trim());
    if secret_id.is_empty() || secret_key.is_empty() {
        return Err(p_err("missing_api_key", "Tencent TMT requires both SecretId and SecretKey"));
    }
    let region = if profile.region.trim().is_empty() { DEFAULT_TENCENT_TMT_REGION } else { profile.region.trim() };
    let base = if profile.base_url.trim().is_empty() { DEFAULT_TENCENT_TMT_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;

    let src_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_tencent_tmt_lang_code(source_lang)
    };
    let dst_code = to_tencent_tmt_lang_code(target_lang);

    let is_batch = texts.len() > 1;
    let action = if is_batch {
        "TextTranslateBatch"
    } else {
        "TextTranslate"
    };
    let payload_json = if is_batch {
        json!({
            "SourceTextList": texts,
            "Source": src_code,
            "Target": dst_code,
            "ProjectId": 0
        })
    } else {
        json!({
            "SourceText": texts.first().map(String::as_str).unwrap_or(""),
            "Source": src_code,
            "Target": dst_code,
            "ProjectId": 0
        })
    };
    let payload = payload_json.to_string();
    let content_type = "application/json; charset=utf-8";
    let action_lower = action.to_ascii_lowercase();
    let date_iso = format_utc_date_iso(unix_timestamp);
    let ts_str = unix_timestamp.to_string();
    let hashed_payload = sha256_hex_lower(payload.as_bytes());

    let canonical_headers = format!(
        "content-type:{content_type}\nhost:{}\nx-tc-action:{action_lower}\n",
        ep.host_header_value
    );
    let signed_headers = "content-type;host;x-tc-action";
    let canonical_request = format!(
        "POST\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{hashed_payload}",
        ep.canonical_path, ep.query
    );
    let hashed_canonical_req = sha256_hex_lower(canonical_request.as_bytes());
    let credential_scope = format!("{date_iso}/{TENCENT_TMT_SERVICE}/tc3_request");
    let string_to_sign =
        format!("TC3-HMAC-SHA256\n{ts_str}\n{credential_scope}\n{hashed_canonical_req}");

    let tc3_key = format!("TC3{secret_key}");
    let secret_date = hmac_sha256_bytes(tc3_key.as_bytes(), date_iso.as_bytes());
    let secret_service = hmac_sha256_bytes(&secret_date, TENCENT_TMT_SERVICE.as_bytes());
    let secret_signing = hmac_sha256_bytes(&secret_service, b"tc3_request");
    let signature = hmac_sha256_hex_lower(&secret_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "TC3-HMAC-SHA256 Credential={secret_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: ep.normalized_url,
        headers: vec![
            ("Content-Type".to_string(), content_type.to_string()),
            ("X-TC-Action".to_string(), action.to_string()),
            ("X-TC-Version".to_string(), TENCENT_TMT_VERSION.to_string()),
            ("X-TC-Timestamp".to_string(), ts_str),
            ("X-TC-Region".to_string(), region.to_string()),
            ("Authorization".to_string(), authorization),
        ],
        body: payload,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_tencent_tmt_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "tencent_tmt_invalid_json"))?;
    let resp = doc.get("Response").and_then(Value::as_object)
        .ok_or_else(|| p_err("invalid_response", "tencent_tmt_missing_response"))?;
    if let Some(err_obj) = resp.get("Error").and_then(Value::as_object) {
        let code = err_obj.get("Code").and_then(Value::as_str).unwrap_or("");
        let err_code = if code.starts_with("AuthFailure") || code.starts_with("UnauthorizedOperation") {
            "auth_failed"
        } else if code.starts_with("RequestLimitExceeded") {
            "rate_limited"
        } else if code.starts_with("UnsupportedOperation") {
            "unsupported_language"
        } else {
            "http_error"
        };
        return Err(p_err(err_code, if code.is_empty() { "tencent_tmt_api_error".into() } else { format!("tencent_tmt_{code}") }));
    }
    let detected = resp.get("Source").and_then(Value::as_str).map(canonicalize_language_code).unwrap_or_default();
    if let Some(arr) = resp.get("TargetTextList").and_then(Value::as_array) {
        if arr.len() != expected_count {
            return Err(p_err("invalid_response", "tencent_tmt_count_mismatch"));
        }
        let mut out = Vec::with_capacity(expected_count);
        for item in arr {
            let s = item.as_str().ok_or_else(|| p_err("invalid_response", "tencent_tmt_invalid_item"))?;
            out.push(s.to_string());
        }
        return Ok((out, detected));
    }
    if expected_count == 1
        && let Some(single) = resp.get("TargetText").and_then(Value::as_str)
    {
        return Ok((vec![single.to_string()], detected));
    }
    Err(p_err("invalid_response", "tencent_tmt_missing_target"))
}

// ── 8. 火山翻译 Volcengine (v4 HMAC-SHA256) ──────────────────────────────────

pub fn build_volc_translate_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let access_key = profile.app_id.trim();
    let secret_key = profile.api_key.trim();
    if access_key.is_empty() || secret_key.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Volcengine Translate requires both AccessKey and SecretKey".to_string(),
        ));
    }
    let region = if profile.region.trim().is_empty() {
        DEFAULT_VOLC_TRANSLATE_REGION
    } else {
        profile.region.trim()
    };
    let raw_base = if profile.base_url.trim().is_empty() {
        DEFAULT_VOLC_TRANSLATE_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let base_no_q = raw_base.split('?').next().unwrap_or(raw_base).trim_end_matches('/');
    let full_url = format!("{base_no_q}/?Action={VOLC_TRANSLATE_ACTION}&Version={VOLC_TRANSLATE_VERSION}");
    let ep = parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;

    let mut body_json = json!({
        "TargetLanguage": to_volc_lang_code(target_lang),
        "TextList": texts,
    });
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        body_json["SourceLanguage"] = json!(to_volc_lang_code(source_lang));
    }
    let payload = body_json.to_string();
    let content_type = "application/json";
    let x_date = format_utc_basic_datetime(unix_timestamp);
    let short_date = format_utc_basic_date(unix_timestamp);
    let hashed_payload = sha256_hex_lower(payload.as_bytes());

    let canonical_query =
        format!("Action={VOLC_TRANSLATE_ACTION}&Version={VOLC_TRANSLATE_VERSION}");
    let canonical_headers = format!(
        "content-type:{content_type}\nhost:{}\nx-content-sha256:{hashed_payload}\nx-date:{x_date}\n",
        ep.host_header_value
    );
    let signed_headers = "content-type;host;x-content-sha256;x-date";
    let canonical_request = format!(
        "POST\n{}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{hashed_payload}",
        ep.canonical_path
    );
    let hashed_canonical_req = sha256_hex_lower(canonical_request.as_bytes());
    let credential_scope = format!("{short_date}/{region}/{VOLC_TRANSLATE_SERVICE}/request");
    let string_to_sign =
        format!("HMAC-SHA256\n{x_date}\n{credential_scope}\n{hashed_canonical_req}");

    let k_date = hmac_sha256_bytes(secret_key.as_bytes(), short_date.as_bytes());
    let k_region = hmac_sha256_bytes(&k_date, region.as_bytes());
    let k_service = hmac_sha256_bytes(&k_region, VOLC_TRANSLATE_SERVICE.as_bytes());
    let k_signing = hmac_sha256_bytes(&k_service, b"request");
    let signature = hmac_sha256_hex_lower(&k_signing, string_to_sign.as_bytes());

    let authorization = format!(
        "HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: full_url,
        headers: vec![
            ("Content-Type".to_string(), content_type.to_string()),
            ("X-Date".to_string(), x_date),
            ("X-Content-Sha256".to_string(), hashed_payload),
            ("Authorization".to_string(), authorization),
        ],
        body: payload,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_volc_translate_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "volc_invalid_json"))?;
    if let Some(err_obj) = doc.pointer("/ResponseMetadata/Error").and_then(Value::as_object) {
        let code = err_obj.get("Code").and_then(Value::as_str).unwrap_or("");
        let err_code = if code.contains("Signature") || code.contains("AccessKey")
            || code.contains("Auth") || code.contains("Unauthorized")
        {
            "auth_failed"
        } else if code.contains("Limit") || code.contains("Throttl") {
            "rate_limited"
        } else if code.contains("Language") {
            "unsupported_language"
        } else {
            "http_error"
        };
        return Err(p_err(err_code, if code.is_empty() { "volc_api_error".into() } else { format!("volc_{code}") }));
    }
    let arr = doc.get("TranslationList").and_then(Value::as_array)
        .ok_or_else(|| p_err("invalid_response", "volc_missing_translation_list"))?;
    if arr.len() != expected_count {
        return Err(p_err("invalid_response", "volc_count_mismatch"));
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for item in arr {
        let txt = item.get("Translation").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "volc_invalid_item"))?;
        if detected.is_empty()
            && let Some(src) = item.get("DetectedSourceLanguage").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 9. 阿里云机器翻译 (纯 Rust SHA-1 / HMAC-SHA1 POP 签名) ──────────────────

/// 阿里云 POP 专用百分号编码（严格对 `+`/`*`/`~` 转义为 `%20`/`%2A`/`~`）。
pub fn pop_percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// 构造阿里云 `TranslateGeneral` POP/HMAC-SHA1 请求（零外部 `sha1` crate）。
pub fn build_ali_translate_request(
    text: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    nonce: &str,
    unix_timestamp: i64,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let access_key_id = profile.app_id.trim();
    let access_key_secret = profile.api_key.trim();
    if access_key_id.is_empty() || access_key_secret.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Aliyun Translate requires both AccessKeyId and AccessKeySecret".to_string(),
        ));
    }
    let base = if profile.base_url.trim().is_empty() {
        DEFAULT_ALI_TRANSLATE_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let ep = parse_safe_endpoint_url(base, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;

    let src_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_ali_lang_code(source_lang)
    };
    let dst_code = to_ali_lang_code(target_lang);
    let ts_iso = format_utc_iso_datetime(unix_timestamp);

    let mut params = BTreeMap::new();
    params.insert("AccessKeyId", access_key_id.to_string());
    params.insert("Action", ALI_TRANSLATE_ACTION.to_string());
    params.insert("Format", "JSON".to_string());
    params.insert("FormatType", "text".to_string());
    params.insert("Scene", "general".to_string());
    params.insert("SignatureMethod", "HMAC-SHA1".to_string());
    params.insert("SignatureNonce", nonce.to_string());
    params.insert("SignatureVersion", "1.0".to_string());
    params.insert("SourceLanguage", src_code);
    params.insert("SourceText", text.to_string());
    params.insert("TargetLanguage", dst_code);
    params.insert("Timestamp", ts_iso);
    params.insert("Version", ALI_TRANSLATE_VERSION.to_string());

    let canonicalized_query: String = params
        .iter()
        .map(|(k, v)| format!("{}={}", pop_percent_encode(k), pop_percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    let string_to_sign = format!(
        "POST&{}&{}",
        pop_percent_encode("/"),
        pop_percent_encode(&canonicalized_query)
    );
    let signing_key = format!("{access_key_secret}&");
    let sig_bytes = hmac_sha1_bytes(signing_key.as_bytes(), string_to_sign.as_bytes());
    let signature = base64::engine::general_purpose::STANDARD.encode(sig_bytes);

    let form_body = format!(
        "{canonicalized_query}&Signature={}",
        pop_percent_encode(&signature)
    );

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: ep.normalized_url,
        headers: vec![
            (
                "Content-Type".to_string(),
                "application/x-www-form-urlencoded; charset=utf-8".to_string(),
            ),
            ("Accept".to_string(), "application/json".to_string()),
        ],
        body: form_body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_ali_translate_response(body: &str) -> Result<(String, String), (String, String)> {
    let doc: Value = serde_json::from_str(body)
        .map_err(|_| ("invalid_response".to_string(), "ali_invalid_json".to_string()))?;
    if let Some(code_str) = doc.get("Code").and_then(Value::as_str)
        && code_str != "200"
    {
        let err_code = if code_str.contains("AccessKey")
            || code_str.contains("Signature")
            || code_str.contains("Unauthorized")
            || code_str == "10004"
        {
            "auth_failed"
        } else if code_str.contains("Throttl") || code_str == "10003" {
            "rate_limited"
        } else if code_str.contains("Language") || code_str == "10008" {
            "unsupported_language"
        } else {
            "http_error"
        };
        return Err((err_code.to_string(), format!("ali_err_{code_str}")));
    }
    let Some(translated) = doc.pointer("/Data/Translated").and_then(Value::as_str) else {
        return Err((
            "invalid_response".to_string(),
            "ali_missing_translated".to_string(),
        ));
    };
    let detected = doc
        .pointer("/Data/DetectedLanguage")
        .and_then(Value::as_str)
        .map(canonicalize_language_code)
        .unwrap_or_default();
    Ok((translated.to_string(), detected))
}

// ── 10. Azure Translator ─────────────────────────────────────────────────────

pub fn build_azure_translator_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let api_key = profile.api_key.trim();
    if api_key.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Azure Translator subscription key is required".to_string(),
        ));
    }
    let base = if profile.base_url.trim().is_empty() {
        DEFAULT_AZURE_TRANSLATOR_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let ep = parse_safe_endpoint_url(base, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;

    let mut url = ep.normalized_url.trim_end_matches('/').to_string();
    if ep.canonical_path == "/" || ep.canonical_path.is_empty() {
        url.push_str("/translate");
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    if !url.contains("api-version=") {
        url.push(sep);
        url.push_str("api-version=");
        url.push_str(AZURE_API_VERSION);
    }
    url.push_str("&to=");
    url.push_str(&percent_encode_utf8(&to_azure_lang_code(target_lang)));
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        url.push_str("&from=");
        url.push_str(&percent_encode_utf8(&to_azure_lang_code(source_lang)));
    }

    let arr: Vec<Value> = texts.iter().map(|t| json!({ "Text": t })).collect();
    let mut headers = vec![
        (
            "Content-Type".to_string(),
            "application/json; charset=utf-8".to_string(),
        ),
        ("Ocp-Apim-Subscription-Key".to_string(), api_key.to_string()),
    ];
    let region = profile.region.trim();
    if !region.is_empty() {
        headers.push(("Ocp-Apim-Subscription-Region".to_string(), region.to_string()));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url,
        headers,
        body: Value::Array(arr).to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_azure_translator_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "azure_invalid_json"))?;
    if let Some(err_obj) = doc.get("error").and_then(Value::as_object) {
        let code = err_obj.get("code").and_then(Value::as_i64).unwrap_or(0);
        let err_code = match code {
            401000 | 401001 | 403000 => "auth_failed",
            429000..=429002 => "rate_limited",
            400035 | 400036 => "unsupported_language",
            _ => "http_error",
        };
        return Err(p_err(err_code, format!("azure_err_{code}")));
    }
    let arr = doc.as_array().ok_or_else(|| p_err("invalid_response", "azure_invalid_root"))?;
    if arr.len() != expected_count {
        return Err(p_err("invalid_response", "azure_count_mismatch"));
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for entry in arr {
        if detected.is_empty()
            && let Some(src) = entry.pointer("/detectedLanguage/language").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        let txt = entry.pointer("/translations/0/text").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "azure_missing_text"))?;
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 11. 小牛翻译 NiuTrans ────────────────────────────────────────────────────

pub fn build_niutrans_request(
    text: &str,
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let api_key = profile.api_key.trim();
    if api_key.is_empty() {
        return Err(p_err("missing_api_key", "NiuTrans API key is required"));
    }
    let base = if profile.base_url.trim().is_empty() { DEFAULT_NIUTRANS_BASE_URL } else { profile.base_url.trim() };
    let ep = parse_safe_endpoint_url(base, true).map_err(|e| p_err("invalid_endpoint", e))?;
    let from_code = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_niutrans_lang_code(source_lang)
    };
    let payload = json!({
        "from": from_code,
        "to": to_niutrans_lang_code(target_lang),
        "apikey": api_key,
        "src_text": text,
    });
    Ok(ProviderHttpRequest {
        method: "POST".into(),
        url: ep.normalized_url,
        headers: json_headers(),
        body: payload.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_niutrans_response(body: &str) -> Result<(String, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "niutrans_invalid_json"))?;
    if let Some(code_val) = doc.get("error_code").filter(|v| !v.is_null()) {
        let code = code_val.as_str().map(str::to_string).unwrap_or_else(|| code_val.to_string());
        if !code.is_empty() && code != "0" {
            let err_code = match code.as_str() {
                "13001" | "13002" | "13003" => "rate_limited",
                "13007" | "13008" | "14001" | "14002" => "auth_failed",
                _ => "http_error",
            };
            return Err(p_err(err_code, format!("niutrans_err_{code}")));
        }
    }
    let tgt = doc.get("tgt_text").and_then(Value::as_str)
        .ok_or_else(|| p_err("invalid_response", "niutrans_missing_tgt_text"))?;
    let detected = doc.get("from").and_then(Value::as_str).map(canonicalize_language_code).unwrap_or_default();
    Ok((tgt.to_string(), detected))
}

// ── 12-16. LLM 引擎协议（Gemini / Ollama / OpenAI / Index-Translate / Claude）──

/// 规范化 Google Gemini `generateContent` / `streamGenerateContent` URL。
pub fn normalize_gemini_generate_url(
    base_url: &str,
    model: &str,
    api_key: &str,
    stream: bool,
) -> Option<String> {
    let base = if base_url.trim().is_empty() {
        DEFAULT_GEMINI_BASE_URL
    } else {
        base_url.trim()
    }
    .trim_end_matches('/');
    let low = base.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    let clean_model = if model.trim().is_empty() {
        crate::constants::DEFAULT_GEMINI_MODEL
    } else {
        model.trim()
    };
    let method = if stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent"
    };
    let mut url = if low.contains(":generatecontent") || low.contains(":streamgeneratecontent") {
        base.to_string()
    } else if low.ends_with("/v1beta") || low.ends_with("/v1") {
        format!("{base}/models/{clean_model}:{method}")
    } else {
        format!("{base}/v1beta/models/{clean_model}:{method}")
    };
    if !api_key.trim().is_empty() {
        let sep = if url.contains('?') { '&' } else { '?' };
        url.push(sep);
        url.push_str("key=");
        url.push_str(&percent_encode_utf8(api_key.trim()));
    }
    Some(url)
}

pub fn build_gemini_translate_request(
    base_url: &str,
    model: &str,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    stream: bool,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let key = api_key.trim();
    let full_url = normalize_gemini_generate_url(base_url, model, key, stream).ok_or_else(|| {
        (
            "invalid_endpoint".to_string(),
            "Invalid Gemini endpoint URL".to_string(),
        )
    })?;
    parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    if key.is_empty() && !is_loopback_http_url(&full_url) {
        return Err((
            "missing_api_key".to_string(),
            "Gemini API key is required".to_string(),
        ));
    }

    let body = json!({
        "systemInstruction": {
            "parts": [{ "text": system_prompt }]
        },
        "contents": [{
            "role": "user",
            "parts": [{ "text": user_prompt }]
        }],
        "generationConfig": {
            "temperature": 0.1
        }
    });

    let mut headers = vec![
        (
            "Content-Type".to_string(),
            "application/json; charset=utf-8".to_string(),
        ),
        (
            "Accept".to_string(),
            if stream {
                "text/event-stream".to_string()
            } else {
                "application/json".to_string()
            },
        ),
    ];
    if !key.is_empty() {
        headers.push(("x-goog-api-key".to_string(), key.to_string()));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: full_url,
        headers,
        body: body.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_gemini_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "gemini_invalid_json".to_string())?;
    let Some(parts) = doc
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
    else {
        return Err("gemini_missing_candidates".to_string());
    };
    let mut text = String::new();
    for p in parts {
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            text.push_str(t);
        }
    }
    if text.trim().is_empty() {
        return Err("gemini_empty_text".to_string());
    }
    Ok(text)
}

pub fn parse_gemini_sse_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    let doc: Value = serde_json::from_str(payload).ok()?;
    let parts = doc.pointer("/candidates/0/content/parts")?.as_array()?;
    let mut out = String::new();
    for p in parts {
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            out.push_str(t);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// 规范化 Ollama Chat URL（支持原生 `/api/chat` 与 `/v1/chat/completions`）。
pub fn normalize_ollama_chat_url(base_url: &str) -> Option<(String, bool)> {
    let base = if base_url.trim().is_empty() {
        DEFAULT_OLLAMA_BASE_URL
    } else {
        base_url.trim()
    }
    .trim_end_matches('/');
    let low = base.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    if low.ends_with("/chat/completions") {
        Some((base.to_string(), true))
    } else if low.ends_with("/v1") {
        Some((format!("{base}/chat/completions"), true))
    } else if low.ends_with("/api/chat") {
        Some((base.to_string(), false))
    } else {
        Some((format!("{base}/api/chat"), false))
    }
}

pub fn build_ollama_translate_request(
    base_url: &str,
    model: &str,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    stream: bool,
    timeout_ms: i32,
) -> Result<(ProviderHttpRequest, bool), (String, String)> {
    let (full_url, is_openai_compat) = normalize_ollama_chat_url(base_url).ok_or_else(|| {
        (
            "invalid_endpoint".to_string(),
            "Invalid Ollama endpoint URL".to_string(),
        )
    })?;
    parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    let clean_model = if model.trim().is_empty() {
        crate::constants::DEFAULT_OLLAMA_MODEL
    } else {
        model.trim()
    };

    let body = if is_openai_compat {
        json!({
            "model": clean_model,
            "temperature": 0.1,
            "stream": stream,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        })
    } else {
        json!({
            "model": clean_model,
            "stream": stream,
            "options": { "temperature": 0.1 },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        })
    };

    let mut headers = vec![(
        "Content-Type".to_string(),
        "application/json; charset=utf-8".to_string(),
    )];
    if !api_key.trim().is_empty() {
        headers.push((
            "Authorization".to_string(),
            format!("Bearer {}", api_key.trim()),
        ));
    }

    Ok((
        ProviderHttpRequest {
            method: "POST".to_string(),
            url: full_url,
            headers,
            body: body.to_string(),
            timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
        },
        is_openai_compat,
    ))
}

pub fn parse_ollama_ndjson_line(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let doc: Value = serde_json::from_str(trimmed).ok()?;
    let done = doc.get("done").and_then(Value::as_bool).unwrap_or(false);
    let piece = doc
        .pointer("/message/content")
        .and_then(Value::as_str)
        .or_else(|| doc.get("response").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    Some((piece, done))
}

pub fn parse_ollama_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "ollama_invalid_json".to_string())?;
    if let Some(txt) = doc
        .pointer("/message/content")
        .and_then(Value::as_str)
        .or_else(|| doc.pointer("/choices/0/message/content").and_then(Value::as_str))
        .or_else(|| doc.get("response").and_then(Value::as_str))
    {
        return Ok(txt.to_string());
    }
    Err("ollama_missing_content".to_string())
}

pub fn parse_openai_single_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "openai_invalid_json".to_string())?;
    let Some(content) = doc
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
    else {
        return Err("openai_missing_content".to_string());
    };
    Ok(strip_think_and_fences(content))
}

pub fn parse_claude_single_response(body: &str) -> Result<String, String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "claude_invalid_json".to_string())?;
    if let Some(err_obj) = doc.get("error").and_then(Value::as_object) {
        let msg = err_obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("claude_api_error");
        return Err(msg.to_string());
    }
    let Some(blocks) = doc.get("content").and_then(Value::as_array) else {
        return Err("claude_missing_content".to_string());
    };
    let mut merged = String::new();
    for blk in blocks {
        if blk.get("type").and_then(Value::as_str) == Some("text")
            && let Some(t) = blk.get("text").and_then(Value::as_str)
            && !t.is_empty()
        {
            if !merged.is_empty() {
                merged.push('\n');
            }
            merged.push_str(t);
        }
    }
    if merged.trim().is_empty() {
        return Err("claude_empty_content".to_string());
    }
    Ok(strip_think_and_fences(&merged))
}

pub fn parse_claude_sse_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    let doc: Value = serde_json::from_str(payload).ok()?;
    if doc.get("type").and_then(Value::as_str) == Some("content_block_delta")
        && doc.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta")
    {
        return doc
            .pointer("/delta/text")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    None
}

/// 剥离 `<think>...</think>` 与最外层代码块围栏，保留纯文本译文；若含 `{"translations":...}` 尝试解包首条。
pub fn strip_think_and_fences(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    loop {
        let lower = text.to_ascii_lowercase();
        let Some(open) = lower.find("<think>") else {
            break;
        };
        if let Some(close_rel) = lower[open + 7..].find("</think>") {
            text.replace_range(open..open + 7 + close_rel + 8, "");
        } else {
            text.truncate(open);
            break;
        }
    }
    let mut plain = text.trim().to_string();
    if plain.starts_with("```")
        && let Some(nl) = plain.find('\n')
    {
        let inner = &plain[nl + 1..];
        if let Some(close_fence) = inner.rfind("```") {
            plain = inner[..close_fence].trim().to_string();
        }
    }
    if plain.starts_with('{') && plain.contains("\"translations\"") {
        let extracted = extract_json_payload(&plain);
        if let Ok(doc) = serde_json::from_str::<Value>(&extracted)
            && let Some(first) = doc
                .pointer("/translations/0/text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        {
            return first.to_string();
        }
    }
    plain
}

/// 默认区域引擎端点回退。
pub fn default_base_url_for_kind(kind: &str) -> &'static str {
    match kind {
        PROVIDER_NIUTRANS => DEFAULT_NIUTRANS_BASE_URL,
        PROVIDER_BAIDU => DEFAULT_BAIDU_BASE_URL,
        PROVIDER_YOUDAO => DEFAULT_YOUDAO_BASE_URL,
        PROVIDER_TENCENT_TMT => DEFAULT_TENCENT_TMT_BASE_URL,
        PROVIDER_VOLC_TRANSLATE => DEFAULT_VOLC_TRANSLATE_BASE_URL,
        PROVIDER_ALI_TRANSLATE => DEFAULT_ALI_TRANSLATE_BASE_URL,
        PROVIDER_AZURE_TRANSLATOR => DEFAULT_AZURE_TRANSLATOR_BASE_URL,
        _ => "",
    }
}

pub fn is_regional_kind(kind: &str) -> bool {
    matches!(
        kind,
        PROVIDER_NIUTRANS
            | PROVIDER_BAIDU
            | PROVIDER_YOUDAO
            | PROVIDER_TENCENT_TMT
            | PROVIDER_VOLC_TRANSLATE
            | PROVIDER_ALI_TRANSLATE
            | PROVIDER_AZURE_TRANSLATOR
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_rust_sha1_and_hmac_sha1_match_rfc_vectors() {
        assert_eq!(
            hex::encode(sha1_digest(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex::encode(sha1_digest(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex::encode(hmac_sha1_bytes(
                b"Jefe",
                b"what do ya want for nothing?"
            )),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
    }

    #[test]
    fn baidu_youdao_tencent_volc_ali_signatures_are_deterministic() {
        // 百度官方示例向量: appid=2015063000000001, q=apple, salt=1435660288, secret=12345678 -> f89f9594663708c1605f3d736d01d2d4
        assert_eq!(
            compute_baidu_sign("2015063000000001", "apple", "1435660288", "12345678"),
            "f89f9594663708c1605f3d736d01d2d4"
        );

        // 有道 v3 input 截断规则（>20 字符：前10+长度+后10）
        assert_eq!(compute_youdao_input("hello"), "hello");
        assert_eq!(
            compute_youdao_input("abcdefghijklmnopqrstuvwxyz"),
            "abcdefghij26qrstuvwxyz"
        );
        let y_sign = compute_youdao_sign("app1", "hello", "salt1", "1700000000", "sec1");
        assert_eq!(y_sign.len(), 64);

        // 腾讯云 TC3-HMAC-SHA256
        let tc_prof = TranslationProfile {
            id: "tc".to_string(),
            kind: PROVIDER_TENCENT_TMT.to_string(),
            app_id: "AKIDtest".to_string(),
            api_key: "SKtest".to_string(),
            ..Default::default()
        };
        let tc_req = build_tencent_tmt_request(
            &["hello".to_string()],
            "en",
            "zh-CN",
            &tc_prof,
            1_700_000_000,
            15_000,
        )
        .unwrap();
        let auth = tc_req
            .headers
            .iter()
            .find(|(k, _)| k == "Authorization")
            .unwrap()
            .1
            .as_str();
        assert!(auth.starts_with("TC3-HMAC-SHA256 Credential=AKIDtest/2023-11-14/tmt/tc3_request"));

        // 火山 v4 HMAC-SHA256
        let volc_prof = TranslationProfile {
            id: "volc".to_string(),
            kind: PROVIDER_VOLC_TRANSLATE.to_string(),
            app_id: "AKvolc".to_string(),
            api_key: "SKvolc".to_string(),
            ..Default::default()
        };
        let volc_req = build_volc_translate_request(
            &["hello".to_string()],
            "en",
            "zh-CN",
            &volc_prof,
            1_700_000_000,
            15_000,
        )
        .unwrap();
        assert!(volc_req.url.contains("Action=TranslateText&Version=2020-06-01"));

        // 阿里云 POP/HMAC-SHA1
        let ali_prof = TranslationProfile {
            id: "ali".to_string(),
            kind: PROVIDER_ALI_TRANSLATE.to_string(),
            app_id: "LTAI_test".to_string(),
            api_key: "ali_secret_key".to_string(),
            ..Default::default()
        };
        let ali_req = build_ali_translate_request(
            "hello world",
            "en",
            "zh-CN",
            &ali_prof,
            "nonce-1",
            1_700_000_000,
            15_000,
        )
        .unwrap();
        assert!(ali_req.body.contains("SignatureMethod=HMAC-SHA1"));
        assert!(ali_req.body.contains("Signature="));
        assert!(!ali_req.body.contains("ali_secret_key"));
    }

    #[test]
    fn secret_redaction_strips_keys_tokens_and_query_params() {
        let raw = "POST https://translation.googleapis.com/v2?key=AIzaSySecret12345 failed with Authorization: Bearer sk-live-999999 and {\"apiKey\":\"my-secret-xyz\"}";
        let redacted = redact_sensitive_text(raw, &["sk-live-999999", "AIzaSySecret12345"]);
        assert!(!redacted.contains("AIzaSySecret12345"));
        assert!(!redacted.contains("sk-live-999999"));
        assert!(!redacted.contains("my-secret-xyz"));
        assert!(redacted.contains("[REDACTED]"));
    }

    #[test]
    fn parse_youdao_response_handles_numeric_and_string_error_codes() {
        let num_err = parse_youdao_response(r#"{"errorCode":108}"#).unwrap_err();
        assert_eq!(num_err.0, "auth_failed");
        assert_eq!(num_err.1, "youdao_err_108");

        let rate_err = parse_youdao_response(r#"{"errorCode":411}"#).unwrap_err();
        assert_eq!(rate_err.0, "rate_limited");

        let ok = parse_youdao_response(r#"{"errorCode":0,"translation":["你好"],"l":"en2zh-CHS"}"#).unwrap();
        assert_eq!(ok.0, vec!["你好"]);
    }
}
