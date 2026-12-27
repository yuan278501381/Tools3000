// ─────────────────────────────────────────────────────────────────────────────
// search/url_direct.rs — 搜索框网址直达识别（复制网址 → 粘贴 → Enter 直接打开）
// ─────────────────────────────────────────────────────────────────────────────
//
// 对应用户诉求：复制一个网页地址后经 alt+空格 唤出搜索框，粘贴后回车希望直达
// 该网页，而不是把整串网址交给 Bing 当关键词搜索。
//
// 识别策略刻意保守（宁可漏报、绝不误报）：
//   1. 以 http:// 或 https:// 开头且主机段合法的完整 URL → 原样直达；
//   2. 无协议的裸域名仅当末段顶级域落在可信白名单内才识别，
//      避免 `main.cpp`、`notes.txt`、`v1.7.0` 等常见文件名/版本号被误判成网址；
//   3. 任何含空白、反斜杠、控制字符或 URL 非法字符的输入一律不识别，
//      让其照常走文件名检索与网页搜索次选路径。

/// 裸域名识别信任的公共顶级域白名单（全小写）。列表覆盖通用与项目用户群高频 TLD。
const BARE_DOMAIN_TRUSTED_TLDS: &[&str] = &[
    "com", "org", "net", "edu", "gov", "mil", "int", //
    "io", "dev", "app", "ai", "co", "me", "tv", "cc", "so", "to", //
    "info", "biz", "xyz", "site", "online", "top", "tech", "cloud", "page", "blog", "shop",
    "store", "live", "news", "wiki", "club", "fun", "pro", "plus", "one", "now", "new", //
    "cn", "tw", "hk", "jp", "kr", "de", "fr", "it", "es", "pt", "nl", "be", "pl", "ru", "ua",
    "cz", "se", "no", "fi", "dk", "at", "ch", "tr", "in", "id", "vn", "br", "mx", "ar", "ca",
    "au", "nz", "za", "sg", "my", "th", "ph", "uk", "us", "eu",
];

/// URL 主机段合法字符（字母数字、点、连字符、下划线；端口冒号在剥离后另行校验）
fn is_host_char(ch: u8) -> bool {
    ch.is_ascii_alphanumeric() || ch == b'.' || ch == b'-' || ch == b'_'
}

/// 校验剥离端口后的主机段：非空、字符合法、不以点/连字符开头结尾、无连续点
fn is_valid_host(host: &str) -> bool {
    let host = host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host); // IPv6 字面量 [::1] 形式放行
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if !host.bytes().all(is_host_char) {
        return false;
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    true
}

/// 校验带可选端口的主机段（`host[:port]`）
fn is_valid_host_with_port(authority: &str) -> bool {
    match authority.split_once(':') {
        None => is_valid_host(authority),
        Some((host, port)) => {
            !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && is_valid_host(host)
        }
    }
}

/// 校验完整 URL 的主机段：取到第一个 `/ ? #` 之前的部分
fn is_valid_url_authority(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && is_valid_host_with_port(authority)
}

/// 判定搜索框输入是否可作为“网址直达”，返回可直接交给默认浏览器打开的 http(s) URL。
pub fn parse_direct_url_query(raw: &str) -> Option<String> {
    let q = raw.trim();
    if q.len() < 6 || q.len() > 2048 {
        return None;
    }
    // URL 非法字符与控制字符一律拒绝（空白天然拒绝粘贴整段文本）
    if q.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '"' | '<' | '>' | '|' | '{' | '}' | '\\' | '`')
    }) {
        return None;
    }
    let lower = q.to_ascii_lowercase();

    // 1) 完整 URL：http(s):// 开头且主机段合法，原样直达（保留用户输入的大小写与路径）
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        if is_valid_url_authority(rest) {
            return Some(q.to_string());
        }
        return None;
    }

    // 2) 裸域名：`github.com/yuan278501381/Tools3000` / `www.bing.com/search?q=x`
    //    仅当主机末段顶级域落在可信白名单内才识别，规范化为 https://
    let authority = lower.split(['/', '?', '#']).next().unwrap_or("");
    let tld = match authority.rsplit_once('.') {
        Some((_, tld)) => tld,
        None => return None,
    };
    if !BARE_DOMAIN_TRUSTED_TLDS.iter().any(|t| *t == tld) {
        return None;
    }
    if !is_valid_host_with_port(authority) {
        return None;
    }
    // 其余部分（路径/查询）仅允许 URL 安全字符，杜绝把任意字符串包装成 https 链接
    let tail = &q[authority.len()..];
    if tail
        .bytes()
        .any(|b| !(b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b)))
    {
        return None;
    }
    Some(format!("https://{q}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_http_urls_open_directly() {
        assert_eq!(
            parse_direct_url_query("https://github.com/yuan278501381/Tools3000"),
            Some("https://github.com/yuan278501381/Tools3000".to_string())
        );
        assert_eq!(
            parse_direct_url_query("http://example.com"),
            Some("http://example.com".to_string())
        );
        assert_eq!(
            parse_direct_url_query("HTTPS://EXAMPLE.COM/PATH"),
            Some("HTTPS://EXAMPLE.COM/PATH".to_string())
        );
        assert_eq!(
            parse_direct_url_query("  https://www.bing.com/search?q=rust+gpui  "),
            Some("https://www.bing.com/search?q=rust+gpui".to_string())
        );
        assert_eq!(
            parse_direct_url_query("http://localhost:3000/preview"),
            Some("http://localhost:3000/preview".to_string())
        );
    }

    #[test]
    fn bare_trusted_domains_normalize_to_https() {
        assert_eq!(
            parse_direct_url_query("github.com/yuan278501381/Tools3000"),
            Some("https://github.com/yuan278501381/Tools3000".to_string())
        );
        assert_eq!(
            parse_direct_url_query("www.bing.com"),
            Some("https://www.bing.com".to_string())
        );
        assert_eq!(
            parse_direct_url_query("tools3000.dev"),
            Some("https://tools3000.dev".to_string())
        );
    }

    #[test]
    fn filenames_and_versions_are_never_treated_as_urls() {
        assert_eq!(parse_direct_url_query("main.cpp"), None);
        assert_eq!(parse_direct_url_query("notes.txt"), None);
        assert_eq!(parse_direct_url_query("v1.7.0"), None);
        assert_eq!(parse_direct_url_query("report 2026.docx"), None);
        assert_eq!(parse_direct_url_query("配置说明.json"), None);
    }

    #[test]
    fn search_keywords_and_paths_are_never_treated_as_urls() {
        assert_eq!(parse_direct_url_query("rust gpui"), None);
        assert_eq!(parse_direct_url_query("C:\\Users\\test\\file.txt"), None);
        assert_eq!(parse_direct_url_query("ext:png"), None);
        assert_eq!(parse_direct_url_query("192.168.1"), None); // 无可信 TLD
        assert_eq!(parse_direct_url_query("a.b"), None);
    }

    #[test]
    fn malformed_inputs_are_rejected() {
        assert_eq!(parse_direct_url_query(""), None);
        assert_eq!(parse_direct_url_query("https://"), None);
        assert_eq!(parse_direct_url_query("http:// bad host"), None);
        assert_eq!(parse_direct_url_query("https://exa\"mple.com"), None);
        assert_eq!(parse_direct_url_query("github.com/a b"), None);
        assert_eq!(parse_direct_url_query("https://host:port"), None);
        assert_eq!(parse_direct_url_query("ftp://example.com"), None);
    }
}
