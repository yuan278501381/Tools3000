// ─────────────────────────────────────────────────────────────────────────────
// core/win_utils.rs — 安全无阻塞 Win32 系统原语封装
//                     包含：崩溃兜底托盘恢复阵列、非阻塞跨进程窗口探测、
//                     显示器 EDID 枚举、DWM 两阶段精准定位、内存工作集冷路径修剪
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::filter::{
    is_eligible_for_auto_center, is_eligible_for_auto_snap, is_eligible_user_window,
    WindowCandidateMeta,
};
use crate::core::geometry::{compensate_dwm_frame_bounds, RectI};
use crate::core::json::JsonValue;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use windows::core::{BOOL, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetGuiResources,
    GetProcessHandleCount, OpenProcess,
    TerminateProcess, GR_GDIOBJECTS, GR_USEROBJECTS, PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LMENU, VK_MENU,
};
use windows::Win32::UI::Shell::{
    IVirtualDesktopManager, SHGetFileInfoW, VirtualDesktopManager, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON, SHGFI_SMALLICON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows,
    GetAncestor, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, PostMessageW, SetForegroundWindow,
    SetWindowPos, ShowWindow, ShowWindowAsync, ASFW_ANY, GA_ROOT, GWL_EXSTYLE, GWL_STYLE,
    GW_OWNER, HWND_TOP, SC_MINIMIZE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, SW_SHOW, WM_CLOSE,
    WM_SYSCOMMAND, WS_CAPTION, WS_CHILD, WS_DISABLED, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP, WS_THICKFRAME,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 崩溃安全托盘恢复阵列（无锁静态 AtomicIsize，极端崩溃时保证用户窗口不丢失）
// ─────────────────────────────────────────────────────────────────────────────
use super::*;
pub fn activate_window_or_popup(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetLastActivePopup;
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let is_uwp = is_uwp_frame_class(&get_window_class_name(hwnd));
    if !is_uwp && is_hung_window(hwnd) {
        return false;
    }
    let popup = unsafe { GetLastActivePopup(hwnd) };
    if !is_uwp
        && !popup.0.is_null()
        && popup != hwnd
        && unsafe { IsWindow(Some(popup)).as_bool() && IsWindowVisible(popup).as_bool() }
        && activate_window(popup) {
            return true;
        }
    activate_window(hwnd)
}

pub fn get_exe_shell_icon(exe_path: &str, large: bool) -> Option<SafeIcon> {
    if exe_path.is_empty() {
        return None;
    }
    let wide = to_wide(exe_path);
    let mut shfi = SHFILEINFOW::default();
    let flags = SHGFI_ICON | windows::Win32::UI::Shell::SHGFI_USEFILEATTRIBUTES | if large { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
            Some(&mut shfi),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if res != 0 && !shfi.hIcon.is_invalid() {
        Some(SafeIcon::owned(shfi.hIcon))
    } else {
        None
    }
}

/// 采集单个窗口的完整候选元数据（安全无阻塞）
pub fn inspect_window_meta(hwnd: HWND) -> Option<(WindowCandidateMeta, u32, String)> {
    inspect_window_meta_inner(hwnd, None, true, false)
}

fn inspect_window_meta_inner(
    hwnd: HWND,
    vd_filter: Option<&mut crate::core::topology::VirtualDesktopFilter>,
    include_minimized: bool,
    fast_user_list_filter: bool,
) -> Option<(WindowCandidateMeta, u32, String)> {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let is_visible = IsWindowVisible(hwnd).as_bool();
        if !is_visible {
            return None;
        }
        let is_hung = IsHungAppWindow(hwnd).as_bool();
        if is_hung {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let root = GetAncestor(hwnd, GA_ROOT);
        let is_child = (style & WS_CHILD.0) != 0 || root.0.is_null() || root != hwnd;
        if is_child {
            return None;
        }
        let is_disabled = (style & WS_DISABLED.0) != 0;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        let is_resizable = (style & WS_THICKFRAME.0) != 0;
        let is_popup = (style & WS_POPUP.0) != 0;
        let is_minimized = IsIconic(hwnd).as_bool();
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let is_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
        let is_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
        let is_no_activate = (ex_style & WS_EX_NOACTIVATE.0) != 0;
        let has_owner = GetWindow(hwnd, GW_OWNER)
            .map(|o| !o.0.is_null())
            .unwrap_or(false);

        // 热路径微秒级早退：在读取标题、OpenProcess 与 DWM 属性前直接淘汰非用户列表窗口
        if fast_user_list_filter
            && (is_disabled
                || (!include_minimized && is_minimized)
                || is_tool_window
                || (has_owner && !is_app_window)
                || (is_no_activate && !is_app_window))
        {
            return None;
        }

        let cloaked_flags = get_window_cloaked_flags(hwnd);
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        let class_name = get_window_class_name(hwnd);
        let on_current_desktop = if cloaked_flags == DWM_CLOAKED_SHELL_FLAG
            && is_minimized
            && is_uwp_frame_class(&class_name)
        {
            if let Some(filter) = vd_filter {
                filter.is_on_current_desktop(hwnd)
            } else {
                crate::core::topology::is_window_on_current_virtual_desktop(hwnd)
            }
        } else {
            false
        };
        let is_cloaked = should_treat_window_as_cloaked(
            cloaked_flags,
            &class_name,
            is_minimized,
            on_current_desktop,
        );
        if fast_user_list_filter && is_cloaked {
            return None;
        }
        let title = get_window_title_safe(hwnd);
        if fast_user_list_filter && title.trim().is_empty() {
            return None;
        }
        let (pid, mut process_name, mut exe_path) = get_window_process_info(hwnd);
        if is_uwp_frame_class(&class_name)
            && let Some((_, core_pid, _)) = find_uwp_core_window(hwnd) {
                let core_exe = query_process_exe_path(core_pid);
                if !core_exe.is_empty() {
                    if let Some(fname) = Path::new(&core_exe).file_name().and_then(|s| s.to_str())
                        && !fname.is_empty() {
                            process_name = fname.to_string();
                        }
                    exe_path = core_exe;
                }
            }

        Some((
            WindowCandidateMeta {
                is_child,
                is_visible,
                is_cloaked,
                is_minimized,
                is_hung,
                is_disabled,
                has_owner,
                has_caption,
                is_resizable,
                is_popup,
                is_tool_window,
                is_app_window,
                is_no_activate,
                rect: rect_from_win32(rc),
                title,
                class_name,
                process_name,
            },
            pid,
            exe_path,
        ))
    }
}

/// 底层权威顶层窗口门禁：双重校验非 WS_CHILD 且 GetAncestor(GA_ROOT) == hwnd，
/// 杜绝文件对话框/资源管理器内嵌 SHELLDLL_DefView 等任何子控件被当作独立顶层窗口操作。
pub fn is_top_level_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CHILD.0) != 0 {
            return false;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        !root.0.is_null() && root == hwnd
    }
}

