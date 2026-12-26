//! 浏览器敏感凭据/会话文件与系统机密目录零句柄触碰守卫（SSOT，零堆分配）。
//!
//! 100% 对齐 `src/service/SensitivePathGuard.h`：
//! 29 个浏览器/凭据敏感文件名 + 30 个主流浏览器/Windows DPAPI 机密目录边界匹配。

/// 29 个浏览器密码/Cookie/密钥或系统机密数据库文件名（全小写 ASCII）。
pub const SENSITIVE_CREDENTIAL_FILE_NAMES: [&str; 29] = [
    // Chromium / Chrome / Edge / Brave / Vivaldi / Opera / Yandex
    "login data",
    "login data-journal",
    "login data-wal",
    "login data-shm",
    "login data for account",
    "login data for account-journal",
    "login data for account-wal",
    "login data for account-shm",
    "web data",
    "web data-journal",
    "cookies",
    "cookies-journal",
    "local state",
    "ya passman data",
    "ya passman data-journal",
    // Firefox / Waterfox / LibreWolf / Zen / Thunderbird
    "logins.json",
    "logins-backup.json",
    "logins-backup.json.tmp",
    "key4.db",
    "key3.db",
    "cert9.db",
    "cert8.db",
    "cookies.sqlite",
    "cookies.sqlite-wal",
    "cookies.sqlite-shm",
    "formhistory.sqlite",
    "signons.sqlite",
    // Opera legacy & generic credential vaults
    "wand.dat",
    "vault.db",
];

/// 30 个主流浏览器用户配置数据或 Windows 系统凭据目录标记（严格路径段边界匹配）。
pub const SENSITIVE_CREDENTIAL_DIR_MARKERS: [&str; 30] = [
    // Chromium family
    r"\google\chrome\user data",
    r"\google\chrome beta\user data",
    r"\google\chrome dev\user data",
    r"\google\chrome sxs\user data",
    r"\microsoft\edge\user data",
    r"\microsoft\edge beta\user data",
    r"\microsoft\edge dev\user data",
    r"\microsoft\edge sxs\user data",
    r"\bravesoftware\brave-browser\user data",
    r"\vivaldi\user data",
    r"\chromium\user data",
    r"\opera software\opera stable",
    r"\opera software\opera gx stable",
    r"\opera software\opera next",
    r"\yandex\yandexbrowser\user data",
    r"\360chrome\chrome\user data",
    r"\360se6\user data",
    r"\centbrowser\user data",
    r"\arc\user data",
    r"\tor browser",
    // Gecko / Firefox family
    r"\mozilla\firefox\profiles",
    r"\waterfox\profiles",
    r"\librewolf\profiles",
    r"\zen\profiles",
    r"\pale moon\profiles",
    r"\thunderbird\profiles",
    // Windows Credential Manager / DPAPI / Vault
    r"\microsoft\credentials",
    r"\microsoft\vault",
    r"\microsoft\protect",
    r"\microsoft\crypto",
];

#[inline]
const fn is_separator_byte(b: u8) -> bool {
    b == b'\\' || b == b'/'
}

#[inline]
const fn normalize_ascii_path_byte(b: u8) -> u8 {
    if b == b'/' {
        b'\\'
    } else if b >= b'A' && b <= b'Z' {
        b + (b'a' - b'A')
    } else {
        b
    }
}

/// 零分配快速判定文件名是否为浏览器密码/Cookie/密钥或系统机密数据库。
pub fn is_sensitive_credential_file_name(file_name: &str) -> bool {
    if file_name.is_empty() || file_name.len() > 64 {
        return false;
    }
    SENSITIVE_CREDENTIAL_FILE_NAMES
        .iter()
        .any(|candidate| file_name.eq_ignore_ascii_case(candidate))
}

/// 零分配路径边界匹配（marker 为纯 ASCII 小写且以 `\` 开头）。
pub fn contains_path_marker_ignore_case(full_path: &str, lower_marker: &str) -> bool {
    let hay = full_path.as_bytes();
    let needle = lower_marker.as_bytes();
    if needle.is_empty() || hay.len() < needle.len() {
        return false;
    }
    let max_start = hay.len() - needle.len();
    let first = needle[0];
    let mut i = 0;
    while i <= max_start {
        if normalize_ascii_path_byte(hay[i]) == first {
            let mut matched = true;
            let mut j = 1;
            while j < needle.len() {
                if normalize_ascii_path_byte(hay[i + j]) != needle[j] {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                let after = i + needle.len();
                if after == hay.len() || is_separator_byte(hay[after]) {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

/// 零分配判定完整目录或文件路径是否位于主流浏览器用户配置数据或 Windows 凭据目录。
pub fn is_sensitive_credential_directory_path(full_path: &str) -> bool {
    if full_path.len() < 12 {
        return false;
    }
    SENSITIVE_CREDENTIAL_DIR_MARKERS
        .iter()
        .any(|marker| contains_path_marker_ignore_case(full_path, marker))
}

/// 联合文件名与目录边界判定是否应零句柄跳过。
pub fn is_sensitive_credential_path(full_path: &str) -> bool {
    if full_path.is_empty() {
        return false;
    }
    let tail = match full_path.rfind(['\\', '/']) {
        Some(pos) => &full_path[pos + 1..],
        None => full_path,
    };
    is_sensitive_credential_file_name(tail) || is_sensitive_credential_directory_path(full_path)
}

/// 联合文件名与父/完整路径判定是否禁止元数据句柄触碰。
pub fn should_skip_metadata_handle_touch(file_name: &str, full_or_parent_path: &str) -> bool {
    is_sensitive_credential_file_name(file_name)
        || is_sensitive_credential_directory_path(full_or_parent_path)
}
