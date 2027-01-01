//! R3.4 敏感密码窗 1ns 脱钩避让检测 (`SensitivePasswordField`)。
//!
//! 结合已知密码管理器进程名（KeePass / Bitwarden / 1Password / CredentialUIBroker 等）、
//! 安全桌面 (`Winlogon`) 与 UIA `IsPassword` 辅助判断，严禁静态预载 UIAutomation COM 重型 DLL。

use serde::{Deserialize, Serialize};

/// 已知密码管理器及 Windows 凭据对话框进程名黑名单（小写，含 `.exe`）。
pub const KNOWN_PASSWORD_MANAGER_PROCESSES: &[&str] = &[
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

/// 已知凭据/密码对话框窗口类名。
pub const CREDENTIAL_WINDOW_CLASSES: &[&str] = &[
    "Credential Dialog Xaml Host",
    "CredDialog",
];

/// 敏感密码区域触发原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitiveFieldReason {
    None,
    PasswordManagerProcess,
    UiaIsPassword,
    SecureDesktop,
    CredentialWindowClass,
}

/// 敏感密码场评估输入上下文（支持 100% 离线确定性测试与实机探针注入）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SensitiveFieldContext {
    pub process_name: Option<String>,
    pub window_class: Option<String>,
    pub window_title: Option<String>,
    pub uia_is_password: bool,
    pub is_secure_desktop: bool,
}

/// 敏感密码场评估结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensitiveFieldVerdict {
    pub is_sensitive: bool,
    pub reason: SensitiveFieldReason,
}

/// 判定进程名或路径是否命中已知密码管理器 / 系统凭据进程。
pub fn is_known_password_manager_process(process_name_or_path: &str) -> bool {
    let trimmed = process_name_or_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    KNOWN_PASSWORD_MANAGER_PROCESSES
        .iter()
        .any(|&known| base == known)
}

/// 判定窗口类名是否命中已知系统凭据输入窗口类。
pub fn is_credential_window_class(class_name: &str) -> bool {
    let trimmed = class_name.trim();
    !trimmed.is_empty()
        && CREDENTIAL_WINDOW_CLASSES
            .iter()
            .any(|&known| trimmed.eq_ignore_ascii_case(known))
}

/// 确定性纯函数：综合进程黑名单、安全桌面、凭据窗口类与 UIA `IsPassword` 评估是否须脱钩避让。
pub fn evaluate_sensitive_password_field(ctx: &SensitiveFieldContext) -> SensitiveFieldVerdict {
    if ctx.is_secure_desktop {
        return SensitiveFieldVerdict {
            is_sensitive: true,
            reason: SensitiveFieldReason::SecureDesktop,
        };
    }
    if ctx.uia_is_password {
        return SensitiveFieldVerdict {
            is_sensitive: true,
            reason: SensitiveFieldReason::UiaIsPassword,
        };
    }
    if let Some(ref proc_name) = ctx.process_name
        && is_known_password_manager_process(proc_name)
    {
        return SensitiveFieldVerdict {
            is_sensitive: true,
            reason: SensitiveFieldReason::PasswordManagerProcess,
        };
    }
    if let Some(ref cls) = ctx.window_class
        && is_credential_window_class(cls)
    {
        return SensitiveFieldVerdict {
            is_sensitive: true,
            reason: SensitiveFieldReason::CredentialWindowClass,
        };
    }
    SensitiveFieldVerdict {
        is_sensitive: false,
        reason: SensitiveFieldReason::None,
    }
}

/// 探测当前输入桌面是否处于 Windows 安全桌面 (`Winlogon`，如 UAC 弹窗 / Ctrl+Alt+Del)。
/// 采用只读 `GetModuleHandleW("user32.dll")` + `GetProcAddress` 动态查询，零静态额外导入表依赖。
#[cfg(windows)]
pub fn is_input_desktop_secure_desktop() -> bool {
    use std::ffi::c_void;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{PCSTR, PCWSTR};

    const DESKTOP_READOBJECTS: u32 = 0x0001;
    const UOI_NAME: u32 = 2;

    let user32_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    let Ok(user32) = (unsafe { GetModuleHandleW(PCWSTR(user32_name.as_ptr())) }) else {
        return false;
    };

    let Some(p_open) = (unsafe { GetProcAddress(user32, PCSTR(c"OpenInputDesktop".as_ptr().cast())) })
    else {
        return false;
    };
    let Some(p_query) =
        (unsafe { GetProcAddress(user32, PCSTR(c"GetUserObjectInformationW".as_ptr().cast())) })
    else {
        return false;
    };
    let Some(p_close) = (unsafe { GetProcAddress(user32, PCSTR(c"CloseDesktop".as_ptr().cast())) })
    else {
        return false;
    };

    type OpenInputDesktopFn = unsafe extern "system" fn(u32, i32, u32) -> *mut c_void;
    type GetUserObjectInfoWFn =
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32, *mut u32) -> i32;
    type CloseDesktopFn = unsafe extern "system" fn(*mut c_void) -> i32;

    let open_fn: OpenInputDesktopFn =
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, OpenInputDesktopFn>(p_open) };
    let query_fn: GetUserObjectInfoWFn =
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, GetUserObjectInfoWFn>(p_query) };
    let close_fn: CloseDesktopFn =
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseDesktopFn>(p_close) };

    let hdesk = unsafe { open_fn(0, 0, DESKTOP_READOBJECTS) };
    if hdesk.is_null() {
        // 无法以普通用户读权限打开当前输入桌面时，通常说明已切换至高权限安全桌面 (Winlogon)
        return true;
    }

    let mut name_buf = [0u16; 64];
    let mut needed: u32 = 0;
    let ok = unsafe {
        query_fn(
            hdesk,
            UOI_NAME,
            name_buf.as_mut_ptr().cast(),
            (name_buf.len() * 2) as u32,
            &mut needed,
        )
    };
    unsafe {
        let _ = close_fn(hdesk);
    }
    if ok == 0 {
        return false;
    }
    let len = name_buf.iter().position(|&c| c == 0).unwrap_or(name_buf.len());
    let desk_name = String::from_utf16_lossy(&name_buf[..len]);
    desk_name.eq_ignore_ascii_case("Winlogon")
}