/// 检查指定窗口是否为合法可管理用户顶层窗口
pub fn is_manageable_window(hwnd: HWND, include_minimized: bool, excluded_apps: &[String]) -> bool {
    if !is_top_level_window(hwnd) {
        return false;
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let Some((meta, pid, _)) = inspect_window_meta(hwnd) else {
        return false;
    };
    if pid == self_pid {
        return false;
    }
    is_eligible_user_window(&meta, include_minimized, excluded_apps)
}

/// 检查 EVENT_OBJECT_SHOW 新显窗口是否符合自动居中 (centerNewWindows) 的严格顶层主窗资格
pub fn is_auto_center_candidate(hwnd: HWND, excluded_apps: &[String]) -> bool {
    if !is_top_level_window(hwnd) {
        return false;
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let Some((meta, pid, _)) = inspect_window_meta(hwnd) else {
        return false;
    };
    if pid == self_pid {
        return false;
    }
    is_eligible_for_auto_center(&meta, excluded_apps)
}

/// 检查 EVENT_OBJECT_SHOW 新显窗口是否符合自动停靠上次分区 (rememberLastZone) 的严格顶层可缩放窗资格
pub fn is_auto_snap_candidate(hwnd: HWND, excluded_apps: &[String]) -> bool {
    if !is_top_level_window(hwnd) {
        return false;
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let Some((meta, pid, _)) = inspect_window_meta(hwnd) else {
        return false;
    };
    if pid == self_pid {
        return false;
    }
    is_eligible_for_auto_snap(&meta, excluded_apps)
}

/// 按 Z-Order 枚举所有合法用户顶层窗口
pub fn enumerate_user_windows(
    include_minimized: bool,
    excluded_apps: &[String],
) -> Vec<WindowInfo> {
    enumerate_user_windows_with_vd_filter(include_minimized, excluded_apps, None, None)
}

/// 高速复用版本：允许调用方传入已采集显示器快照与可复用 `VirtualDesktopFilter`，
/// 避免每次 Alt+Tab 重复枚举显示器及对每个最小化 UWP 窗口反复 `CoCreateInstance`。
pub fn enumerate_user_windows_with_vd_filter(
    include_minimized: bool,
    excluded_apps: &[String],
    monitors_override: Option<&[MonitorInfo]>,
    vd_filter: Option<&mut crate::core::topology::VirtualDesktopFilter>,
) -> Vec<WindowInfo> {
    let owned_monitors;
    let monitors: &[MonitorInfo] = match monitors_override {
        Some(m) => m,
        None => {
            owned_monitors = enumerate_monitors();
            &owned_monitors
        }
    };
    let self_pid = unsafe { GetCurrentProcessId() };

    struct EnumState<'a, 'b> {
        include_minimized: bool,
        excluded_apps: &'a [String],
        monitors: &'a [MonitorInfo],
        vd_filter: Option<&'b mut crate::core::topology::VirtualDesktopFilter>,
        self_pid: u32,
        out: Vec<WindowInfo>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL { unsafe {
        let state = &mut *(lparam.0 as *mut EnumState<'_, '_>);
        let vd_ref = state.vd_filter.as_deref_mut();
        if let Some((meta, pid, exe_path)) =
            inspect_window_meta_inner(hwnd, vd_ref, state.include_minimized, true)
            && pid != state.self_pid
            && is_eligible_user_window(&meta, state.include_minimized, state.excluded_apps)
        {
            let mon_id = monitor_for_hwnd(hwnd, state.monitors)
                .map(|m| m.id)
                .unwrap_or_default();
            let is_maximized = IsZoomed(hwnd).as_bool();
            state.out.push(WindowInfo {
                hwnd,
                pid,
                title: meta.title,
                class_name: meta.class_name,
                process_name: meta.process_name,
                exe_path,
                rect: meta.rect,
                monitor_id: mon_id,
                is_maximized,
                is_minimized: meta.is_minimized,
            });
        }
        TRUE
    }}

    let mut state = EnumState {
        include_minimized,
        excluded_apps,
        monitors,
        vd_filter,
        self_pid,
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut state as *mut EnumState<'_, '_> as isize),
        );
    }
    state.out
}

/// 获取目标窗口精确可视外框（优先 DWMWA_EXTENDED_FRAME_BOUNDS，回退 GetWindowRect）
pub fn get_window_visual_rect(hwnd: HWND) -> Option<RectI> {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }
        let mut ext = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut ext as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok()
        {
            let r = rect_from_win32(ext);
            if r.is_valid() {
                return Some(r);
            }
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            let r = rect_from_win32(rc);
            if r.is_valid() {
                return Some(r);
            }
        }
        None
    }
}

