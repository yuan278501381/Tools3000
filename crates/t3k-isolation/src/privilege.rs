//! R3.2 欧美友好 3 级权限模型、Token Integrity Level 查询、UIPI 拦截冷却节流与 Medium-IL 降权令牌构造器。

use std::collections::HashMap;
use std::ffi::c_void;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    AllocateAndInitializeSid, CREATE_RESTRICTED_TOKEN_FLAGS, CreateRestrictedToken, FreeSid,
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, PSID, SID_AND_ATTRIBUTES,
    SID_IDENTIFIER_AUTHORITY, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY,
    TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenIntegrityLevel as WinTokenIntegrityLevel, TokenUIAccess,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::constants::{
    SECURITY_MANDATORY_HIGH_RID_VAL, SECURITY_MANDATORY_LOW_RID_VAL,
    SECURITY_MANDATORY_MEDIUM_PLUS_RID_VAL, SECURITY_MANDATORY_MEDIUM_RID_VAL,
    SECURITY_MANDATORY_PROTECTED_PROCESS_RID_VAL, SECURITY_MANDATORY_SYSTEM_RID_VAL,
    SECURITY_MANDATORY_UNTRUSTED_RID_VAL, UIPI_HINT_COOLDOWN_MS, UIPI_THROTTLE_MAX_ENTRIES,
};

const SE_GROUP_INTEGRITY_ATTR: u32 = 0x0000_0020;
const DISABLE_MAX_PRIVILEGE_FLAG: u32 = 0x1;

/// R3.2 3 级权限运行档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivilegeLevel {
    /// Level 1: 默认 100% 标准用户 Medium-IL（0 UAC，搜索降级 + UIPI 智能提示）。
    Level1StandardMediumIl,
    /// Level 2: 仅云端签名正式安装包落盘 `Program Files\Tools3000` 时启用 `uiAccess="true"`。
    Level2SignedUiAccess,
    /// Level 3: 便携版可选仅 P1 轻核提权，派生 P2/P3/P4/P6 时强制降回 Medium-IL。
    Level3ElevatedCoreOnly,
}

/// Windows 令牌强制完整性级别 (`TokenIntegrityLevel`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenIntegrityLevel {
    Untrusted,
    Low,
    Medium,
    MediumPlus,
    High,
    System,
    Protected,
    Unknown(u32),
}

impl TokenIntegrityLevel {
    /// 返回对应 Mandatory RID 数值。
    pub const fn rid(self) -> u32 {
        match self {
            Self::Untrusted => SECURITY_MANDATORY_UNTRUSTED_RID_VAL,
            Self::Low => SECURITY_MANDATORY_LOW_RID_VAL,
            Self::Medium => SECURITY_MANDATORY_MEDIUM_RID_VAL,
            Self::MediumPlus => SECURITY_MANDATORY_MEDIUM_PLUS_RID_VAL,
            Self::High => SECURITY_MANDATORY_HIGH_RID_VAL,
            Self::System => SECURITY_MANDATORY_SYSTEM_RID_VAL,
            Self::Protected => SECURITY_MANDATORY_PROTECTED_PROCESS_RID_VAL,
            Self::Unknown(v) => v,
        }
    }

    /// 按 Windows Mandatory RID 分级。
    pub const fn from_rid(rid: u32) -> Self {
        if rid < SECURITY_MANDATORY_LOW_RID_VAL {
            Self::Untrusted
        } else if rid < SECURITY_MANDATORY_MEDIUM_RID_VAL {
            Self::Low
        } else if rid < SECURITY_MANDATORY_MEDIUM_PLUS_RID_VAL {
            Self::Medium
        } else if rid < SECURITY_MANDATORY_HIGH_RID_VAL {
            Self::MediumPlus
        } else if rid < SECURITY_MANDATORY_SYSTEM_RID_VAL {
            Self::High
        } else if rid < SECURITY_MANDATORY_PROTECTED_PROCESS_RID_VAL {
            Self::System
        } else if rid >= SECURITY_MANDATORY_PROTECTED_PROCESS_RID_VAL {
            Self::Protected
        } else {
            Self::Unknown(rid)
        }
    }

    #[inline]
    pub const fn is_elevated(self) -> bool {
        self.rid() >= SECURITY_MANDATORY_HIGH_RID_VAL
    }

    #[inline]
    pub const fn is_medium_or_lower(self) -> bool {
        self.rid() < SECURITY_MANDATORY_HIGH_RID_VAL
    }
}

impl Ord for TokenIntegrityLevel {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rid().cmp(&other.rid())
    }
}

impl PartialOrd for TokenIntegrityLevel {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// 进程权限与 UIPI 判定快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessPrivilegeProbe {
    pub integrity_level: TokenIntegrityLevel,
    pub ui_access: bool,
    pub recommended_tier: PrivilegeLevel,
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct OwnedAllocatedSid(PSID);

impl Drop for OwnedAllocatedSid {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = FreeSid(self.0);
            }
        }
    }
}

