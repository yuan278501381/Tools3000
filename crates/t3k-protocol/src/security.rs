//! 4 级安全门控 (`L0..L3`)、`gui_only` 强制保护及 L1 敏感凭证硬过滤状态机（零外部正则库依赖）。

use crate::constants::L1_MAX_INSPECT_BYTES;

/// 4 级安全门控等级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SecurityTier {
    /// 公开只读（默认开放，自动脱敏敏感路径）。
    L0,
    /// 敏感只读（剪贴板历史、OCR 文本；默认关闭，需 GUI 显式开启并强制秘钥硬过滤）。
    L1,
    /// 受控配置写入（强制 schema 校验 + 自动回滚快照 + 支持 `--dry-run`）。
    L2,
    /// 高危动作执行（Shell/Lua/宏；严禁自动执行，必须生成 `PendingActionDraft` 交由人类审批）。
    L3,
}

impl SecurityTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L0 => "L0",
            Self::L1 => "L1",
            Self::L2 => "L2",
            Self::L3 => "L3",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "L0" => Some(Self::L0),
            "L1" => Some(Self::L1),
            "L2" => Some(Self::L2),
            "L3" => Some(Self::L3),
            _ => None,
        }
    }
}

/// 强制 `gui_only = true` 的安全敏感配置指针前缀与精确指针（CLI/MCP 写入一律返回 `E_GUI_ONLY_PROTECTED`）。
pub const GUI_ONLY_PROTECTED_PREFIXES: &[&str] = &[
    "/externalApi",
    "/mcp",
    "/security",
    "/audit",
    "/privacy",
    "/policy",
    "/network/airgapMode",
    "/clipboard/dlp",
];

pub const GUI_ONLY_PROTECTED_EXACT_POINTERS: &[&str] = &[
    "/search/pipeToken",
    "/general/autoTheme/systemRegistryConfirmed",
    "/general/autoThemeSystemRegistryConfirmed",
    "/elevation/elevatedCoreEnabled",
];

/// 包含敏感配置或凭据的顶级域祖先指针（整节点覆盖或清空时一律视为触及受保护子树）。
pub const GUI_ONLY_PROTECTED_DOMAIN_ANCESTORS: &[&str] = &[
    "/translate",
    "/ocr",
    "/backup",
    "/feedback",
];

fn normalize_pointer_lower(pointer: &str) -> Option<String> {
    let trimmed = pointer.trim();
    if trimmed.is_empty() {
        return None;
    }
    let trimmed_no_trailing = if trimmed == "/" {
        "/"
    } else {
        trimmed.trim_end_matches('/')
    };
    if trimmed_no_trailing.is_empty() || trimmed_no_trailing == "/" {
        return Some("/".to_string());
    }
    let norm = if trimmed_no_trailing.starts_with('/') {
        trimmed_no_trailing.to_string()
    } else {
        format!("/{trimmed_no_trailing}")
    };
    Some(norm.to_ascii_lowercase())
}

/// 判断指定 JSON Pointer 是否属于 `gui_only` 受保护安全配置项。
pub fn is_gui_only_config_pointer(pointer: &str) -> bool {
    let Some(lower) = normalize_pointer_lower(pointer) else {
        return false;
    };
    if lower == "/" {
        return false;
    }

    for exact in GUI_ONLY_PROTECTED_EXACT_POINTERS {
        let exact_lower = exact.to_ascii_lowercase();
        if lower == exact_lower || lower.starts_with(&format!("{exact_lower}/")) {
            return true;
        }
    }
    for prefix in GUI_ONLY_PROTECTED_PREFIXES {
        let p_lower = prefix.to_ascii_lowercase();
        if lower == p_lower || lower.starts_with(&format!("{p_lower}/")) {
            return true;
        }
    }
    // 任意节点名命中凭据/端点敏感后缀或包含 credential 的字段一律锁定或脱敏
    // 覆盖 openaiApiKey / openaiBaseUrl / customVlmApiKey / customVlmApiKeyEnc / apiEndpoint 等
    for seg in lower.split('/').filter(|s| !s.is_empty()) {
        if seg == "pipetoken"
            || seg == "credentials"
            || seg.ends_with("apikey")
            || seg.ends_with("api_key")
            || seg.ends_with("apikeyenc")
            || seg.ends_with("api_key_enc")
            || seg.ends_with("baseurl")
            || seg.ends_with("base_url")
            || seg.ends_with("endpoint")
            || seg.ends_with("token")
            || seg.ends_with("secret")
            || seg.ends_with("password")
            || seg.ends_with("passphrase")
            || seg.contains("credential")
        {
            return true;
        }
    }
    false
}

