//! 10 维确定性本地隐私脱敏引擎。
//!
//! 覆盖 10 大敏感维度：
//! 1. Windows 用户名路径（含中英文及非 ASCII 用户名）
//! 2. URL 内嵌凭据（`https://user:pass@host`）
//! 3. JWT & Bearer Token
//! 4. 主流平台 API Key（GitHub / OpenAI / Anthropic / AWS / Slack）
//! 5. 通用敏感键值对与 Cookie / Set-Cookie 凭据
//! 6. 电子邮箱地址
//! 7. Windows 账户 SID（`S-1-5-21-...`）
//! 8. 非回环 IPv4 地址（**严格放行 `127.0.0.1` / `0.0.0.0` 并精准豁免四段版本号如 `1.7.25.0`**）
//! 9. 中国大陆 11 位手机号（防误伤长数字串）
//! 10. 18 位中国大陆居民身份证号

use std::sync::OnceLock;

use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};

/// 脱敏执行结果报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactionReport {
    pub redacted_text: String,
    pub total_replacements: u32,
}

struct RedactorRegexSet {
    win_user_path: Regex,
    url_creds: Regex,
    bearer_token: Regex,
    jwt_token: Regex,
    api_keys: Regex,
    cookie_header: Regex,
    secret_kv: Regex,
    email: Regex,
    win_sid: Regex,
    ipv4: Regex,
    version_key_prefix: Regex,
    cn_phone: Regex,
    cn_id_card: Regex,
}

fn regex_set() -> &'static RedactorRegexSet {
    static SET: OnceLock<RedactorRegexSet> = OnceLock::new();
    SET.get_or_init(|| RedactorRegexSet {
        win_user_path: Regex::new(r#"(?i)([A-Za-z]:[/\\]Users[/\\])([^/\\\r\n\t"':*?<>|]+)"#)
            .expect("valid win_user_path regex"),
        url_creds: Regex::new(r"(?i)(https?://)([^/\s:@]+):([^/\s@]+)@")
            .expect("valid url_creds regex"),
        bearer_token: Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9\-._~+/]+=*")
            .expect("valid bearer_token regex"),
        jwt_token: Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b")
            .expect("valid jwt_token regex"),
        api_keys: Regex::new(
            r"\b(?:ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9\-_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{16,})\b",
        )
        .expect("valid api_keys regex"),
        cookie_header: Regex::new(r"(?i)((?:set-)?cookie\s*[:=]\s*)([^\r\n]+)")
            .expect("valid cookie_header regex"),
        secret_kv: Regex::new(
            r#"(?i)((?:password|passwd|secret|api[_-]?key|access[_-]?token|refresh[_-]?token|authorization)\s*[:=]\s*["']?)([^"'\s,;}\r\n]{4,})"#,
        )
        .expect("valid secret_kv regex"),
        email: Regex::new(r"\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b")
            .expect("valid email regex"),
        win_sid: Regex::new(r"\bS-1-5-21-\d+-\d+-\d+-\d+\b").expect("valid win_sid regex"),
        ipv4: Regex::new(
            r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b",
        )
        .expect("valid ipv4 regex"),
        version_key_prefix: Regex::new(
            r#"(?:file|product|app|module|os|driver|kernel|tools3000|release)?\s*(?:version|ver|build|release)\s*["']?\s*[:=\s\(]+\s*["']?v?$"#,
        )
        .expect("valid version_key_prefix regex"),
        cn_phone: Regex::new(r"(^|[^0-9])(1[3-9]\d{9})($|[^0-9])").expect("valid cn_phone regex"),
        cn_id_card: Regex::new(
            r"(^|[^0-9])([1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[0-9Xx])($|[^0-9])",
        )
        .expect("valid cn_id_card regex"),
    })
}

fn apply_regex_replace(
    text: &mut String,
    total: &mut u32,
    re: &Regex,
    replacer: impl Fn(&Captures<'_>) -> String,
) {
    let mut count = 0u32;
    let replaced = re.replace_all(text, |caps: &Captures<'_>| {
        count = count.saturating_add(1);
        replacer(caps)
    });
    if count > 0 {
        *text = replaced.into_owned();
        *total = total.saturating_add(count);
    }
}

