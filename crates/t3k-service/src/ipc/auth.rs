//! 命名管道内核令牌鉴权、跨账户 `C:\Users\<Other>\` 路径隔离与 `ExternalApiPolicy` 纵深防线。
//!
//! 100% 对齐 `src/service/PipeClientAuth.h` 与 `src/service/ExternalApiPolicy.h`：
//! 1. **内核鉴权时序铁律**：仅在完成首帧 `ReadFile` 之后执行 `ImpersonateNamedPipeClient`；
//! 2. 强制拒绝 Anonymous SID、Integrity < Medium、Network SID 及非管理员 Session 0；
//! 3. `is_path_allowed_for_client` 在微秒内隔离跨用户私密路径；
//! 4. `ExternalApiPolicy` 强制外部 CLI/MCP 只读边界并屏蔽全部凭证目录/文件名/扩展名。

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_BAD_IMPERSONATION_LEVEL, GetLastError, HANDLE};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    AllocateAndInitializeSid, CheckTokenMembership, CreateWellKnownSid, DuplicateToken,
    DuplicateTokenEx, FreeSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
    IsWellKnownSid, PSID, RevertToSelf, SECURITY_IMPERSONATION_LEVEL, SECURITY_NT_AUTHORITY,
    SecurityDelegation, SecurityIdentification, SecurityImpersonation, TOKEN_DUPLICATE,
    TOKEN_IMPERSONATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenImpersonation,
    TokenImpersonationLevel, TokenIntegrityLevel, TokenSessionId, TokenUser, WELL_KNOWN_SID_TYPE,
    WinAnonymousSid, WinLocalSystemSid, WinNetworkSid,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Environment::{
    ExpandEnvironmentStringsForUserW, ExpandEnvironmentStringsW,
};
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken, SetThreadToken,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Profile, FOLDERID_UserProfiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{PCWSTR, PWSTR};

use crate::win_utils::{OwnedHandle, OwnedLocalPwstr, fold_path_char_lower, to_wide_null, utf16_to_string};

const SECURITY_BUILTIN_DOMAIN_RID: u32 = 0x0000_0020;
const DOMAIN_ALIAS_RID_ADMINS: u32 = 0x0000_0220;
const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x0000_2000;

/// 命名管道客户端内核鉴权会话（RAII 自动释放复制令牌）。
#[derive(Debug, Default)]
pub struct PipeClientAuthSession {
    client_token: Option<OwnedHandle>,
    pub is_same_user_process_sid: bool,
    pub authorized: bool,
    pub is_admin: bool,
    pub is_system: bool,
    pub last_error: u32,
    pub client_sid: String,
    pub user_profile_prefix: String,
    pub users_root_prefix: String,
    system_service_boundary_override: Option<bool>,
}

impl PipeClientAuthSession {
    pub fn token_raw(&self) -> Option<HANDLE> {
        self.client_token.as_ref().map(OwnedHandle::raw)
    }

    /// 判定客户端是否具备管理员或 `NT AUTHORITY\SYSTEM` 特权。
    pub fn is_privileged_admin_or_system(&self) -> bool {
        self.is_admin || self.is_system
    }

    /// 判定当前是否处于 `LocalSystem` 服务安全边界下（生产态由进程令牌实时决定，支持测试显式覆写）。
    pub fn is_system_service_boundary(&self) -> bool {
        self.system_service_boundary_override
            .unwrap_or_else(is_current_process_local_system)
    }

    /// 供单元测试与集成测试模拟 SYSTEM 服务安全边界或便携单用户边界。
    pub fn with_system_service_boundary_for_test(mut self, enabled: bool) -> Self {
        self.system_service_boundary_override = Some(enabled);
        self
    }