/// 双向祖先-后代保护判定：若指针命中受保护项本身，或其为受保护子树/敏感域的祖先节点
/// （如 `/`、`/network`、`/clipboard`、`/general`、`/search`、`/elevation`、`/translate`、`/ocr`），
/// 一律拦截整节点覆写、删除或重置。
pub fn is_gui_only_or_ancestor_pointer(pointer: &str) -> bool {
    if is_gui_only_config_pointer(pointer) {
        return true;
    }
    let Some(lower) = normalize_pointer_lower(pointer) else {
        return false;
    };
    if lower == "/" {
        return true;
    }
    let child_prefix = format!("{lower}/");
    for protected in GUI_ONLY_PROTECTED_PREFIXES
        .iter()
        .chain(GUI_ONLY_PROTECTED_EXACT_POINTERS.iter())
        .chain(GUI_ONLY_PROTECTED_DOMAIN_ANCESTORS.iter())
    {
        let p_lower = protected.to_ascii_lowercase();
        if p_lower == lower || p_lower.starts_with(&child_prefix) {
            return true;
        }
    }
    false
}

/// 已知密码管理器与系统凭据输入窗口进程黑名单（小写比较，覆盖 `.exe` 后缀与无后缀名称）。
pub const PASSWORD_MANAGER_PROCESS_BLACKLIST: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "bitwarden.exe",
    "1password.exe",
    "lastpass.exe",
    "dashlane.exe",
    "enpass.exe",
    "roboform.exe",
    "keeper.exe",
    "protonpass.exe",
    "nordpass.exe",
    "credentialuibroker.exe",
    "consent.exe",
];

/// 判定进程名是否命中密码管理器黑名单（忽略路径前缀与大小写）。
pub fn is_password_manager_process(process_name_or_path: &str) -> bool {
    let trimmed = process_name_or_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    PASSWORD_MANAGER_PROCESS_BLACKLIST
        .iter()
        .any(|&blocked| base == blocked)
}

/// L1 敏感内容硬过滤裁决结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum L1FilterVerdict {
    Allowed,
    BlockedPasswordManager(String),
    BlockedSecretToken(&'static str),
}

impl L1FilterVerdict {
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// 确定性有限状态机扫描文本是否包含高危秘钥 / Token 模式（零外部正则库依赖）。
///
/// 覆盖模式：
/// - `Bearer <token>` / `DeepL-Auth-Key <token>`（大小写不敏感）
/// - `sk-<token>` / `sk-proj-` / `sk-ant-` / `sk_live_` / `sk_test_`
/// - `AKIA<16位大写字母数字>` / `ASIA<16位大写字母数字>`（AWS Access Key）
/// - `LTAI<12+位字母数字>`（阿里云 AccessKey ID）
/// - `AKID<16+位字母数字>`（腾讯云 SecretId）
/// - `-----BEGIN ... PRIVATE KEY-----` / `-----BEGIN PGP PRIVATE KEY BLOCK-----`
/// - `ghp_` / `gho_` / `ghu_` / `ghs_` / `github_pat_` / `glpat-` / `hf_`
/// - `xoxb-` / `xoxp-` / `xoxa-` / `AIza<token>` / DeepL `<uuid>:fx`
/// - `eyJ<hdr>.<payload>.<sig>`（JWT 三段式）
/// - JSON 敏感字段键值（容忍冒号前后任意空白，如 `"apiKey" : "..."`）
pub fn detect_secret_token_pattern(text: &str) -> Option<&'static str> {
    let inspect = if text.len() > L1_MAX_INSPECT_BYTES {
        let mut end = L1_MAX_INSPECT_BYTES;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text
    };
    let bytes = inspect.as_bytes();
    let n = bytes.len();

