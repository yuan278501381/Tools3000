// ─────────────────────────────────────────────────────────────────────────────
// search/url_direct.rs — 搜索框网址直达识别（复制网址 → 粘贴 → Enter 直接打开）
// ─────────────────────────────────────────────────────────────────────────────
//
// 对应用户诉求：复制一个网页地址后经 alt+空格 唤出搜索框，粘贴后回车希望直达
// 该网页，而不是把整串网址交给 Bing 当关键词搜索。
//
// 识别策略刻意保守（宁可漏报、绝不误报）：
//   1. 以 http:// 或 https:// 开头且主机段合法的完整 URL → 经 `url` crate 标准
//      解析后原样直达（端口范围、域名结构等由解析器把关）；
//   2. 无协议的裸域名仅在末段是真实公共顶级域（`tld` crate IANA 数据库，
//      含 IDN 形如 例子.中国 的 punycode 项）时才识别为 https://，避免
//      `main.cpp`、`notes.txt`、`v1.7.0` 等常见文件名/版本号被误判成网址；
//   3. 任何含空白、反斜杠、控制字符或 URL 非法字符的输入一律不识别，
//      让其照常走文件名检索与网页搜索次选路径。

use super::visual_category_for_ext;
use url::Url;

/// 输入中出现即绝不识别为网址的字符（反斜杠/引号/尖括号/竖线/花括号/反引号）
const ILLEGAL_QUERY_CHARS: &[char] = &['\\', '"', '<', '>', '|', '{', '}', '`'];

/// 若输入以 http(s)://（大小写不敏感）开头，返回 scheme 之后的部分
fn http_url_rest(input: &str) -> Option<&str> {
    let (scheme, rest) = input.split_once("://")?;
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")).then_some(rest)
}

/// 判定搜索框输入是否可作为“网址直达”，返回可直接交给默认浏览器打开的 http(s) URL。
pub fn parse_direct_url_query(raw: &str) -> Option<String> {
    let q = raw.trim();
    if q.len() < 6 || q.len() > 2048 {
        return None;
    }
    // URL 非法字符与控制字符一律拒绝（空白天然拒绝粘贴整段文本）
    if q.contains(ILLEGAL_QUERY_CHARS) || q.chars().any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }

    let explicit = http_url_rest(q);
    let rest = explicit.unwrap_or(q);
    // 不依赖 URL 解析器对缺失主机、多余斜杠等输入的自动修复，先做形态校验
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return None;
    }

    let url = if explicit.is_some() {
        Url::parse(q).ok()?
    } else {
        // 只推断有公开顶级域名的地址，避免将普通关键词、文件名、版本号等交给浏览器。
        if !authority.contains('.')
            || (q == authority && visual_category_for_ext(q, false) != "file")
        {
            return None;
        }
        let url = Url::parse(&format!("https://{q}")).ok()?;
        let (_, suffix) = url.domain()?.trim_end_matches('.').rsplit_once('.')?;
        if !tld::exist(suffix) {
            return None;
        }
        url
    };

    // 域名结构逐标签校验（长度、空标签、连字符位置），杜绝 `-bad.com`、`bad..com` 等
    if let Some(domain) = url.domain() {
        let domain = domain.strip_suffix('.').unwrap_or(domain);
        if domain.len() > 253
            || !domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return None;
        }
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_http_urls_open_directly() {
        for (input, expected) in [
            (
                "https://github.com/yuan278501381/Tools3000",
                "https://github.com/yuan278501381/Tools3000",
            ),
            ("http://example.com", "http://example.com/"),
            // scheme 与主机统一规范化为小写，路径保留原样
            ("HTTPS://EXAMPLE.COM/PATH", "https://example.com/PATH"),
            (
                "  https://www.bing.com/search?q=rust+gpui  ",
                "https://www.bing.com/search?q=rust+gpui",
            ),
            (
                "http://localhost:3000/preview",
                "http://localhost:3000/preview",
            ),
            ("http://localhost:3000/docs", "http://localhost:3000/docs"),
            ("http://[::1]:8080/", "http://[::1]:8080/"),
            // 超范围端口被 url 解析器拒绝
        ] {
            assert_eq!(
                parse_direct_url_query(input),
                Some(expected.to_string()),
                "{input}"
            );
        }
    }

    #[test]
    fn bare_trusted_domains_normalize_to_https() {
        for (input, expected) in [
            (
                "github.com/yuan278501381/Tools3000",
                "https://github.com/yuan278501381/Tools3000",
            ),
            ("www.bing.com", "https://www.bing.com/"),
            ("tools3000.dev", "https://tools3000.dev/"),
            ("example.org", "https://example.org/"),
            (
                "example.com:8443/a%20b?q=a+b&n=2#Top",
                "https://example.com:8443/a%20b?q=a+b&n=2#Top",
            ),
            // IDN 国际化域名：tld 库 IANA 表含 punycode 项
            (
                "例子.中国/目录",
                "https://xn--fsqu00a.xn--fiqs8s/%E7%9B%AE%E5%BD%95",
            ),
        ] {
            assert_eq!(
                parse_direct_url_query(input),
                Some(expected.to_string()),
                "{input}"
            );
        }
    }

    #[test]
    fn filenames_and_versions_are_never_treated_as_urls() {
        for input in [
            "main.cpp",
            "notes.txt",
            "v1.7.0",
            "report 2026.docx",
            "配置说明.json",
            "report.pdf",
            "README.md",
            "main.rs",
            "archive.zip",
        ] {
            assert_eq!(parse_direct_url_query(input), None, "{input}");
        }
    }

    #[test]
    fn search_keywords_and_paths_are_never_treated_as_urls() {
        for input in [
            "rust gpui",
            "C:\\Users\\test\\file.txt",
            "C:/Docs/example.com",
            "ext:png",
            "192.168.1", // 末段非真实 TLD
            "a.b",
            "github",
            "find example.com",
            "1.2.3",
            "*.com",
            "file:example.com",
            "bi github.com",
            "ftp://example.com",
            "javascript:alert(1)",
            "file:///C:/example.com",
            "\\\\server\\share",
        ] {
            assert_eq!(parse_direct_url_query(input), None, "{input}");
        }
    }

    #[test]
    fn malformed_inputs_are_rejected() {
        for input in [
            "",
            "https://",
            "http:// bad host",
            "https://exa\"mple.com",
            "github.com/a b",
            "https://host:port",
            "https:///example.com",
            "http://example.com:99999", // 端口超范围
            "example.com:99999",        // 裸域名同样被端口范围拒绝
            "example.com:abc",
            "a@example.com", // userinfo 不交给浏览器
            "https://a\nb.com",
            "bad..com",
            "-bad.com",
            "https://example.com more",
        ] {
            assert_eq!(parse_direct_url_query(input), None, "{input:?}");
        }
    }
}
