//! 按键回显密码框自动静音与隐私排除应用策略。
//!
//! 纯策略逻辑零 Win32 副作用，支持 100% 确定性离线单元测试；
//! 同时提供 `#[cfg(windows)]` 真实前台窗口与 `ES_PASSWORD` / `EM_GETPASSWORDCHAR` 探针。

use serde::{Deserialize, Serialize};

use crate::constants::{
    ALLOWED_OVERLAY_CLASS_SUBSTRINGS, ALLOWED_OVERLAY_EXACT_CLASSES,
    DEFAULT_PRIVACY_EXCLUDED_PROCESSES, ES_PASSWORD_STYLE,
};
use crate::style::{KeycastSettings, normalize_exe_name};

/// 前台焦点窗口与隐私上下文快照（可由 Win32 实时探针或单元测试构造）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycastForegroundContext {
    pub process_name: String,
    pub window_class: String,
    pub focused_control_class: String,
    pub focused_control_style: u32,
    pub password_char: u16,
    pub uia_is_password: bool,
    pub is_fullscreen_exclusive: bool,
    pub capture_overlay_visible: bool,
}

/// 隐私静音裁决结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMuteDecision {
    Allowed,
    Disabled,
    CaptureOverlayVisible,
    PasswordFieldFocused,
    PrivacyExcludedApp,
    FullscreenBypass,
}

impl PrivacyMuteDecision {
    #[inline]
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// 判定焦点控件是否属于密码输入框（兼容 Win32 `ES_PASSWORD`、`EM_GETPASSWORDCHAR`、UIA `IsPassword` 与常见密码类名提示）。
pub fn is_password_input_focused(ctx: &KeycastForegroundContext) -> bool {
    if ctx.uia_is_password {
        return true;
    }
    if (ctx.focused_control_style & ES_PASSWORD_STYLE) != 0 {
        return true;
    }
    if ctx.password_char != 0 {
        return true;
    }
    let lower_cls = ctx.focused_control_class.to_ascii_lowercase();
    if lower_cls.contains("password") || lower_cls.contains("credential") {
        return true;
    }
    let lower_win = ctx.window_class.to_ascii_lowercase();
    lower_win.contains("credential dialog")
}

/// 判定进程名是否命中隐私排除名单（内置 11 个敏感进程 + 用户自定义排除名单）。
pub fn is_privacy_excluded_app(
    process_name: &str,
    include_builtin_sensitive: bool,
    user_excluded_apps: &[String],
) -> bool {
    let norm = normalize_exe_name(process_name);
    if norm.is_empty() {
        return false;
    }
    if include_builtin_sensitive
        && DEFAULT_PRIVACY_EXCLUDED_PROCESSES
            .iter()
            .any(|&p| p == norm)
    {
        return true;
    }
    user_excluded_apps
        .iter()
        .any(|entry| normalize_exe_name(entry) == norm)
}

/// 判定窗口类名是否属于允许叠加回显的辅助浮层（不被全屏免打扰误判）。
pub fn is_allowed_overlay_window_class(class_name: &str) -> bool {
    if class_name.starts_with("Tools3000_") {
        return true;
    }
    if ALLOWED_OVERLAY_EXACT_CLASSES.contains(&class_name) {
        return true;
    }
    ALLOWED_OVERLAY_CLASS_SUBSTRINGS
        .iter()
        .any(|&sub| class_name.contains(sub))
}

/// 综合评估当前击键是否应被静音拦截。
///
/// 优先级铁律：
/// 1. 密码输入框与隐私排除应用享有最高安全优先级（即使在录屏停靠模式下，只要开启自动静音也必须保护密码与凭据绝不泄露入镜！）；
/// 2. 非录屏停靠模式下，全局关闭、截图浮层活跃与全屏免打扰生效；
/// 3. 录屏选区停靠模式下，允许绕过全局关闭与全屏免打扰（录屏场景正需要展示快捷键）。
pub fn evaluate_privacy_mute(
    settings: &KeycastSettings,
    ctx: &KeycastForegroundContext,
    is_docked_recording: bool,
) -> PrivacyMuteDecision {
    if settings.auto_mute_password_fields && is_password_input_focused(ctx) {
        return PrivacyMuteDecision::PasswordFieldFocused;
    }
    if is_privacy_excluded_app(
        &ctx.process_name,
        settings.auto_mute_privacy_apps,
        &settings.privacy_excluded_apps,
    ) {
        return PrivacyMuteDecision::PrivacyExcludedApp;
    }
    if !is_docked_recording && !settings.enabled {
        return PrivacyMuteDecision::Disabled;
    }
    if !is_docked_recording && ctx.capture_overlay_visible {
        return PrivacyMuteDecision::CaptureOverlayVisible;
    }
    if !is_docked_recording
        && settings.auto_bypass_fullscreen
        && ctx.is_fullscreen_exclusive
        && !is_allowed_overlay_window_class(&ctx.window_class)
    {
        return PrivacyMuteDecision::FullscreenBypass;
    }
    PrivacyMuteDecision::Allowed
}

/// Win32 实时前台窗口与密码框无阻塞探针（使用 15ms `SendMessageTimeoutW` 杜绝挂起）。
#[cfg(windows)]
pub fn probe_foreground_context_win32(
    is_fullscreen_exclusive: bool,
    capture_overlay_visible: bool,
) -> KeycastForegroundContext {
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
        GetWindowLongPtrW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    };
    use windows::core::PWSTR;

    use crate::constants::{EM_GETPASSWORDCHAR_MSG, PASSWORD_PROBE_TIMEOUT_MS};

    let mut ctx = KeycastForegroundContext {
        is_fullscreen_exclusive,
        capture_overlay_visible,
        ..Default::default()
    };

    // SAFETY: 标准只读 Win32 窗口查询，所有缓冲区均带显式容量边界与空句柄校验。
    unsafe {
        let fg: HWND = GetForegroundWindow();
        if fg.0.is_null() {
            return ctx;
        }

        let mut cls_buf = [0u16; 256];
        let cls_len = GetClassNameW(fg, &mut cls_buf);
        if cls_len > 0 {
            ctx.window_class = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
        }

        let mut pid: u32 = 0;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid != 0
            && let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        {
            let mut path_buf = [0u16; 512];
            let mut len = path_buf.len() as u32;
            if QueryFullProcessImageNameW(
                proc_handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(path_buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
                && len > 0
            {
                let full_path = String::from_utf16_lossy(&path_buf[..len as usize]);
                ctx.process_name = normalize_exe_name(&full_path);
            }
            let _ = CloseHandle(proc_handle);
        }

        if tid != 0 {
            let mut gti = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(tid, &mut gti).is_ok() && !gti.hwndFocus.0.is_null() {
                let focus_hwnd = gti.hwndFocus;
                let mut fcls_buf = [0u16; 128];
                let flen = GetClassNameW(focus_hwnd, &mut fcls_buf);
                if flen > 0 {
                    ctx.focused_control_class =
                        String::from_utf16_lossy(&fcls_buf[..flen as usize]);
                }
                ctx.focused_control_style = GetWindowLongPtrW(focus_hwnd, GWL_STYLE) as u32;

                let mut pw_result: usize = 0;
                let sent = SendMessageTimeoutW(
                    focus_hwnd,
                    EM_GETPASSWORDCHAR_MSG,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    PASSWORD_PROBE_TIMEOUT_MS,
                    Some(&mut pw_result),
                );
                if sent.0 != 0 && pw_result != 0 && pw_result <= u16::MAX as usize {
                    ctx.password_char = pw_result as u16;
                }
            }
        }
    }

    ctx
}