    // 1. 私钥 PEM 块头硬拦截
    if let Some(pos) = find_ascii_subslice(bytes, b"-----BEGIN ") {
        let rest = &bytes[pos + 11..];
        let line_end = rest.iter().position(|&b| b == b'\n' || b == b'\r').unwrap_or(rest.len());
        let header_line = &rest[..line_end];
        if find_ascii_subslice(header_line, b"PRIVATE KEY-----").is_some()
            || find_ascii_subslice(header_line, b"PRIVATE KEY BLOCK-----").is_some()
        {
            return Some("PRIVATE_KEY_HEADER");
        }
    }

    let mut i = 0usize;
    while i < n {
        // `_` 与 `-` 均视为边界分隔符，确保 `KEY_sk-...` / `token-hf_...` 等边界拼接不漏报
        let at_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();

        // 2. Bearer <token> 与 DeepL-Auth-Key <token>（大小写不敏感）
        if at_boundary && i + 7 < n && bytes[i..i + 7].eq_ignore_ascii_case(b"bearer ") {
            let mut j = i + 7;
            while j < n && bytes[j] == b' ' {
                j += 1;
            }
            let tok_len = scan_token_len(&bytes[j..]);
            if tok_len >= 8 {
                return Some("BEARER_TOKEN");
            }
        }
        if at_boundary && i + 15 < n && bytes[i..i + 15].eq_ignore_ascii_case(b"deepl-auth-key ") {
            let mut j = i + 15;
            while j < n && bytes[j] == b' ' {
                j += 1;
            }
            let tok_len = bytes[j..]
                .iter()
                .take_while(|&&b| is_token_char(b) || b == b':')
                .count();
            if tok_len >= 8 {
                return Some("DEEPL_API_KEY");
            }
        }

        // 3. sk- / sk_live_ / sk_test_
        if at_boundary
            && ((i + 3 < n && &bytes[i..i + 3] == b"sk-")
                || (i + 8 < n && &bytes[i..i + 8] == b"sk_live_")
                || (i + 8 < n && &bytes[i..i + 8] == b"sk_test_"))
        {
            let tok_len = scan_token_len(&bytes[i..]);
            if tok_len >= 14 {
                return Some("SECRET_KEY_PREFIX");
            }
        }

        // 4. AWS AKIA / ASIA Access Key ID (4 + 16 大写字母数字)
        if at_boundary
            && i + 20 <= n
            && (&bytes[i..i + 4] == b"AKIA" || &bytes[i..i + 4] == b"ASIA")
        {
            let key_body = &bytes[i + 4..i + 20];
            let followed_by_boundary =
                i + 20 == n || !bytes[i + 20].is_ascii_alphanumeric();
            if followed_by_boundary
                && key_body
                    .iter()
                    .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Some("AWS_ACCESS_KEY");
            }
        }

        // 4b. 阿里云 LTAI* AccessKey ID (LTAI + >=12 字母数字)
        if at_boundary && i + 16 <= n && &bytes[i..i + 4] == b"LTAI" {
            let body_len = bytes[i + 4..]
                .iter()
                .take_while(|&&b| b.is_ascii_alphanumeric())
                .count();
            if body_len >= 12 {
                return Some("ALIYUN_ACCESS_KEY");
            }
        }

        // 4c. 腾讯云 AKID* SecretId (AKID + >=16 字母数字)
        if at_boundary && i + 20 <= n && &bytes[i..i + 4] == b"AKID" {
            let body_len = bytes[i + 4..]
                .iter()
                .take_while(|&&b| b.is_ascii_alphanumeric())
                .count();
            if body_len >= 16 {
                return Some("TENCENT_SECRET_ID");
            }
        }

        // 5. GitHub / GitLab / Slack / Google / HuggingFace API Key 前缀
        if at_boundary {
            for prefix in [
                b"ghp_".as_slice(),
                b"gho_".as_slice(),
                b"ghu_".as_slice(),
                b"ghs_".as_slice(),
                b"github_pat_".as_slice(),
                b"glpat-".as_slice(),
                b"xoxb-".as_slice(),
                b"xoxp-".as_slice(),
                b"xoxa-".as_slice(),
                b"AIza".as_slice(),
            ] {
                if i + prefix.len() < n && &bytes[i..i + prefix.len()] == prefix {
                    let tok_len = scan_token_len(&bytes[i..]);
                    if tok_len >= prefix.len() + 12 {
                        return Some("PROVIDER_API_TOKEN");
                    }
                }
            }
            if i + 15 <= n && &bytes[i..i + 3] == b"hf_" {
                let body_len = bytes[i + 3..]
                    .iter()
                    .take_while(|&&b| b.is_ascii_alphanumeric())
                    .count();
                let next_is_underscore =
                    i + 3 + body_len < n && bytes[i + 3 + body_len] == b'_';
                if body_len >= 12 && !next_is_underscore {
                    return Some("PROVIDER_API_TOKEN");
                }
            }
        }

