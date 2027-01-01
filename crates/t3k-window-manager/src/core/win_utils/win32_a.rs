// ─────────────────────────────────────────────────────────────────────────────
// core/win_utils.rs — 安全无阻塞 Win32 系统原语封装
//                     包含：崩溃兜底托盘恢复阵列、非阻塞跨进程窗口探测、
//                     显示器 EDID 枚举、DWM 两阶段精准定位、内存工作集冷路径修剪
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{FOREIGN_SEND_TIMEOUT_MS, MAX_TRAY_RECOVERY_SLOTS};
use crate::core::geometry::RectI;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::Debug::{
    SetUnhandledExceptionFilter, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, EnumChildWindows,
    GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow,
    IsWindowVisible, SendMessageTimeoutW, ShowWindow, GA_ROOT,
    GW_OWNER, HICON, SMTO_ABORTIFHUNG, SMTO_NORMAL, SW_RESTORE, SW_SHOW, WM_GETTEXT,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 崩溃安全托盘恢复阵列（无锁静态 AtomicIsize，极端崩溃时保证用户窗口不丢失）
// ─────────────────────────────────────────────────────────────────────────────
use super::*;

pub(super) static TRAY_RECOVERY_HWNDS: [AtomicIsize; MAX_TRAY_RECOVERY_SLOTS] =
    [const { AtomicIsize::new(0) }; MAX_TRAY_RECOVERY_SLOTS];

/// 崩溃安全透明度恢复阵列（确保极端崩溃时已调透明的用户窗口不残留半透明态）
static OPACITY_RECOVERY_HWNDS: [AtomicIsize; MAX_TRAY_RECOVERY_SLOTS] =
    [const { AtomicIsize::new(0) }; MAX_TRAY_RECOVERY_SLOTS];

/// 显式动作目标句柄覆写槽（支持宿主/Lua/CLI/隔离端到端测试精准指定目标 HWND，默认 0 时严格回落 GetForegroundWindow）
static ACTION_TARGET_HWND_OVERRIDE: AtomicIsize = AtomicIsize::new(0);

pub struct ActionTargetOverrideGuard;

impl ActionTargetOverrideGuard {
    pub fn enter(hwnd: Option<HWND>) -> Self {
        ACTION_TARGET_HWND_OVERRIDE.store(
            hwnd.map(|h| h.0 as isize).unwrap_or(0),
            Ordering::Release,
        );
        Self
    }
}

impl Drop for ActionTargetOverrideGuard {
    fn drop(&mut self) {
        ACTION_TARGET_HWND_OVERRIDE.store(0, Ordering::Release);
    }
}

pub fn resolve_foreground_or_target_hwnd() -> HWND {
    let raw = ACTION_TARGET_HWND_OVERRIDE.load(Ordering::Acquire);
    if raw != 0 {
        let h = HWND(raw as *mut std::ffi::c_void);
        if unsafe { IsWindow(Some(h)).as_bool() } {
            return h;
        }
    }
    unsafe { GetForegroundWindow() }
}

/// 登记一个最小化到托盘的窗口句柄（无锁 O(64)）
pub fn register_tray_recovery_hwnd(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    for slot in &TRAY_RECOVERY_HWNDS {
        if slot.load(Ordering::Acquire) == raw {
            return;
        }
    }
    for slot in &TRAY_RECOVERY_HWNDS {
        if slot
            .compare_exchange(0, raw, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return;
        }
    }
}

/// 注销已恢复的托盘窗口句柄（无锁）
pub fn unregister_tray_recovery_hwnd(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    for slot in &TRAY_RECOVERY_HWNDS {
        let _ = slot.compare_exchange(raw, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// 登记被调整透明度的窗口句柄（无锁）
pub fn register_opacity_recovery_hwnd(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    for slot in &OPACITY_RECOVERY_HWNDS {
        if slot.load(Ordering::Acquire) == raw {
            return;
        }
    }
    for slot in &OPACITY_RECOVERY_HWNDS {
        if slot
            .compare_exchange(0, raw, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return;
        }
    }
}

/// 注销已恢复 100% 不透明的窗口句柄（无锁）
pub fn unregister_opacity_recovery_hwnd(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    for slot in &OPACITY_RECOVERY_HWNDS {
        let _ = slot.compare_exchange(raw, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// 紧急无锁恢复所有托管隐藏窗口与透明度（可供 SEH 异常过滤器、panic hook 与退出清理安全调用）
pub fn emergency_restore_all_tray_windows() {
    for slot in &TRAY_RECOVERY_HWNDS {
        let raw = slot.swap(0, Ordering::AcqRel);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                }
            }
        }
    }
    for slot in &OPACITY_RECOVERY_HWNDS {
        let raw = slot.swap(0, Ordering::AcqRel);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() && !IsHungAppWindow(hwnd).as_bool() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetLayeredWindowAttributes(
                        hwnd,
                        windows::Win32::Foundation::COLORREF(0),
                        255,
                        windows::Win32::UI::WindowsAndMessaging::LWA_ALPHA,
                    );
                }
            }
        }
    }
}

unsafe extern "system" fn unhandled_exception_restore_filter(
    _info: *const EXCEPTION_POINTERS,
) -> i32 {
    emergency_restore_all_tray_windows();
    EXCEPTION_CONTINUE_SEARCH
}

/// 安装进程级 SEH 异常兜底与 Rust panic hook，确保任何异常都不会遗失托盘隐藏窗口且精准留痕日志
pub fn install_crash_recovery_guards() {
    unsafe {
        SetUnhandledExceptionFilter(Some(unhandled_exception_restore_filter));
    }
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let tname = thread.name().unwrap_or("<unnamed>");
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            *s
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.as_str()
        } else {
            "<non-string panic payload>"
        };
        let loc = if let Some(l) = info.location() {
            format!("{}:{}:{}", l.file(), l.line(), l.column())
        } else {
            "<unknown location>".to_string()
        };
        crate::core::logger::log_panic_and_flush(&format!(
            "FATAL PANIC on thread '{}' at {}: {}",
            tname, loc, payload
        ));
        emergency_restore_all_tray_windows();
        prev_hook(info);
    }));
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 基础宽字符串与安全 RAII 图标句柄
// ─────────────────────────────────────────────────────────────────────────────

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn from_wide_nul(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn rect_from_win32(r: RECT) -> RectI {
    RectI::new(r.left, r.top, r.right, r.bottom)
}

/// 自动释放拥有权的 HICON 包装（防止 GDI/USER 对象泄漏）
pub struct SafeIcon {
    pub hicon: HICON,
    owned: bool,
}

impl SafeIcon {
    pub fn borrowed(hicon: HICON) -> Self {
        Self {
            hicon,
            owned: false,
        }
    }

    pub fn owned(hicon: HICON) -> Self {
        Self { hicon, owned: true }
    }
}

impl Drop for SafeIcon {
    fn drop(&mut self) {
        if self.owned && !self.hicon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. 显示器枚举（含 EDID 稳定硬件键、真实友好名称、工作区、物理区与 DPI）
// ─────────────────────────────────────────────────────────────────────────────

fn query_display_friendly_map() -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            .is_err()
            || path_count == 0
        {
            return map;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return map;
        }

        for path in paths.iter().take(path_count as usize) {
            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            let gdi_name = from_wide_nul(&src_name.viewGdiDeviceName);
            if gdi_name.is_empty() {
                continue;
            }

            let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut target_name.header) != 0 {
                continue;
            }

            let friendly = from_wide_nul(&target_name.monitorFriendlyDeviceName);
            let dev_path = from_wide_nul(&target_name.monitorDevicePath);
            let stable_id = if !dev_path.is_empty() {
                // 提取稳定硬件设备路径键（去除易变前缀）
                dev_path
                    .trim_start_matches(r"\\?\")
                    .to_ascii_uppercase()
            } else if target_name.edidManufactureId != 0 || target_name.edidProductCodeId != 0 {
                format!(
                    "EDID_{:04X}_{:04X}_{}",
                    target_name.edidManufactureId, target_name.edidProductCodeId, path.targetInfo.id
                )
            } else {
                gdi_name.clone()
            };
            let display_label = if friendly.trim().is_empty() {
                gdi_name.clone()
            } else {
                friendly
            };
            map.insert(gdi_name.to_ascii_uppercase(), (stable_id, display_label));
        }
    }
    map
}

/// 枚举当前全部激活显示器（主屏排首位，其余按从左到右、从上到下稳定排序）
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    struct EnumCtx {
        list: Vec<MonitorInfo>,
        friendly_map: HashMap<String, (String, String)>,
    }

    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL { unsafe {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
            return TRUE;
        }
        let device_name = from_wide_nul(&mi.szDevice);
        let (stable_id, friendly_name) = ctx
            .friendly_map
            .get(&device_name.to_ascii_uppercase())
            .cloned()
            .unwrap_or_else(|| (device_name.clone(), device_name.clone()));

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        // dpi-ssot: physical monitor DPI enumeration for MonitorInfo
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        if dpi_x == 0 {
            dpi_x = 96;
        }
        let scale_percent = ((dpi_x as f64 / 96.0) * 100.0).round() as u32;

        ctx.list.push(MonitorInfo {
            hmonitor: hmon.0 as isize,
            id: stable_id,
            device_name,
            friendly_name,
            physical_rect: rect_from_win32(mi.monitorInfo.rcMonitor),
            work_rect: rect_from_win32(mi.monitorInfo.rcWork),
            dpi: dpi_x,
            scale_percent,
            is_primary: (mi.monitorInfo.dwFlags & 1) != 0,
        });
        TRUE
    }}

    let mut ctx = EnumCtx {
        list: Vec::new(),
        friendly_map: query_display_friendly_map(),
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM(&mut ctx as *mut EnumCtx as isize),
        );
    }

    ctx.list.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.physical_rect.left.cmp(&b.physical_rect.left))
            .then_with(|| a.physical_rect.top.cmp(&b.physical_rect.top))
    });
    // 美化未提供 EDID 型号名的内置屏/通用显示器，杜绝直接裸露 `\\.\DISPLAY1` 原始设备串
    for (idx, mon) in ctx.list.iter_mut().enumerate() {
        let trimmed = mon.friendly_name.trim();
        if trimmed.is_empty() || trimmed.starts_with(r"\\.\") {
            mon.friendly_name = format!("Display {}", idx + 1);
        }
    }
    ctx.list
}