    /// 供离线安全策略单元测试构造指定权限/轮廓的模拟会话。
    pub fn synthetic_for_test(
        client_sid: &str,
        is_admin: bool,
        users_root_prefix: &str,
        user_profile_prefix: &str,
    ) -> Self {
        Self {
            client_token: None,
            is_same_user_process_sid: true,
            authorized: true,
            is_admin,
            is_system: client_sid.eq_ignore_ascii_case("S-1-5-18"),
            last_error: 0,
            client_sid: client_sid.to_string(),
            user_profile_prefix: normalize_dir_prefix_lower(user_profile_prefix),
            users_root_prefix: normalize_dir_prefix_lower(users_root_prefix),
            system_service_boundary_override: None,
        }
    }
}

/// 剥离 Win32 设备命名空间前缀（`\\?\`、`\\.\` 及对应 `UNC\` 变体，兼容 `/` 分隔符），零堆分配。
#[inline]
fn strip_win32_device_prefix(mut path: &str) -> (bool, &str) {
    let mut prepend_unc_slashes = false;
    loop {
        let b = path.as_bytes();
        let is_slash = |c: u8| c == b'\\' || c == b'/';
        if b.len() >= 8
            && is_slash(b[0])
            && is_slash(b[1])
            && (b[2] == b'?' || b[2] == b'.')
            && is_slash(b[3])
            && b[4..7].eq_ignore_ascii_case(b"unc")
            && is_slash(b[7])
        {
            path = &path[8..];
            prepend_unc_slashes = true;
            continue;
        }
        if b.len() >= 4
            && is_slash(b[0])
            && is_slash(b[1])
            && (b[2] == b'?' || b[2] == b'.')
            && is_slash(b[3])
        {
            path = &path[4..];
            continue;
        }
        break;
    }
    (prepend_unc_slashes, path)
}

/// 归一化目录前缀（剥离设备命名空间前缀、统一小写、`\` 且末尾带 `\`）。
pub fn normalize_dir_prefix_lower(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let (prepend_unc, stripped) = strip_win32_device_prefix(raw);
    let mut norm = String::with_capacity(stripped.len() + if prepend_unc { 3 } else { 1 });
    if prepend_unc {
        norm.push_str(r"\\");
    }
    for ch in stripped.chars() {
        norm.push(fold_path_char_lower(ch));
    }
    while norm.len() > 3 && norm.ends_with('\\') {
        norm.pop();
    }
    if !norm.ends_with('\\') {
        norm.push('\\');
    }
    norm
}

pub fn query_token_user_sid_string(token: HANDLE) -> Option<String> {
    if token.is_invalid() || token.0.is_null() {
        return None;
    }
    let mut needed = 0u32;
    unsafe {
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
    }
    if needed == 0 || needed > 65_536 {
        return None;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let mut ret = 0u32;
    unsafe {
        GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), needed, &mut ret)
            .ok()?;
    }
    let token_user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    if token_user.User.Sid.is_invalid() {
        return None;
    }
    let mut raw_sid = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(token_user.User.Sid, &mut raw_sid).ok()?;
    }
    let owned = OwnedLocalPwstr(raw_sid);
    unsafe { owned.0.to_string().ok().filter(|s| !s.is_empty()) }
}

pub fn is_token_user_well_known_sid(token: HANDLE, sid_type: WELL_KNOWN_SID_TYPE) -> bool {
    if token.is_invalid() || token.0.is_null() {
        return false;
    }
    let mut needed = 0u32;
    unsafe {
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
    }
    if needed == 0 || needed > 65_536 {
        return false;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let mut ret = 0u32;
    if unsafe {
        GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), needed, &mut ret)
            .is_err()
    } {
        return false;
    }
    let tu = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    !tu.User.Sid.is_invalid() && unsafe { IsWellKnownSid(tu.User.Sid, sid_type).as_bool() }
}

/// 判定当前服务进程是否运行在 `NT AUTHORITY\SYSTEM` (`LocalSystem`) 账户下。
pub fn is_current_process_local_system() -> bool {
    let mut raw = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw).is_err() } {
        return false;
    }
    let Some(tok) = OwnedHandle::new(raw) else {
        return false;
    };
    is_token_user_well_known_sid(tok.raw(), WinLocalSystemSid)
}