        // 5b. DeepL Free API Key (<8hex>-<4hex>-<4hex>-<4hex>-<12hex>:fx)
        if at_boundary && i + 39 <= n && is_deepl_uuid_fx_at(&bytes[i..]) {
            let after = i + 39;
            if after == n || !bytes[after].is_ascii_alphanumeric() {
                return Some("DEEPL_API_KEY");
            }
        }

        // 6. JWT Token (eyJ<b64>.<b64>.<b64>)
        if at_boundary && i + 10 < n && &bytes[i..i + 3] == b"eyJ" && is_jwt_at(&bytes[i..]) {
            return Some("JWT_TOKEN");
        }

        // 7. JSON 敏感字段键值（容忍冒号前后任意空白，如 `"apiKey" : "..."`）
        if bytes[i] == b'"' && has_json_secret_field_at(&bytes[i..]) {
            return Some("JSON_SECRET_FIELD");
        }

        i += 1;
    }

    None
}

/// 执行 L1 剪贴板/OCR 敏感只读硬过滤：命中密码管理器黑名单或秘钥特征时一律阻断。
pub fn filter_l1_sensitive_entry(
    text: &str,
    source_process: Option<&str>,
) -> L1FilterVerdict {
    if let Some(proc_name) = source_process
        && is_password_manager_process(proc_name)
    {
        return L1FilterVerdict::BlockedPasswordManager(proc_name.to_string());
    }
    if let Some(rule) = detect_secret_token_pattern(text) {
        return L1FilterVerdict::BlockedSecretToken(rule);
    }
    L1FilterVerdict::Allowed
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b'+' | b'=')
}

fn scan_token_len(slice: &[u8]) -> usize {
    slice.iter().take_while(|&&b| is_token_char(b)).count()
}

fn is_deepl_uuid_fx_at(slice: &[u8]) -> bool {
    if slice.len() < 39 {
        return false;
    }
    let hex_spans = [(0, 8), (9, 13), (14, 18), (19, 23), (24, 36)];
    let dashes = [8, 13, 18, 23];
    for pos in dashes {
        if slice[pos] != b'-' {
            return false;
        }
    }
    for (s, e) in hex_spans {
        if !slice[s..e].iter().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
    }
    slice[36] == b':' && slice[37..39].eq_ignore_ascii_case(b"fx")
}

fn is_secret_json_key_name(key_lower: &str) -> bool {
    matches!(
        key_lower,
        "apikey"
            | "api_key"
            | "apikeyenc"
            | "api_key_enc"
            | "secret"
            | "secretkey"
            | "secret_key"
            | "accesstoken"
            | "access_token"
            | "refreshtoken"
            | "refresh_token"
            | "clientsecret"
            | "client_secret"
            | "privatekey"
            | "private_key"
            | "password"
            | "passphrase"
            | "authtoken"
            | "auth_token"
            | "bearertoken"
            | "bearer_token"
            | "appsecret"
            | "app_secret"
            | "token"
    )
}