/// 查询给定 Token 句柄的强制完整性级别 (`TokenIntegrityLevel`)。
pub fn query_token_integrity_level(token: HANDLE) -> Result<TokenIntegrityLevel, String> {
    let mut needed: u32 = 0;
    unsafe {
        let _ = GetTokenInformation(token, WinTokenIntegrityLevel, None, 0, &mut needed);
    }
    if needed == 0 || needed > 16 * 1024 {
        return Err(format!("unexpected TokenIntegrityLevel size: {needed}"));
    }
    let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buf = vec![0u64; words];
    let mut ret_len: u32 = 0;
    unsafe {
        GetTokenInformation(
            token,
            WinTokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut ret_len,
        )
        .map_err(|e| format!("GetTokenInformation(TokenIntegrityLevel) failed: {e}"))?;
    }
    let label = unsafe { &*(buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()) };
    let sid = label.Label.Sid;
    if sid.0.is_null() {
        return Err("TokenIntegrityLevel returned null SID".to_string());
    }
    let count = unsafe { *GetSidSubAuthorityCount(sid) } as u32;
    if count == 0 {
        return Err("TokenIntegrityLevel SID has 0 subauthorities".to_string());
    }
    let rid = unsafe { *GetSidSubAuthority(sid, count - 1) };
    Ok(TokenIntegrityLevel::from_rid(rid))
}

/// 查询指定 Token 是否具有 `uiAccess` 标记。
pub fn query_token_ui_access(token: HANDLE) -> bool {
    let mut val: u32 = 0;
    let mut ret: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUIAccess,
            Some((&mut val as *mut u32).cast()),
            std::mem::size_of::<u32>() as u32,
            &mut ret,
        )
        .is_ok()
    };
    ok && val != 0
}

/// 查询当前进程强制完整性级别。
pub fn query_current_process_integrity_level() -> Result<TokenIntegrityLevel, String> {
    let mut raw_token = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token)
            .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
    }
    let token = OwnedHandle(raw_token);
    query_token_integrity_level(token.0)
}

/// 探测当前进程完整权限级别快照（用于决定运行档位与 UIPI 检查）。
pub fn probe_current_process_privilege() -> Result<ProcessPrivilegeProbe, String> {
    let mut raw_token = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token)
            .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
    }
    let token = OwnedHandle(raw_token);
    let integrity_level = query_token_integrity_level(token.0)?;
    let ui_access = query_token_ui_access(token.0);
    let recommended_tier = if ui_access {
        PrivilegeLevel::Level2SignedUiAccess
    } else if integrity_level.is_elevated() {
        PrivilegeLevel::Level3ElevatedCoreOnly
    } else {
        PrivilegeLevel::Level1StandardMediumIl
    };
    Ok(ProcessPrivilegeProbe {
        integrity_level,
        ui_access,
        recommended_tier,
    })
}

/// 查询指定 PID 进程的强制完整性级别（用于前景窗口 UIPI 拦截诊断）。
pub fn query_process_integrity_level(pid: u32) -> Result<TokenIntegrityLevel, String> {
    if pid == 0 {
        return Err("cannot query PID 0 integrity level".to_string());
    }
    let proc_h = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|e| format!("OpenProcess({pid}) failed: {e}"))?
    };
    let owned_proc = OwnedHandle(proc_h);
    let mut raw_token = HANDLE::default();
    unsafe {
        OpenProcessToken(owned_proc.0, TOKEN_QUERY, &mut raw_token)
            .map_err(|e| format!("OpenProcessToken(pid={pid}) failed: {e}"))?;
    }
    let token = OwnedHandle(raw_token);
    query_token_integrity_level(token.0)
}

/// 纯函数判定：当前进程向目标前景进程发注入/挂钩消息是否会被 Windows UIPI 拦截。
#[inline]
pub const fn is_uipi_blocked(
    caller_il: TokenIntegrityLevel,
    target_il: TokenIntegrityLevel,
    caller_has_ui_access: bool,
) -> bool {
    !caller_has_ui_access && target_il.rid() > caller_il.rid()
}

/// 实机检测目标前景 PID 是否触发了 UIPI 跨特权拦截。
pub fn detect_uipi_interception_for_pid(target_pid: u32) -> bool {
    let Ok(caller) = probe_current_process_privilege() else {
        return false;
    };
    if caller.ui_access {
        return false;
    }
    let Ok(target_il) = query_process_integrity_level(target_pid) else {
        // 对 System/Protected 进程若因权限不足无法 OpenProcess，通常表明目标高于 Medium-IL
        return !caller.integrity_level.is_elevated();
    };
    is_uipi_blocked(caller.integrity_level, target_il, caller.ui_access)
}

/// 按 `(session_id, target_exe)` 维度施加 10 分钟冷却 + 永久关闭开关的 UIPI 提示节流器。
#[derive(Debug, Clone)]
pub struct UipiHintThrottle {
    cooldown_ms: u64,
    permanently_dismissed: bool,
    last_notified_ms: HashMap<(u32, String), u64>,
}

