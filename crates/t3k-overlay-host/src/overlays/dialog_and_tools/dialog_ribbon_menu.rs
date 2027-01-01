//! 对话框丝带原生二级菜单（无锁 `TrackPopupMenuEx`）、暗色菜单/Tooltip 主题与 1:1 矢量图标子模块。
//!
//! 严格对齐 `main:src/dialog/DialogRibbonOverlay.cpp`：
//! - **彻底根治 `[P0-DR-1 / P0-SYS-1]` 自死锁**：`run_native_popup_menu_unlocked` 仅消费纯只读快照，
//!   在调用方释放 `global_dialog_ribbon()` MutexGuard 后同步运行 `TrackPopupMenuEx`，
//!   模态消息循环重入 `WM_SETCURSOR`/`WM_MOUSEMOVE` 绝不阻塞。
//! - **原生暗色菜单与 Tooltip 主题**：动态解析 `uxtheme.dll` 序号 135 (`SetPreferredAppMode`)、
//!   136 (`FlushMenuThemes`) 与 `SetWindowTheme`，零新增静态导入表依赖。
//! - **High-DPI 字号与纯 D2D 矢量图标**：统一提供 `ribbon_dpi_font_px` 与时钟/书签/折角文件/下拉箭头图元，
//!   供 `dialog_ribbon.rs` 与 `dialog_search_popup.rs` 单源复用。

use std::ffi::c_void;
use std::sync::OnceLock;

use t3k_graphics::{ColorF, PointF, RectF, Vector2Ext};
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, IsWindow, MF_CHECKED, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SetForegroundWindow, TPM_LAYOUTRTL, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_TOPALIGN, TrackPopupMenuEx,
};
use windows::core::{HRESULT, PCSTR, PCWSTR};

use crate::native_win::to_wide_null;
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{create_solid_brush, draw_line, overlay_scaled_font_px};

/// 96-DPI 渲染目标专用 High-DPI 字号缩放（同步尊重 `dpi_scale` 与系统 `TextScaleFactor`，下限 `11.8px`）。
#[inline]
pub(crate) fn ribbon_dpi_font_px(base_dip: f32, dpi_scale: f32) -> f32 {
    let s = if dpi_scale.is_finite() {
        dpi_scale.clamp(0.75, 4.0)
    } else {
        1.0
    };
    (overlay_scaled_font_px(base_dip) * s).max(11.8)
}

fn normalize_path_key(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\").to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn escape_win32_menu_text(raw: &str) -> String {
    raw.replace('&', "&&")
}

fn folder_leaf_name(raw_path: &str) -> String {
    let trimmed = raw_path.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return raw_path.trim().to_string();
    }
    std::path::Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| trimmed.to_string())
}

// ── 1. uxtheme.dll 动态解析：暗色原生弹出菜单 & DarkMode_Explorer Tooltip ─────────

type FnSetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
type FnFlushMenuThemes = unsafe extern "system" fn();
type FnSetWindowTheme = unsafe extern "system" fn(HWND, PCWSTR, PCWSTR) -> HRESULT;

struct UxThemeProcs {
    set_preferred_app_mode: Option<FnSetPreferredAppMode>,
    flush_menu_themes: Option<FnFlushMenuThemes>,
    set_window_theme: Option<FnSetWindowTheme>,
}

static UXTHEME_PROCS: OnceLock<UxThemeProcs> = OnceLock::new();