pub fn monitor_for_hwnd(hwnd: HWND, monitors: &[MonitorInfo]) -> Option<MonitorInfo> {
    if monitors.is_empty() {
        return None;
    }
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let raw = hmon.0 as isize;
    monitors
        .iter()
        .find(|m| m.hmonitor == raw)
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first())
        .cloned()
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: HWND,
    pub pid: u32,
    pub title: String,
    pub class_name: String,
    pub process_name: String,
    pub exe_path: String,
    pub rect: RectI,
    pub monitor_id: String,
    pub is_maximized: bool,
    pub is_minimized: bool,
}

pub fn is_hung_window(hwnd: HWND) -> bool {
    unsafe { !IsWindow(Some(hwnd)).as_bool() || IsHungAppWindow(hwnd).as_bool() }
}

/// Windows DWMWA_CLOAKED 位掩码：Shell 隐藏（跨虚拟桌面或最小化/挂起态 UWP）
pub fn get_window_cloaked_flags(hwnd: HWND) -> u32 {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
    };
    if hr.is_ok() { cloaked } else { 0 }
}

pub fn is_window_cloaked(hwnd: HWND) -> bool {
    get_window_cloaked_flags(hwnd) != 0
}

fn query_window_process_basename_wide(hwnd: HWND, buf: &mut [u16]) -> Option<&[u16]> {
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || size == 0 {
            return None;
        }
        let full = &buf[..(size as usize).min(buf.len())];
        let start = full
            .iter()
            .rposition(|&c| c == b'\\' as u16 || c == b'/' as u16)
            .map(|idx| idx + 1)
            .unwrap_or(0);
        Some(&full[start..])
    }
}

