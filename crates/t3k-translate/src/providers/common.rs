use super::*;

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
    mac.finalize().into_bytes().into()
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

    // 4. 脱敏 JSON 明文键值（容忍冒号前后任意空白，如 `"apiKey" : "..."`）
    out = redact_json_secret_fields(
        &out,
        &[
            "apiKey",
            "apikey",
            "api_key",
            "secret",
            "secretKey",
            "secret_key",
            "token",
            "accessToken",
            "access_token",
            "appSecret",
            "app_secret",
            "password",
        ],
    );

    out
}

fn redact_json_secret_fields(text: &str, keys: &[&str]) -> String {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut cursor = 0usize;
    let mut i = 0usize;

    while i < n {
        if bytes[i] == b'"' {
            let key_start = i + 1;
            let mut key_end = key_start;
            while key_end < n && key_end - key_start <= 32 && bytes[key_end] != b'"' {
                if bytes[key_end] == b'\\' || bytes[key_end] == b'\n' || bytes[key_end] == b'\r' {
                    break;
                }
                key_end += 1;
            }
            if key_end < n
                && bytes[key_end] == b'"'
                && let Ok(key_str) = core::str::from_utf8(&bytes[key_start..key_end])
                && keys.iter().any(|k| k.eq_ignore_ascii_case(key_str))
            {
                let mut idx = key_end + 1;
                while idx < n && bytes[idx].is_ascii_whitespace() {
                    idx += 1;
                }
                if idx < n && bytes[idx] == b':' {
                    idx += 1;
                    while idx < n && bytes[idx].is_ascii_whitespace() {
                        idx += 1;
                    }
                    if idx < n && bytes[idx] == b'"' {
                        let val_start = idx + 1;
                        let mut val_end = val_start;
                        let mut escaped = false;
                        while val_end < n {
                            let b = bytes[val_end];
                            if escaped {
                                escaped = false;
                                val_end += 1;
                                continue;
                            }
                            if b == b'\\' {
                                escaped = true;
                                val_end += 1;
                                continue;
                            }
                            if b == b'"' {
                                break;
                            }
                            val_end += 1;
                        }
                        if val_end < n && bytes[val_end] == b'"' {
                            out.push_str(&text[cursor..val_start]);
                            if val_end > val_start {
                                out.push_str("[REDACTED]");
                            }
                            cursor = val_end;
                            i = val_end + 1;
                            continue;
                        }
                    }
                }
            }
        }
        i += 1;
    }

    out.push_str(&text[cursor..]);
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

    let (authority, path_and_query) = match rest.find(['/', '?', '#']) {
        Some(idx) => {
            let delim = rest.as_bytes()[idx];
            if delim == b'#' {
                (&rest[..idx], "/".to_string())
            } else if delim == b'?' {
                let tail = rest[idx..].split('#').next().unwrap_or(&rest[idx..]);
                (&rest[..idx], format!("/{tail}"))
            } else {
                let tail = rest[idx..].split('#').next().unwrap_or(&rest[idx..]);
                (&rest[..idx], tail.to_string())
            }
        }
        None => (rest, "/".to_string()),
    };

    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('\\')
        || authority.bytes().any(|b| b.is_ascii_whitespace())
    {
        return Err("invalid_authority_or_userinfo".to_string());
    }

    let (host_lower, port_opt) = if authority.starts_with('[') {
        let Some(end_b) = authority.find(']') else {
            return Err("malformed_ipv6_host".to_string());
        };
        let host = authority[..=end_b].to_ascii_lowercase();
        let tail = &authority[end_b + 1..];
        let port = if let Some(p_str) = tail.strip_prefix(':') {
            let p = p_str.parse::<u16>().map_err(|_| "invalid_port".to_string())?;
            if p == 0 {
                return Err("invalid_port".to_string());
            }
            Some(p)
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
        if port == 0 {
            return Err("invalid_port".to_string());
        }
        (h.to_ascii_lowercase(), Some(port))
    } else {
        (authority.to_ascii_lowercase(), None)
    };

    if is_blocked_ssrf_host(&host_lower, allow_loopback_http) {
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

fn is_blocked_ipv4(ip: std::net::Ipv4Addr, allow_loopback_http: bool) -> bool {
    let octets = ip.octets();
    if ip.is_unspecified()
        || octets[0] == 0
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || octets[0] >= 240
        // CGNAT / Shared Address Space 100.64.0.0/10
        || (octets[0] == 100 && (octets[1] & 0xC0) == 64)
    {
        return true;
    }
    if ip.is_loopback() {
        return !allow_loopback_http || ip != std::net::Ipv4Addr::LOCALHOST;
    }
    false
}

fn is_blocked_ipv6(ip: std::net::Ipv6Addr, allow_loopback_http: bool) -> bool {
    if ip.is_loopback() {
        return !allow_loopback_http;
    }
    let seg0 = ip.segments()[0];
    if ip.is_unspecified()
        || ip.is_multicast()
        // ULA fc00::/7
        || (seg0 & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (seg0 & 0xffc0) == 0xfe80
    {
        return true;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(v4, false);
    }
    if let Some(v4) = ip.to_ipv4() {
        return is_blocked_ipv4(v4, false);
    }
    false
}

fn parse_non_canonical_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    if let Some(hex) = part.strip_prefix("0x") {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok();
    }
    if part.len() > 1 && part.starts_with('0') {
        if !part.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            return None;
        }
        return u64::from_str_radix(&part[1..], 8).ok();
    }
    if !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

fn is_non_canonical_numeric_ip(host_lower: &str) -> bool {
    let trimmed = host_lower.trim_end_matches('.');
    if trimmed.is_empty() {
        return true;
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if !(1..=4).contains(&parts.len()) {
        return false;
    }
    parts
        .iter()
        .all(|p| parse_non_canonical_numeric_part(p).is_some())
}

fn is_blocked_ssrf_host(host_lower: &str, allow_loopback_http: bool) -> bool {
    if host_lower.is_empty()
        || host_lower.contains('%')
        || host_lower == "metadata.google.internal"
        || host_lower == "metadata"
    {
        return true;
    }
    if host_lower == "localhost" {
        return !allow_loopback_http;
    }
    if host_lower.ends_with(".localhost") {
        return true;
    }

    if host_lower.starts_with('[') && host_lower.ends_with(']') {
        let inner = &host_lower[1..host_lower.len() - 1];
        return match inner.parse::<std::net::Ipv6Addr>() {
            Ok(v6) => is_blocked_ipv6(v6, allow_loopback_http),
            Err(_) => true,
        };
    }

    if host_lower.parse::<std::net::Ipv6Addr>().is_ok() {
        return true;
    }

    if let Ok(v4) = host_lower.parse::<std::net::Ipv4Addr>() {
        return is_blocked_ipv4(v4, allow_loopback_http);
    }

    // 拦截八进制/十六进制/单整数/缺段缩写等非标准数字 IP 绕过（如 0177.0.0.1 / 0x7f000001 / 2130706433 / 127.1）
    is_non_canonical_numeric_ip(host_lower)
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

#[cfg(test)]
mod common_security_tests {
    use super::*;

    #[test]
    fn parse_safe_endpoint_url_blocks_ssrf_fragments_and_remote_plaintext_http() {
        assert!(parse_safe_endpoint_url("https://api.openai.com/v1/chat/completions", true).is_ok());
        assert!(parse_safe_endpoint_url("http://127.0.0.1:11434/api/chat", true).is_ok());
        assert!(parse_safe_endpoint_url("http://localhost:8080/v1", true).is_ok());
        assert!(parse_safe_endpoint_url("http://[::1]:8080/v1", true).is_ok());

        for bad in [
            "http://api.openai.com/v1/chat/completions",
            "https://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254#@api.openai.com",
            "https://metadata.google.internal#ok",
            "https://[::ffff:169.254.169.254]/v1",
            "https://[::ffff:127.0.0.1]/v1",
            "https://[::ffff:10.0.0.1]/v1",
            "https://[::ffff:7f00:1]/v1",
            "https://[fc00::1]/v1",
            "https://[fd12:3456::1]/v1",
            "https://[fe80::1]/v1",
            "https://[fe90::1]/v1",
            "https://10.0.0.1/v1",
            "https://172.16.0.1/v1",
            "https://192.168.1.1/v1",
            "https://100.64.0.1/v1",
            "https://0177.0.0.1/v1",
            "https://0x7f000001/v1",
            "https://2130706433/v1",
            "https://127.1/v1",
            "https://127.0.0.2/v1",
            "https://0.0.0.0/v1",
            "https://[::]/v1",
            "https://user:pass@api.openai.com/v1",
            "https://api.openai.com:0/v1",
            r"https://169.254.169.254\latest",
            "ftp://api.openai.com/file",
        ] {
            assert!(
                parse_safe_endpoint_url(bad, true).is_err(),
                "expected parse_safe_endpoint_url to reject '{bad}'"
            );
        }

        // allow_loopback_http = false 时必须拦截全部环回端点
        for loopback in [
            "http://127.0.0.1:11434/api/chat",
            "https://127.0.0.1:11434/api/chat",
            "https://localhost/v1",
            "https://[::1]/v1",
        ] {
            assert!(
                parse_safe_endpoint_url(loopback, false).is_err(),
                "expected allow_loopback_http=false to reject '{loopback}'"
            );
        }

        // JSON 冒号空白脱敏回归校验
        let redacted = redact_sensitive_text(
            r#"{"apiKey" : "sk-custom-secret-123", "secretKey" : "top-secret-456"}"#,
            &[],
        );
        assert!(!redacted.contains("sk-custom-secret-123"));
        assert!(!redacted.contains("top-secret-456"));
        assert!(redacted.contains("[REDACTED]"));
    }
}