fn resolve_uxtheme_procs() -> &'static UxThemeProcs {
    UXTHEME_PROCS.get_or_init(|| unsafe {
        let dll_w = to_wide_null("uxtheme.dll");
        let hmod: Option<HMODULE> = LoadLibraryExW(
            PCWSTR(dll_w.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()
        .or_else(|| GetModuleHandleW(PCWSTR(dll_w.as_ptr())).ok());

        let Some(h) = hmod else {
            return UxThemeProcs {
                set_preferred_app_mode: None,
                flush_menu_themes: None,
                set_window_theme: None,
            };
        };

        let set_preferred_app_mode = GetProcAddress(h, PCSTR(135usize as *const u8))
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, FnSetPreferredAppMode>(f));
        let flush_menu_themes = GetProcAddress(h, PCSTR(136usize as *const u8))
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, FnFlushMenuThemes>(f));
        let set_window_theme = GetProcAddress(h, PCSTR(c"SetWindowTheme".as_ptr().cast::<u8>()))
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, FnSetWindowTheme>(f));

        UxThemeProcs {
            set_preferred_app_mode,
            flush_menu_themes,
            set_window_theme,
        }
    })
}

/// 弹出 Win32 原生菜单前应用深/浅色主题（1:1 对齐 `main:WinUtils::applyNativeMenuTheme`）。
pub(crate) fn apply_native_menu_theme(is_dark: bool) {
    if cfg!(test) {
        return;
    }
    let procs = resolve_uxtheme_procs();
    // PreferredAppMode: ForceDark = 2, ForceLight = 3
    let mode = if is_dark { 2 } else { 3 };
    unsafe {
        if let Some(f) = procs.set_preferred_app_mode {
            let _ = f(mode);
        }
        if let Some(f) = procs.flush_menu_themes {
            f();
        }
    }
}

/// 为原生 `TOOLTIPS_CLASSW` 窗口同步 `DarkMode_Explorer` / `Explorer` 视觉主题。
#[allow(dead_code)]
pub(crate) fn apply_tooltip_window_theme(tooltip_hwnd: HWND, is_dark: bool) {
    if tooltip_hwnd.0.is_null() || cfg!(test) {
        return;
    }
    let procs = resolve_uxtheme_procs();
    if let Some(f) = procs.set_window_theme {
        let theme_w = to_wide_null(if is_dark {
            "DarkMode_Explorer"
        } else {
            "Explorer"
        });
        unsafe {
            let _ = f(tooltip_hwnd, PCWSTR(theme_w.as_ptr()), PCWSTR::null());
        }
    }
}

// ── 2. 1:1 对齐 main 的纯 Direct2D 矢量小图标 ────────────────────────────────────

/// 绘制纯矢量时钟图标（1:1 对齐 `main:DialogRibbonOverlay::drawClockIcon`）。
pub(crate) fn draw_clock_icon_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    color: ColorF,
    stroke_w: f32,
) {
    let size = rect.width().min(rect.height()).max(4.0);
    let cx = rect.left + rect.width() * 0.5;
    let cy = rect.top + rect.height() * 0.5;
    let r = size * 0.46;
    if let Some(brush) = create_solid_brush(rt, color) {
        let ell = D2D1_ELLIPSE {
            point: PointF::new(cx, cy).to_vector2(),
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            rt.DrawEllipse(&ell, &brush, stroke_w, None);
        }
    }
    draw_line(
        rt,
        PointF::new(cx, cy),
        PointF::new(cx, cy - r * 0.58),
        stroke_w,
        color,
    );
    draw_line(
        rt,
        PointF::new(cx, cy),
        PointF::new(cx + r * 0.46, cy),
        stroke_w,
        color,
    );
}

/// 绘制纯矢量书签图标（1:1 对齐 `main:DialogRibbonOverlay::drawBookmarkIcon`）。
pub(crate) fn draw_bookmark_icon_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    color: ColorF,
    stroke_w: f32,
) {
    let size = rect.width().min(rect.height()).max(4.0);
    let w = size * 0.74;
    let h = size;
    let left = rect.left + (rect.width() - w) * 0.5;
    let right = left + w;
    let top = rect.top + (rect.height() - h) * 0.5;
    let bottom = top + h;
    let notch_y = bottom - h * 0.28;
    let mid_x = left + w * 0.5;

    let tl = PointF::new(left, top);
    let tr = PointF::new(right, top);
    let br = PointF::new(right, bottom);
    let notch = PointF::new(mid_x, notch_y);
    let bl = PointF::new(left, bottom);
    draw_line(rt, tl, tr, stroke_w, color);
    draw_line(rt, tr, br, stroke_w, color);
    draw_line(rt, br, notch, stroke_w, color);
    draw_line(rt, notch, bl, stroke_w, color);
    draw_line(rt, bl, tl, stroke_w, color);
}