/// 检测 Windows 系统当前是否处于深色应用主题（用于 theme == "system" 自动跟随）
pub fn is_system_dark_mode() -> bool {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        REG_DWORD, REG_VALUE_TYPE,
    };
    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let val_name = to_wide("AppsUseLightTheme");
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut data: u32 = 1;
        let mut data_size = size_of::<u32>() as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&mut val_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut data_size),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() && val_type == REG_DWORD {
            data == 0
        } else {
            false
        }
    }
}

/// 两阶段 DPI 安全 DWM 零缝隙精确定位（自动解除最大化/最小化并等待状态落稳，先跨屏触发 WM_DPICHANGED，再按目标屏 DPI 补偿隐形阴影边框）
/// 若遭遇 UIPI 权限拒绝（提权窗口），静默返回 false 绝不刷错误日志
pub fn place_window_visual_rect(hwnd: HWND, desired_visible: RectI) -> bool {
    // 底层写屏障物理熔断：绝不允许将屏幕坐标 SetWindowPos 下发至任何 WS_CHILD 或非顶层子控件！
    if !is_top_level_window(hwnd) || !desired_visible.is_valid() || is_hung_window(hwnd) {
        return false;
    }
    unsafe {
        let was_iconic_or_zoomed = IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool();
        if was_iconic_or_zoomed {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            // 跨进程窗口执行 SW_RESTORE 后，GetWindowRect 与 DWM 阴影边框存在短异步窗口：
            // 最多等待 150ms 直到窗口实际退出最小化/最大化态且离开 -32000 离屏占位区，避免误算隐形边框导致移位缩放。
            let restore_deadline = std::time::Instant::now() + std::time::Duration::from_millis(150);
            while std::time::Instant::now() < restore_deadline {
                if !IsWindow(Some(hwnd)).as_bool() {
                    return false;
                }
                let still_special = IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool();
                let mut probe = RECT::default();
                let offscreen_minimized = GetWindowRect(hwnd, &mut probe).is_ok()
                    && (probe.left <= -30000 || probe.top <= -30000);
                if !still_special && !offscreen_minimized {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        // 执行最多 3 轮定位：第 1 轮迁移至目标显示器触发 WM_DPICHANGED，后续按新 DPI 下隐形阴影精确贴齐
        for pass in 0..3 {
            let mut win_rc = RECT::default();
            if GetWindowRect(hwnd, &mut win_rc).is_err() {
                return false;
            }
            let win_rect = rect_from_win32(win_rc);
            let ext_rect = get_window_visual_rect(hwnd).unwrap_or(win_rect);

            if pass >= 1 && ext_rect == desired_visible {
                break;
            }
            let compensated = compensate_dwm_frame_bounds(desired_visible, win_rect, ext_rect);
            if SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                compensated.left,
                compensated.top,
                compensated.width().max(64),
                compensated.height().max(48),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .is_err()
            {
                // UIPI 拒绝或窗口句柄并发销毁：静默退出不刷错误
                return false;
            }
            if pass == 0 && was_iconic_or_zoomed {
                // 刚从最小化/最大化恢复后的首轮落位，短暂让步等待跨进程窗口同步更新 DWM 边框再做精确补偿
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
        true
    }
}

/// 纯函数：裁决切窗阶段 C 是否允许发送无副作用掩码 Alt 破锁脉冲。
/// - 当低级键盘钩子活跃时，以原子物理 Alt 追踪位（`phys_alt_held`）为准，彻底免疫物理 `LAlt UP` 后
///   1ms 内内核 `GetAsyncKeyState(VK_MENU)` 仍短暂滞后返回按下态而误跳过破锁的竞态；
/// - 当键盘钩子未挂载时（如仅通过快捷键调用），安全回退至 `async_alt_down`。
#[inline]
pub fn send_alt_menu_suppress_mask() -> u32 {
    let mask_vk = VIRTUAL_KEY(crate::core::constants::VK_ALT_MENU_SUPPRESS_MASK);
    let extra_tag = crate::core::constants::SYNTHETIC_FG_UNLOCK_EXTRA_TAG;
    let make_key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: mask_vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: extra_tag,
            },
        },
    };
    let inputs = [make_key(KEYBD_EVENT_FLAGS(0)), make_key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) }
}

/// 向系统注入一次无副作用的「左 Alt + 0xE8 掩码键」脉冲并等待低级钩子排空退场，解除 Windows 11 前台焦点锁：
/// 1) 使用标准扫描码 `0x38` 的纯净左 Alt（VK_LMENU，严禁带 KEYEVENTF_EXTENDEDKEY 误发 AltGr 假 LCtrl）；
/// 2) 带 LLKHF_INJECTED 与 SYNTHETIC_FG_UNLOCK_EXTRA_TAG 标志，被我方低级键盘钩子首行零重入识别过滤；
/// 3) 中间夹带微软 Unassigned 掩码虚键 0xE8 彻底阻断旧前台 Win32 菜单与 WinUI 3 记事本 AccessKey KeyTips；
/// 4) 若独立钩子线程活跃，等待本轮合成 LAlt UP 彻底通过钩子并让旧前台消化后再返回，确保新激活的目标窗口 0 字节收到合成 Alt；
/// 5) 仅在物理 Alt 已抬起时调用，严禁干扰用户按住 Alt 导航。
unsafe fn send_masked_alt_foreground_unlock(kbd_hook_installed: bool) {
    let mask_vk = VIRTUAL_KEY(crate::core::constants::VK_ALT_MENU_SUPPRESS_MASK);
    let alt_scan = crate::core::constants::SCAN_CODE_LMENU;
    let extra_tag = crate::core::constants::SYNTHETIC_FG_UNLOCK_EXTRA_TAG;
    let seq_before = super::synthetic_fg_unlock_up_seq();

    let make_key = |vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: extra_tag,
            },
        },
    };

    let inputs = [
        make_key(VK_LMENU, alt_scan, KEYBD_EVENT_FLAGS(0)),
        make_key(mask_vk, 0, KEYBD_EVENT_FLAGS(0)),
        make_key(mask_vk, 0, KEYEVENTF_KEYUP),
        make_key(VK_LMENU, alt_scan, KEYEVENTF_KEYUP),
    ];
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };

    if should_wait_synthetic_alt_unlock_drain(kbd_hook_installed, sent) {
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(
                crate::core::constants::SYNTHETIC_ALT_UNLOCK_DRAIN_MAX_MS,
            );
        while super::synthetic_fg_unlock_up_seq() == seq_before
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // 给内核 RawInputThread 1 个极短调度片将已过钩子的 LAlt UP 投递给旧前台队列，再执行 SetForegroundWindow
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// 统一世界级前台窗口激活原语（兼容传统 Win32、提权窗口、TSF/小狼毫独立输入法与 Win11 WinUI3/UWP）：
/// - 严禁调用 `SwitchToThisWindow(hwnd, TRUE)`：Windows 11 Build 26100+ 中传 `fAltTab=TRUE` 会误唤醒
///   `explorer.exe` 的 `ForegroundStaging` 壳层保护带并劫持后续 `Tab`/`Alt UP` 绕过非 UIAccess 钩子；
/// - `allow_alt_unlock = true`：优先走零 `AttachThreadInput` 的无侵入原生/纯净左 Alt+0xFC 解锁直切，
///   彻底避免强行粘合撕裂双边进程输入队列导致 TSF/Rime 候选框错位与 Win11 记事本 XAML 焦点丢失；
/// - `allow_alt_unlock = false`：用于用户仍可能按住物理 Alt 的场景，绝不注入任何 Alt 脉冲。
pub fn force_foreground_window_ex(hwnd: HWND, allow_alt_unlock: bool) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let is_uwp = is_uwp_frame_class(&get_window_class_name(hwnd));
    if !is_uwp && is_hung_window(hwnd) {
        return false;
    }

    let core_info = if is_uwp {
        find_uwp_core_window(hwnd)
    } else {
        None
    };
    let core_hwnd = core_info.map(|(h, _, _)| h);

    struct ThreadAttachGuard {
        cur_tid: u32,
        attached: Vec<u32>,
    }
    impl Drop for ThreadAttachGuard {
        fn drop(&mut self) {
            for tid in self.attached.iter().rev() {
                unsafe {
                    let _ = AttachThreadInput(self.cur_tid, *tid, false);
                }
            }
        }
    }

    unsafe {
        // 1. 唤醒最小化或隐藏窗口：
        //    - UWP 窗口走异步 ShowWindowAsync，避免对 PLM 挂起态 UWP 同步 ShowWindow 阻塞或丢状态；
        //    - 非 UWP 且非挂起的常规 Win32/Electron 窗口走同步 ShowWindow，确保还原落位后再执行 SetForegroundWindow。
        if IsIconic(hwnd).as_bool() {
            if is_uwp {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        } else if !IsWindowVisible(hwnd).as_bool() {
            if is_uwp {
                let _ = ShowWindowAsync(hwnd, SW_SHOW);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }

        // 2. 同时向目标外框进程与 UWP 内部 AppContainer 子进程开放前台切换授权
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let mut target_pid = 0u32;
        let target_tid = GetWindowThreadProcessId(hwnd, Some(&mut target_pid));
        if target_pid != 0 {
            let _ = AllowSetForegroundWindow(target_pid);
        }
        if let Some((_, core_pid, _)) = core_info
            && core_pid != 0 && core_pid != target_pid {
                let _ = AllowSetForegroundWindow(core_pid);
            }

        let try_single_set_foreground = |target: HWND| -> bool {
            let sf_ok = SetForegroundWindow(target).as_bool();
            if is_window_effectively_foreground(hwnd, core_hwnd) {
                return true;
            }
            if should_poll_foreground_settle(sf_ok, false) {
                let deadline = std::time::Instant::now()
                    + std::time::Duration::from_millis(
                        crate::core::constants::FOREGROUND_ACTIVATION_SETTLE_MAX_MS,
                    );
                while std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    if is_window_effectively_foreground(hwnd, core_hwnd) {
                        return true;
                    }
                }
            }
            false
        };

        let try_direct_set_foreground = || -> bool {
            if try_single_set_foreground(hwnd) {
                return true;
            }
            if let Some(ch) = core_hwnd
                && try_single_set_foreground(ch) {
                    return true;
                }
            false
        };

        let try_attached_activate = |include_target: bool| -> bool {
            let cur_tid = GetCurrentThreadId();
            let fg = GetForegroundWindow();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let fg_core_tid = if !fg.0.is_null() && is_uwp_frame_class(&get_window_class_name(fg)) {
                find_uwp_core_window(fg).map(|(_, _, tid)| tid).unwrap_or(0)
            } else {
                0
            };
            let target_core_tid = core_info.map(|(_, _, tid)| tid).unwrap_or(0);

            let attach_candidates = if include_target {
                collect_unique_attach_tids(
                    cur_tid,
                    &[fg_tid, fg_core_tid, target_tid, target_core_tid],
                )
            } else {
                collect_unique_attach_tids(cur_tid, &[fg_tid, fg_core_tid])
            };
            let mut attached_tids = Vec::with_capacity(attach_candidates.len());
            for tid in attach_candidates {
                if AttachThreadInput(cur_tid, tid, true).as_bool() {
                    attached_tids.push(tid);
                }
            }
            let guard = ThreadAttachGuard {
                cur_tid,
                attached: attached_tids,
            };

            let _ = SetForegroundWindow(hwnd);
            if !is_window_effectively_foreground(hwnd, core_hwnd) {
                let _ = BringWindowToTop(hwnd);
                let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                let _ = SetForegroundWindow(hwnd);
            }
            if !is_window_effectively_foreground(hwnd, core_hwnd)
                && let Some(ch) = core_hwnd {
                    let _ = SetForegroundWindow(ch);
                }
            drop(guard);
            is_window_effectively_foreground(hwnd, core_hwnd)
        };

        let async_alt_down = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
        let phys_alt_held = super::is_phys_alt_held();
        let kbd_installed = super::is_kbd_hook_installed();
        let plan = resolve_foreground_activation_plan(
            allow_alt_unlock,
            async_alt_down,
            phys_alt_held,
            kbd_installed,
        );

        for &step in plan {
            let ok = match step {
                ForegroundActivationStep::DirectSetForeground => try_direct_set_foreground(),
                ForegroundActivationStep::MaskedAltUnlockDirect => {
                    send_masked_alt_foreground_unlock(kbd_installed);
                    try_direct_set_foreground()
                }
                ForegroundActivationStep::AttachForegroundOnly => try_attached_activate(false),
                ForegroundActivationStep::AttachForegroundAndTarget => try_attached_activate(true),
            };
            if ok {
                return true;
            }
        }

        is_window_effectively_foreground(hwnd, core_hwnd)
    }
}

/// 安全激活并切至前台（自动恢复最小化窗口并绕过 Windows 11 / UWP 前台焦点锁）
pub fn activate_window(hwnd: HWND) -> bool {
    force_foreground_window_ex(hwnd, true)
}

/// 非阻塞异步关闭窗口
pub fn close_window_async(hwnd: HWND) {
    if !is_hung_window(hwnd) {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// 非阻塞异步最小化窗口
pub fn minimize_window_async(hwnd: HWND) {
    if !is_hung_window(hwnd) {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
        }
    }
}

/// 强制结束指定窗口对应进程（严格阻断结束自身进程与 PID<=4 系统内核进程；UWP 优先只杀目标 AppContainer 子进程不连坐宿主）
pub fn kill_window_process_safe(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    if let Some((_, core_pid, _)) = find_uwp_core_window(hwnd) {
        pid = core_pid;
    }
    unsafe {
        if pid == 0 {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid <= 4 || pid == GetCurrentProcessId() {
            return false;
        }
        if let Ok(handle) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let ok = TerminateProcess(handle, 1).is_ok();
            let _ = CloseHandle(handle);
            return ok;
        }
    }
    false
}

/// 检测当前交互式桌面是否存在运行中的 Windows 任务栏（Shell_TrayWnd）
pub fn is_shell_taskbar_present() -> bool {
    let cls = to_wide("Shell_TrayWnd");
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null())
            .map(|h| !h.0.is_null())
            .unwrap_or(false)
    }
}