/// 低级键盘钩子热路径专用：零堆分配、零锁、微秒级探测当前前台窗口是否为 Windows 原生 Alt+Tab / 多任务视图窗口。
/// 仅在准备首次拦截 Alt+Tab / Alt+` 启动 Quick Switch 的瞬间调用，杜绝任何情况下与系统原生切换器重叠。
pub fn is_foreground_windows_native_task_switcher() -> bool {
    unsafe fn check_hwnd(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let mut cls_buf = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
        if len <= 0 {
            return false;
        }
        let cls_slice = &cls_buf[..len as usize];
        if NATIVE_TASK_SWITCHER_EXACT_CLASSES
            .iter()
            .any(|&c| wide_eq_ascii_ignore_case(cls_slice, c))
        {
            return true;
        }
        if wide_eq_ascii_ignore_case(cls_slice, NATIVE_TASK_SWITCHER_XAML_HOST_CLASS) {
            if !unsafe { IsWindowVisible(hwnd).as_bool() } {
                return false;
            }
            let mut proc_buf = [0u16; 260];
            return match query_window_process_basename_wide(hwnd, &mut proc_buf) {
                Some(base) => wide_eq_ascii_ignore_case(base, EXPLORER_PROCESS_NAME),
                None => true,
            };
        }
        false
    }

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        if check_hwnd(fg) {
            return true;
        }
        let root = GetAncestor(fg, GA_ROOT);
        if !root.0.is_null() && root != fg {
            return check_hwnd(root);
        }
        false
    }
}