/// 绘制纯矢量折角文件图标（1:1 对齐 `main:DialogRibbonOverlay::drawFileIcon`）。
pub(crate) fn draw_file_icon_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    color: ColorF,
    stroke_w: f32,
) {
    let size = rect.width().min(rect.height()).max(4.0);
    let w = size * 0.78;
    let left = rect.left + (rect.width() - w) * 0.5;
    let right = left + w;
    let top = rect.top + (rect.height() - size) * 0.5;
    let bottom = top + size;
    let fold = size * 0.28;

    let p_tl = PointF::new(left, top);
    let p_fold_top = PointF::new(right - fold, top);
    let p_fold_right = PointF::new(right, top + fold);
    let p_fold_corner = PointF::new(right - fold, top + fold);
    let p_br = PointF::new(right, bottom);
    let p_bl = PointF::new(left, bottom);

    draw_line(rt, p_tl, p_fold_top, stroke_w, color);
    draw_line(rt, p_fold_top, p_fold_right, stroke_w, color);
    draw_line(rt, p_fold_right, p_br, stroke_w, color);
    draw_line(rt, p_br, p_bl, stroke_w, color);
    draw_line(rt, p_bl, p_tl, stroke_w, color);
    draw_line(rt, p_fold_top, p_fold_corner, stroke_w, color);
    draw_line(rt, p_fold_corner, p_fold_right, stroke_w, color);
}

/// 绘制小号下拉指示箭头（1:1 对齐 `main:DialogRibbonOverlay::drawChevron`）。
pub(crate) fn draw_small_down_chevron_d2d(
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    half_w: f32,
    stroke_w: f32,
    color: ColorF,
) {
    let p1 = PointF::new(cx - half_w, cy - half_w * 0.45);
    let p2 = PointF::new(cx, cy + half_w * 0.55);
    let p3 = PointF::new(cx + half_w, cy - half_w * 0.45);
    draw_line(rt, p1, p2, stroke_w, color);
    draw_line(rt, p2, p3, stroke_w, color);
}