pub fn query_current_process_user_sid() -> Option<String> {
    let mut raw = HANDLE::default();
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw).ok()?;
    }
    let tok = OwnedHandle::new(raw)?;
    query_token_user_sid_string(tok.raw())
}

fn query_token_impersonation_at_least_impersonation(thread_token: HANDLE) -> bool {
    let mut level = SECURITY_IMPERSONATION_LEVEL::default();
    let mut ret = 0u32;
    if unsafe {
        GetTokenInformation(
            thread_token,
            TokenImpersonationLevel,
            Some((&mut level as *mut SECURITY_IMPERSONATION_LEVEL).cast()),
            std::mem::size_of::<SECURITY_IMPERSONATION_LEVEL>() as u32,
            &mut ret,
        )
        .is_err()
    } {
        return false;
    }
    level == SecurityImpersonation || level == SecurityDelegation
}

fn query_token_integrity_at_least_medium(token: HANDLE) -> bool {
    let mut needed = 0u32;
    unsafe {
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed);
    }
    if needed == 0 || needed > 65_536 {
        return false;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let mut ret = 0u32;
    if unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut ret,
        )
        .is_err()
    } {
        return false;
    }
    let label = unsafe { &*(buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()) };
    if label.Label.Sid.is_invalid() {
        return false;
    }
    unsafe {
        let count_ptr = GetSidSubAuthorityCount(label.Label.Sid);
        if count_ptr.is_null() || *count_ptr == 0 {
            return false;
        }
        let rid_ptr = GetSidSubAuthority(label.Label.Sid, (*count_ptr as u32) - 1);
        !rid_ptr.is_null() && *rid_ptr >= SECURITY_MANDATORY_MEDIUM_RID
    }
}

fn check_token_is_administrator(impersonation_token: HANDLE) -> bool {
    if impersonation_token.is_invalid() || impersonation_token.0.is_null() {
        return false;
    }
    let nt_auth = SECURITY_NT_AUTHORITY;
    let mut admin_sid = PSID::default();
    if unsafe {
        AllocateAndInitializeSid(
            &nt_auth,
            2,
            SECURITY_BUILTIN_DOMAIN_RID,
            DOMAIN_ALIAS_RID_ADMINS,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut admin_sid,
        )
        .is_err()
    } {
        return false;
    }
    let mut is_member = windows::core::BOOL::default();
    let ok = unsafe { CheckTokenMembership(Some(impersonation_token), admin_sid, &mut is_member) };
    unsafe {
        FreeSid(admin_sid);
    }
    ok.is_ok() && is_member.as_bool()
}

fn check_current_process_is_administrator() -> bool {
    let mut raw_proc = HANDLE::default();
    if unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut raw_proc).is_err()
    } {
        return false;
    }
    let Some(proc_tok) = OwnedHandle::new(raw_proc) else {
        return false;
    };
    let mut raw_imp = HANDLE::default();
    if unsafe { DuplicateToken(proc_tok.raw(), SecurityIdentification, &mut raw_imp).is_err() } {
        return false;
    }
    let Some(imp_tok) = OwnedHandle::new(raw_imp) else {
        return false;
    };
    check_token_is_administrator(imp_tok.raw())
}

fn check_token_has_network_sid(impersonation_token: HANDLE) -> bool {
    let mut sid_buf = [0u8; 68];
    let mut sid_len = sid_buf.len() as u32;
    if unsafe {
        CreateWellKnownSid(
            WinNetworkSid,
            None,
            Some(PSID(sid_buf.as_mut_ptr().cast())),
            &mut sid_len,
        )
        .is_err()
    } {
        return false;
    }
    let mut is_member = windows::core::BOOL::default();
    let ok = unsafe {
        CheckTokenMembership(
            Some(impersonation_token),
            PSID(sid_buf.as_mut_ptr().cast()),
            &mut is_member,
        )
    };
    ok.is_ok() && is_member.as_bool()
}