/// 纯规则判定：区分「真正的隐身/跨桌面/幽灵窗口」与「当前虚拟桌面上被最小化的真实 UWP 窗口」。
/// Windows 10/11 对最小化的 UWP (ApplicationFrameWindow) 常标记 DWM_CLOAKED_SHELL (2)，
pub fn find_uwp_core_window(frame_hwnd: HWND) -> Option<(HWND, u32, u32)> {
    if frame_hwnd.0.is_null() || !is_uwp_frame_class(&get_window_class_name(frame_hwnd)) {
        return None;
    }
    let mut frame_pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(frame_hwnd, Some(&mut frame_pid));
    }

    struct ChildSearch {
        frame_pid: u32,
        best: Option<(HWND, u32, u32)>,
        fallback: Option<(HWND, u32, u32)>,
    }

    unsafe extern "system" fn child_proc(child: HWND, lparam: LPARAM) -> BOOL { unsafe {
        let ctx = &mut *(lparam.0 as *mut ChildSearch);
        let cls = get_window_class_name(child);
        if cls.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow") {
            let mut cpid = 0u32;
            let ctid = GetWindowThreadProcessId(child, Some(&mut cpid));
            if cpid != 0 && cpid != ctx.frame_pid {
                ctx.best = Some((child, cpid, ctid));
                return BOOL(0);
            }
            if ctx.fallback.is_none() {
                ctx.fallback = Some((child, cpid, ctid));
            }
        }
        TRUE
    }}

    let mut ctx = ChildSearch {
        frame_pid,
        best: None,
        fallback: None,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(frame_hwnd),
            Some(child_proc),
            LPARAM(&mut ctx as *mut ChildSearch as isize),
        );
    }
    ctx.best.or(ctx.fallback)
}

/// 判断目标窗口是否已真实落稳为当前前台窗口（兼容 UWP ApplicationFrameWindow、子 CoreWindow 及 Owned 模态子窗判定）
pub fn is_window_effectively_foreground(target_hwnd: HWND, core_hwnd: Option<HWND>) -> bool {
    if target_hwnd.0.is_null() {
        return false;
    }
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    if fg == target_hwnd {
        return true;
    }
    if let Some(core) = core_hwnd
        && !core.0.is_null() && fg == core {
            return true;
        }
    let fg_root = unsafe { GetAncestor(fg, GA_ROOT) };
    if !fg_root.0.is_null() && fg_root == target_hwnd {
        return true;
    }
    // 兼容由目标窗口拥有（GW_OWNER）的活跃模态子窗（例如 activate_window_or_popup 激活 GetLastActivePopup 时）
    let mut owner_probe = if !fg_root.0.is_null() { fg_root } else { fg };
    for _ in 0..4 {
        let Ok(owner) = (unsafe { GetWindow(owner_probe, GW_OWNER) }) else {
            break;
        };
        if owner.0.is_null() {
            break;
        }
        if owner == target_hwnd {
            return true;
        }
        owner_probe = owner;
    }
    false
}

