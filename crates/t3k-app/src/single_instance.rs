//! 会话级单实例互斥锁 (`Local\`) 与跨实例激活消息转发 (`single_instance.rs`)。
//!
//! 核心工程铁律：
//! 1. 单实例互斥锁严格限定在 `Local\` 会话命名空间内（由 `t3k-isolation::RuntimeNamespace` 生成），
//!    彻底支持单机多用户与 Windows Server 多并发 RDP 各自独立运行互不阻塞；
//! 2. 安全描述符允许同用户标准令牌与提权令牌安全交接，同时对低完整性/无关用户 Fail-Closed；
//! 3. 已存在运行实例时，通过带隔离前缀的隐藏消息窗转发激活/退出消息，绝不串台干扰生产版 `Tools3000`。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;

use t3k_isolation::{RuntimeNamespace, build_current_user_pipe_sddl, query_current_process_user_sid};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HLOCAL, HWND,
    LPARAM, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Threading::{
    CreateMutexExW, MUTEX_MODIFY_STATE, ReleaseMutex, SYNCHRONIZATION_ACCESS_RIGHTS,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW,
};
use windows::core::PCWSTR;

use crate::cli::StartupLaunchIntent;
use crate::constants::{
    SINGLE_INSTANCE_FORWARD_TIMEOUT_MS, WM_TOOLS3000_ACTIVATE, WM_TOOLS3000_QUIT,
};

/// 跨实例转发指令类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardCommand {
    /// 转发激活到指定视图（默认打开设置中心）。
    Activate(StartupLaunchIntent),
    /// 转发优雅退出请求 (`--quit`)。
    Quit,
}

/// 单实例互斥锁获取结果。
pub enum SingleInstanceOutcome {
    /// 成功抢占会话级单实例锁，当前进程为主控宿主。
    Acquired(SingleInstanceGuard),
    /// 同命名空间同会话已有实例在运行。
    AlreadyRunning { mutex_name: String },
}

/// RAII 会话级单实例互斥锁守卫（离开作用域自动 `ReleaseMutex` + `CloseHandle`）。
pub struct SingleInstanceGuard {
    handle: HANDLE,
    mutex_name: String,
    window_class: String,
    owned: bool,
}

// SAFETY: Win32 互斥体句柄在主控宿主退出阶段仅按所有权释放，无并发可变别名。
unsafe impl Send for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// 返回当前实际锁定的 `Local\` 互斥体名称。
    pub fn mutex_name(&self) -> &str {
        &self.mutex_name
    }

    /// 返回同命名空间匹配的隐藏消息窗类名。
    pub fn message_window_class(&self) -> &str {
        &self.window_class
    }

    /// 显式提前释放单实例互斥锁（幂等，常用于重启交接前）。
    pub fn release_now(&mut self) {
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                if self.owned {
                    let _ = ReleaseMutex(self.handle);
                    self.owned = false;
                }
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE(null_mut());
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.release_now();
    }
}

/// 构造会话级单实例互斥锁名称（强制校验 `Local\` 前缀防跨用户互锁）。
pub fn build_scoped_mutex_name(ns: &RuntimeNamespace, role: &str) -> String {
    let name = ns.single_instance_mutex(role);
    debug_assert!(
        name.starts_with(r"Local\"),
        "单实例互斥锁必须位于 Local\\ 会话命名空间: {name}"
    );
    name
}

/// 尝试在当前桌面会话与隔离命名空间内获取单实例互斥锁（无等待）。
pub fn try_acquire_single_instance(
    ns: &RuntimeNamespace,
    role: &str,
) -> Result<SingleInstanceOutcome, String> {
    try_acquire_single_instance_with_wait(ns, role, 0)
}

/// 尝试获取单实例互斥锁，支持 `--restart-pid` 交接场景等待旧实例在 `wait_ms`（如 30s）内释放锁。
///
/// 1:1 对齐 `main:src/main.cpp:1608-1620`：以单实例互斥锁而非盲等 PID 作为权威交接屏障，
/// 等待超时仍无法获取时返回 `AlreadyRunning` 供调用方 Fail-Closed，严防双托盘图标与双钩子冲突。
pub fn try_acquire_single_instance_with_wait(
    ns: &RuntimeNamespace,
    role: &str,
    wait_ms: u32,
) -> Result<SingleInstanceOutcome, String> {
    let mutex_name = build_scoped_mutex_name(ns, role);
    let window_class = ns.message_window_class(role);
    let wide_name = encode_wide_nul(&mutex_name);

    // 与 C++ 主宿主保持一致：显式授予同用户跨 IL 同步权 + 拒绝低完整性抢占。
    let sddl_str = query_current_process_user_sid()
        .map(|sid| build_current_user_pipe_sddl(&sid, true))
        .unwrap_or_else(|_| build_current_user_pipe_sddl("", true));
    let wide_sddl = encode_wide_nul(&sddl_str);

    let mut sd = PSECURITY_DESCRIPTOR::default();
    let sd_ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide_sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .is_ok()
    };

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: if sd_ok { sd.0 } else { null_mut() },
        bInheritHandle: false.into(),
    };

    // CREATE_MUTEX_INITIAL_OWNER = 0x0000_0001；只申请 SYNCHRONIZE | MUTEX_MODIFY_STATE
    const CREATE_MUTEX_INITIAL_OWNER: u32 = 0x0000_0001;
    let access = SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000 | MUTEX_MODIFY_STATE.0);

    let create_res = unsafe {
        CreateMutexExW(
            if sd_ok { Some(&sa) } else { None },
            PCWSTR(wide_name.as_ptr()),
            CREATE_MUTEX_INITIAL_OWNER,
            access.0,
        )
    };
    let last_err = unsafe { GetLastError() };

    if sd_ok && !sd.0.is_null() {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }

    match create_res {
        Ok(handle) => {
            if last_err == ERROR_ALREADY_EXISTS {
                if wait_ms > 0 {
                    let wr = unsafe { WaitForSingleObject(handle, wait_ms) };
                    if wr == WAIT_OBJECT_0 || wr == WAIT_ABANDONED {
                        return Ok(SingleInstanceOutcome::Acquired(SingleInstanceGuard {
                            handle,
                            mutex_name,
                            window_class,
                            owned: true,
                        }));
                    }
                }
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Ok(SingleInstanceOutcome::AlreadyRunning { mutex_name })
            } else {
                Ok(SingleInstanceOutcome::Acquired(SingleInstanceGuard {
                    handle,
                    mutex_name,
                    window_class,
                    owned: true,
                }))
            }
        }
        Err(err) => {
            if last_err == ERROR_ACCESS_DENIED {
                // 已存在高完整性同用户实例且当前令牌权限受限时同样视作已运行
                Ok(SingleInstanceOutcome::AlreadyRunning { mutex_name })
            } else {
                Err(format!("CreateMutexExW('{mutex_name}') 失败: {err}"))
            }
        }
    }
}

