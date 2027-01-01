//! 文件占用检测与安全解锁窗 (`Tools3000_FileLocksmithWindow`)。
//!
//! 1:1 复刻原版 `FileLocksmithWindow.cpp` 并全量闭环 `FL-01~03`：
//! - 后台非阻塞线程调用 `t3k_overlays::file_locksmith::scan_target_locks_full`（RestartManager + Toolhelp32 +
//!   内核句柄扫描 + `QueryFullProcessImageNameW` 真实路径与 `inaccessible_process_count`）；
//! - **严格线程安全 (`FL-02`)**：后台扫描线程仅写入结果槽位并 `PostMessageW(WM_LOCKSMITH_SCAN_DONE)`，
//!   绝不跨线程调用 `render_window()` 操作主线程 HWND/D2D；
//! - 完整交互：`WM_LBUTTONDOWN` 顶栏平滑拖拽移动窗体、按钮 `SetCapture` 按下态与松手容差校验、
//!   `PushAxisAlignedClip` 进程列表平滑裁切与右侧滚动条滑块、`WM_DPICHANGED` 跨屏自适应；
//! - 进程实机体验：`SHGetFileInfoW` 提取 `.exe` 真实图标缓存渲染、结束进程/重启资源管理器后 180ms 自动复扫核验、
//!   UAC 提权命令行参数按 Win32 `CommandLineToArgvW` 规范双反斜杠转义（修复 `D:\` 闭合引号损坏隐患）；
//! - 严格按 `classify_process_risk` 与 `can_terminate_process_safely` 三级风险保护系统关键进程，
//!   中和 `SC_KEYMENU` / `SC_CONTEXTHELP` / `WM_HELP` / `WM_MENUCHAR`。

#[path = "file_locksmith_render.rs"]
mod render;

pub use render::render_file_locksmith_scene_d2d;
use render::{FileLocksmithRenderExtras, render_file_locksmith_scene_with_scroll_d2d};

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI, rect_from_win32};
use t3k_overlays::file_locksmith::scan_target_locks_full;
use t3k_overlays::{
    FileLockProcessInfo, FileLockScanResult, LockProcessRisk, can_terminate_process_safely,
    classify_process_risk, scan_target_locks_via_restart_manager,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, ScreenToClient,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
    VK_F5,
};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, DefWindowProcW, DestroyIcon, GetCursorPos, GetIconInfo, GetWindowRect,
    HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST, ICONINFO, IDC_ARROW, KillTimer, MINMAXINFO, MNC_CLOSE,
    PostMessageW, SC_CONTEXTHELP, SC_KEYMENU, SIZE_MINIMIZED, SW_SHOWNORMAL, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer,
    SetWindowPos, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_SETCURSOR, WM_SIZE, WM_SYSCOMMAND,
    WM_TIMER,
};
use windows::core::PCWSTR;

use super::global_file_locksmith;
use crate::native_win::{
    ensure_layered_popup_window_ex, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window_with_topmost, query_primary_work_area,
    set_native_window_topmost, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::keycast_overlay::query_active_monitor_work_area;
use crate::overlays::shared_ui::{
    clamp_popup_rect_to_work_area, overlay_effective_scale_for_point,
    query_monitor_work_area_at_point,
};
use crate::theme_sync::OverlayThemeHub;
use crate::ui_native::chrome::{NativeCursorKind, apply_native_cursor, hit_test_8way};

pub const CLASS_FILE_LOCKSMITH: &str = "Tools3000_FileLocksmithWindow";
const WM_LOCKSMITH_SCAN_DONE: u32 = WM_APP + 61;
const TIMER_ID_LOCKSMITH_RESCAN: usize = 0x30C1;
const RESCAN_DELAY_MS: u32 = 180;
const MAX_EXE_ICON_CACHE: usize = 128;

struct PendingLocksmithScanResult {
    scan_gen: u64,
    scan: FileLockScanResult,
    inaccessible_count: usize,
}

static PENDING_LOCKSMITH_SCAN: OnceLock<Mutex<Option<PendingLocksmithScanResult>>> = OnceLock::new();

fn pending_scan_slot() -> &'static Mutex<Option<PendingLocksmithScanResult>> {
    PENDING_LOCKSMITH_SCAN.get_or_init(|| Mutex::new(None))
}

thread_local! {
    static LOCKSMITH_EXE_ICON_CACHE: RefCell<HashMap<String, Option<ImageBuf>>> =
        RefCell::new(HashMap::new());
}