pub fn query_system_users_root_prefix() -> String {
    static CACHED: OnceLock<String> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            if let Ok(raw) =
                unsafe { SHGetKnownFolderPath(&FOLDERID_UserProfiles, KF_FLAG_DEFAULT, None) }
            {
                let path = unsafe { raw.to_string().unwrap_or_default() };
                unsafe {
                    CoTaskMemFree(Some(raw.0.cast()));
                }
                if !path.is_empty() {
                    return normalize_dir_prefix_lower(&path);
                }
            }
            if let Ok(sys_drive) = std::env::var("SystemDrive")
                && !sys_drive.trim().is_empty()
            {
                return normalize_dir_prefix_lower(&format!("{}\\Users", sys_drive.trim()));
            }
            r"c:\users\".to_string()
        })
        .clone()
}

fn cached_user_profile_prefix_for_sid(sid: &str) -> Option<String> {
    if sid.is_empty() {
        return None;
    }
    static PROFILE_CACHE: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    let lock = PROFILE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    lock.read()
        .unwrap_or_else(|e| e.into_inner())
        .get(sid)
        .cloned()
}

fn cache_user_profile_prefix_for_sid(sid: &str, prefix: &str) {
    if sid.is_empty() || prefix.is_empty() {
        return;
    }
    static PROFILE_CACHE: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    let lock = PROFILE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let mut guard = lock.write().unwrap_or_else(|e| e.into_inner());
    if guard.len() < 128 {
        guard.insert(sid.to_string(), prefix.to_string());
    }
}

fn populate_isolation_metadata(session: &mut PipeClientAuthSession) {
    session.users_root_prefix = query_system_users_root_prefix();
    let sid_key = session.client_sid.to_ascii_uppercase();
    if let Some(tok) = session.token_raw() {
        session.is_admin = check_token_is_administrator(tok);
        session.is_system = is_token_user_well_known_sid(tok, WinLocalSystemSid)
            || session.client_sid.eq_ignore_ascii_case("S-1-5-18");
        if let Some(cached) = cached_user_profile_prefix_for_sid(&sid_key) {
            session.user_profile_prefix = cached;
            return;
        }
        if let Ok(raw) = unsafe {
            SHGetKnownFolderPath(&FOLDERID_Profile, KF_FLAG_DEFAULT, Some(tok))
        } {
            let path = unsafe { raw.to_string().unwrap_or_default() };
            unsafe {
                CoTaskMemFree(Some(raw.0.cast()));
            }
            if !path.is_empty() {
                let norm = normalize_dir_prefix_lower(&path);
                cache_user_profile_prefix_for_sid(&sid_key, &norm);
                session.user_profile_prefix = norm;
            }
        }
    } else if session.is_same_user_process_sid {
        session.is_admin = check_current_process_is_administrator();
        session.is_system = is_current_process_local_system()
            || session.client_sid.eq_ignore_ascii_case("S-1-5-18");
        if let Some(cached) = cached_user_profile_prefix_for_sid(&sid_key) {
            session.user_profile_prefix = cached;
            return;
        }
        if let Ok(raw) =
            unsafe { SHGetKnownFolderPath(&FOLDERID_Profile, KF_FLAG_DEFAULT, None) }
        {
            let path = unsafe { raw.to_string().unwrap_or_default() };
            unsafe {
                CoTaskMemFree(Some(raw.0.cast()));
            }
            if !path.is_empty() {
                let norm = normalize_dir_prefix_lower(&path);
                cache_user_profile_prefix_for_sid(&sid_key, &norm);
                session.user_profile_prefix = norm;
            }
        }
    }
}

