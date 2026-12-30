//! Windows 实机进程会话、用户 SID 与 OS 版本原生探针（基于微软官方 `windows 0.101.0` & `windows-version 0.101.0`）。

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcessToken,
};
use windows::core::PWSTR;
use windows_version::{OsVersion, is_server, revision};

/// 当前进程的 Windows 多用户会话身份快照（零重型 DLL 预载）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIdentity {
    pub pid: u32,
    pub session_id: u32,
    pub user_sid: String,
}

/// 操作系统原生版本快照（直接调用 `windows-version 0.101.0` 的 `RtlGetVersion`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostOsSnapshot {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub revision: u32,
    pub is_server: bool,
}

impl HostOsSnapshot {
    /// 探测真实主机 OS 版本与是否为 Windows Server（绝不依赖易被 manifest 欺骗的 `GetVersionEx`）。
    pub fn probe_current() -> Self {
        let ver = OsVersion::current();
        Self {
            major: ver.major,
            minor: ver.minor,
            build: ver.build,
            revision: revision(),
            is_server: is_server(),
        }
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: OwnedHandle 独占该内核对象句柄，仅在析构时关闭一次。
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct OwnedLocalSid(PWSTR);

impl Drop for OwnedLocalSid {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: ConvertSidToStringSidW 分配的缓冲区须由 LocalFree 释放。
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.0.cast())));
            }
        }
    }
}

/// 探测当前进程 PID、所属 Windows Session ID 与当前登录用户 SID 字符串。
pub fn probe_current_session_identity() -> Result<SessionIdentity, String> {
    // SAFETY: GetCurrentProcessId / ProcessIdToSessionId 为无副作用标准 Win32 查询。
    let pid = unsafe { GetCurrentProcessId() };
    let mut session_id: u32 = 0;
    let session_ok = unsafe { ProcessIdToSessionId(pid, &mut session_id) };
    if session_ok.is_err() {
        return Err(format!("ProcessIdToSessionId failed for pid {pid}"));
    }

    let user_sid = query_current_process_user_sid()?;
    Ok(SessionIdentity {
        pid,
        session_id,
        user_sid,
    })
}

/// 查询当前进程令牌对应的用户 SID 字符串（如 `S-1-5-21-...`）。
pub fn query_current_process_user_sid() -> Result<String, String> {
    let mut raw_token = HANDLE::default();
    // SAFETY: GetCurrentProcess 返回伪句柄，OpenProcessToken 返回的新令牌由 OwnedHandle 托管释放。
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token)
            .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
    }
    let token = OwnedHandle(raw_token);

    let mut needed: u32 = 0;
    // 第一次调用获取所需缓冲区字节数（预期返回 ERROR_INSUFFICIENT_BUFFER）。
    unsafe {
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut needed);
    }
    if needed == 0 || needed > 64 * 1024 {
        return Err(format!("unexpected TokenUser buffer size: {needed}"));
    }

    // 使用对齐的 u64 缓冲避免 TOKEN_USER 指针未对齐风险（兼顾 x64 与 ARM64 严格对齐）。
    let word_len = (needed as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buf = vec![0u64; word_len];
    let mut returned: u32 = 0;
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut returned,
        )
        .map_err(|e| format!("GetTokenInformation(TokenUser) failed: {e}"))?;
    }

    // SAFETY: buf 已按 8 字节对齐且包含内核写入的有效 TOKEN_USER 结构。
    let token_user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let mut sid_pwstr = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr)
            .map_err(|e| format!("ConvertSidToStringSidW failed: {e}"))?;
    }
    let owned_sid = OwnedLocalSid(sid_pwstr);
    // SAFETY: ConvertSidToStringSidW 成功后返回以 NUL 结尾的 UTF-16 字符串。
    unsafe {
        owned_sid
            .0
            .to_string()
            .map_err(|e| format!("UTF-16 SID conversion failed: {e}"))
    }
}