/// 在向已运行宿主转发激活/Shell 动作前，显式授予其前台窗口激活权 (`AllowSetForegroundWindow`)。
pub fn allow_foreground_for_window(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let mut target_pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut target_pid));
        if target_pid != 0 {
            let _ = AllowSetForegroundWindow(target_pid);
        }
    }
}

/// 在当前命名空间内查找已运行主宿主的隐藏消息窗句柄。
pub fn find_existing_host_window(ns: &RuntimeNamespace, role: &str) -> Option<HWND> {
    let class_name = ns.message_window_class(role);
    let wide_class = encode_wide_nul(&class_name);
    let found = unsafe { FindWindowW(PCWSTR(wide_class.as_ptr()), PCWSTR::null()) };
    match found {
        Ok(hwnd) if !hwnd.0.is_null() => Some(hwnd),
        _ => None,
    }
}

/// 向同命名空间已运行主宿主转发激活或退出消息（带超时防挂起，绝不阻塞主线程）。
pub fn forward_command_to_running_instance(
    ns: &RuntimeNamespace,
    role: &str,
    command: ForwardCommand,
) -> bool {
    let Some(hwnd) = find_existing_host_window(ns, role) else {
        return false;
    };

    if matches!(command, ForwardCommand::Activate(_)) {
        allow_foreground_for_window(hwnd);
    }

    let (msg, wparam) = match command {
        ForwardCommand::Quit => (WM_TOOLS3000_QUIT, 0usize),
        ForwardCommand::Activate(intent) => {
            let action = intent
                .to_activate_wparam()
                .unwrap_or(crate::constants::ACTIVATE_ACTION_SHOW_SETTINGS);
            (WM_TOOLS3000_ACTIVATE, action)
        }
    };

    let mut result: usize = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            WPARAM(wparam),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            SINGLE_INSTANCE_FORWARD_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    sent.0 != 0
}

pub(crate) fn encode_wide_nul(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_test_ns(tag: &str) -> RuntimeNamespace {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kAppTest_{tag}_{}_{n}", std::process::id());
        ns.allow_scm_service = false;
        ns
    }

    #[test]
    fn local_namespace_single_instance_blocks_duplicate_and_isolates_namespaces() {
        let ns_a = unique_test_ns("Alpha");
        let ns_b = unique_test_ns("Beta");

        let guard_a = match try_acquire_single_instance(&ns_a, "Main").expect("acquire A") {
            SingleInstanceOutcome::Acquired(g) => g,
            SingleInstanceOutcome::AlreadyRunning { mutex_name } => {
                panic!("预期首次获取成功，但遇到冲突: {mutex_name}")
            }
        };
        assert!(guard_a.mutex_name().starts_with(r"Local\"));
        assert!(guard_a.mutex_name().contains(&ns_a.prefix));

        // 同命名空间第二次获取必须识别为 AlreadyRunning
        let dup_a = try_acquire_single_instance(&ns_a, "Main").expect("second probe A");
        assert!(matches!(dup_a, SingleInstanceOutcome::AlreadyRunning { .. }));

        // 不同隔离命名空间（模拟同机双仓或独立沙箱）必须互不阻塞
        let guard_b = try_acquire_single_instance(&ns_b, "Main").expect("acquire B");
        assert!(matches!(guard_b, SingleInstanceOutcome::Acquired(_)));

        // 释放 A 后必须可以重新获取
        drop(guard_a);
        let reacquire_a = try_acquire_single_instance(&ns_a, "Main").expect("reacquire A");
        assert!(matches!(reacquire_a, SingleInstanceOutcome::Acquired(_)));
    }
}