// ── 3. 无锁两阶段原生下拉菜单数据结构与执行器 ──────────────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct RecentMenuSnapshot {
    pub hwnd_raw: usize,
    pub target_dialog_hwnd: usize,
    pub process_name: String,
    pub app_last_folder: String,
    pub recent_mru: Vec<String>,
    pub sys_recent: Vec<String>,
    pub anchor_rect: RectF,
    pub ribbon_width: f32,
    pub ribbon_height: f32,
    pub dpi_scale: f32,
    pub ribbon_position: String,
    pub is_dark: bool,
    pub is_rtl: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct WorkspaceMenuSnapshot {
    pub hwnd_raw: usize,
    pub target_dialog_hwnd: usize,
    pub process_name: String,
    pub current_folder: String,
    pub fixed_workspace: String,
    pub is_current_starred: bool,
    pub favorites: Vec<String>,
    pub workspaces: Vec<String>,
    pub anchor_rect: RectF,
    pub ribbon_width: f32,
    pub ribbon_height: f32,
    pub dpi_scale: f32,
    pub ribbon_position: String,
    pub is_dark: bool,
    pub is_rtl: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum PendingNativeMenu {
    Recent(RecentMenuSnapshot),
    Workspace(WorkspaceMenuSnapshot),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NativeMenuOutcome {
    Cancelled,
    NavigateFolder {
        target_dialog_hwnd: usize,
        path: String,
    },
    ToggleFavoriteCurrent {
        target_dialog_hwnd: usize,
        path: String,
        remove: bool,
    },
    PinAppWorkspace {
        target_dialog_hwnd: usize,
        process_name: String,
        path: String,
    },
}

/// 纯函数：依据丝带停靠位与 RTL 阅读方向计算原生弹出菜单对齐边、本地锚点 X 与 `TrackPopupMenuEx` 标志位。
pub(crate) fn compute_popup_menu_align(
    ribbon_position: &str,
    anchor_rect: RectF,
    ribbon_width: f32,
    is_rtl: bool,
) -> (bool, i32, u32) {
    let is_center = ribbon_position.to_ascii_lowercase().contains("center");
    let mut right_align = (!is_center) || (anchor_rect.right > ribbon_width * 0.55);
    if is_rtl {
        right_align = !right_align;
    }
    let local_anchor_x = if right_align {
        anchor_rect.right.round() as i32
    } else {
        anchor_rect.left.round() as i32
    };
    let align_flag = if right_align {
        TPM_RIGHTALIGN
    } else {
        TPM_LEFTALIGN
    };
    let mut flags = (align_flag | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY).0;
    if is_rtl {
        flags |= TPM_LAYOUTRTL.0;
    }
    (right_align, local_anchor_x, flags)
}

fn restore_dialog_focus(target_dialog_hwnd: usize) {
    if target_dialog_hwnd != 0 && !cfg!(test) {
        let dlg = HWND(target_dialog_hwnd as *mut c_void);
        if unsafe { IsWindow(Some(dlg)).as_bool() } {
            unsafe {
                let _ = SetForegroundWindow(dlg);
            }
        }
    }
}

/// 完全无锁运行原生 `TrackPopupMenuEx`（必须在释放 `global_dialog_ribbon()` MutexGuard 后调用！）。
pub(crate) fn run_native_popup_menu_unlocked(pending: PendingNativeMenu) -> NativeMenuOutcome {
    match pending {
        PendingNativeMenu::Recent(snap) => run_recent_menu_unlocked(snap),
        PendingNativeMenu::Workspace(snap) => run_workspace_menu_unlocked(snap),
    }
}

fn run_recent_menu_unlocked(snap: RecentMenuSnapshot) -> NativeMenuOutcome {
    if snap.hwnd_raw == 0 || cfg!(test) {
        return NativeMenuOutcome::Cancelled;
    }
    let hwnd = HWND(snap.hwnd_raw as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return NativeMenuOutcome::Cancelled;
    }

    apply_native_menu_theme(snap.is_dark);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return NativeMenuOutcome::Cancelled;
    };

    let i18n = OverlayI18n::global();
    const BASE_CMD: usize = 2000;
    let mut cmd_paths: Vec<String> = Vec::new();

    let append_header = |text: &str| {
        let w = to_wide_null(&escape_win32_menu_text(text));
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED | MF_DISABLED,
                0,
                PCWSTR(w.as_ptr()),
            );
        }
    };
    let mut append_path = |path: &str, suffix_app: Option<&str>| {
        let id = BASE_CMD + cmd_paths.len();
        let mut display = format!("{}  [{}]", folder_leaf_name(path), path);
        if let Some(app) = suffix_app
            && !app.is_empty()
        {
            display.push('\t');
            display.push_str(app);
        }
        let w = to_wide_null(&escape_win32_menu_text(&display));
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(w.as_ptr()));
        }
        cmd_paths.push(path.to_string());
    };

    // 第 1 段：当前应用上次打开/保存位置（若存在）
    let app_last_trimmed = snap.app_last_folder.trim();
    let app_last_key = normalize_path_key(app_last_trimmed);
    let mut has_first_section = false;
    if !app_last_trimmed.is_empty() {
        let hdr = if !snap.process_name.is_empty() {
            i18n.tr_fmt(
                "{0} 上次使用的位置",
                "Last used in {0}",
                &[&snap.process_name],
            )
        } else {
            i18n.tr("当前应用上次使用的位置", "Last used in current app")
        };
        append_header(&hdr);
        append_path(app_last_trimmed, None);
        has_first_section = true;
    }

    // 第 2 段：Tools3000 MRU 记录 + Windows 系统最近访问位置
    let other_mru: Vec<&String> = snap
        .recent_mru
        .iter()
        .filter(|p| normalize_path_key(p) != app_last_key)
        .collect();
    if !other_mru.is_empty() {
        if has_first_section {
            unsafe {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
        append_header(&i18n.tr("最近使用的文件夹", "Recent folders"));
        for p in other_mru {
            append_path(p, None);
        }
        has_first_section = true;
    }

    if !snap.sys_recent.is_empty() {
        if has_first_section {
            unsafe {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
        append_header(&i18n.tr("Windows 系统最近访问位置", "Windows recent locations"));
        for p in &snap.sys_recent {
            append_path(p, None);
        }
    }

    if cmd_paths.is_empty() {
        append_header(&i18n.tr("暂无最近使用的文件夹", "No recent folders yet"));
    }

    let (_, anchor_x, flags) = compute_popup_menu_align(
        &snap.ribbon_position,
        snap.anchor_rect,
        snap.ribbon_width,
        snap.is_rtl,
    );
    let mut pt = POINT {
        x: anchor_x,
        y: (snap.ribbon_height + 4.0 * snap.dpi_scale.clamp(0.75, 4.0)).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let chosen = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
    }
    restore_dialog_focus(snap.target_dialog_hwnd);

    let cmd_id = chosen.0 as usize;
    if cmd_id >= BASE_CMD && (cmd_id - BASE_CMD) < cmd_paths.len() {
        let path = cmd_paths[cmd_id - BASE_CMD].clone();
        return NativeMenuOutcome::NavigateFolder {
            target_dialog_hwnd: snap.target_dialog_hwnd,
            path,
        };
    }
    NativeMenuOutcome::Cancelled
}

fn run_workspace_menu_unlocked(snap: WorkspaceMenuSnapshot) -> NativeMenuOutcome {
    if snap.hwnd_raw == 0 || cfg!(test) {
        return NativeMenuOutcome::Cancelled;
    }
    let hwnd = HWND(snap.hwnd_raw as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return NativeMenuOutcome::Cancelled;
    }

    apply_native_menu_theme(snap.is_dark);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return NativeMenuOutcome::Cancelled;
    };

    let i18n = OverlayI18n::global();
    const CMD_TOGGLE_CURRENT_FAV: usize = 3001;
    const CMD_FIX_APP_WORKSPACE: usize = 3002;
    const CMD_PATH_BASE: usize = 3100;

    let cur_trimmed = snap.current_folder.trim().to_string();
    let can_operate_on_dialog = snap.target_dialog_hwnd != 0
        && unsafe { IsWindow(Some(HWND(snap.target_dialog_hwnd as *mut c_void))).as_bool() };

    // 对齐 main:2131-2146：即便 current_folder 尚未就绪为空，只要目标对话框有效仍保留操作项
    if can_operate_on_dialog || !cur_trimmed.is_empty() {
        let suffix = if cur_trimmed.is_empty() {
            String::new()
        } else {
            format!(" ({cur_trimmed})")
        };
        let add_lbl = if !cur_trimmed.is_empty() && snap.is_current_starred {
            i18n.tr_fmt(
                "[-] 从常用工作区移除当前目录{0}",
                "[-] Remove Current Folder from Workspaces{0}",
                &[&suffix],
            )
        } else {
            i18n.tr_fmt(
                "[+] 将当前目录加入常用工作区{0}",
                "[+] Add Current Folder to Workspaces{0}",
                &[&suffix],
            )
        };
        let w_add = to_wide_null(&escape_win32_menu_text(&add_lbl));
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_TOGGLE_CURRENT_FAV,
                PCWSTR(w_add.as_ptr()),
            );
        }

        let is_fixed = !cur_trimmed.is_empty()
            && !snap.fixed_workspace.is_empty()
            && normalize_path_key(&snap.fixed_workspace) == normalize_path_key(&cur_trimmed);
        let fix_lbl = if !snap.process_name.is_empty() {
            i18n.tr_fmt(
                "[*] 为当前软件 ({0}) 固定此目录",
                "[*] Pin Folder for Current App ({0})",
                &[&snap.process_name],
            )
        } else {
            i18n.tr(
                "[*] 为当前软件固定此目录",
                "[*] Pin Folder for Current App",
            )
        };
        let w_fix = to_wide_null(&escape_win32_menu_text(&fix_lbl));
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | if is_fixed { MF_CHECKED } else { MF_UNCHECKED },
                CMD_FIX_APP_WORKSPACE,
                PCWSTR(w_fix.as_ptr()),
            );
        }
        if !snap.favorites.is_empty() || !snap.workspaces.is_empty() {
            unsafe {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
    }

    let mut cmd_paths: Vec<String> = Vec::new();
    let mut append_path = |path: &str| {
        let id = CMD_PATH_BASE + cmd_paths.len();
        let display = format!("{}  [{}]", folder_leaf_name(path), path);
        let w = to_wide_null(&escape_win32_menu_text(&display));
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(w.as_ptr()));
        }
        cmd_paths.push(path.to_string());
    };

    for p in &snap.favorites {
        append_path(p);
    }
    if !snap.workspaces.is_empty() {
        if !snap.favorites.is_empty() {
            unsafe {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
        let hdr_w = to_wide_null(&escape_win32_menu_text(
            &i18n.tr("项目工作区目录", "Workspace directories"),
        ));
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED | MF_DISABLED,
                0,
                PCWSTR(hdr_w.as_ptr()),
            );
        }
        for p in &snap.workspaces {
            append_path(p);
        }
    }

    if cmd_paths.is_empty() && !can_operate_on_dialog && cur_trimmed.is_empty() {
        let empty_w = to_wide_null(&i18n.tr("暂无常用工作区", "No workspaces yet"));
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED | MF_DISABLED,
                0,
                PCWSTR(empty_w.as_ptr()),
            );
        }
    }

    let (_, anchor_x, flags) = compute_popup_menu_align(
        &snap.ribbon_position,
        snap.anchor_rect,
        snap.ribbon_width,
        snap.is_rtl,
    );
    let mut pt = POINT {
        x: anchor_x,
        y: (snap.ribbon_height + 4.0 * snap.dpi_scale.clamp(0.75, 4.0)).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let chosen = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
    }
    restore_dialog_focus(snap.target_dialog_hwnd);

    let cmd_id = chosen.0 as usize;
    if cmd_id == CMD_TOGGLE_CURRENT_FAV {
        return NativeMenuOutcome::ToggleFavoriteCurrent {
            target_dialog_hwnd: snap.target_dialog_hwnd,
            path: cur_trimmed,
            remove: !snap.current_folder.trim().is_empty() && snap.is_current_starred,
        };
    }
    if cmd_id == CMD_FIX_APP_WORKSPACE {
        return NativeMenuOutcome::PinAppWorkspace {
            target_dialog_hwnd: snap.target_dialog_hwnd,
            process_name: snap.process_name,
            path: cur_trimmed,
        };
    }
    if cmd_id >= CMD_PATH_BASE && (cmd_id - CMD_PATH_BASE) < cmd_paths.len() {
        let path = cmd_paths[cmd_id - CMD_PATH_BASE].clone();
        return NativeMenuOutcome::NavigateFolder {
            target_dialog_hwnd: snap.target_dialog_hwnd,
            path,
        };
    }
    NativeMenuOutcome::Cancelled
}