/// 零堆分配路径前缀比对（自动剥离 `\\?\` / `\\?\UNC\` / `\\.\` 前缀并归一化 `/` -> `\` 与 ASCII/Unicode 大小写折叠）。
fn strip_normalized_dir_prefix<'a>(full_path: &'a str, lower_prefix: &str) -> Option<&'a str> {
    let (prepend_unc, effective_path) = strip_win32_device_prefix(full_path);
    let mut pref_chars = lower_prefix.chars();
    if prepend_unc && (pref_chars.next() != Some('\\') || pref_chars.next() != Some('\\')) {
        return None;
    }
    let mut path_chars = effective_path.char_indices();
    let mut end_byte = 0usize;
    for pc in pref_chars {
        let (idx, fc) = path_chars.next()?;
        if fold_path_char_lower(fc) != pc {
            return None;
        }
        end_byte = idx + fc.len_utf8();
    }
    Some(&effective_path[end_byte..])
}

/// 零堆分配单路径段与已小写目标段比对。
fn eq_path_segment_lower(raw_seg: &str, lower_target: &str) -> bool {
    let mut rc = raw_seg.chars();
    let mut tc = lower_target.chars();
    loop {
        match (rc.next(), tc.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) => {
                if fold_path_char_lower(a) != b {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// 微秒级跨账户私密文件名隔离过滤（零堆分配热路径，100% 对齐 `PipeClientAuth.h::isPathAllowedForClient`）。
pub fn is_path_allowed_for_client(full_path: &str, auth: &PipeClientAuthSession) -> bool {
    if !auth.authorized {
        return false;
    }
    if auth.is_privileged_admin_or_system() || auth.users_root_prefix.is_empty() {
        return true;
    }
    let Some(rest) = strip_normalized_dir_prefix(full_path, &auth.users_root_prefix) else {
        return true;
    };
    if rest.is_empty() {
        return true;
    }
    let account_seg = match rest.find(['\\', '/']) {
        Some(pos) => &rest[..pos],
        None => rest,
    };
    if account_seg.is_empty() {
        return true;
    }

    if account_seg.eq_ignore_ascii_case("public")
        || account_seg.eq_ignore_ascii_case("default")
        || account_seg.eq_ignore_ascii_case("default user")
        || account_seg.eq_ignore_ascii_case("all users")
    {
        return true;
    }

    if !auth.user_profile_prefix.is_empty()
        && auth.user_profile_prefix.starts_with(&auth.users_root_prefix)
    {
        let self_rel = auth.user_profile_prefix[auth.users_root_prefix.len()..]
            .trim_end_matches('\\');
        if !self_rel.is_empty() && eq_path_segment_lower(account_seg, self_rel) {
            return true;
        }
    }

    false
}

/// 必须在首帧 `ReadFile` 完成后调用：内核态模拟命名管道客户端身份并严格校验安全边界。
pub fn authenticate_pipe_client_after_first_read(
    pipe: HANDLE,
    expected_client_sid: Option<&str>,
) -> PipeClientAuthSession {
    let mut session = PipeClientAuthSession::default();
    let process_sid = query_current_process_user_sid().unwrap_or_default();
    let is_system = is_current_process_local_system();

    if let Some(exp_sid) = expected_client_sid.filter(|s| !s.is_empty())
        && !process_sid.is_empty()
        && !is_system
        && process_sid.eq_ignore_ascii_case(exp_sid)
    {
        session.is_same_user_process_sid = true;
        session.authorized = true;
        session.client_sid = process_sid;
        populate_isolation_metadata(&mut session);
        return session;
    }

    // SAFETY: 首帧 ReadFile 已完成，内核确保客户端身份可读，随后 RevertGuard 必恢复。
    if unsafe { ImpersonateNamedPipeClient(pipe).is_err() } {
        session.last_error = unsafe { GetLastError().0 };
        return session;
    }

    struct RevertGuard;
    impl Drop for RevertGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = RevertToSelf();
            }
        }
    }
    let _revert = RevertGuard;

    let mut raw_thread_tok = HANDLE::default();
    let open_ok = unsafe {
        OpenThreadToken(
            GetCurrentThread(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_IMPERSONATE,
            true,
            &mut raw_thread_tok,
        )
        .or_else(|_| {
            OpenThreadToken(
                GetCurrentThread(),
                TOKEN_DUPLICATE | TOKEN_QUERY,
                true,
                &mut raw_thread_tok,
            )
        })
    };
    if open_ok.is_err() {
        session.last_error = unsafe { GetLastError().0 };
        return session;
    }
    let Some(thread_tok) = OwnedHandle::new(raw_thread_tok) else {
        session.last_error = ERROR_ACCESS_DENIED.0;
        return session;
    };

    if is_token_user_well_known_sid(thread_tok.raw(), WinAnonymousSid)
        || !query_token_integrity_at_least_medium(thread_tok.raw())
    {
        session.last_error = ERROR_ACCESS_DENIED.0;
        return session;
    }

    let Some(client_sid) = query_token_user_sid_string(thread_tok.raw()) else {
        session.last_error = ERROR_ACCESS_DENIED.0;
        return session;
    };

    if let Some(exp_sid) = expected_client_sid.filter(|s| !s.is_empty())
        && !client_sid.eq_ignore_ascii_case(exp_sid)
    {
        session.last_error = ERROR_ACCESS_DENIED.0;
        return session;
    }

    if !process_sid.is_empty() && !is_system && client_sid.eq_ignore_ascii_case(&process_sid) {
        session.is_same_user_process_sid = true;
        session.authorized = true;
        session.client_sid = client_sid;
        populate_isolation_metadata(&mut session);
        return session;
    }

    if !query_token_impersonation_at_least_impersonation(thread_tok.raw()) {
        session.last_error = ERROR_BAD_IMPERSONATION_LEVEL.0;
        return session;
    }

    if check_token_has_network_sid(thread_tok.raw()) {
        session.last_error = ERROR_ACCESS_DENIED.0;
        return session;
    }

    let mut token_session_id = 0u32;
    let mut ret = 0u32;
    let has_session_id = unsafe {
        GetTokenInformation(
            thread_tok.raw(),
            TokenSessionId,
            Some((&mut token_session_id as *mut u32).cast()),
            std::mem::size_of::<u32>() as u32,
            &mut ret,
        )
        .is_ok()
    };
    let is_client_admin = check_token_is_administrator(thread_tok.raw());
    let is_client_system = is_token_user_well_known_sid(thread_tok.raw(), WinLocalSystemSid);
    if !(is_client_admin || is_client_system) && (!has_session_id || token_session_id == 0) {
        session.last_error = ERROR_ACCESS_DENIED.0;
        return session;
    }

    let mut raw_dup = HANDLE::default();
    if unsafe {
        DuplicateTokenEx(
            thread_tok.raw(),
            TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_DUPLICATE,
            None,
            SecurityImpersonation,
            TokenImpersonation,
            &mut raw_dup,
        )
        .is_err()
    } {
        session.last_error = unsafe { GetLastError().0 };
        return session;
    }
    session.client_token = OwnedHandle::new(raw_dup);
    session.client_sid = client_sid;
    session.authorized = session.client_token.is_some();
    populate_isolation_metadata(&mut session);
    session
}

/// 客户端模拟读守卫（在客户端低权限上下文中执行文件内容读取/历史读写，退场自动 `RevertToSelf`）。
pub struct ScopedImpersonationGuard {
    impersonating: bool,
}

impl ScopedImpersonationGuard {
    pub fn enter_for_auth(auth: &PipeClientAuthSession) -> Option<Self> {
        if let Some(tok) = auth.token_raw() {
            if unsafe { SetThreadToken(None, Some(tok)).is_ok() } {
                return Some(Self { impersonating: true });
            }
            return None;
        }
        if auth.is_same_user_process_sid || !is_current_process_local_system() {
            return Some(Self { impersonating: false });
        }
        None
    }
}

impl Drop for ScopedImpersonationGuard {
    fn drop(&mut self) {
        if self.impersonating {
            unsafe {
                let _ = RevertToSelf();
            }
        }
    }
}

/// 临时 `RevertToSelf` 并在作用域结束时恢复原线程模拟令牌（供拉起降权 IFilter Worker 使用）。
pub struct ScopedRevertToSelfGuard {
    saved_token: HANDLE,
    reverted: bool,
}

impl ScopedRevertToSelfGuard {
    pub fn new(thread_token: HANDLE) -> Self {
        let reverted = !thread_token.is_invalid()
            && !thread_token.0.is_null()
            && unsafe { RevertToSelf().is_ok() };
        Self {
            saved_token: thread_token,
            reverted,
        }
    }
}

impl Drop for ScopedRevertToSelfGuard {
    fn drop(&mut self) {
        if self.reverted {
            unsafe {
                let _ = SetThreadToken(None, Some(self.saved_token));
            }
        }
    }
}

/// 按客户端用户环境展开查询中的 `%VAR%` 占位符。
pub fn expand_query_env_for_client(input: &str, auth: &PipeClientAuthSession) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let wide = to_wide_null(input);
    let mut out_buf = vec![0u16; 4096];
    if let Some(tok) = auth.token_raw() {
        let ok = unsafe {
            ExpandEnvironmentStringsForUserW(Some(tok), PCWSTR(wide.as_ptr()), &mut out_buf)
        };
        if ok.is_ok() {
            let expanded = utf16_to_string(&out_buf);
            if !expanded.is_empty() {
                return expanded;
            }
        }
    } else if auth.is_same_user_process_sid || !is_current_process_local_system() {
        let n = unsafe { ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), Some(&mut out_buf)) };
        if n > 0 && (n as usize) <= out_buf.len() {
            let expanded = utf16_to_string(&out_buf);
            if !expanded.is_empty() {
                return expanded;
            }
        }
    }
    input.to_string()
}