/// 占用面板内可点击命中区标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocksmithHitTarget {
    Close,
    Pin,
    Refresh,
    UnlockAll,
    RestartExplorer,
    RestartElevated,
    LocateProcess(u32),
    EndProcess(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocksmithHitBox {
    pub target: LocksmithHitTarget,
    pub rect: RectF,
    pub disabled: bool,
}

/// 供 `FileLocksmithWindow` 与 `--snapshot-phase4` 共用的纯只读渲染视图模型（保持字段签名不变）。
#[derive(Debug, Clone)]
pub struct FileLocksmithSceneModel {
    pub target_path: String,
    pub scanning: bool,
    pub pinned: bool,
    pub is_elevated: bool,
    pub scan_result: FileLockScanResult,
    pub status_banner: String,
    pub scroll_y: f32,
    pub hovered: Option<LocksmithHitTarget>,
    pub scale: f32,
}

/// 文件占用扫描与解锁面板 (`Tools3000_FileLocksmithWindow`)。
#[derive(Debug, Clone)]
pub struct FileLocksmithWindow {
    pub visible: bool,
    pub target_paths: Vec<String>,
    pub scan_result: FileLockScanResult,
    pub inaccessible_process_count: usize,
    pub rect: RectI,
    pub hwnd_raw: usize,
    pub scanning: bool,
    pub pinned: bool,
    pub is_elevated: bool,
    pub status_banner: String,
    pub scroll_y: f32,
    pub max_scroll_y: f32,
    pub hovered_target: Option<LocksmithHitTarget>,
    pub pressed_target: Option<LocksmithHitTarget>,
    pub dragging: bool,
    pub drag_start_cursor: (i32, i32),
    pub drag_start_rect: RectI,
    pub hit_boxes: Vec<LocksmithHitBox>,
    pub scan_generation: u64,
}

impl Default for FileLocksmithWindow {
    fn default() -> Self {
        Self {
            visible: false,
            target_paths: Vec::new(),
            scan_result: FileLockScanResult::default(),
            inaccessible_process_count: 0,
            rect: RectI::new(220, 160, 940, 680),
            hwnd_raw: 0,
            scanning: false,
            pinned: false,
            is_elevated: detect_current_process_elevated(),
            status_banner: String::new(),
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            hovered_target: None,
            pressed_target: None,
            dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_rect: RectI::default(),
            hit_boxes: Vec::new(),
            scan_generation: 0,
        }
    }
}

fn detect_current_process_elevated() -> bool {
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

/// 按 Win32 `CommandLineToArgvW` 规范对路径加双引号并转义引号前连续反斜杠（解决 `D:\` 尾部 `\"` 破拆引号隐患）。
pub fn quote_win32_cmdline_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 4);
    out.push('"');
    let mut pending_bs = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            pending_bs += 1;
        } else if ch == '"' {
            for _ in 0..(pending_bs * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            pending_bs = 0;
        } else {
            for _ in 0..pending_bs {
                out.push('\\');
            }
            pending_bs = 0;
            out.push(ch);
        }
    }
    for _ in 0..(pending_bs * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// 构造 UAC 提权重启参数串（FL-03 防 `D:\` 反斜杠转义闭合引号，保持既有签名兼容）。
pub fn format_uac_locksmith_args(target_path: &str) -> String {
    format_uac_locksmith_args_with_context(target_path, None, None)
}

/// P1-FL-2: 构造携带 `--namespace` / `--app-dir` 沙箱上下文的 UAC 提权重启参数串。
pub fn format_uac_locksmith_args_with_context(
    target_path: &str,
    namespace: Option<&str>,
    app_dir: Option<&str>,
) -> String {
    let trimmed = target_path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut parts = vec![format!(
        "--file-locksmith {}",
        quote_win32_cmdline_arg(trimmed)
    )];
    if let Some(ns) = namespace.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("--namespace {}", quote_win32_cmdline_arg(ns)));
    }
    if let Some(dir) = app_dir.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("--app-dir {}", quote_win32_cmdline_arg(dir)));
    }
    parts.join(" ")
}

fn current_process_cli_flag_value(flag: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    let prefix = format!("{flag}=");
    while let Some(arg) = args.next() {
        if arg == flag {
            return args
                .next()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
        }
        if let Some(rest) = arg.strip_prefix(&prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// 安全终止目标进程（100% 强制阻断 `CriticalSystem` 与当前进程自身）。
pub fn terminate_process_safely(pid: u32, exe_name: &str) -> Result<(), String> {
    let self_pid = std::process::id();
    if !can_terminate_process_safely(pid, exe_name, self_pid) {
        return Err("system_protected".to_string());
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid).map_err(|e| {
            if GetLastError() == ERROR_ACCESS_DENIED {
                "access_denied".to_string()
            } else {
                format!("open_process_failed:{e}")
            }
        })?;
        let term_res = TerminateProcess(handle, 1);
        let err = GetLastError();
        let _ = CloseHandle(handle);
        if term_res.is_err() {
            if err == ERROR_ACCESS_DENIED {
                return Err("access_denied".to_string());
            }
            return Err(format!("terminate_failed:{err:?}"));
        }
    }
    Ok(())
}

/// 在资源管理器中定位目标进程可执行文件。
pub fn locate_process_in_explorer(exe_path: &str) -> bool {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() || !Path::new(trimmed).exists() {
        return false;
    }
    let op = to_wide_null("open");
    let file = to_wide_null("explorer.exe");
    let args = to_wide_null(&format!("/select,\"{trimmed}\""));
    let ret = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (ret.0 as isize) > 32
}

/// 安全重启 Explorer 进程（先逐个关闭 `explorer.exe`，再通过 `ShellExecuteW` 重新拉起）。
pub fn restart_explorer_safely(processes: &[FileLockProcessInfo]) -> Result<(), String> {
    for p in processes {
        if classify_process_risk(p.pid, &p.exe_name) == LockProcessRisk::Explorer {
            let _ = terminate_process_safely(p.pid, &p.exe_name);
        }
    }
    let op = to_wide_null("open");
    let file = to_wide_null("explorer.exe");
    let ret = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) > 32 {
        Ok(())
    } else {
        Err("restart_explorer_failed".to_string())
    }
}

/// 以管理员提权重启自身以重新扫描受保护句柄 (`ShellExecuteW("runas")`)，并透传 `--namespace`/`--app-dir`。
pub fn restart_elevated_uac(hwnd_raw: usize, target_path: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let op = to_wide_null("runas");
    let file = to_wide_null(&exe.to_string_lossy());
    let ns = current_process_cli_flag_value("--namespace")
        .or_else(|| std::env::var("T3K_NAMESPACE").ok())
        .filter(|s| !s.trim().is_empty());
    let app_dir = current_process_cli_flag_value("--app-dir")
        .or_else(|| std::env::var("T3K_APP_DIR").ok())
        .filter(|s| !s.trim().is_empty());
    let params_str =
        format_uac_locksmith_args_with_context(target_path, ns.as_deref(), app_dir.as_deref());
    let params = to_wide_null(&params_str);
    let hwnd_opt = (hwnd_raw != 0).then_some(HWND(hwnd_raw as *mut c_void));
    let ret = unsafe {
        ShellExecuteW(
            hwnd_opt,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            if params_str.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (ret.0 as isize) > 32
}

/// 按 `.exe` 路径提取小尺寸真实进程图标为 32bpp PBGRA `ImageBuf`（带线程局部 LRU 缓存并立即释放 HICON/HBITMAP）。
pub(crate) fn lookup_cached_exe_icon(exe_path: &str) -> Option<ImageBuf> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() || !Path::new(trimmed).exists() {
        return None;
    }
    let key = trimmed.to_ascii_lowercase();
    LOCKSMITH_EXE_ICON_CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if let Some(cached) = map.get(&key) {
            return cached.clone();
        }
        if map.len() >= MAX_EXE_ICON_CACHE {
            map.clear();
        }
        let extracted = extract_exe_small_icon_bgra(trimmed);
        map.insert(key, extracted.clone());
        extracted
    })
}