fn has_json_secret_field_at(slice: &[u8]) -> bool {
    if slice.len() < 8 || slice[0] != b'"' {
        return false;
    }
    let mut k_end = 1usize;
    while k_end < slice.len() && k_end <= 32 {
        let b = slice[k_end];
        if b == b'"' {
            break;
        }
        if !b.is_ascii_alphanumeric() && b != b'_' {
            return false;
        }
        k_end += 1;
    }
    if k_end <= 1 || k_end >= slice.len() || slice[k_end] != b'"' {
        return false;
    }
    let Ok(key_str) = core::str::from_utf8(&slice[1..k_end]) else {
        return false;
    };
    let key_lower = key_str.to_ascii_lowercase();
    if !is_secret_json_key_name(&key_lower) {
        return false;
    }

    let mut idx = k_end + 1;
    while idx < slice.len() && slice[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx >= slice.len() || slice[idx] != b':' {
        return false;
    }
    idx += 1;
    while idx < slice.len() && slice[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx >= slice.len() || slice[idx] != b'"' {
        return false;
    }
    let val_start = idx + 1;
    let mut v_idx = val_start;
    let mut escaped = false;
    let max_scan = (val_start + 512).min(slice.len());
    while v_idx < max_scan {
        let b = slice[v_idx];
        if escaped {
            escaped = false;
            v_idx += 1;
            continue;
        }
        if b == b'\\' {
            escaped = true;
            v_idx += 1;
            continue;
        }
        if b == b'\r' || b == b'\n' {
            return false;
        }
        if b == b'"' {
            let val = &slice[val_start..v_idx];
            let min_len = if key_lower == "token" { 8 } else { 6 };
            if val.len() < min_len {
                return false;
            }
            if val.eq_ignore_ascii_case(b"[redacted]")
                || val.eq_ignore_ascii_case(b"true")
                || val.eq_ignore_ascii_case(b"false")
                || val.eq_ignore_ascii_case(b"null")
            {
                return false;
            }
            if let Ok(val_str) = core::str::from_utf8(val) {
                let non_ws: Vec<char> = val_str.chars().filter(|c| !c.is_whitespace()).collect();
                if non_ws.is_empty()
                    || non_ws.iter().all(|&c| {
                        matches!(
                            c,
                            '*' | '\u{2022}' | '\u{25CF}' | '\u{00B7}' | '\u{2219}' | '\u{2217}'
                                | '\u{FF0A}'
                        )
                    })
                {
                    return false;
                }
            }
            return true;
        }
        v_idx += 1;
    }
    false
}

fn find_ascii_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_b64url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn is_jwt_at(slice: &[u8]) -> bool {
    let mut idx = 0usize;
    let mut segments = 0usize;
    for seg in 0..3 {
        let start = idx;
        while idx < slice.len() && is_b64url_char(slice[idx]) {
            idx += 1;
        }
        if idx - start < 4 {
            return false;
        }
        segments += 1;
        if seg < 2 {
            if idx >= slice.len() || slice[idx] != b'.' {
                return false;
            }
            idx += 1;
        }
    }
    segments == 3 && (idx == slice.len() || !is_token_char(slice[idx]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_only_exact_pointers_reject_trailing_slashes_and_subpaths() {
        for ptr in [
            "/general/autoThemeSystemRegistryConfirmed/",
            "/general/autoThemeSystemRegistryConfirmed///",
            "general/autoThemeSystemRegistryConfirmed/",
            "/general/autoThemeSystemRegistryConfirmed/sub",
            "/general/autoTheme/systemRegistryConfirmed/",
            "/elevation/elevatedCoreEnabled/",
            "/search/pipeToken/",
        ] {
            assert!(
                is_gui_only_config_pointer(ptr),
                "expected gui_only protection for '{ptr}'"
            );
        }

        assert!(!is_gui_only_config_pointer(""));
        assert!(!is_gui_only_config_pointer("/"));
        assert!(!is_gui_only_config_pointer("///"));
        assert!(!is_gui_only_config_pointer("/general/theme"));
        assert!(!is_gui_only_config_pointer("/general/theme/"));
    }

    #[test]
    fn gui_only_camelcase_suffixes_and_ancestor_bidirectional_checks() {
        for ptr in [
            "/translate/openaiApiKey",
            "/translate/openaiBaseUrl",
            "/ocr/customVlmApiKey",
            "/ocr/customVlmApiKeyEnc",
            "/ocr/customVlmBaseUrl",
            "/translate/proxyEndpoint",
            "/backup/webdavPassword",
            "/backup/passphrase",
            "/auth/accessToken",
            "/auth/clientSecret",
            "/auth/userCredentialCache",
            "/translate/api_key",
            "/translate/base_url",
        ] {
            assert!(
                is_gui_only_config_pointer(ptr),
                "expected suffix gui_only protection for '{ptr}'"
            );
            assert!(
                is_gui_only_or_ancestor_pointer(ptr),
                "expected ancestor-or-self protection for '{ptr}'"
            );
        }

        // 祖先路径必须受双向保护，且保留 / 与普通叶子的精确区分
        for anc in [
            "/",
            "///",
            "/network",
            "/network/",
            "/clipboard",
            "/general",
            "/general/autoTheme",
            "/search",
            "/elevation",
            "/translate",
            "/ocr",
            "/backup",
            "/feedback",
        ] {
            assert!(
                is_gui_only_or_ancestor_pointer(anc),
                "expected ancestor protection for '{anc}'"
            );
        }

        // 常规叶节点配置不得被误判为受保护指针或祖先
        for safe in [
            "",
            "/general/theme",
            "/general/language",
            "/translate/targetLang",
            "/ocr/enabled",
            "/capture/enabled",
            "/hotkeys/Toggle Search",
        ] {
            assert!(
                !is_gui_only_config_pointer(safe),
                "unexpected gui_only false positive for '{safe}'"
            );
            assert!(
                !is_gui_only_or_ancestor_pointer(safe),
                "unexpected ancestor false positive for '{safe}'"
            );
        }
    }

    #[test]
    fn l1_secret_detection_covers_boundary_cloud_providers_and_json_whitespace() {
        // `_` / `-` 边界分隔符号前缀 Token（运行时动态拼接，避免源码字面量触发 Secret Scanning 误报）
        let fake_sk = format!("MY_KEY_{}{}", "sk-proj-", "1234567890abcdef");
        let fake_ghp = format!("token-{}{}", "ghp_", "1234567890abcdefghij");
        let fake_aws = format!("aws_{}{}_prod", "AKIA", "IOSFODNN7EXAMPLE");
        assert!(detect_secret_token_pattern(&fake_sk).is_some());
        assert!(detect_secret_token_pattern(&fake_ghp).is_some());
        assert!(detect_secret_token_pattern(&fake_aws).is_some());

        // 阿里云 LTAI* / 腾讯云 AKID* / DeepL / GitLab glpat- / HuggingFace hf_
        let fake_aliyun = format!("aliyun={}{}", "LTAI", "5t7K9mN2pQ4xR8vW1yZ3");
        assert_eq!(
            detect_secret_token_pattern(&fake_aliyun),
            Some("ALIYUN_ACCESS_KEY")
        );
        let fake_tencent = format!("tencent: {}{}", "AKID", "z8krbsJ5yKBZQpn74WFkmLPx3example");
        assert_eq!(
            detect_secret_token_pattern(&fake_tencent),
            Some("TENCENT_SECRET_ID")
        );
        let fake_deepl_uuid = format!("{}-{}-{}-{}-{}:fx", "12345678", "1234", "1234", "1234", "1234567890ab");
        assert_eq!(
            detect_secret_token_pattern(&format!("DeepL-Auth-Key {fake_deepl_uuid}")),
            Some("DEEPL_API_KEY")
        );
        assert_eq!(
            detect_secret_token_pattern(&format!("key={fake_deepl_uuid}")),
            Some("DEEPL_API_KEY")
        );
        let fake_gitlab = format!("{}{}", "glpat-", "1234567890abcdefghij");
        assert_eq!(
            detect_secret_token_pattern(&fake_gitlab),
            Some("PROVIDER_API_TOKEN")
        );
        let fake_hf = format!("env_{}{}", "hf_", "aBcDeFgHiJkLmNoPqRsTuVwXyZ");
        assert_eq!(
            detect_secret_token_pattern(&fake_hf),
            Some("PROVIDER_API_TOKEN")
        );
        // 避免误伤正常蛇形命名
        assert_eq!(detect_secret_token_pattern("hf_configuration_file"), None);

        // JSON 冒号前后任意空白容忍
        assert_eq!(
            detect_secret_token_pattern(r#"{"apiKey" : "my-provider-secret-123"}"#),
            Some("JSON_SECRET_FIELD")
        );
        assert_eq!(
            detect_secret_token_pattern("{\"api_key\"\t:\n\"custom_secret_value_99\"}"),
            Some("JSON_SECRET_FIELD")
        );
        // 已脱敏/掩码/空串不得误判
        assert_eq!(detect_secret_token_pattern(r#"{"apiKey" : "[REDACTED]"}"#), None);
        assert_eq!(detect_secret_token_pattern(r#"{"apiKey" : "********"}"#), None);
        assert_eq!(detect_secret_token_pattern(r#"{"apiKey" : ""}"#), None);
    }
}