// ── ExternalApiPolicy 外部 CLI / MCP 只读纵深防线（100% 对齐 ExternalApiPolicy.h）──

pub fn is_external_client_source(source: &str) -> bool {
    source == "external_cli" || source == "external_mcp"
}

pub fn is_action_allowed_for_external(action: &str) -> bool {
    matches!(action, "getDbStats" | "getIndexGeneration" | "search")
}

/// 外部 CLI/MCP 高危敏感凭证路径服务端强制过滤。
pub fn is_sensitive_credential_path_external(raw_path: &str) -> bool {
    let mut norm: String = raw_path.chars().map(fold_path_char_lower).collect();
    if let Some(stripped) = norm.strip_prefix(r"\\?\") {
        norm = stripped.to_string();
    }
    while norm.len() > 3 && norm.ends_with('\\') {
        norm.pop();
    }
    if norm.is_empty() {
        return true;
    }

    const MULTI_SEG: [&str; 8] = [
        r"microsoft\credentials",
        r"microsoft\vault",
        r"microsoft\protect",
        r"microsoft\crypto",
        r"google\chrome\user data",
        r"microsoft\edge\user data",
        r"mozilla\firefox\profiles",
        r"bravesoftware\brave-browser\user data",
    ];
    for seg in MULTI_SEG {
        let mid = format!(r"\{seg}\");
        let tail = format!(r"\{seg}");
        if norm.contains(&mid) || norm.ends_with(&tail) {
            return true;
        }
    }

    const SINGLE_SEG: [&str; 10] = [
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".gcloud",
        ".terraform.d",
        "1password",
        "bitwarden",
        "keepass",
    ];

    let mut last_seg = "";
    for part in norm.split('\\') {
        if part.is_empty() {
            continue;
        }
        last_seg = part;
        if SINGLE_SEG.contains(&part) {
            return true;
        }
    }

    if !last_seg.is_empty() {
        if last_seg == ".env" || last_seg.starts_with(".env.") || last_seg == "ntuser.dat" {
            return true;
        }
        const SENSITIVE_FILES: [&str; 22] = [
            ".git-credentials",
            ".npmrc",
            ".pypirc",
            ".netrc",
            "_netrc",
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "id_dsa",
            "authorized_keys",
            "known_hosts",
            "credentials.json",
            "service-account.json",
            "secrets.json",
            "secrets.yaml",
            "secrets.yml",
            "login data",
            "local state",
            "cookies",
            "web data",
            "key4.db",
            "logins.json",
        ];
        if SENSITIVE_FILES.contains(&last_seg) {
            return true;
        }
        if let Some(dot) = last_seg.rfind('.')
            && dot + 1 < last_seg.len()
        {
            let ext = &last_seg[dot + 1..];
            const SENSITIVE_EXTS: [&str; 8] = [
                "pem", "key", "p12", "pfx", "kdbx", "jks", "keystore", "ppk",
            ];
            if SENSITIVE_EXTS.contains(&ext) {
                return true;
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privilege_and_system_boundary_helpers_work_consistently() {
        let user = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1-2-3-1001",
            false,
            r"C:\Users\",
            r"C:\Users\Alice\",
        );
        assert!(!user.is_system);
        assert!(!user.is_privileged_admin_or_system());
        assert!(!user.is_system_service_boundary());
        assert!(!is_path_allowed_for_client(
            r"C:\Users\Bob\secret.txt",
            &user
        ));

        let user_under_sys = user.with_system_service_boundary_for_test(true);
        assert!(user_under_sys.is_system_service_boundary());
        assert!(!user_under_sys.is_privileged_admin_or_system());

        let admin = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1-2-3-500",
            true,
            r"C:\Users\",
            r"C:\Users\Admin\",
        )
        .with_system_service_boundary_for_test(true);
        assert!(!admin.is_system);
        assert!(admin.is_privileged_admin_or_system());
        assert!(admin.is_system_service_boundary());
        assert!(is_path_allowed_for_client(
            r"C:\Users\Bob\secret.txt",
            &admin
        ));

        let sys_client = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-18",
            false,
            r"C:\Users\",
            r"C:\Windows\System32\config\systemprofile\",
        )
        .with_system_service_boundary_for_test(true);
        assert!(sys_client.is_system);
        assert!(sys_client.is_privileged_admin_or_system());
        assert!(is_path_allowed_for_client(
            r"C:\Users\Bob\secret.txt",
            &sys_client
        ));
    }

    #[test]
    fn device_namespace_prefixes_cannot_bypass_user_isolation() {
        let alice = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1-2-3-1001",
            false,
            r"C:\Users\",
            r"C:\Users\Alice\",
        );
        assert!(!is_path_allowed_for_client(
            r"\\?\C:\Users\Bob\secret.txt",
            &alice
        ));
        assert!(!is_path_allowed_for_client(
            r"\\.\C:\Users\Bob\secret.txt",
            &alice
        ));
        assert!(!is_path_allowed_for_client(
            r"//?/c:/users/Bob/secret.txt",
            &alice
        ));
        assert!(is_path_allowed_for_client(
            r"\\?\C:\Users\Alice\notes.txt",
            &alice
        ));
        assert!(is_path_allowed_for_client(
            r"\\.\C:\Users\Public\shared.txt",
            &alice
        ));
        assert!(is_path_allowed_for_client(
            r"\\?\D:\Data\report.txt",
            &alice
        ));

        let unc_alice = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1-2-3-1002",
            false,
            r"\\fileserver\Users\",
            r"\\fileserver\Users\Alice\",
        );
        assert!(!is_path_allowed_for_client(
            r"\\?\UNC\fileserver\Users\Bob\secret.txt",
            &unc_alice
        ));
        assert!(!is_path_allowed_for_client(
            r"\\.\unc\fileserver\Users\Bob\secret.txt",
            &unc_alice
        ));
        assert!(is_path_allowed_for_client(
            r"\\?\UNC\fileserver\Users\Alice\notes.txt",
            &unc_alice
        ));
        assert!(is_path_allowed_for_client(
            r"\\?\UNC\fileserver\PublicShare\doc.txt",
            &unc_alice
        ));
    }
}