/// 获取指定窗口 DPI（高分屏物理缩放因子）
pub fn get_window_dpi(hwnd: HWND) -> u32 {
    // dpi-ssot: physical Win32 window DPI for border/snap geometry
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96
    } else {
        dpi
    }
}

/// 通过 Windows 公开 COM 接口 IVirtualDesktopManager 查询窗口所属虚拟桌面 GUID
pub fn get_window_virtual_desktop_id(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        let mgr: IVirtualDesktopManager =
            CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok()?;
        let guid: GUID = mgr.GetWindowDesktopId(hwnd).ok()?;
        if guid == GUID::zeroed() {
            return None;
        }
        Some(format_guid_lower(&guid))
    }
}

fn format_guid_lower(guid: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7],
    )
}

/// 从 Windows 注册表读取当前活动虚拟桌面 GUID（同时兼容 Win11 根目录与 Win10/Server 2019/2022 SessionInfo 路径）
pub fn get_current_virtual_desktop_id() -> Option<String> {
    crate::core::topology::query_current_desktop_guid_cross_os()
}

/// 优先解析窗口所属虚拟桌面 GUID，若对提权/UWP/瞬态窗无返回则安全回退到当前活动虚拟桌面 GUID
pub fn resolve_window_or_current_desktop_id(hwnd: HWND) -> Option<String> {
    get_window_virtual_desktop_id(hwnd).or_else(get_current_virtual_desktop_id)
}