/// 判断命中的四段数字是否为软件/系统/模块版本号（绝不误脱敏为 IPv4）。
fn is_four_part_version_token(
    text: &str,
    match_start: usize,
    match_end: usize,
    ip_str: &str,
    version_key_re: &Regex,
) -> bool {
    let bytes = text.as_bytes();

    // 1. 显式 v/V 前缀（如 v1.7.25.0）
    if match_start > 0 {
        let prev = bytes[match_start - 1];
        if (prev == b'v' || prev == b'V')
            && (match_start == 1 || !bytes[match_start - 2].is_ascii_alphanumeric())
        {
            return true;
        }
    }

    // 取前方最多 64 字节 UTF-8 安全上下文
    let mut prefix_start = match_start.saturating_sub(64);
    while prefix_start < match_start && !text.is_char_boundary(prefix_start) {
        prefix_start += 1;
    }
    let prefix_low = text[prefix_start..match_start].to_ascii_lowercase();

    // 2. 括号内紧跟可执行/DLL/SYS 或 WER 崩溃字段上下文：如 Tools3000_Service.exe (1.7.25.0)
    if match_start > 0
        && bytes[match_start - 1] == b'('
        && match_end < bytes.len()
        && bytes[match_end] == b')'
        && (prefix_low.contains(".exe")
            || prefix_low.contains(".dll")
            || prefix_low.contains(".sys")
            || prefix_low.contains("process=")
            || prefix_low.contains("faultmodule=")
            || prefix_low.contains("module=")
            || prefix_low.contains("version"))
    {
        return true;
    }

    // 3. 行内显式 version / ver / build / appVersion / Tools3000 版本上下文
    if version_key_re.is_match(&prefix_low) {
        return true;
    }
    if prefix_low.trim_end().ends_with("tools3000") || prefix_low.trim_end().ends_with("tools3000:") {
        return true;
    }

    // 4. 裸四段软件版本号结构豁免（例如单独出现的 "1.7.25.0" / "2.0.1.0"）：
    // 首段在 0..=9 且末段为 0（排除所有 RFC 1918 私网 10.x / 172.16-31.x / 192.168.x 与真实公网主机地址）
    let mut octets = ip_str.split('.').filter_map(|s| s.parse::<u8>().ok());
    if let (Some(a), Some(_b), Some(_c), Some(d)) =
        (octets.next(), octets.next(), octets.next(), octets.next())
        && a <= 9
        && d == 0
    {
        return true;
    }

    false
}

/// 对任意文本执行 10 维确定性本地隐私脱敏。
pub fn redact_sensitive_text(input: &str) -> RedactionReport {
    if input.is_empty() {
        return RedactionReport::default();
    }

    let set = regex_set();
    let mut text = input.to_string();
    let mut total = 0u32;

    // 1. Windows 用户目录路径
    apply_regex_replace(&mut text, &mut total, &set.win_user_path, |c| {
        format!("{}<USER>", &c[1])
    });

    // 2. URL 内嵌凭据
    apply_regex_replace(&mut text, &mut total, &set.url_creds, |c| {
        format!("{}[REDACTED_CRED]@", &c[1])
    });

    // 3. Bearer Token & JWT
    apply_regex_replace(&mut text, &mut total, &set.bearer_token, |c| {
        format!("{}[REDACTED_TOKEN]", &c[1])
    });
    apply_regex_replace(&mut text, &mut total, &set.jwt_token, |_| {
        "[REDACTED_TOKEN]".to_string()
    });

    // 4. 主流平台 API Key
    apply_regex_replace(&mut text, &mut total, &set.api_keys, |_| {
        "[REDACTED_KEY]".to_string()
    });

    // 5. Cookie / Set-Cookie 与通用敏感键值对
    apply_regex_replace(&mut text, &mut total, &set.cookie_header, |c| {
        format!("{}[REDACTED_COOKIE]", &c[1])
    });
    apply_regex_replace(&mut text, &mut total, &set.secret_kv, |c| {
        format!("{}[REDACTED_SECRET]", &c[1])
    });

    // 6. 电子邮箱
    apply_regex_replace(&mut text, &mut total, &set.email, |_| {
        "[REDACTED_EMAIL]".to_string()
    });

    // 7. Windows SID
    apply_regex_replace(&mut text, &mut total, &set.win_sid, |_| {
        "S-1-5-21-[REDACTED_SID]".to_string()
    });

    // 8. 非回环 IPv4（放行 127.0.0.1 / 0.0.0.0 与四段版本号）
    {
        let snapshot = text.clone();
        let mut out = String::with_capacity(snapshot.len());
        let mut last = 0usize;
        let mut ip_replacements = 0u32;
        for m in set.ipv4.find_iter(&snapshot) {
            let ip = m.as_str();
            if ip == "127.0.0.1"
                || ip == "0.0.0.0"
                || is_four_part_version_token(
                    &snapshot,
                    m.start(),
                    m.end(),
                    ip,
                    &set.version_key_prefix,
                )
            {
                continue;
            }
            out.push_str(&snapshot[last..m.start()]);
            out.push_str("[REDACTED_IP]");
            last = m.end();
            ip_replacements = ip_replacements.saturating_add(1);
        }
        if ip_replacements > 0 {
            out.push_str(&snapshot[last..]);
            text = out;
            total = total.saturating_add(ip_replacements);
        }
    }

    // 9. 中国大陆 11 位手机号（循环匹配防相邻边界共享分隔符漏脱敏）
    loop {
        let before = total;
        apply_regex_replace(&mut text, &mut total, &set.cn_phone, |c| {
            format!("{}[REDACTED_PHONE]{}", &c[1], &c[3])
        });
        if total == before {
            break;
        }
    }

    // 10. 18 位中国大陆居民身份证号
    loop {
        let before = total;
        apply_regex_replace(&mut text, &mut total, &set.cn_id_card, |c| {
            format!("{}[REDACTED_ID]{}", &c[1], &c[3])
        });
        if total == before {
            break;
        }
    }

    RedactionReport {
        redacted_text: text,
        total_replacements: total,
    }
}