#[cfg(not(windows))]
pub fn is_input_desktop_secure_desktop() -> bool {
    false
}

/// 采集当前前景窗口的进程名、类名与安全桌面状态（供 P1 热路径后台检查 `SensitivePasswordField`）。
#[cfg(windows)]
pub fn probe_foreground_sensitive_context(uia_is_password: bool) -> SensitiveFieldContext {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId,
    };
    use windows::core::PWSTR;

    let is_secure_desktop = is_input_desktop_secure_desktop();
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return SensitiveFieldContext {
            uia_is_password,
            is_secure_desktop,
            ..SensitiveFieldContext::default()
        };
    }

    let mut cls_buf = [0u16; 128];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    let window_class = if cls_len > 0 {
        Some(String::from_utf16_lossy(&cls_buf[..cls_len as usize]))
    } else {
        None
    };

    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let mut process_name = None;
    if pid != 0
        && let Ok(proc_h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
    {
        struct Owned(HANDLE);
        impl Drop for Owned {
            fn drop(&mut self) {
                if !self.0.is_invalid() && !self.0.0.is_null() {
                    unsafe {
                        let _ = CloseHandle(self.0);
                    }
                }
            }
        }
        let owned = Owned(proc_h);
        let mut path_buf = [0u16; 512];
        let mut path_len = path_buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                owned.0,
                PROCESS_NAME_WIN32,
                PWSTR(path_buf.as_mut_ptr()),
                &mut path_len,
            )
            .is_ok()
        };
        if ok && path_len > 0 {
            let full = String::from_utf16_lossy(&path_buf[..path_len as usize]);
            if let Some(base) = full.rsplit(['\\', '/']).next() {
                process_name = Some(base.to_string());
            }
        }
    }

    SensitiveFieldContext {
        process_name,
        window_class,
        window_title: None,
        uia_is_password,
        is_secure_desktop,
    }
}

#[cfg(not(windows))]
pub fn probe_foreground_sensitive_context(uia_is_password: bool) -> SensitiveFieldContext {
    SensitiveFieldContext {
        uia_is_password,
        ..SensitiveFieldContext::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_password_managers_uia_password_and_secure_desktop() {
        assert!(is_known_password_manager_process(
            r"C:\Program Files\KeePass Password Safe 2\KeePass.exe"
        ));
        assert!(is_known_password_manager_process("Bitwarden.exe"));
        assert!(is_known_password_manager_process("1Password.exe"));
        assert!(is_known_password_manager_process("CredentialUIBroker.exe"));
        assert!(!is_known_password_manager_process("explorer.exe"));

        let v1 = evaluate_sensitive_password_field(&SensitiveFieldContext {
            process_name: Some("KeePassXC.exe".to_string()),
            ..Default::default()
        });
        assert!(v1.is_sensitive);
        assert_eq!(v1.reason, SensitiveFieldReason::PasswordManagerProcess);

        let v2 = evaluate_sensitive_password_field(&SensitiveFieldContext {
            process_name: Some("chrome.exe".to_string()),
            uia_is_password: true,
            ..Default::default()
        });
        assert!(v2.is_sensitive);
        assert_eq!(v2.reason, SensitiveFieldReason::UiaIsPassword);

        let v3 = evaluate_sensitive_password_field(&SensitiveFieldContext {
            is_secure_desktop: true,
            ..Default::default()
        });
        assert!(v3.is_sensitive);
        assert_eq!(v3.reason, SensitiveFieldReason::SecureDesktop);

        let v4 = evaluate_sensitive_password_field(&SensitiveFieldContext {
            window_class: Some("Credential Dialog Xaml Host".to_string()),
            ..Default::default()
        });
        assert!(v4.is_sensitive);
        assert_eq!(v4.reason, SensitiveFieldReason::CredentialWindowClass);

        let ok = evaluate_sensitive_password_field(&SensitiveFieldContext {
            process_name: Some("notepad.exe".to_string()),
            ..Default::default()
        });
        assert!(!ok.is_sensitive);
        assert_eq!(ok.reason, SensitiveFieldReason::None);
    }
}