/// 从注册表读取指定虚拟桌面 GUID 的用户自定义名称（若未命名则返回 None）
pub fn get_virtual_desktop_name(desktop_guid: &str) -> Option<String> {
    let trimmed = desktop_guid.trim().trim_matches('{').trim_matches('}');
    if trimmed.is_empty() {
        return None;
    }
    let key_path = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops\\Desktops\\{{{}}}",
        trimmed
    );
    unsafe {
        let subkey = to_wide(&key_path);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let val_name = to_wide("Name");
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut buf = [0u16; 256];
        let mut buf_bytes = (buf.len() * size_of::<u16>()) as u32;
        let query_res = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut buf_bytes),
        );
        let _ = RegCloseKey(hkey);
        if query_res.is_err() || reg_type != REG_SZ || buf_bytes < 2 {
            return None;
        }
        let u16_len = (buf_bytes as usize / 2).min(buf.len());
        let name = from_wide_nul(&buf[..u16_len]).trim().to_string();
        if name.is_empty() { None } else { Some(name) }
    }
}

/// 真实桌面可见窗口快照（用于 1:1 全屏布局编辑器的边缘磁吸参考线与「一键从当前窗口生成布局」）
pub fn enumerate_visible_windows_on_monitor(
    mon: &MonitorInfo,
    exclude_hwnd: Option<HWND>,
    excluded_apps: &[String],
) -> Vec<RealWindowSnapshot> {
    let windows = enumerate_user_windows(false, excluded_apps);
    let mut out = Vec::new();
    for w in windows {
        if w.is_minimized {
            continue;
        }
        if let Some(ex) = exclude_hwnd
            && w.hwnd == ex {
                continue;
            }
        let vis = get_window_visual_rect(w.hwnd).unwrap_or(w.rect);
        let Some(clipped) = vis.intersect(&mon.work_rect) else {
            continue;
        };
        // 至少有 40% 以上面积落在该显示器工作区内，避免跨屏残边污染磁吸线
        if clipped.width() < 80 || clipped.height() < 60 {
            continue;
        }
        if clipped.area() * 10 < vis.area().max(1) * 4 {
            continue;
        }
        out.push(RealWindowSnapshot {
            process_name: w.process_name,
            rect: clipped,
            is_maximized: w.is_maximized,
        });
    }
    out
}