impl Default for UipiHintThrottle {
    fn default() -> Self {
        Self::new(UIPI_HINT_COOLDOWN_MS, false)
    }
}

impl UipiHintThrottle {
    pub fn new(cooldown_ms: u64, permanently_dismissed: bool) -> Self {
        Self {
            cooldown_ms,
            permanently_dismissed,
            last_notified_ms: HashMap::new(),
        }
    }

    pub fn is_permanently_dismissed(&self) -> bool {
        self.permanently_dismissed
    }

    pub fn set_permanently_dismissed(&mut self, dismissed: bool) {
        self.permanently_dismissed = dismissed;
    }

    /// 检查在 `(session_id, target_exe)` 上是否应当弹出 UIPI 提示；若放行则自动更新冷却时间戳。
    pub fn try_acquire_hint(&mut self, session_id: u32, target_exe: &str, now_ms: u64) -> bool {
        if self.permanently_dismissed {
            return false;
        }
        let norm_exe = normalize_exe_key(target_exe);
        if norm_exe.is_empty() {
            return false;
        }
        let key = (session_id, norm_exe);
        if let Some(&last_ms) = self.last_notified_ms.get(&key)
            && now_ms.saturating_sub(last_ms) < self.cooldown_ms
        {
            return false;
        }
        if self.last_notified_ms.len() >= UIPI_THROTTLE_MAX_ENTRIES {
            // 清理最陈旧条目，确保有界内存
            if let Some(oldest_key) = self
                .last_notified_ms
                .iter()
                .min_by_key(|(_, ts)| *ts)
                .map(|(k, _)| k.clone())
            {
                self.last_notified_ms.remove(&oldest_key);
            }
        }
        self.last_notified_ms.insert(key, now_ms);
        true
    }
}

fn normalize_exe_key(raw: &str) -> String {
    raw.trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// RAII 托管的 Medium-IL 降权主令牌（供提权便携 P1 创建 P2/P3/P4/P6 时强制降回 Medium-IL）。
pub struct DemotedMediumToken {
    handle: HANDLE,
}

unsafe impl Send for DemotedMediumToken {}
unsafe impl Sync for DemotedMediumToken {}

impl DemotedMediumToken {
    /// 获取底层 Win32 主令牌句柄（仅在自身存活期间有效，可传入 `CreateProcessAsUserW`）。
    #[inline]
    pub fn raw_handle(&self) -> HANDLE {
        self.handle
    }

    /// 校验该降权令牌的当前完整性级别确为 Medium 或更低。
    pub fn integrity_level(&self) -> Result<TokenIntegrityLevel, String> {
        query_token_integrity_level(self.handle)
    }
}

impl Drop for DemotedMediumToken {
    fn drop(&mut self) {
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// 基于当前进程令牌构造降权至 Medium-IL (`S-1-16-8192`) 的受限主令牌：
/// - 剥离全部特权 (`DISABLE_MAX_PRIVILEGE`)；
/// - 强制设定 `TokenIntegrityLevel = SECURITY_MANDATORY_MEDIUM_RID (0x2000)`；
/// - 严禁 P2/P3/P4/P6 继承 High-IL 管理员特权。
pub fn build_medium_il_demoted_token() -> Result<DemotedMediumToken, String> {
    let mut cur_token = HANDLE::default();
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
            &mut cur_token,
        )
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
    }
    let cur_owned = OwnedHandle(cur_token);

    let mut restricted = HANDLE::default();
    unsafe {
        CreateRestrictedToken(
            cur_owned.0,
            CREATE_RESTRICTED_TOKEN_FLAGS(DISABLE_MAX_PRIVILEGE_FLAG),
            None,
            None,
            None,
            &mut restricted,
        )
        .map_err(|e| format!("CreateRestrictedToken failed: {e}"))?;
    }
    let restricted_owned = OwnedHandle(restricted);

    // 分配 S-1-16-8192 (SECURITY_MANDATORY_MEDIUM_RID)
    let authority = SID_IDENTIFIER_AUTHORITY {
        Value: [0, 0, 0, 0, 0, 16],
    };
    let mut medium_sid = PSID::default();
    unsafe {
        AllocateAndInitializeSid(
            &authority,
            1,
            SECURITY_MANDATORY_MEDIUM_RID_VAL,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut medium_sid,
        )
        .map_err(|e| format!("AllocateAndInitializeSid(Medium) failed: {e}"))?;
    }
    let owned_sid = OwnedAllocatedSid(medium_sid);

    let tml = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: owned_sid.0,
            Attributes: SE_GROUP_INTEGRITY_ATTR,
        },
    };
    unsafe {
        SetTokenInformation(
            restricted_owned.0,
            WinTokenIntegrityLevel,
            &tml as *const TOKEN_MANDATORY_LABEL as *const c_void,
            std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32,
        )
        .map_err(|e| format!("SetTokenInformation(Medium IL) failed: {e}"))?;
    }

    let handle = restricted_owned.0;
    std::mem::forget(restricted_owned);
    Ok(DemotedMediumToken { handle })
}