/// 去重收集需要临时 AttachThreadInput 的关联线程 ID（排除 0 与自身线程）
pub fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// 读取窗口标题（先 IsHungAppWindow 检查，再使用 SendMessageTimeoutW + SMTO_ABORTIFHUNG，
/// 若遇 UIPI 提权窗口被拒则回退至跨进程直读内核缓存的 GetWindowTextW，绝不阻塞假死进程）
pub fn get_window_title_safe(hwnd: HWND) -> String {
    if is_hung_window(hwnd) {
        return String::new();
    }
    let mut buf = [0u16; 512];
    let mut copied: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            WPARAM(buf.len()),
            LPARAM(buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_NORMAL,
            FOREIGN_SEND_TIMEOUT_MS,
            Some(&mut copied),
        )
    };
    if ok != LRESULT(0) && copied > 0 {
        let len = copied.min(buf.len().saturating_sub(1));
        return from_wide_nul(&buf[..len]);
    }
    // UIPI 拒绝跨完整性级 WM_GETTEXT 时回退直读内核窗口标题缓存（Windows 跨进程不发送消息）
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != GetCurrentProcessId() {
            let len = GetWindowTextW(hwnd, &mut buf);
            if len > 0 {
                return String::from_utf16_lossy(&buf[..len as usize]);
            }
        }
    }
    String::new()
}

/// 查询窗口所属进程完整路径与可执行文件名
pub fn get_window_process_info(hwnd: HWND) -> (u32, String, String) {
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return (0, String::new(), String::new());
    }
    let exe_path = query_process_exe_path(pid);
    let process_name = Path::new(&exe_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    (pid, process_name, exe_path)
}

pub fn query_process_exe_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if ok && size > 0 {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        }
    }
}

/// 严格采用 SendMessageTimeoutW (60ms, SMTO_ABORTIFHUNG) 获取目标窗口图标（含 UWP / MSIX / Win32 统一高清提取）
pub fn get_window_icon_safe(hwnd: HWND, exe_path: &str, large: bool) -> Option<SafeIcon> {
    crate::core::app_icon::get_window_safe_icon_unified(hwnd, exe_path, large)
}

/// 获取 UWP / MSIX / 打包应用的 System.AppUserModel.ID（PropertyStore + CoreWindow/进程内核 Token 双通道）
pub fn get_window_aumid(hwnd: HWND) -> Option<String> {
    crate::core::app_icon::resolve_window_aumid(hwnd)
}

/// 将任意 Win32 HICON 安全光栅化为 32bpp Top-Down BGRA 像素缓冲（零裸 DIB 指针解引用）
///
/// 全程仅通过 Win32 安全 API（`CreateDIBSection` + `PatBlt` + `DrawIconEx` + `GetDIBits`）
/// 写入托管 `Vec<u8>`，绝不直接解引用 `CreateDIBSection` 输出指针，彻底消除 CWE-476/825
/// 静态告警，同时确保跨进程 / 高 DPI / MSIX / 旧式无 Alpha 图标 100% 稳定提取。
fn rasterize_hicon_to_bgra(hicon: HICON, target_px: u32) -> Option<(u32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits, PatBlt,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLACKNESS, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};

    if hicon.is_invalid() {
        return None;
    }
    let sz = target_px.clamp(16, 64);
    let stride = sz * 4;
    let byte_len = (stride * sz) as usize;

    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sz as i32,
                biHeight: -(sz as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut unused_bits: *mut c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut unused_bits, None, 0) {
            Ok(b) if !b.is_invalid() => b,
            _ => {
                let _ = DeleteDC(hdc);
                return None;
            }
        };
        let _ = unused_bits;

        let old = SelectObject(hdc, hbmp.into());
        // 显式清空为全零 BGRA（透明底）后再光栅化 HICON
        let _ = PatBlt(hdc, 0, 0, sz as i32, sz as i32, BLACKNESS);
        let drawn = DrawIconEx(
            hdc,
            0,
            0,
            hicon,
            sz as i32,
            sz as i32,
            0,
            None,
            DI_NORMAL,
        )
        .is_ok();
        // 遵循 Win32 GetDIBits 契约：读取像素前必须先将位图反选出 DC
        SelectObject(hdc, old);

        let mut pixels = vec![0u8; byte_len];
        let copied_lines = if drawn {
            GetDIBits(
                hdc,
                hbmp,
                0,
                sz,
                Some(pixels.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc);

        if !drawn || copied_lines != sz as i32 {
            return None;
        }

        // 若旧式图标仅绘制了 RGB 未写入 Alpha 通道（全部 alpha==0 但存在非零像素），补全不透明 Alpha=255
        let any_alpha = pixels.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
        if !any_alpha {
            let mut any_rgb = false;
            for px in pixels.as_chunks_mut::<4>().0 {
                if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                    px[3] = 255;
                    any_rgb = true;
                }
            }
            if !any_rgb {
                return None;
            }
        }

        Some((sz, pixels))
    }
}