fn extract_exe_small_icon_bgra(exe_path: &str) -> Option<ImageBuf> {
    let path_w = to_wide_null(exe_path);
    let mut sfi = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(path_w.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    if ok == 0 || sfi.hIcon.is_invalid() || sfi.hIcon.0.is_null() {
        return None;
    }
    let hicon = sfi.hIcon;
    let mut info = ICONINFO::default();
    if unsafe { GetIconInfo(hicon, &mut info) }.is_err() {
        unsafe {
            let _ = DestroyIcon(hicon);
        }
        return None;
    }

    let mut result = None;
    if !info.hbmColor.is_invalid() && !info.hbmColor.0.is_null() {
        let mut bm = BITMAP::default();
        if unsafe {
            GetObjectW(
                info.hbmColor.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            )
        } > 0
            && bm.bmWidth > 0
            && bm.bmHeight > 0
            && bm.bmWidth <= 128
            && bm.bmHeight <= 128
        {
            let w = bm.bmWidth as u32;
            let h = bm.bmHeight as u32;
            let mem_dc = unsafe { CreateCompatibleDC(None) };
            if !mem_dc.is_invalid() {
                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: bm.bmWidth,
                        biHeight: -bm.bmHeight,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                if let Some(mut img) = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Premul) {
                    let scan_lines = unsafe {
                        GetDIBits(
                            mem_dc,
                            info.hbmColor,
                            0,
                            h,
                            Some(img.as_bytes_mut().as_mut_ptr().cast()),
                            &mut bmi,
                            DIB_RGB_COLORS,
                        )
                    };
                    if scan_lines > 0 {
                        let bytes = img.as_bytes_mut();
                        let any_alpha = bytes.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
                        for px in bytes.as_chunks_mut::<4>().0 {
                            if !any_alpha {
                                px[3] = 255;
                            } else {
                                let a = px[3] as u16;
                                px[0] = ((px[0] as u16 * a) / 255) as u8;
                                px[1] = ((px[1] as u16 * a) / 255) as u8;
                                px[2] = ((px[2] as u16 * a) / 255) as u8;
                            }
                        }
                        result = Some(img);
                    }
                }
                unsafe {
                    let _ = DeleteDC(mem_dc);
                }
            }
        }
    }

    unsafe {
        if !info.hbmColor.0.is_null() {
            let _ = DeleteObject(info.hbmColor.into());
        }
        if !info.hbmMask.0.is_null() {
            let _ = DeleteObject(info.hbmMask.into());
        }
        let _ = DestroyIcon(hicon);
    }
    result
}

impl FileLocksmithWindow {
    pub fn to_scene_model(&self, scale: f32) -> FileLocksmithSceneModel {
        FileLocksmithSceneModel {
            target_path: self.target_paths.first().cloned().unwrap_or_default(),
            scanning: self.scanning,
            pinned: self.pinned,
            is_elevated: self.is_elevated,
            scan_result: self.scan_result.clone(),
            status_banner: self.status_banner.clone(),
            scroll_y: self.scroll_y,
            hovered: self.hovered_target.clone(),
            scale,
        }
    }

