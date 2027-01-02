//! 通用浮窗任务栏与专注助手安全护栏 (`overlay_shell_guard.rs`)。
//!
//! 职责边界（纯通用层，零业务反向依赖，同时覆盖 DirectComposition 与 LayeredPresenter 降级路径）：
//! 1. 为无任务栏入口的非抢焦浮窗挂接当前线程共享的不可见辅助宿主窗 (`Tools3000_OverlayHelperOwner`, `NonRudeHWND`)，
//!    消除透明浮窗与 Explorer 任务栏 / Alt+Tab 争抢顶层 Z-Order；
//! 2. 统一写入 `SetPropW("NonRudeHWND", 1)`，告知任务栏与专注助手该浮窗不独占屏幕、不拦截任务栏点击；
//! 3. 对纯穿透浮窗附加 Win11 `DWMWCP_DONOTROUND`（Win10 自动静默忽略）与 `DWMWA_TRANSITIONS_FORCEDISABLED`
//!    （关闭 DWM 弹出淡入淡出残影截获命中）。

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetWindowThreadProcessId, IsWindow, SetPropW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::native_win::to_wide_null;

thread_local! {
    static THREAD_OVERLAY_HELPER_OWNER: RefCell<usize> = const { RefCell::new(0) };
}

/// 纯策略：判定给定浮窗是否应挂接不可见辅助 Owner（防止无任务栏浮窗成为独立顶层孤岛干扰任务栏与 Alt+Tab）。
#[inline]
pub const fn should_attach_overlay_helper_owner(app_window: bool, no_activate: bool) -> bool {
    !app_window && no_activate
}

/// 纯策略：判定给定浮窗是否应附加 `NonRudeHWND` 与任务栏安全属性。
#[inline]
pub const fn should_apply_non_rude_overlay_attrs(app_window: bool) -> bool {
    !app_window
}

/// 获取或按需创建当前 UI 线程的不可见共享辅助宿主窗 (`Tools3000_OverlayHelperOwner`, `NonRudeHWND`)。
///
/// 兼容 Windows 10 / 11 全版本及 WARP / RDP 降级路径；创建失败时安全回退 `None`。
pub fn ensure_overlay_helper_owner_window() -> Option<HWND> {
    if cfg!(test) {
        return None;
    }
    let cur_tid = unsafe { GetCurrentThreadId() };
    THREAD_OVERLAY_HELPER_OWNER.with(|cell| {
        let existing = *cell.borrow();
        if existing != 0 {
            let h = HWND(existing as *mut c_void);
            if unsafe { IsWindow(Some(h)).as_bool() }
                && unsafe { GetWindowThreadProcessId(h, None) } == cur_tid
            {
                return Some(h);
            }
            *cell.borrow_mut() = 0;
        }
        let hinst = unsafe { GetModuleHandleW(PCWSTR::null()).ok() }.map(HINSTANCE::from);
        let static_w = to_wide_null("STATIC");
        let title_w = to_wide_null("Tools3000_OverlayHelperOwner");
        let created = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                PCWSTR(static_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            )
            .ok()?
        };
        if created.0.is_null() {
            return None;
        }
        let non_rude = to_wide_null("NonRudeHWND");
        unsafe {
            let _ = SetPropW(
                created,
                PCWSTR(non_rude.as_ptr()),
                Some(HANDLE(std::ptr::dangling_mut::<c_void>())),
            );
        }
        *cell.borrow_mut() = created.0 as usize;
        Some(created)
    })
}

/// 为非任务栏应用浮窗统一施加任务栏与专注助手安全护栏（全仓通用层收口，覆盖 DComp 与 Layered 降级路径）。
pub fn apply_taskbar_safe_overlay_attributes(hwnd: HWND, click_through: bool) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    let non_rude = to_wide_null("NonRudeHWND");
    unsafe {
        let _ = SetPropW(
            hwnd,
            PCWSTR(non_rude.as_ptr()),
            Some(HANDLE(std::ptr::dangling_mut::<c_void>())),
        );
        if click_through {
            let no_round: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&no_round as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            let disable_transitions: i32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&disable_transitions as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskbar_safe_overlay_policy_covers_passive_popups_without_affecting_app_windows() {
        assert!(should_attach_overlay_helper_owner(false, true));
        assert!(!should_attach_overlay_helper_owner(true, true));
        assert!(!should_attach_overlay_helper_owner(false, false));

        assert!(should_apply_non_rude_overlay_attrs(false));
        assert!(!should_apply_non_rude_overlay_attrs(true));
    }
}