/// 检测当前前台窗口是否处于独占全屏状态（用于焦点边框自动避让全屏游戏/视频）
pub fn is_foreground_fullscreen() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindow(Some(fg)).as_bool() || is_hung_window(fg) {
            return false;
        }
        let cls = get_window_class_name(fg);
        if cls.eq_ignore_ascii_case("Progman")
            || cls.eq_ignore_ascii_case("WorkerW")
            || cls.eq_ignore_ascii_case("Shell_TrayWnd")
            || cls.starts_with("Tools3000_")
        {
            return false;
        }
        let mut rc = RECT::default();
        if GetWindowRect(fg, &mut rc).is_err() {
            return false;
        }
        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
            return false;
        }
        let m = mi.monitorInfo.rcMonitor;
        rc.left <= m.left && rc.top <= m.top && rc.right >= m.right && rc.bottom >= m.bottom
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 5. 冷路径物理内存修剪与实时进程观测指标（Action 18）
// ─────────────────────────────────────────────────────────────────────────────

/// 仅在冷路径退场延迟 2000ms 后调用：统一委托 `t3k_system::memory::trim_working_set_guarded(false, false)`，
/// 确保受 HDD 零换页保护与静默策略约束，不绕过安全门禁直接强排工作集。
pub fn trim_working_set_cold_path() {
    let _ = t3k_system::memory::trim_working_set_guarded(false, false);
}