    fn spawn_scan_worker(&mut self, target_path: &str) {
        self.scanning = true;
        self.inaccessible_process_count = 0;
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let scan_gen = self.scan_generation;

        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_ID_LOCKSMITH_RESCAN,
                );
            }
        }
        let _ = self.render_window();

        let path_owned = target_path.to_string();
        let hwnd_raw = self.hwnd_raw;
        let _ = std::thread::Builder::new()
            .name(format!("t3k-locksmith-scan-{scan_gen}"))
            .spawn(move || {
                let ext = scan_target_locks_full(&path_owned);
                if let Ok(mut slot) = pending_scan_slot().lock() {
                    *slot = Some(PendingLocksmithScanResult {
                        scan_gen,
                        scan: ext.scan,
                        inaccessible_count: ext.inaccessible_process_count,
                    });
                }
                if hwnd_raw != 0 {
                    let h = HWND(hwnd_raw as *mut c_void);
                    unsafe {
                        let _ = PostMessageW(
                            Some(h),
                            WM_LOCKSMITH_SCAN_DONE,
                            WPARAM(scan_gen as usize),
                            LPARAM(0),
                        );
                    }
                }
            });
    }

    /// 首次打开并居中于当前活动屏，执行安全 Z-Order 托举与异步非阻塞双引擎扫描（P0-FL-3）。
    pub fn open_and_scan(&mut self, target_path: &str) {
        self.target_paths = vec![target_path.to_string()];
        self.status_banner.clear();
        self.scroll_y = 0.0;

        let work = query_active_monitor_work_area(query_primary_work_area());
        let scale = overlay_effective_scale_for_point((
            work.left + work.width() / 2,
            work.top + work.height() / 2,
        ));
        let w = (720.0 * scale)
            .round()
            .clamp(520.0, (work.width() - 32).max(520) as f32) as i32;
        let h = (520.0 * scale)
            .round()
            .clamp(380.0, (work.height() - 32).max(380) as f32) as i32;
        let cx = work.left + (work.width() - w) / 2;
        let cy = work.top + (work.height() - h) / 2;
        self.rect = clamp_popup_rect_to_work_area(RectI::from_xywh(cx, cy, w, h), None, work, 12);
        self.visible = true;
        self.spawn_scan_worker(target_path);

        // P0-FL-3: 跨进程安全 Z-Order 托举并前置焦点（1:1 对齐 main:145-152）
        if !cfg!(test) && self.hwnd_raw != 0 {
            let h = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = SetWindowPos(
                    h,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                if !self.pinned {
                    let _ = SetWindowPos(
                        h,
                        Some(HWND_NOTOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                    );
                }
                let _ = BringWindowToTop(h);
                let _ = SetForegroundWindow(h);
            }
        }
    }

    /// P0-FL-3: 原地复扫（供 Refresh / F5 / 180ms 延迟复扫调用，绝不把窗体弹回居中，可选择保留状态横幅）。
    pub fn rescan_in_place(&mut self, preserve_banner: bool) {
        let Some(target) = self.target_paths.first().cloned() else {
            return;
        };
        if !preserve_banner {
            self.status_banner.clear();
        }
        self.scroll_y = 0.0;
        self.spawn_scan_worker(&target);
    }

    /// 同步扫描辅助入口（供单测与离线快照确定性构建过程列表使用）。
    pub fn scan_sync(&mut self, target_path: &str) {
        self.target_paths = vec![target_path.to_string()];
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.scan_result = scan_target_locks_via_restart_manager(target_path);
        self.scanning = false;
    }

    pub fn apply_scan_result(&mut self, scan_gen: u64, res: FileLockScanResult) {
        self.apply_scan_result_with_inaccessible(scan_gen, res, 0);
    }

    pub fn apply_scan_result_with_inaccessible(
        &mut self,
        scan_gen: u64,
        res: FileLockScanResult,
        inaccessible_count: usize,
    ) {
        if scan_gen != self.scan_generation {
            return;
        }
        self.scan_result = res;
        self.inaccessible_process_count = inaccessible_count;
        self.scanning = false;
        self.scroll_y = 0.0;
        if inaccessible_count > 0 && !self.is_elevated && self.status_banner.is_empty() {
            let i18n = OverlayI18n::global();
            let n_str = inaccessible_count.to_string();
            self.status_banner = i18n.tr_fmt(
                "有 {0} 个受保护进程无法访问，建议管理员提权扫描",
                "{0} protected processes inaccessible - elevate to scan",
                &[&n_str],
            );
        }
        if self.visible {
            let _ = self.render_window();
        }
    }

    fn schedule_delayed_rescan(&self) {
        if self.hwnd_raw != 0 && self.visible {
            unsafe {
                let _ = SetTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_ID_LOCKSMITH_RESCAN,
                    RESCAN_DELAY_MS,
                    None,
                );
            }
        }
    }

    pub fn try_end_process(&mut self, pid: u32) -> Result<(), String> {
        let i18n = OverlayI18n::global();
        let exe_name = self
            .scan_result
            .processes
            .iter()
            .find(|p| p.pid == pid)
            .map(|p| p.exe_name.clone())
            .unwrap_or_default();
        match terminate_process_safely(pid, &exe_name) {
            Ok(()) => {
                let pid_str = pid.to_string();
                self.status_banner =
                    i18n.tr_fmt("已终止 PID {0}，正在复扫...", "Terminated PID {0}, rescanning...", &[&pid_str]);
                self.scan_result.processes.retain(|p| p.pid != pid);
                if self.visible {
                    let _ = self.render_window();
                    // FL-03: 结束进程后延迟 180ms 自动复扫核验是否仍有子进程或其它句柄占用
                    self.schedule_delayed_rescan();
                }
                Ok(())
            }
            Err(err) => {
                self.status_banner = if err == "access_denied" {
                    i18n.tr("权限不足，需管理员提权", "Access Denied - Elevation Required")
                } else {
                    i18n.tr("系统关键进程(受保护)", "System Protected")
                };
                if self.visible {
                    let _ = self.render_window();
                }
                Err(err)
            }
        }
    }

    pub fn unlock_all_safe(&mut self) -> usize {
        let i18n = OverlayI18n::global();
        let safe_targets: Vec<(u32, String)> = self
            .scan_result
            .processes
            .iter()
            .filter(|p| {
                p.risk == LockProcessRisk::Normal
                    && can_terminate_process_safely(p.pid, &p.exe_name, std::process::id())
            })
            .map(|p| (p.pid, p.exe_name.clone()))
            .collect();
        let mut killed = 0usize;
        let mut denied = 0usize;
        for (pid, exe) in safe_targets.iter() {
            match terminate_process_safely(*pid, exe) {
                Ok(()) => {
                    killed += 1;
                    self.scan_result.processes.retain(|p| p.pid != *pid);
                }
                Err(err) if err == "access_denied" => {
                    denied += 1;
                }
                Err(_) => {}
            }
        }
        // P1-FL-1: 写入明确的一键解锁成功/权限不足状态反馈
        self.status_banner = if killed > 0 && denied == 0 {
            let ks = killed.to_string();
            i18n.tr_fmt(
                "已终止 {0} 个占用进程，正在复扫...",
                "Terminated {0} process(es), rescanning...",
                &[&ks],
            )
        } else if killed > 0 && denied > 0 {
            let ks = killed.to_string();
            let ds = denied.to_string();
            i18n.tr_fmt(
                "已终止 {0} 个进程，另有 {1} 个权限不足（请以管理员重新扫描）",
                "Terminated {0}, {1} denied (rescan as Admin)",
                &[&ks, &ds],
            )
        } else if denied > 0 {
            i18n.tr(
                "权限不足，请点击「以管理员重新扫描」",
                "Access denied - please rescan as Admin",
            )
        } else {
            i18n.tr(
                "当前没有可安全自动终止的普通占用进程",
                "No safely terminable normal locking processes",
            )
        };
        if self.visible {
            let _ = self.render_window();
            if killed > 0 {
                self.schedule_delayed_rescan();
            }
        }
        killed
    }

    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<LocksmithHitTarget> {
        self.hit_test_with_slop(x_dip, y_dip, 2.0)
    }

    pub fn hit_test_with_slop(
        &self,
        x_dip: f32,
        y_dip: f32,
        slop: f32,
    ) -> Option<LocksmithHitTarget> {
        self.hit_boxes
            .iter()
            .find(|hb| {
                !hb.disabled
                    && x_dip >= hb.rect.left - slop
                    && x_dip <= hb.rect.right + slop
                    && y_dip >= hb.rect.top - slop
                    && y_dip <= hb.rect.bottom + slop
            })
            .map(|hb| hb.target.clone())
    }

    pub fn is_in_header_drag_zone(&self, x_dip: f32, y_dip: f32) -> bool {
        let scale = overlay_effective_scale_for_point((self.rect.left, self.rect.top));
        let header_h = 74.0 * scale.clamp(0.85, 3.0);
        y_dip >= 0.0 && y_dip <= header_h && self.hit_test(x_dip, y_dip).is_none()
    }

    pub fn execute_hit_action(&mut self, hit: LocksmithHitTarget) {
        let i18n = OverlayI18n::global();
        match hit {
            LocksmithHitTarget::Close => self.close(),
            LocksmithHitTarget::Pin => {
                // P0-FL-1: Pin 真实切换系统 HWND_TOPMOST / HWND_NOTOPMOST
                self.pinned = !self.pinned;
                set_native_window_topmost(self.hwnd_raw, self.pinned);
                let _ = self.render_window();
            }
            LocksmithHitTarget::Refresh => {
                // P0-FL-3: 原地复扫不弹回居中
                self.rescan_in_place(false);
            }
            LocksmithHitTarget::UnlockAll => {
                let _ = self.unlock_all_safe();
            }
            LocksmithHitTarget::RestartExplorer => {
                // P1-FL-1: 明确反馈重启资源管理器成败并在成功后延迟原地复扫
                match restart_explorer_safely(&self.scan_result.processes) {
                    Ok(()) => {
                        self.status_banner = i18n.tr(
                            "资源管理器已安全重启，正在复扫...",
                            "File Explorer restarted safely, rescanning...",
                        );
                        if self.visible {
                            let _ = self.render_window();
                            self.schedule_delayed_rescan();
                        }
                    }
                    Err(_) => {
                        self.status_banner = i18n.tr(
                            "重启资源管理器失败，请手动重启",
                            "Failed to restart File Explorer",
                        );
                        if self.visible {
                            let _ = self.render_window();
                        }
                    }
                }
            }
            LocksmithHitTarget::RestartElevated => {
                let target = self.target_paths.first().cloned().unwrap_or_default();
                if restart_elevated_uac(self.hwnd_raw, &target) {
                    self.close();
                }
            }
            LocksmithHitTarget::LocateProcess(pid) => {
                if let Some(p) = self.scan_result.processes.iter().find(|x| x.pid == pid) {
                    let target = if p.exe_path.is_empty() {
                        &p.exe_name
                    } else {
                        &p.exe_path
                    };
                    let _ = locate_process_in_explorer(target);
                }
            }
            LocksmithHitTarget::EndProcess(pid) => {
                let _ = self.try_end_process(pid);
            }
        }
    }

    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32) -> Option<LocksmithHitTarget> {
        let hit = self.hit_test(x_dip, y_dip)?;
        self.execute_hit_action(hit.clone());
        Some(hit)
    }

    fn render_window(&mut self) -> Result<(), String> {
        let rect = self.rect;
        // P0-FL-1 / P0-FL-3: 遵循 pinned 真切换 TOPMOST、带 WS_EX_APPWINDOW 任务栏可见与 WS_THICKFRAME 8 向缩放
        let hwnd = ensure_layered_popup_window_ex(
            &mut self.hwnd_raw,
            CLASS_FILE_LOCKSMITH,
            "Tools3000 File Locksmith",
            Some(file_locksmith_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            self.pinned,
            true,
            true,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let model = self.to_scene_model(scale);
        let extras = FileLocksmithRenderExtras {
            pressed_target: self.pressed_target.clone(),
            inaccessible_process_count: self.inaccessible_process_count,
        };
        let i18n = OverlayI18n::global();
        let mut boxes = Vec::new();
        let mut max_scroll = 0.0f32;
        let res = present_layered_glass_d2d_window_with_topmost(
            "file_locksmith_window",
            hwnd,
            rect,
            (12.0 * scale).round() as i32,
            252,
            false,
            Some(self.pinned),
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                let (b, ms) = render_file_locksmith_scene_with_scroll_d2d(
                    gfx, rt, bounds, &model, &extras, palette, style, bg_ctx, i18n,
                );
                boxes = b;
                max_scroll = ms;
            },
        );
        self.hit_boxes = boxes;
        self.max_scroll_y = max_scroll;
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll.max(0.0));
        res
    }

    pub fn close(&mut self) {
        self.dragging = false;
        self.pressed_target = None;
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_ID_LOCKSMITH_RESCAN,
                );
            }
        }
        if self.visible {
            self.visible = false;
            self.scanning = false;
            self.scan_generation = self.scan_generation.wrapping_add(1);
            hide_native_window("file_locksmith_window", self.hwnd_raw);
        }
    }
}