/// 将任意 Win32 HICON（含 1/4/8/32bpp、高 DPI、MSIX/UWP）光栅化为直通 RGBA8 像素缓冲区（供 Slint 零拷贝渲染真实彩色应用图标）
pub fn hicon_to_rgba8(hicon: HICON, target_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (sz, mut pixels) = rasterize_hicon_to_bgra(hicon, target_px)?;
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2); // BGRA -> RGBA
    }
    Some((sz, sz, pixels))
}

/// 抽取指定窗口的高清 RGBA8 彩色图标（显式绑定宿主界面深浅主题，自动切换 altform-lightunplated / altform-unplated）
pub fn extract_window_icon_rgba8_themed(
    hwnd: HWND,
    exe_path: &str,
    aumid: &str,
    target_px: u32,
    dark_theme: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    crate::core::app_icon::extract_window_icon_rgba8_themed(
        hwnd, exe_path, aumid, target_px, dark_theme,
    )
}

/// 将任意 Win32 HICON（含 1/4/8/32bpp、高 DPI、MSIX/UWP）通过安全 BGRA 光栅化 + WIC WritePixels
/// 100% 无损编码为紧凑 `data:image/png;base64,...`（供前端工作区微缩舞台展示真实彩色图标）
#[cfg(test)]
pub fn hicon_to_png_data_url(hicon: HICON, target_px: u32) -> Option<String> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
        IWICBitmapEncoder, IWICImagingFactory, WICBitmapEncoderNoCache,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        CreateStreamOnHGlobal, GetHGlobalFromStream,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STATFLAG_NONAME, STATSTG,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    struct ComScope(bool);
    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    let (sz, pixels) = rasterize_hicon_to_bgra(hicon, target_px)?;
    let stride = sz * 4;

    unsafe {
        // 使用 WIC PNG Container Format (GUID_ContainerFormatPng) + WritePixels 编码为内存流
        // 自动兜底线程 COM 初始化（S_OK/S_FALSE 成对卸载；RPC_E_CHANGED_MODE 沿用已有 MTA）
        let _com = ComScope(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = CreateStreamOnHGlobal(
            windows::Win32::Foundation::HGLOBAL(std::ptr::null_mut()),
            true,
        )
        .ok()?;
        let encoder: IWICBitmapEncoder = wic
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(sz, sz).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        frame.WritePixels(sz, stride, &pixels).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let len = (stat.cbSize as usize).min(64 * 1024);
        if len == 0 {
            return None;
        }
        let hglobal = GetHGlobalFromStream(&stream).ok()?;
        let non_null = std::ptr::NonNull::new(GlobalLock(hglobal).cast::<u8>())?;
        let bytes = std::slice::from_raw_parts(non_null.as_ptr(), len).to_vec();
        let _ = GlobalUnlock(hglobal);

        Some(format!("data:image/png;base64,{}", encode_base64(&bytes)))
    }
}

/// 窗口图标 PNG 统一抽取链（全形态 UWP/MSIX/Win32 统一多级引擎，透明未镀底高清编码）
pub fn extract_window_icon_png_data_url(
    hwnd: HWND,
    exe_path: &str,
    aumid: &str,
    target_px: u32,
) -> Option<String> {
    crate::core::app_icon::extract_window_icon_png_data_url_themed(
        hwnd,
        exe_path,
        aumid,
        target_px,
        is_system_dark_mode(),
    )
}

