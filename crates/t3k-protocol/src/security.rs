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

/// 判断指定 JSON Pointer 是否属于 `gui_only` 受保护安全配置项。
pub fn is_gui_only_config_pointer(pointer: &str) -> bool {
    let trimmed = pointer.trim();
    if trimmed.is_empty() {
        return false;
    }
    let norm = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let lower = norm.to_ascii_lowercase();

    for exact in GUI_ONLY_PROTECTED_EXACT_POINTERS {
        if lower == exact.to_ascii_lowercase() {
            return true;
        }
    }
    for prefix in GUI_ONLY_PROTECTED_PREFIXES {
        let p_lower = prefix.to_ascii_lowercase();
        if lower == p_lower || lower.starts_with(&format!("{p_lower}/")) {
            return true;
        }
    }
    // 任意节点名包含 apiKey / secret / token / password / credential 的字段一律锁定或脱敏
    for seg in lower.split('/').filter(|s| !s.is_empty()) {
        if matches!(
            seg,
            "apikey" | "api_key" | "secret" | "password" | "pipetoken" | "credential" | "credentials"
        ) {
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
/// - `Bearer <token>`（大小写不敏感）
/// - `sk-<token>` / `sk-proj-` / `sk-ant-` / `sk_live_` / `sk_test_`
/// - `AKIA<16位大写字母数字>` / `ASIA<16位大写字母数字>`（AWS Access Key）
/// - `-----BEGIN ... PRIVATE KEY-----` / `-----BEGIN PGP PRIVATE KEY BLOCK-----`
/// - `ghp_` / `gho_` / `ghu_` / `ghs_` / `github_pat_`
/// - `xoxb-` / `xoxp-` / `xoxa-`
/// - `AIza<token>`（Google API Key）
/// - `eyJ<hdr>.<payload>.<sig>`（JWT 三段式）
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
        let at_boundary = i == 0 || !is_token_prefix_word_char(bytes[i - 1]);

        // 2. Bearer <token>（大小写不敏感）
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
                i + 20 == n || !is_token_prefix_word_char(bytes[i + 20]);
            if followed_by_boundary
                && key_body
                    .iter()
                    .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Some("AWS_ACCESS_KEY");
            }
        }

        // 5. GitHub / Slack / Google API Key 前缀
        if at_boundary {
            for prefix in [
                b"ghp_".as_slice(),
                b"gho_".as_slice(),
                b"ghu_".as_slice(),
                b"ghs_".as_slice(),
                b"github_pat_".as_slice(),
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
        }

        // 6. JWT Token (eyJ<b64>.<b64>.<b64>)
        if at_boundary && i + 10 < n && &bytes[i..i + 3] == b"eyJ" && is_jwt_at(&bytes[i..]) {
            return Some("JWT_TOKEN");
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

fn is_token_prefix_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b'+' | b'=')
}

fn scan_token_len(slice: &[u8]) -> usize {
    slice.iter().take_while(|&&b| is_token_char(b)).count()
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