pub(super) unsafe extern "system" fn file_locksmith_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => LRESULT(0),
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                // P0 根治：CreateWindowExW(..., WS_THICKFRAME) 同步派发 WM_GETMINMAXINFO，
                // 严禁调用阻塞 .lock() 引发与 main.rs:582 同线程自死锁！
                let scale = global_file_locksmith()
                    .try_lock()
                    .ok()
                    .map(|g| overlay_effective_scale_for_point((g.rect.left, g.rect.top)))
                    .unwrap_or_else(|| {
                        let mut wr = RECT::default();
                        if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() }
                            && wr.right > wr.left
                            && wr.bottom > wr.top
                        {
                            overlay_effective_scale_for_point((wr.left, wr.top))
                        } else {
                            let mut pt = POINT::default();
                            if unsafe { GetCursorPos(&mut pt).is_ok() } {
                                overlay_effective_scale_for_point((pt.x, pt.y))
                            } else {
                                overlay_effective_scale_for_point((0, 0))
                            }
                        }
                    });
                let s = scale.clamp(0.85, 3.0);
                let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (520.0 * s).round() as i32;
                mmi.ptMinTrackSize.y = (380.0 * s).round() as i32;
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() } {
                let lx = sx - wr.left;
                let ly = sy - wr.top;
                let w = (wr.right - wr.left).max(1);
                let h = (wr.bottom - wr.top).max(1);
                if let Ok(g) = global_file_locksmith().try_lock() {
                    if g.hit_test(lx as f32, ly as f32).is_some() {
                        return LRESULT(HTCLIENT as isize);
                    }
                    let s = overlay_effective_scale_for_point((wr.left, wr.top)).clamp(0.85, 3.0);
                    let edge = (6.0 * s).round() as i32;
                    let corner = (12.0 * s).round() as i32;
                    return LRESULT(hit_test_8way(lx, ly, w, h, edge, corner));
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_SIZE => {
            if wparam.0 as u32 != SIZE_MINIMIZED {
                let mut wr = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() }
                    && wr.right > wr.left
                    && wr.bottom > wr.top
                    && let Ok(mut g) = global_file_locksmith().try_lock()
                    && g.visible
                {
                    let next_rect = rect_from_win32(wr);
                    if next_rect != g.rect {
                        g.rect = next_rect;
                        let _ = g.render_window();
                    }
                }
            }
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        // FL-02: 仅在主 UI 线程消费后台扫描结果并单次渲染
        WM_LOCKSMITH_SCAN_DONE => {
            let pending = pending_scan_slot()
                .lock()
                .ok()
                .and_then(|mut slot| slot.take());
            if let Some(res) = pending
                && let Ok(mut g) = global_file_locksmith().lock()
            {
                g.apply_scan_result_with_inaccessible(
                    res.scan_gen,
                    res.scan,
                    res.inaccessible_count,
                );
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_LOCKSMITH_RESCAN => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_LOCKSMITH_RESCAN);
            }
            if let Ok(mut g) = global_file_locksmith().lock()
                && g.visible
            {
                // P0-FL-3: 180ms 延迟复扫原地刷新且保留操作反馈状态横幅
                g.rescan_in_place(true);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if lparam.0 != 0 {
                let suggested = unsafe { *(lparam.0 as *const RECT) };
                if suggested.right > suggested.left
                    && suggested.bottom > suggested.top
                    && let Ok(mut g) = global_file_locksmith().try_lock()
                {
                    g.rect = rect_from_win32(suggested);
                    if g.visible {
                        let _ = g.render_window();
                    }
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            // 非客户区 8 向缩放边缘交还给系统默认光标
            if (lparam.0 & 0xFFFF) as u32 != HTCLIENT {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            let mut cursor_kind = NativeCursorKind::Arrow;
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = global_file_locksmith().try_lock()
            {
                if g.dragging {
                    cursor_kind = NativeCursorKind::Grabbing;
                } else if g.hit_test(pt.x as f32, pt.y as f32).is_some() {
                    cursor_kind = NativeCursorKind::Hand;
                } else if g.is_in_header_drag_zone(pt.x as f32, pt.y as f32) {
                    cursor_kind = NativeCursorKind::Grab;
                }
            }
            apply_native_cursor(hwnd, cursor_kind);
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut want_capture = false;
            if let Ok(mut g) = global_file_locksmith().lock() {
                if let Some(hit) = g.hit_test(x, y) {
                    g.pressed_target = Some(hit.clone());
                    g.hovered_target = Some(hit);
                    want_capture = true;
                    let _ = g.render_window();
                } else if g.is_in_header_drag_zone(x, y) {
                    g.dragging = true;
                    g.pressed_target = None;
                    g.drag_start_cursor = (cursor.x, cursor.y);
                    g.drag_start_rect = g.rect;
                    want_capture = true;
                }
            }
            if want_capture {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut moved_rect: Option<RectI> = None;
            if let Ok(mut g) = global_file_locksmith().lock() {
                if g.dragging {
                    let dx = cursor.x - g.drag_start_cursor.0;
                    let dy = cursor.y - g.drag_start_cursor.1;
                    let work = query_monitor_work_area_at_point((cursor.x, cursor.y));
                    let raw = RectI::from_xywh(
                        g.drag_start_rect.left + dx,
                        g.drag_start_rect.top + dy,
                        g.drag_start_rect.width(),
                        g.drag_start_rect.height(),
                    );
                    let clamped = clamp_popup_rect_to_work_area(raw, None, work, 6);
                    g.rect = clamped;
                    moved_rect = Some(clamped);
                } else {
                    let hit = if let Some(ref pressed) = g.pressed_target {
                        let slop_hit = g.hit_test_with_slop(x, y, 6.0);
                        if slop_hit.as_ref() == Some(pressed) {
                            Some(pressed.clone())
                        } else {
                            None
                        }
                    } else {
                        g.hit_test(x, y)
                    };
                    if hit != g.hovered_target {
                        g.hovered_target = hit;
                        let _ = g.render_window();
                    }
                }
            }
            if let Some(r) = moved_rect {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_file_locksmith().lock()
                && !g.dragging
                && g.pressed_target.is_none()
                && g.hovered_target.is_some()
            {
                g.hovered_target = None;
                let _ = g.render_window();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut need_release = false;
            let mut action_to_run: Option<LocksmithHitTarget> = None;
            let mut need_rerender = false;
            {
                if let Ok(mut g) = global_file_locksmith().lock() {
                    if g.dragging {
                        g.dragging = false;
                        need_release = true;
                    } else if let Some(pressed) = g.pressed_target.take() {
                        need_release = true;
                        let verified = g.hit_test_with_slop(x, y, 6.0);
                        g.hovered_target = g.hit_test(x, y);
                        if verified.as_ref() == Some(&pressed) {
                            action_to_run = Some(pressed);
                        } else if g.visible {
                            need_rerender = true;
                        }
                    } else if let Some(hit) = g.hit_test(x, y) {
                        action_to_run = Some(hit);
                    }
                }
            }
            // 先释放 MutexGuard 再 ReleaseCapture，杜绝同步 WM_CAPTURECHANGED 重入锁死锁
            if need_release && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            if let Some(hit) = action_to_run {
                if let Ok(mut g) = global_file_locksmith().lock() {
                    g.execute_hit_action(hit);
                }
            } else if need_rerender
                && let Ok(mut g) = global_file_locksmith().lock()
                && g.visible
            {
                let _ = g.render_window();
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Ok(mut g) = global_file_locksmith().try_lock() {
                let changed = g.dragging || g.pressed_target.is_some();
                g.dragging = false;
                g.pressed_target = None;
                if changed && g.visible {
                    let _ = g.render_window();
                }
            }
            if msg == WM_CANCELMODE && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = global_file_locksmith().lock() {
                let scale =
                    overlay_effective_scale_for_point((g.rect.left, g.rect.top)).clamp(0.85, 3.0);
                let cap = if g.max_scroll_y > 0.0 {
                    g.max_scroll_y
                } else {
                    ((g.scan_result.processes.len() as f32) * 72.0 * scale - 260.0 * scale)
                        .max(0.0)
                };
                // P1-FL-2: 步长按 DPI 缩放，到达边界时零冗余重绘
                let next = (g.scroll_y - delta * 0.4 * scale).clamp(0.0, cap);
                if (next - g.scroll_y).abs() > 0.1 {
                    g.scroll_y = next;
                    if g.visible {
                        let _ = g.render_window();
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                if let Ok(mut g) = global_file_locksmith().lock() {
                    g.close();
                }
                return LRESULT(0);
            }
            if vk == VK_F5.0 {
                if let Ok(mut g) = global_file_locksmith().lock() {
                    g.rescan_in_place(false);
                }
                return LRESULT(0);
            }
            // P0-FL-3: 放行未处理按键给 DefWindowProcW（确保 Alt+F4 等系统快捷键可用）
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_file_locksmith().lock() {
                g.close();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::d2d::SharedGraphics;
    use std::path::PathBuf;
    use t3k_graphics::{FloatingOverlayStyle, SurfaceMaterial, ThemePalette};
    use t3k_i18n::UiLanguage;

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn uac_cmdline_escaping_handles_drive_roots_and_trailing_backslashes() {
        // FL-03 防回退：根目录 D:\ 末尾反斜杠必须双写转义，杜绝闭合引号被吃掉
        assert_eq!(format_uac_locksmith_args(r"D:\"), r#"--file-locksmith "D:\\""#);
        assert_eq!(
            format_uac_locksmith_args(r"C:\My Folder\"),
            r#"--file-locksmith "C:\My Folder\\""#
        );
        assert_eq!(
            format_uac_locksmith_args(r"D:\Work\lock.db"),
            r#"--file-locksmith "D:\Work\lock.db""#
        );
        assert_eq!(format_uac_locksmith_args("   "), "");

        // P1-FL-2 防回退：UAC 透传 --namespace 与 --app-dir 沙箱参数
        assert_eq!(
            format_uac_locksmith_args_with_context(
                r"D:\Work\lock.db",
                Some("sandbox_e2e"),
                Some(r"C:\Temp\App Dir\")
            ),
            r#"--file-locksmith "D:\Work\lock.db" --namespace "sandbox_e2e" --app-dir "C:\Temp\App Dir\\""#
        );
    }

    #[test]
    fn locksmith_protects_critical_system_processes_and_renders_three_risk_tiers() {
        let mut fl = FileLocksmithWindow {
            target_paths: vec![r"D:\Workspace\design_lock.db".to_string()],
            scan_result: FileLockScanResult {
                ok: true,
                is_directory: false,
                restart_manager_loaded: true,
                elapsed_ms: 14,
                target_path: r"D:\Workspace\design_lock.db".to_string(),
                processes: vec![
                    FileLockProcessInfo {
                        pid: 512,
                        exe_name: "csrss.exe".to_string(),
                        exe_path: r"C:\Windows\System32\csrss.exe".to_string(),
                        display_name: "Client Server Runtime Process".to_string(),
                        locked_paths: vec![r"D:\Workspace\design_lock.db".to_string()],
                        risk: LockProcessRisk::CriticalSystem,
                        via_restart_manager: true,
                        via_handle_scan: false,
                    },
                    FileLockProcessInfo {
                        pid: 4100,
                        exe_name: "explorer.exe".to_string(),
                        exe_path: r"C:\Windows\explorer.exe".to_string(),
                        display_name: "Windows Explorer".to_string(),
                        locked_paths: vec![r"D:\Workspace\design_lock.db".to_string()],
                        risk: LockProcessRisk::Explorer,
                        via_restart_manager: true,
                        via_handle_scan: false,
                    },
                    FileLockProcessInfo {
                        pid: 12840,
                        exe_name: "Code.exe".to_string(),
                        exe_path: r"C:\Program Files\Microsoft VS Code\Code.exe".to_string(),
                        display_name: "Visual Studio Code".to_string(),
                        locked_paths: vec![r"D:\Workspace\design_lock.db".to_string()],
                        risk: LockProcessRisk::Normal,
                        via_restart_manager: true,
                        via_handle_scan: false,
                    },
                ],
            },
            ..Default::default()
        };

        assert_eq!(fl.try_end_process(512), Err("system_protected".to_string()));
        assert_eq!(
            terminate_process_safely(std::process::id(), "Tools3000_Overlay.exe"),
            Err("system_protected".to_string())
        );

        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");
        let model = fl.to_scene_model(1.0);
        let mut boxes = Vec::new();
        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 720, 520, |rt| {
            boxes = render_file_locksmith_scene_d2d(
                &gfx,
                rt,
                RectF::from_xywh(0.0, 0.0, 720.0, 520.0),
                &model,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n,
            );
        })
        .expect("offscreen locksmith");
        assert_eq!((img.width(), img.height()), (720, 520));
        fl.hit_boxes = boxes;

        let crit_btn = fl
            .hit_boxes
            .iter()
            .find(|b| b.target == LocksmithHitTarget::EndProcess(512))
            .expect("critical button box");
        assert!(crit_btn.disabled);
        assert!(fl.hit_test(crit_btn.rect.center().x, crit_btn.rect.center().y).is_none());

        let norm_btn = fl
            .hit_boxes
            .iter()
            .find(|b| b.target == LocksmithHitTarget::EndProcess(12840))
            .expect("normal button box");
        assert!(!norm_btn.disabled);
        assert_eq!(
            fl.hit_test(norm_btn.rect.center().x, norm_btn.rect.center().y),
            Some(LocksmithHitTarget::EndProcess(12840))
        );
    }

    #[test]
    fn locksmith_open_and_scan_creates_and_destroys_hwnd_cleanly() {
        let _ui = crate::native_win::lock_test_ui();
        let tmp = std::env::temp_dir().join("t3k_fl_ui_test.tmp");
        let _ = std::fs::write(&tmp, b"lock");
        let mut fl = FileLocksmithWindow::default();
        fl.open_and_scan(&tmp.to_string_lossy());
        assert!(fl.visible);
        assert!(fl.hwnd_raw != 0);
        fl.close();
        assert!(!fl.visible);
        crate::native_win::destroy_native_window("file_locksmith_window", &mut fl.hwnd_raw);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn locksmith_global_lock_open_and_scan_never_deadlocks_on_create_window() {
        // P0 防回退：1:1 复现 main.rs:582 持有 global_file_locksmith().lock() 时调用 open_and_scan()，
        // CreateWindowExW(..., WS_THICKFRAME) 同步派发 WM_GETMINMAXINFO / WM_SIZE 绝不可同线程自死锁！
        let _ui = crate::native_win::lock_test_ui();
        let tmp = std::env::temp_dir().join("t3k_fl_global_deadlock_guard.tmp");
        let _ = std::fs::write(&tmp, b"lock");
        let mut fl = global_file_locksmith()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        fl.open_and_scan(&tmp.to_string_lossy());
        assert!(fl.visible);
        assert_ne!(fl.hwnd_raw, 0, "HWND must be created without WM_GETMINMAXINFO/WM_SIZE self-deadlock");
        fl.close();
        crate::native_win::destroy_native_window("file_locksmith_window", &mut fl.hwnd_raw);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn locksmith_header_close_and_pin_remain_enabled_while_scanning() {
        let _ui = crate::native_win::lock_test_ui();
        let mut fl = FileLocksmithWindow {
            scanning: true,
            target_paths: vec![r"D:\Workspace\lock.db".to_string()],
            ..Default::default()
        };
        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");
        let model = fl.to_scene_model(1.0);
        let mut boxes = Vec::new();
        let _ = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 720, 520, |rt| {
            boxes = render_file_locksmith_scene_d2d(
                &gfx,
                rt,
                RectF::from_xywh(0.0, 0.0, 720.0, 520.0),
                &model,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n,
            );
        })
        .expect("offscreen scanning locksmith");
        fl.hit_boxes = boxes;

        let close_box = fl
            .hit_boxes
            .iter()
            .find(|b| b.target == LocksmithHitTarget::Close)
            .expect("close hitbox");
        let pin_box = fl
            .hit_boxes
            .iter()
            .find(|b| b.target == LocksmithHitTarget::Pin)
            .expect("pin hitbox");
        let refresh_box = fl
            .hit_boxes
            .iter()
            .find(|b| b.target == LocksmithHitTarget::Refresh)
            .expect("refresh hitbox");
        assert!(!close_box.disabled);
        assert!(!pin_box.disabled);
        assert!(refresh_box.disabled);
        assert_eq!(
            fl.hit_test(close_box.rect.center().x, close_box.rect.center().y),
            Some(LocksmithHitTarget::Close)
        );
        assert_eq!(
            fl.hit_test(pin_box.rect.center().x, pin_box.rect.center().y),
            Some(LocksmithHitTarget::Pin)
        );

        // P0-FL-3 防回退：原地复扫绝不重置用户拖拽后的窗口位置，且 preserve_banner=true 保留反馈横幅
        fl.rect = RectI::from_xywh(123, 234, 720, 520);
        fl.status_banner = "已终止 PID 12840，正在复扫...".to_string();
        fl.rescan_in_place(true);
        assert_eq!(fl.rect.left, 123);
        assert_eq!(fl.rect.top, 234);
        assert!(!fl.status_banner.is_empty());
        fl.rescan_in_place(false);
        assert_eq!(fl.rect.left, 123);
        assert_eq!(fl.rect.top, 234);
        assert!(fl.status_banner.is_empty());
        fl.close();
        crate::native_win::destroy_native_window("file_locksmith_window", &mut fl.hwnd_raw);
    }
}
