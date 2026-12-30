//! 同用户 / Medium-IL 命名管道 SDDL 校验与安全构造（Fail-Closed，防 SID 注入）。

use crate::constants::{FALLBACK_PIPE_SDDL, MEDIUM_IL_SACL_SUFFIX};

/// 严格校验标准 Windows 字符串 SID（格式 `S-<rev>-<auth>(-<subauth>)+`，全 ASCII 数字与连字符）。
pub fn is_valid_windows_sid(sid: &str) -> bool {
    let trimmed = sid.trim();
    if trimmed.len() < 7 || trimmed.len() > 184 {
        return false;
    }
    let mut parts = trimmed.split('-');
    if parts.next() != Some("S") {
        return false;
    }
    let Some(rev) = parts.next() else {
        return false;
    };
    let Some(auth) = parts.next() else {
        return false;
    };
    if rev.is_empty()
        || auth.is_empty()
        || !rev.bytes().all(|b| b.is_ascii_digit())
        || !auth.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let mut sub_count = 0usize;
    for sub in parts {
        if sub.is_empty() || !sub.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        sub_count += 1;
    }
    sub_count >= 1
}

/// 构造严格限定当前用户、Administrators 与 SYSTEM 访问的命名管道 SDDL。
///
/// - `medium_il = true`：附加 `S:(ML;;NW;;;ME)`，允许同用户降权 Medium-IL UI 宿主通信；
/// - 非法、空或含注入字符的 SID：安全 Fail-Closed 回退 `FALLBACK_PIPE_SDDL`。
pub fn build_current_user_pipe_sddl(user_sid: &str, medium_il: bool) -> String {
    let trimmed = user_sid.trim();
    if !is_valid_windows_sid(trimmed) {
        return FALLBACK_PIPE_SDDL.to_string();
    }
    let mut sddl = format!("D:P(A;;GA;;;{trimmed})(A;;GA;;;BA)(A;;GA;;;SY)");
    if medium_il {
        sddl.push_str(MEDIUM_IL_SACL_SUFFIX);
    }
    sddl
}

/// 将用户 SID 折叠为紧凑且无敏感特殊字符的 16 进制 64-bit FNV-1a 标签（用于管道命名防多用户串台）。
pub fn compact_sid_tag(user_sid: &str) -> String {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    for b in user_sid.trim().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{hash:016x}")
}