/// 采集当前进程精确内存、句柄、GDI/USER 对象与业务运行时状态 JSON
pub fn query_runtime_stats_json(
    pinned_count: usize,
    tray_minimized_count: usize,
    active_features: &[&str],
) -> JsonValue {
    let mut working_set_bytes: u64 = 0;
    let mut private_bytes: u64 = 0;
    let mut handle_count: u32 = 0;
    let gdi_objects: u32;
    let user_objects: u32;
    let pid: u32;

    unsafe {
        let proc = GetCurrentProcess();
        pid = GetCurrentProcessId();

        let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        if GetProcessMemoryInfo(
            proc,
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
        .is_ok()
        {
            working_set_bytes = pmc.WorkingSetSize as u64;
            private_bytes = pmc.PrivateUsage as u64;
        }

        let _ = GetProcessHandleCount(proc, &mut handle_count);
        gdi_objects = GetGuiResources(proc, GR_GDIOBJECTS);
        user_objects = GetGuiResources(proc, GR_USEROBJECTS);
    }

    let mut obj = JsonValue::object();
    obj.insert("running", JsonValue::Bool(true));
    obj.insert("pid", JsonValue::from_u64(pid as u64));
    obj.insert("workingSetBytes", JsonValue::from_u64(working_set_bytes));
    obj.insert("privateBytes", JsonValue::from_u64(private_bytes));
    obj.insert("handleCount", JsonValue::from_u64(handle_count as u64));
    obj.insert("gdiObjects", JsonValue::from_u64(gdi_objects as u64));
    obj.insert("userObjects", JsonValue::from_u64(user_objects as u64));
    obj.insert("pinnedCount", JsonValue::from_usize(pinned_count));
    obj.insert(
        "trayMinimizedCount",
        JsonValue::from_usize(tray_minimized_count),
    );
    let mut feats = JsonValue::array();
    for f in active_features {
        feats.push(JsonValue::String((*f).to_string()));
    }
    obj.insert("activeFeatures", feats);
    obj
}

/// 原子写文件（先写临时文件再替换，避免宿主并发读取到半截 JSON）
pub fn copy_text_to_clipboard(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT_ID: u32 = 13;
    let wide = to_wide(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, byte_len);
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(CF_UNICODETEXT_ID, Some(HANDLE(hmem.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(hmem));
        }
        let _ = CloseClipboard();
        ok
    }
}

/// 在指定物理目录打开现代终端：优先 Windows Terminal (wt.exe -d)，自动回退 PowerShell 7 / Windows PowerShell
pub fn open_directory_in_terminal(dir_path: &str) -> bool {
    let trimmed = dir_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return false;
    }
    let clean_dir = crate::core::project_resolver::normalize_windows_path(trimmed);
    let quoted_dir = crate::core::project_resolver::quote_windows_path_arg(&clean_dir);

    // 1. 优先 Windows Terminal (Microsoft Store AppExecutionAlias: %LOCALAPPDATA%\Microsoft\WindowsApps\wt.exe)
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let wt = Path::new(&local_app)
            .join("Microsoft")
            .join("WindowsApps")
            .join("wt.exe");
        if wt.is_file() {
            let wt_str = wt.to_string_lossy().into_owned();
            if spawn_process_with_elevation_policy(&wt_str, &format!("-d {quoted_dir}"), "", false) {
                return true;
            }
        }
    }

    // 2. 尝试直接通过 PATH 上的 wt.exe / pwsh.exe / powershell.exe
    let sys_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let ps_exe = Path::new(&sys_dir)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let ps_args = format!(
        "-NoExit -Command \"Set-Location -LiteralPath '{}'\"",
        clean_dir.replace('\'', "''")
    );
    if ps_exe.is_file() {
        let ps_str = ps_exe.to_string_lossy().into_owned();
        return spawn_process_with_elevation_policy(&ps_str, &ps_args, "", false);
    }

    let cmd_exe = Path::new(&sys_dir).join("System32").join("cmd.exe");
    let cmd_str = cmd_exe.to_string_lossy().into_owned();
    spawn_process_with_elevation_policy(&cmd_str, &format!("/K cd /d {quoted_dir}"), "", false)
}

