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

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PixelFormat, PointF, RectF,
    RectI, ThemePalette, VectorIconId,
};
use t3k_overlays::file_locksmith::scan_target_locks_full;
use t3k_overlays::{
    FileLockProcessInfo, FileLockScanResult, LockProcessRisk, can_terminate_process_safely,
    classify_process_risk, scan_target_locks_via_restart_manager,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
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
    DefWindowProcW, DestroyIcon, GetCursorPos, GetIconInfo, ICONINFO, IDC_ARROW, IDC_HAND,
    IDC_SIZEALL, KillTimer, LoadCursorW, MNC_CLOSE, PostMessageW, SC_CONTEXTHELP, SC_KEYMENU,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetCursor, SetTimer, SetWindowPos,
    WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};
use windows::core::PCWSTR;

use super::global_file_locksmith;
use crate::native_win::{
    draw_image_buf_d2d, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, clamp_popup_rect_to_work_area, draw_badge_pill_d2d, draw_dwrite_text,
    draw_icon_pill_button_d2d, draw_line, draw_rounded_rect, draw_themed_window_card_d2d,
    fill_rounded_rect, measure_text_width_dip, overlay_effective_scale_for_point,
    overlay_text_format, query_monitor_work_area_at_point, query_monitor_work_area_for_rect,
    resolve_pill_button_colors, resolve_wcag_accessible_fg, rtl_rect, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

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

/// 构造 UAC 提权重启参数串（FL-03 防 `D:\` 反斜杠转义闭合引号）。
pub fn format_uac_locksmith_args(target_path: &str) -> String {
    let trimmed = target_path.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("--file-locksmith {}", quote_win32_cmdline_arg(trimmed))
    }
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

/// 以管理员提权重启自身以重新扫描受保护句柄 (`ShellExecuteW("runas")`)。
pub fn restart_elevated_uac(hwnd_raw: usize, target_path: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let op = to_wide_null("runas");
    let file = to_wide_null(&exe.to_string_lossy());
    let params_str = format_uac_locksmith_args(target_path);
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
fn lookup_cached_exe_icon(exe_path: &str) -> Option<ImageBuf> {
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

    /// 异步非阻塞启动双引擎占用扫描（FL-02：后台线程绝不触碰 HWND/D2D，仅写槽位 + PostMessage 回主线程渲染）。
    pub fn open_and_scan(&mut self, target_path: &str) {
        self.target_paths = vec![target_path.to_string()];
        self.status_banner.clear();
        self.scroll_y = 0.0;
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

        let work = query_monitor_work_area_for_rect(self.rect);
        let scale = overlay_effective_scale_for_point((
            work.left + work.width() / 2,
            work.top + work.height() / 2,
        ));
        let w = (720.0 * scale).round().clamp(520.0, (work.width() - 32).max(520) as f32) as i32;
        let h = (520.0 * scale).round().clamp(380.0, (work.height() - 32).max(380) as f32) as i32;
        let cx = work.left + (work.width() - w) / 2;
        let cy = work.top + (work.height() - h) / 2;
        self.rect = clamp_popup_rect_to_work_area(RectI::from_xywh(cx, cy, w, h), None, work, 12);
        self.visible = true;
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
        for (pid, exe) in safe_targets {
            if terminate_process_safely(pid, &exe).is_ok() {
                killed += 1;
                self.scan_result.processes.retain(|p| p.pid != pid);
            }
        }
        if self.visible {
            let _ = self.render_window();
            self.schedule_delayed_rescan();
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
        match hit {
            LocksmithHitTarget::Close => self.close(),
            LocksmithHitTarget::Pin => {
                self.pinned = !self.pinned;
                let _ = self.render_window();
            }
            LocksmithHitTarget::Refresh => {
                if let Some(p) = self.target_paths.first().cloned() {
                    self.open_and_scan(&p);
                }
            }
            LocksmithHitTarget::UnlockAll => {
                let _ = self.unlock_all_safe();
            }
            LocksmithHitTarget::RestartExplorer => {
                let _ = restart_explorer_safely(&self.scan_result.processes);
                if self.visible {
                    self.schedule_delayed_rescan();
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
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_FILE_LOCKSMITH,
            "Tools3000 File Locksmith",
            Some(file_locksmith_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let model = self.to_scene_model(scale);
        let i18n = OverlayI18n::global();
        let mut boxes = Vec::new();
        let mut max_scroll = 0.0f32;
        let res = present_layered_glass_d2d_window(
            "file_locksmith_window",
            hwnd,
            rect,
            12,
            252,
            false,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                let (b, ms) = render_file_locksmith_scene_with_scroll_d2d(
                    gfx, rt, bounds, &model, palette, style, bg_ctx, i18n,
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

/// 纯 D2D 场景渲染：完整呈现 `Tools3000_FileLocksmithWindow` 并返回可点击命中区（保持公开签名兼容）。
#[allow(clippy::too_many_arguments)]
pub fn render_file_locksmith_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    model: &FileLocksmithSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<LocksmithHitBox> {
    render_file_locksmith_scene_with_scroll_d2d(
        gfx,
        rt,
        bounds,
        model,
        palette,
        floating_style,
        backdrop,
        i18n,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
fn render_file_locksmith_scene_with_scroll_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    model: &FileLocksmithSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> (Vec<LocksmithHitBox>, f32) {
    let mut hits = Vec::new();
    let mut max_scroll_y = 0.0f32;
    if !bounds.is_valid() {
        return (hits, max_scroll_y);
    }
    let s = model.scale.clamp(0.85, 3.0);
    let pad = 16.0 * s;
    let header_h = 74.0 * s;
    let footer_h = 56.0 * s;
    let is_rtl = i18n.is_rtl();

    draw_themed_window_card_d2d(rt, bounds, 12.0 * s, palette, floating_style, backdrop, false);

    // 1. 顶栏：标题 + 目标路径胶囊 + [Refresh] [Pin] [Close]
    let title_str = i18n.tr("文件占用检测与解锁", "File Locksmith");
    let icon_sz = 28.0 * s;
    let gap = 6.0 * s;
    let close_x = bounds.right - pad - icon_sz;
    let pin_x = close_x - gap - icon_sz;
    let ref_x = pin_x - gap - icon_sz;

    for (tx, target, icon, active) in [
        (ref_x, LocksmithHitTarget::Refresh, VectorIconId::ActionRefresh, false),
        (pin_x, LocksmithHitTarget::Pin, VectorIconId::ActionPin, model.pinned),
        (close_x, LocksmithHitTarget::Close, VectorIconId::ActionClose, false),
    ] {
        let rc = rtl_rect(
            bounds,
            RectF::from_xywh(tx, bounds.top + 12.0 * s, icon_sz, icon_sz),
            is_rtl,
        );
        let is_disabled = model.scanning && matches!(target, LocksmithHitTarget::Refresh);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: rc,
                radius: 7.0 * s,
                icon: Some(icon),
                hovered: model.hovered.as_ref() == Some(&target),
                active,
                disabled: is_disabled,
                icon_size_dip: 14.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(LocksmithHitBox {
            target,
            rect: rc,
            disabled: is_disabled,
        });
    }

    if let Ok(title_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        15.0,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let title_rc = rtl_rect(
            bounds,
            RectF::new(
                bounds.left + pad,
                bounds.top + 10.0 * s,
                ref_x - 10.0 * s,
                bounds.top + 38.0 * s,
            ),
            is_rtl,
        );
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &title_str, &title_fmt, title_rc, fg);
    }

    // 目标路径胶囊
    let path_pill = RectF::new(
        bounds.left + pad,
        bounds.top + 42.0 * s,
        bounds.right - pad,
        bounds.top + 66.0 * s,
    );
    fill_rounded_rect(rt, path_pill, 7.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, path_pill, 7.0 * s, 1.0, palette.chip_border);
    if let Ok(path_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        Some("Cascadia Mono"),
        12.0,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let target_lbl = format!(
            "{} {}",
            i18n.tr("目标路径:", "Target:"),
            if model.target_path.is_empty() {
                "-"
            } else {
                model.target_path.as_str()
            }
        );
        let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &target_lbl, &path_fmt, path_pill.inset(10.0 * s, 0.0), sec_fg);
    }

    let div1_y = bounds.top + header_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, div1_y),
        PointF::new(bounds.right - pad, div1_y),
        1.0,
        palette.divider,
    );

    // 2. 主体进程列表区（FL-02：严格 PushAxisAlignedClip 平滑滚屏 + 右侧圆角滚动条滑块）
    let list_top = div1_y + 10.0 * s;
    let list_bottom = bounds.bottom - footer_h - 8.0 * s;
    let list_viewport_h = (list_bottom - list_top).max(1.0);
    let list_clip_rect = RectF::new(bounds.left + pad, list_top, bounds.right - pad, list_bottom);

    if model.scanning {
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            13.5,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            true,
            i18n,
        ) {
            let fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
            draw_dwrite_text(rt, &i18n.tr("正在扫描占用...", "Scanning..."), &fmt, list_clip_rect, fg);
        }
    } else if model.scan_result.processes.is_empty() {
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            13.5,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            true,
            i18n,
        ) {
            draw_dwrite_text(
                rt,
                &i18n.tr("未发现锁定进程", "No locking processes found"),
                &fmt,
                list_clip_rect,
                resolve_wcag_accessible_fg(
                    ColorF::rgb_u8(22, 163, 74, 1.0),
                    palette.panel_bg,
                    palette,
                ),
            );
        }
    } else {
        let row_h = 64.0 * s;
        let row_gap = 8.0 * s;
        let total_rows = model.scan_result.processes.len();
        let total_content_h =
            (total_rows as f32) * row_h + (total_rows.saturating_sub(1) as f32) * row_gap;
        max_scroll_y = (total_content_h - list_viewport_h).max(0.0);
        let has_scrollbar = max_scroll_y > 0.5;
        let sb_reserve = if has_scrollbar { 10.0 * s } else { 0.0 };
        let card_left = if is_rtl {
            bounds.left + pad + sb_reserve
        } else {
            bounds.left + pad
        };
        let card_right = if is_rtl {
            bounds.right - pad
        } else {
            bounds.right - pad - sb_reserve
        };
        let clamped_scroll = model.scroll_y.clamp(0.0, max_scroll_y);

        unsafe {
            rt.PushAxisAlignedClip(&rect_f_to_d2d(list_clip_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        for (idx, proc_info) in model.scan_result.processes.iter().enumerate() {
            let y0 = list_top + (idx as f32) * (row_h + row_gap) - clamped_scroll;
            let y1 = y0 + row_h;
            if y1 <= list_top || y0 >= list_bottom {
                continue;
            }
            let card = RectF::new(card_left, y0, card_right, y1);
            fill_rounded_rect(rt, card, 9.0 * s, palette.chip_bg);
            draw_rounded_rect(rt, card, 9.0 * s, 1.0, palette.chip_border);

            let warn_col = resolve_wcag_accessible_fg(
                ColorF::rgb_u8(217, 119, 6, 1.0),
                palette.panel_bg,
                palette,
            );
            let (risk_col, risk_icon, risk_label) = match proc_info.risk {
                LockProcessRisk::CriticalSystem => (
                    warn_col,
                    VectorIconId::ActionShield,
                    i18n.tr("系统关键进程(受保护)", "System Protected"),
                ),
                LockProcessRisk::Explorer => (
                    warn_col,
                    VectorIconId::ActionAlertTriangle,
                    i18n.tr("资源管理器", "Explorer"),
                ),
                LockProcessRisk::Normal => (
                    palette.accent,
                    VectorIconId::ActionCheck,
                    i18n.tr("标准", "Normal"),
                ),
            };
            let stripe = rtl_rect(
                card,
                RectF::from_xywh(
                    card.left + 6.0 * s,
                    card.top + 12.0 * s,
                    3.5 * s,
                    row_h - 24.0 * s,
                ),
                is_rtl,
            );
            fill_rounded_rect(rt, stripe, 2.0, risk_col);

            // FL-03: 优先绘制从 .exe 提取的真实进程图标，无图标时优雅降级为风险分级矢量图标
            let icon_rc = rtl_rect(
                card,
                RectF::from_xywh(card.left + 16.0 * s, card.top + 12.0 * s, 18.0 * s, 18.0 * s),
                is_rtl,
            );
            if let Some(ref exe_img) = lookup_cached_exe_icon(&proc_info.exe_path) {
                draw_image_buf_d2d(rt, exe_img, icon_rc, 1.0);
            } else {
                render_vector_icon_d2d(gfx, rt, risk_icon, icon_rc, risk_col, None);
            }

            let end_w = match proc_info.risk {
                LockProcessRisk::CriticalSystem => 238.0 * s,
                LockProcessRisk::Explorer => 142.0 * s,
                LockProcessRisk::Normal => 108.0 * s,
            };
            let loc_w = 78.0 * s;
            let end_rc = rtl_rect(
                card,
                RectF::from_xywh(
                    card.right - 10.0 * s - end_w,
                    card.top + 17.0 * s,
                    end_w,
                    30.0 * s,
                ),
                is_rtl,
            );
            let loc_rc = rtl_rect(
                card,
                RectF::from_xywh(
                    card.right - 10.0 * s - end_w - 6.0 * s - loc_w,
                    card.top + 17.0 * s,
                    loc_w,
                    30.0 * s,
                ),
                is_rtl,
            );

            let clip_hit = |rc: RectF| -> Option<RectF> {
                let top = rc.top.max(list_top);
                let bot = rc.bottom.min(list_bottom);
                if bot > top + 2.0 {
                    Some(RectF::new(rc.left, top, rc.right, bot))
                } else {
                    None
                }
            };

            let loc_lbl = i18n.tr("定位", "Locate");
            let loc_disabled = proc_info.exe_path.is_empty() && proc_info.exe_name.is_empty();
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: loc_rc,
                    radius: 7.0 * s,
                    icon: Some(VectorIconId::ActionOpenFolder),
                    label: Some(&loc_lbl),
                    hovered: model.hovered == Some(LocksmithHitTarget::LocateProcess(proc_info.pid)),
                    disabled: loc_disabled,
                    font_size_dip: 11.8,
                    icon_size_dip: 13.0 * s.min(1.2),
                    ..Default::default()
                },
                palette,
                i18n,
            );
            if let Some(cl_rc) = clip_hit(loc_rc) {
                hits.push(LocksmithHitBox {
                    target: LocksmithHitTarget::LocateProcess(proc_info.pid),
                    rect: cl_rc,
                    disabled: loc_disabled,
                });
            }

            match proc_info.risk {
                LockProcessRisk::CriticalSystem => {
                    let prot_lbl = i18n.tr("系统关键进程(受保护)", "System Protected");
                    let (bg, border, fg) =
                        resolve_pill_button_colors(false, false, true, false, None, palette);
                    let r_pill = (7.0 * s).clamp(0.0, end_rc.width().min(end_rc.height()) * 0.5);
                    fill_rounded_rect(rt, end_rc, r_pill, bg);
                    if let Some(bc) = border {
                        draw_rounded_rect(
                            rt,
                            end_rc.inset(0.5, 0.5),
                            (r_pill - 0.5).max(0.5),
                            1.0,
                            bc,
                        );
                    }
                    let icon_sz_p = 13.0 * s.min(1.2);
                    let gap_px = 6.0 * s;
                    if let Ok(fmt) = overlay_text_format(
                        &gfx.dwrite_factory,
                        None,
                        11.8,
                        TextWeight::Medium,
                        TextAlign::Center,
                        TextParaAlign::Center,
                        false,
                        i18n,
                    ) {
                        let measured_w = measure_text_width_dip(&gfx.dwrite_factory, &prot_lbl, &fmt);
                        let max_lbl_w = (end_rc.width() - 12.0 * s - icon_sz_p - gap_px).max(24.0);
                        let lbl_w = (measured_w + 14.0 * s).min(max_lbl_w);
                        let total_w =
                            (icon_sz_p + gap_px + lbl_w).min((end_rc.width() - 8.0 * s).max(icon_sz_p));
                        let group_left = end_rc.left + (end_rc.width() - total_w) * 0.5;
                        let icon_y = end_rc.top + (end_rc.height() - icon_sz_p) * 0.5;
                        let icon_x = rtl_x(end_rc.left, end_rc.width(), group_left, icon_sz_p, is_rtl);
                        let text_x = rtl_x(
                            end_rc.left,
                            end_rc.width(),
                            group_left + icon_sz_p + gap_px,
                            lbl_w,
                            is_rtl,
                        );
                        render_vector_icon_d2d(
                            gfx,
                            rt,
                            VectorIconId::ActionShield,
                            RectF::from_xywh(icon_x, icon_y, icon_sz_p, icon_sz_p),
                            fg,
                            None,
                        );
                        draw_dwrite_text(
                            rt,
                            &prot_lbl,
                            &fmt,
                            RectF::from_xywh(text_x, end_rc.top, lbl_w, end_rc.height()),
                            fg,
                        );
                    }
                    if let Some(cl_rc) = clip_hit(end_rc) {
                        hits.push(LocksmithHitBox {
                            target: LocksmithHitTarget::EndProcess(proc_info.pid),
                            rect: cl_rc,
                            disabled: true,
                        });
                    }
                }
                LockProcessRisk::Explorer => {
                    let re_lbl = i18n.tr("重启资源管理器", "Restart Explorer");
                    draw_icon_pill_button_d2d(
                        gfx,
                        rt,
                        &IconPillButtonParams {
                            rect: end_rc,
                            radius: 7.0 * s,
                            icon: Some(VectorIconId::ActionRefresh),
                            label: Some(&re_lbl),
                            hovered: model.hovered == Some(LocksmithHitTarget::RestartExplorer),
                            accent_override: Some(warn_col),
                            active: true,
                            font_size_dip: 11.8,
                            icon_size_dip: 13.0 * s.min(1.2),
                            ..Default::default()
                        },
                        palette,
                        i18n,
                    );
                    if let Some(cl_rc) = clip_hit(end_rc) {
                        hits.push(LocksmithHitBox {
                            target: LocksmithHitTarget::RestartExplorer,
                            rect: cl_rc,
                            disabled: false,
                        });
                    }
                }
                LockProcessRisk::Normal => {
                    let end_lbl = i18n.tr("结束进程", "End Process");
                    draw_icon_pill_button_d2d(
                        gfx,
                        rt,
                        &IconPillButtonParams {
                            rect: end_rc,
                            radius: 7.0 * s,
                            icon: Some(VectorIconId::ActionClose),
                            label: Some(&end_lbl),
                            hovered: model.hovered == Some(LocksmithHitTarget::EndProcess(proc_info.pid)),
                            danger: true,
                            font_size_dip: 11.8,
                            icon_size_dip: 13.0 * s.min(1.2),
                            ..Default::default()
                        },
                        palette,
                        i18n,
                    );
                    if let Some(cl_rc) = clip_hit(end_rc) {
                        hits.push(LocksmithHitBox {
                            target: LocksmithHitTarget::EndProcess(proc_info.pid),
                            rect: cl_rc,
                            disabled: false,
                        });
                    }
                }
            }

            let text_left = card.left + 40.0 * s;
            let text_right =
                (card.right - 10.0 * s - end_w - 6.0 * s - loc_w - 10.0 * s).max(text_left + 80.0);
            if let Ok(name_fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                13.5,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let badge_w = match proc_info.risk {
                    LockProcessRisk::CriticalSystem => 144.0 * s,
                    LockProcessRisk::Explorer => 86.0 * s,
                    LockProcessRisk::Normal => 58.0 * s,
                };
                let title = format!("{}  (PID {})", proc_info.display_name, proc_info.pid);
                let title_rc = rtl_rect(
                    card,
                    RectF::new(
                        text_left,
                        card.top + 8.0 * s,
                        (text_right - badge_w - 8.0 * s).max(text_left + 40.0),
                        card.top + 32.0 * s,
                    ),
                    is_rtl,
                );
                let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, &title, &name_fmt, title_rc, fg);

                let badge_rc = rtl_rect(
                    card,
                    RectF::new(
                        (text_right - badge_w).max(text_left),
                        card.top + 10.0 * s,
                        text_right,
                        card.top + 30.0 * s,
                    ),
                    is_rtl,
                );
                draw_badge_pill_d2d(
                    gfx,
                    rt,
                    badge_rc,
                    5.0 * s,
                    &risk_label,
                    palette.panel_bg,
                    Some(risk_col.with_alpha(0.45)),
                    risk_col,
                    11.8,
                    i18n,
                );
            }
            if let Ok(sub_fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                Some("Cascadia Mono"),
                11.8,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let sub = if proc_info.exe_path.is_empty() {
                    proc_info.exe_name.as_str()
                } else {
                    proc_info.exe_path.as_str()
                };
                let sub_rc = rtl_rect(
                    card,
                    RectF::new(text_left, card.top + 34.0 * s, text_right, card.top + 56.0 * s),
                    is_rtl,
                );
                let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, sub, &sub_fmt, sub_rc, sec_fg);
            }
        }
        unsafe {
            rt.PopAxisAlignedClip();
        }

        // 右侧圆角滚动条指示器
        if has_scrollbar {
            let sb_w = 4.5 * s;
            let sb_x = if is_rtl {
                bounds.left + pad + 1.5 * s
            } else {
                bounds.right - pad - sb_w - 1.0 * s
            };
            let track_rc = RectF::from_xywh(sb_x, list_top, sb_w, list_viewport_h);
            fill_rounded_rect(rt, track_rc, sb_w * 0.5, palette.divider.with_alpha(0.35));

            let ratio = (list_viewport_h / total_content_h.max(1.0)).clamp(0.12, 1.0);
            let thumb_h = (list_viewport_h * ratio).max(24.0 * s);
            let travel = (list_viewport_h - thumb_h).max(0.0);
            let progress = (clamped_scroll / max_scroll_y.max(1.0)).clamp(0.0, 1.0);
            let thumb_rc = RectF::from_xywh(sb_x, list_top + travel * progress, sb_w, thumb_h);
            fill_rounded_rect(rt, thumb_rc, sb_w * 0.5, palette.secondary_text.with_alpha(0.55));
        }
    }

    // 3. 底栏动作条
    let footer_top = bounds.bottom - footer_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, footer_top),
        PointF::new(bounds.right - pad, footer_top),
        1.0,
        palette.divider,
    );

    let btn_y = footer_top + (footer_h - 32.0 * s) * 0.5;
    let btn_h = 32.0 * s;
    let mut rx = bounds.right - pad;

    let close_lbl = i18n.tr("关闭", "Close");
    let refresh_lbl = i18n.tr("刷新", "Refresh");
    let unlock_lbl = i18n.tr("一键解锁", "Unlock All");
    let explorer_lbl = i18n.tr("重启资源管理器", "Restart Explorer");
    let uac_lbl = i18n.tr("管理员提权重启 (UAC)", "Restart Elevated (UAC)");

    let mut push_footer_btn = |target: LocksmithHitTarget,
                               icon: VectorIconId,
                               lbl: String,
                               w: f32,
                               danger: bool,
                               active: bool,
                               disabled: bool| {
        let brc = rtl_rect(bounds, RectF::from_xywh(rx - w, btn_y, w, btn_h), is_rtl);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: brc,
                radius: 7.0 * s,
                icon: Some(icon),
                label: Some(&lbl),
                hovered: model.hovered.as_ref() == Some(&target),
                active,
                disabled,
                danger,
                font_size_dip: 11.8,
                icon_size_dip: 13.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(LocksmithHitBox {
            target,
            rect: brc,
            disabled,
        });
        rx -= w + gap;
    };

    push_footer_btn(
        LocksmithHitTarget::Close,
        VectorIconId::ActionClose,
        close_lbl,
        74.0 * s,
        false,
        false,
        false,
    );
    if !model.is_elevated {
        push_footer_btn(
            LocksmithHitTarget::RestartElevated,
            VectorIconId::ActionShield,
            uac_lbl,
            154.0 * s,
            false,
            true,
            false,
        );
    }
    push_footer_btn(
        LocksmithHitTarget::RestartExplorer,
        VectorIconId::ActionRefresh,
        explorer_lbl,
        122.0 * s,
        false,
        false,
        false,
    );
    let has_normal_locks = model
        .scan_result
        .processes
        .iter()
        .any(|p| p.risk == LockProcessRisk::Normal);
    push_footer_btn(
        LocksmithHitTarget::UnlockAll,
        VectorIconId::ActionAlertTriangle,
        unlock_lbl,
        98.0 * s,
        true,
        false,
        !has_normal_locks || model.scanning,
    );
    push_footer_btn(
        LocksmithHitTarget::Refresh,
        VectorIconId::ActionRefresh,
        refresh_lbl,
        78.0 * s,
        false,
        false,
        model.scanning,
    );

    let banner = if !model.status_banner.is_empty() {
        model.status_banner.clone()
    } else if model.scanning {
        i18n.tr("正在扫描占用...", "Scanning...")
    } else {
        format!(
            "{} ms · {}",
            model.scan_result.elapsed_ms,
            model.scan_result.processes.len()
        )
    };
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.0,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        let status_rc = rtl_rect(
            bounds,
            RectF::new(
                bounds.left + pad,
                footer_top,
                (rx - 6.0 * s).max(bounds.left + pad + 40.0),
                bounds.bottom,
            ),
            is_rtl,
        );
        draw_dwrite_text(rt, &banner, &fmt, status_rc, sec_fg);
    }

    (hits, max_scroll_y)
}

pub(super) unsafe extern "system" fn file_locksmith_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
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
                && let Some(path) = g.target_paths.first().cloned()
            {
                g.open_and_scan(&path);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if lparam.0 != 0 {
                let suggested = unsafe { *(lparam.0 as *const RECT) };
                if suggested.right > suggested.left
                    && suggested.bottom > suggested.top
                    && let Ok(mut g) = global_file_locksmith().lock()
                {
                    g.rect = RectI::from(suggested);
                    if g.visible {
                        let _ = g.render_window();
                    }
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut cur_id = IDC_ARROW;
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = global_file_locksmith().lock()
            {
                if g.dragging {
                    cur_id = IDC_SIZEALL;
                } else if g.hit_test(pt.x as f32, pt.y as f32).is_some() {
                    cur_id = IDC_HAND;
                } else if g.is_in_header_drag_zone(pt.x as f32, pt.y as f32) {
                    cur_id = IDC_SIZEALL;
                }
            }
            if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                unsafe {
                    let _ = SetCursor(Some(cur));
                }
            }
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
            if let Ok(mut g) = global_file_locksmith().lock() {
                if g.dragging {
                    g.dragging = false;
                    need_release = true;
                } else if let Some(pressed) = g.pressed_target.take() {
                    need_release = true;
                    let verified = g.hit_test_with_slop(x, y, 6.0);
                    if verified.as_ref() == Some(&pressed) {
                        g.execute_hit_action(pressed);
                    } else if g.visible {
                        let _ = g.render_window();
                    }
                } else {
                    let _ = g.handle_click_at(x, y);
                }
            }
            if need_release && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_file_locksmith().lock() {
                let changed = g.dragging || g.pressed_target.is_some();
                g.dragging = false;
                g.pressed_target = None;
                if changed && g.visible {
                    let _ = g.render_window();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = global_file_locksmith().lock() {
                let cap = if g.max_scroll_y > 0.0 {
                    g.max_scroll_y
                } else {
                    ((g.scan_result.processes.len() as f32) * 72.0 - 260.0).max(0.0)
                };
                g.scroll_y = (g.scroll_y - delta * 0.4).clamp(0.0, cap);
                let _ = g.render_window();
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
                if let Ok(mut g) = global_file_locksmith().lock()
                    && let Some(p) = g.target_paths.first().cloned()
                {
                    g.open_and_scan(&p);
                }
                return LRESULT(0);
            }
            LRESULT(0)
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
    use std::path::PathBuf;
    use t3k_graphics::SurfaceMaterial;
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
    fn locksmith_header_close_and_pin_remain_enabled_while_scanning() {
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
    }
}