pub fn is_process_elevated(pid: u32) -> bool {
    use windows::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::OpenProcessToken;

    if pid <= 4 {
        return true;
    }
    unsafe {
        let proc = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(_) => {
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(proc, TOKEN_QUERY, &mut token).is_ok();
        let _ = CloseHandle(proc);
        if !opened {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut TOKEN_ELEVATION as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

/// 通过 ntdll!NtQueryInformationProcess(ProcessCommandLineInformation = 60)
/// 以最小只读权限 (PROCESS_QUERY_LIMITED_INFORMATION) 安全直读目标进程命令行并剥离首个可执行文件路径。
/// 全程零 PROCESS_VM_READ、零 ReadProcessMemory，天然兼容 x64/ARM64 且避免触发企业 EDR 内存攻击防护。
pub fn query_process_command_line_args(pid: u32) -> String {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    if pid <= 4 {
        return String::new();
    }

    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
    const MAX_CMDLINE_BUFFER_BYTES: usize = 1024 * 1024;

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        max_length: u16,
        #[cfg(target_pointer_width = "64")]
        _pad: u32,
        buffer: usize,
    }

    type NtQueryInfoFn = unsafe extern "system" fn(
        windows::Win32::Foundation::HANDLE,
        u32,
        *mut c_void,
        u32,
        *mut u32,
    ) -> i32;

    unsafe {
        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let ntdll = to_wide("ntdll.dll");
        let query_fn: Option<NtQueryInfoFn> = GetModuleHandleW(PCWSTR(ntdll.as_ptr()))
            .ok()
            .and_then(|m| GetProcAddress(m, windows::core::s!("NtQueryInformationProcess")))
            .map(|p| std::mem::transmute(p));
        let Some(nt_query) = query_fn else {
            let _ = CloseHandle(proc);
            return String::new();
        };

        let mut required: u32 = 0;
        let _ = nt_query(
            proc,
            PROCESS_COMMAND_LINE_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut required,
        );
        let req_bytes = required as usize;
        if req_bytes < size_of::<UnicodeString>() || req_bytes > MAX_CMDLINE_BUFFER_BYTES {
            let _ = CloseHandle(proc);
            return String::new();
        }

        // 以 u64 对齐分配接收缓冲，确保 UnicodeString 头与紧随其后的 UTF-16LE 缓冲区严格满足自然对齐
        let alloc_bytes = req_bytes.saturating_add(64);
        let qword_len = alloc_bytes.div_ceil(size_of::<u64>());
        let mut backing = vec![0u64; qword_len];
        let buf_ptr = backing.as_mut_ptr() as *mut u8;
        let buf_byte_len = backing.len() * size_of::<u64>();

        let mut returned: u32 = 0;
        let status = nt_query(
            proc,
            PROCESS_COMMAND_LINE_INFORMATION,
            buf_ptr as *mut c_void,
            buf_byte_len as u32,
            &mut returned,
        );
        let _ = CloseHandle(proc);
        if status < 0 {
            return String::new();
        }

        let us = &*(buf_ptr as *const UnicodeString);
        let byte_len = us.length as usize;
        if us.buffer == 0 || byte_len < 2 {
            return String::new();
        }

        let buf_start = buf_ptr as usize;
        let buf_end = buf_start.saturating_add(buf_byte_len);
        let str_end = us.buffer.saturating_add(byte_len);
        if us.buffer < buf_start || str_end > buf_end || !(us.buffer - buf_start).is_multiple_of(2) {
            return String::new();
        }

        let wchar_count = (byte_len / 2).min(4096);
        let utf16_slice = std::slice::from_raw_parts(us.buffer as *const u16, wchar_count);
        let full = String::from_utf16_lossy(utf16_slice);
        strip_executable_from_cmdline(&full)
    }
}

pub fn get_window_normal_placement_rect(hwnd: HWND) -> Option<RectI> {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, WINDOWPLACEMENT};
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_ok() {
            let r = rect_from_win32(wp.rcNormalPosition);
            if r.is_valid() {
                return Some(r);
            }
        }
    }
    None
}

/// 参考 AltTabio：优先经未提权 Windows Explorer 进程 Token 降权启动普通应用；仅当 run_as_admin=true 时提权运行
pub fn spawn_process_with_elevation_policy(
    exe_path: &str,
    args: &str,
    aumid: &str,
    run_as_admin: bool,
) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{
        DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenElevation, TokenPrimary,
        TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{
        CreateProcessWithTokenW, OpenProcessToken, LOGON_WITH_PROFILE, PROCESS_CREATION_FLAGS,
        PROCESS_INFORMATION, STARTUPINFOW,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, SW_SHOWNORMAL};

    let clean_aumid = aumid.trim();
    let is_uwp_shell = !clean_aumid.is_empty()
        && (exe_path.trim().is_empty()
            || exe_path
                .to_ascii_lowercase()
                .ends_with("applicationframehost.exe"));
    let target_file = if is_uwp_shell {
        format!("shell:AppsFolder\\{clean_aumid}")
    } else {
        exe_path.trim().to_string()
    };
    if target_file.is_empty() {
        return false;
    }

    // 1. 非管理员目标且当前宿主处于提权态：经桌面 Explorer 未提权令牌降权拉起（防止子应用继承管理员权限导致无法拖放文件）
    if !run_as_admin && !is_uwp_shell && is_process_elevated(unsafe { GetCurrentProcessId() }) {
        let token_launched = unsafe {
            (|| -> Option<()> {
                let shell_hwnd = GetShellWindow();
                if shell_hwnd.0.is_null() {
                    return None;
                }
                let mut shell_pid = 0u32;
                let _ = GetWindowThreadProcessId(shell_hwnd, Some(&mut shell_pid));
                if shell_pid == 0 {
                    return None;
                }
                let shell_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, shell_pid).ok()?;
                let mut raw_token = HANDLE::default();
                let open_ok = OpenProcessToken(
                    shell_proc,
                    TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
                    &mut raw_token,
                )
                .is_ok();
                let _ = CloseHandle(shell_proc);
                if !open_ok {
                    return None;
                }

                // 确认 Explorer 令牌本身未提权
                let mut elev = TOKEN_ELEVATION::default();
                let mut ret_len = 0u32;
                let elev_ok = GetTokenInformation(
                    raw_token,
                    TokenElevation,
                    Some(&mut elev as *mut TOKEN_ELEVATION as *mut c_void),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &mut ret_len,
                )
                .is_ok();
                if elev_ok && elev.TokenIsElevated != 0 {
                    let _ = CloseHandle(raw_token);
                    return None;
                }

                let mut primary_token = HANDLE::default();
                let dup_ok = DuplicateTokenEx(
                    raw_token,
                    TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY,
                    None,
                    SecurityImpersonation,
                    TokenPrimary,
                    &mut primary_token,
                )
                .is_ok();
                let _ = CloseHandle(raw_token);
                if !dup_ok {
                    return None;
                }

                let app_w = to_wide(&target_file);
                let mut cmd_w = if args.trim().is_empty() {
                    Vec::new()
                } else {
                    to_wide(&format!("\"{}\" {}", target_file, args.trim()))
                };
                let cmd_pwstr = if cmd_w.is_empty() {
                    PWSTR::null()
                } else {
                    PWSTR(cmd_w.as_mut_ptr())
                };
                let si = STARTUPINFOW {
                    cb: size_of::<STARTUPINFOW>() as u32,
                    ..Default::default()
                };
                let mut pi = PROCESS_INFORMATION::default();
                let created = CreateProcessWithTokenW(
                    primary_token,
                    LOGON_WITH_PROFILE,
                    PCWSTR(app_w.as_ptr()),
                    Some(cmd_pwstr),
                    PROCESS_CREATION_FLAGS::default(),
                    None,
                    PCWSTR::null(),
                    &si,
                    &mut pi,
                )
                .is_ok();
                let _ = CloseHandle(primary_token);
                if created {
                    let _ = CloseHandle(pi.hThread);
                    let _ = CloseHandle(pi.hProcess);
                    Some(())
                } else {
                    None
                }
            })()
            .is_some()
        };
        if token_launched {
            return true;
        }
    }

    // 2. 管理员提权启动、UWP 协议启动、非提权宿主直接启动或安全回退
    let verb = to_wide(if run_as_admin && !is_uwp_shell {
        "runas"
    } else {
        "open"
    });
    let file = to_wide(&target_file);
    let params = to_wide(args.trim());
    let params_ptr = if args.trim().is_empty() || is_uwp_shell {
        PCWSTR::null()
    } else {
        PCWSTR(params.as_ptr())
    };
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

/// 参考 AltTabio：读取进程创建时间用于防 PID 复用误杀校验
pub fn query_process_creation_time(pid: u32) -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetProcessTimes;
    if pid == 0 {
        return 0;
    }
    unsafe {
        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return 0;
        };
        let mut created = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = GetProcessTimes(proc, &mut created, &mut exit, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(proc);
        if ok {
            ((created.dwHighDateTime as u64) << 32) | (created.dwLowDateTime as u64)
        } else {
            0
        }
    }
}