/// 提取标准系统文件夹或任意磁盘文件/目录的透明高清 RGBA8 图标（严格释放 HICON，零 GDI 泄漏）
pub fn extract_path_icon_rgba8(path: &str, is_folder: bool, size: u32) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows::Win32::UI::Shell::{
        SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
    };
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let clean = path.trim().trim_matches('"');
    let query_path = if !clean.is_empty() && Path::new(clean).exists() {
        clean
    } else if is_folder {
        "folder"
    } else {
        clean
    };
    if query_path.is_empty() {
        return None;
    }

    let wide = to_wide(query_path);
    let mut sfi = SHFILEINFOW::default();
    // Rule-H1: 始终强制携带 SHGFI_USEFILEATTRIBUTES，绝不在主/UI 进程同步穿透云端或网络外壳扩展
    let flags = SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES;
    let file_attr = if is_folder {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };

    let ret = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            file_attr,
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if ret == 0 || sfi.hIcon.0.is_null() {
        return None;
    }
    let rgba = hicon_to_rgba8(sfi.hIcon, size);
    unsafe {
        let _ = DestroyIcon(sfi.hIcon);
    }
    rgba
}

/// 提取标准文件夹或文件图标并编码为 PNG Data URL（供前端工作区与手动添加展示）
pub fn extract_path_icon_png_data_url(path: &str, is_folder: bool, size: u32) -> Option<String> {
    let (w, h, rgba) = extract_path_icon_rgba8(path, is_folder, size)?;
    crate::core::app_icon::rgba8_to_png_data_url(w, h, &rgba)
}

/// 子 UI 进程系统关机优先级常量（0x300 高于主控宿主 0x280，确保子进程先于主控安全退出且不重试阻塞）
const SHUTDOWN_NORETRY_FLAG: u32 = 0x0000_0001;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetProcessShutdownParameters(dwLevel: u32, dwFlags: u32) -> i32;
}
pub fn apply_child_process_shutdown_priority() -> bool {
    unsafe { SetProcessShutdownParameters(CHILD_UI_SHUTDOWN_LEVEL, SHUTDOWN_NORETRY_FLAG) != 0 }
}

#[cfg(test)]
mod tests {
    use super::trim_working_set_cold_path;

    #[test]
    fn trim_working_set_cold_path_respects_guarded_hdd_contract() {
        // 验证冷路径委托至 t3k_system::memory::trim_working_set_guarded(false, false) 可安全执行且不 panic
        let guarded = t3k_system::memory::trim_working_set_guarded(false, false);
        trim_working_set_cold_path();
        if t3k_system::memory::is_system_drive_rotational() {
            assert!(!guarded, "HDD 机械盘下非强制冷路径不得强排工作集");
        }
    }
}
