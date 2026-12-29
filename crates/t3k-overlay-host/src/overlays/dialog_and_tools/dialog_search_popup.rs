//! 对话框助手内嵌极速搜索浮层 (`Tools3000_DialogSearchPopup`) — DR-02 1:1 复刻实现。
//!
//! 对齐 `main:src/dialog/DialogRibbonOverlay.cpp:2245-3300`：
//! - 480x360 DIP Listary 风格独立 `WS_POPUP | WS_CLIPCHILDREN` 弹窗（`DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`），
//!   内嵌真实 Win32 `EDIT` 子控件原生支持中文 IME 拼音组合输入与 `WM_CTLCOLOREDIT` 明暗主题；
//! - 40ms 防抖定时器异步经 P1 RPC `search.query` 查询全盘索引（严守 `DEMAND_START` 契约，仅在用户主动呼出搜索时按需查询），
//!   并结合本地 Explorer/收藏夹/工作区/最近目录秒级候选合并；
//! - 完整键盘与鼠标闭环：`Up`/`Down`/`PgUp`/`PgDn`/鼠标滚轮选择结果列表、`Tab` 切换「仅文件夹 / 全部」、
//!   严格调用 `t3k_dialog::decide_inline_search_action(mode, is_dir, ctrl, shift)` 裁决 `Enter` / `Shift+Enter` / `Ctrl+Enter`；
//! - `DialogMode::SaveFile` 安全提示横幅（绝不覆写用户正在输入的文件名）；
//! - 关闭或完成跳转后立即将前景焦点归还 `target_dialog_hwnd`。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_dialog::{DialogMode, SearchActionKind, decide_inline_search_action};
use t3k_graphics::{PointF, RectF, RectI, ThemePalette, VectorIconId};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DeleteDC, DeleteObject,
    EndPaint, FF_SWISS, FW_MEDIUM, HBRUSH, HDC, HFONT, HGDIOBJ, InvalidateRect,
    OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL, ES_LEFT,
    GWLP_WNDPROC, GetClientRect, GetWindowTextLengthW, GetWindowTextW, HMENU, IDC_ARROW, IsWindow,
    KillTimer, MNC_CLOSE, MoveWindow, PostMessageW, SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT,
    WM_ERASEBKGND, WM_HELP, WM_KEYDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETFONT, WM_SYSCOMMAND, WM_TIMER, WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW,
    WS_POPUP, WS_VISIBLE,
};
use windows::core::{Interface, PCWSTR};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, ensure_class_registered, rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
    with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    clamp_popup_rect_to_work_area, draw_badge_pill_d2d, draw_dwrite_text, draw_line,
    draw_rounded_rect, fill_rounded_rect, overlay_effective_scale_for_point, overlay_text_format,
    query_monitor_work_area_for_rect, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_DIALOG_SEARCH_POPUP: &str = "Tools3000_DialogSearchPopup";

const SEARCH_EDIT_CTRL_ID: usize = 0x5101;
const EN_CHANGE_CODE: u16 = 0x0300;
const EM_SETCUEBANNER_MSG: u32 = 0x1501;
const EM_SETSEL_MSG: u32 = 0x00B1;
const TIMER_ID_SEARCH_DEBOUNCE: usize = 0x5102;
const SEARCH_DEBOUNCE_MS: u32 = 40;
const WM_DIALOG_SEARCH_RESULTS: u32 = WM_APP + 72;

const POPUP_BASE_WIDTH_DIP: f32 = 480.0;
const POPUP_BASE_HEIGHT_DIP: f32 = 360.0;
const ROW_HEIGHT_DIP: f32 = 42.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InlineSearchSource {
    ExplorerTab,
    Favorite,
    Workspace,
    AppMemory,
    Recent,
    FullDiskIndex,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineSearchEntry {
    pub path: String,
    pub display_name: String,
    pub parent_dir: String,
    pub is_dir: bool,
    pub source: InlineSearchSource,
}

/// 供 `DialogSearchPopupWindow` 构造本地候选集的数据上下文。
#[derive(Debug, Clone, Default)]
pub struct DialogSearchLocalContext {
    pub explorer_folders: Vec<String>,
    pub favorite_folders: Vec<String>,
    pub workspace_folders: Vec<String>,
    pub app_last_folder: String,
    pub recent_folders: Vec<String>,
    pub system_recent_folders: Vec<String>,
}

struct PendingRemoteSearch {
    seq: u64,
    items: Vec<InlineSearchEntry>,
    unavailable: bool,
}

static DIALOG_SEARCH_POPUP: OnceLock<Mutex<DialogSearchPopupWindow>> = OnceLock::new();
static PENDING_SEARCH_RESULTS: OnceLock<Mutex<Option<PendingRemoteSearch>>> = OnceLock::new();
static SEARCH_QUERY_SEQ: AtomicU64 = AtomicU64::new(0);
static ORIG_EDIT_WNDPROC: AtomicIsize = AtomicIsize::new(0);

pub fn global_dialog_search_popup() -> &'static Mutex<DialogSearchPopupWindow> {
    DIALOG_SEARCH_POPUP.get_or_init(|| Mutex::new(DialogSearchPopupWindow::default()))
}

fn pending_remote_slot() -> &'static Mutex<Option<PendingRemoteSearch>> {
    PENDING_SEARCH_RESULTS.get_or_init(|| Mutex::new(None))
}

fn normalize_dedup_key(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\").to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn split_name_and_parent(raw_path: &str) -> (String, String) {
    let trimmed = raw_path.trim().trim_end_matches(['\\', '/']);
    let p = Path::new(trimmed);
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string();
    let parent = p
        .parent()
        .and_then(|d| d.to_str())
        .unwrap_or("")
        .to_string();
    (name, parent)
}

/// 构建本地候选列表（Explorer / 收藏 / 工作区 / 应用记忆 / 最近目录），支持多词不区分大小写过滤。
pub fn collect_local_search_candidates(
    ctx: &DialogSearchLocalContext,
    query: &str,
) -> Vec<InlineSearchEntry> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let mut seen = std::collections::HashSet::<String>::new();
    let mut out = Vec::<InlineSearchEntry>::new();

    let mut push = |raw: &str, src: InlineSearchSource| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = normalize_dedup_key(trimmed);
        if key.is_empty() || !seen.insert(key) {
            return;
        }
        let (display_name, parent_dir) = split_name_and_parent(trimmed);
        if !tokens.is_empty() {
            let hay = format!(
                "{} {}",
                display_name.to_ascii_lowercase(),
                trimmed.to_ascii_lowercase()
            );
            if !tokens.iter().all(|t| hay.contains(t)) {
                return;
            }
        }
        out.push(InlineSearchEntry {
            path: trimmed.to_string(),
            display_name,
            parent_dir,
            is_dir: true,
            source: src,
        });
    };

    for p in &ctx.explorer_folders {
        push(p, InlineSearchSource::ExplorerTab);
    }
    for p in &ctx.favorite_folders {
        push(p, InlineSearchSource::Favorite);
    }
    for p in &ctx.workspace_folders {
        push(p, InlineSearchSource::Workspace);
    }
    if !ctx.app_last_folder.is_empty() {
        push(&ctx.app_last_folder, InlineSearchSource::AppMemory);
    }
    for p in &ctx.recent_folders {
        push(p, InlineSearchSource::Recent);
    }
    for p in &ctx.system_recent_folders {
        push(p, InlineSearchSource::Recent);
    }
    out
}

/// 根据 `decide_inline_search_action` 构造要发给 P1 的精准导航指令（RPC 方法名 + Payload）。
pub fn build_search_commit_rpc(
    target_dialog_hwnd: usize,
    mode: DialogMode,
    entry: &InlineSearchEntry,
    ctrl_pressed: bool,
    shift_pressed: bool,
) -> (&'static str, serde_json::Value) {
    let decision = decide_inline_search_action(mode, entry.is_dir, ctrl_pressed, shift_pressed);
    let target_dir = if (decision.use_parent_directory || !entry.is_dir) && !entry.parent_dir.is_empty() {
        entry.parent_dir.clone()
    } else {
        entry.path.clone()
    };

    match decision.kind {
        SearchActionKind::NavigateFolderOnly => (
            "dialog.navigateToFolder",
            json!({
                "hwnd": target_dialog_hwnd,
                "path": target_dir,
                "actionKind": "navigateFolderOnly"
            }),
        ),
        SearchActionKind::NavigateAndFillFileName => (
            "dialog.navigateToFolder",
            json!({
                "hwnd": target_dialog_hwnd,
                "path": target_dir,
                "fileName": entry.display_name,
                "fullPath": entry.path,
                "actionKind": "navigateAndFillFileName",
                "confirmOpen": false
            }),
        ),
        SearchActionKind::NavigateFillAndConfirmOpen => (
            "dialog.navigateToFolder",
            json!({
                "hwnd": target_dialog_hwnd,
                "path": target_dir,
                "fileName": entry.display_name,
                "fullPath": entry.path,
                "actionKind": "navigateFillAndConfirmOpen",
                "confirmOpen": true
            }),
        ),
    }
}

/// 独立 Listary 风格内嵌 IME 搜索浮窗状态机。
pub struct DialogSearchPopupWindow {
    pub visible: bool,
    pub hwnd_raw: usize,
    pub edit_hwnd_raw: usize,
    pub target_dialog_hwnd: usize,
    pub mode: DialogMode,
    pub rect: RectI,
    pub dpi_scale: f32,
    pub query: String,
    pub only_folders: bool,
    pub local_ctx: DialogSearchLocalContext,
    pub results: Vec<InlineSearchEntry>,
    pub selected_index: usize,
    pub hovered_index: Option<usize>,
    pub scroll_top: usize,
    pub searching_remote: bool,
    pub remote_unavailable: bool,
    suppress_next_change: bool,
    edit_bg_brush_raw: isize,
    edit_bg_color: u32,
    edit_fg_color: u32,
    edit_font_raw: isize,
    edit_font_dpi: f32,
}

impl Default for DialogSearchPopupWindow {
    fn default() -> Self {
        Self {
            visible: false,
            hwnd_raw: 0,
            edit_hwnd_raw: 0,
            target_dialog_hwnd: 0,
            mode: DialogMode::OpenFile,
            rect: RectI::from_xywh(300, 200, 480, 360),
            dpi_scale: 1.0,
            query: String::new(),
            only_folders: false,
            local_ctx: DialogSearchLocalContext::default(),
            results: Vec::new(),
            selected_index: 0,
            hovered_index: None,
            scroll_top: 0,
            searching_remote: false,
            remote_unavailable: false,
            suppress_next_change: false,
            edit_bg_brush_raw: 0,
            edit_bg_color: 0,
            edit_fg_color: 0,
            edit_font_raw: 0,
            edit_font_dpi: 0.0,
        }
    }
}

impl DialogSearchPopupWindow {
    pub fn open_for_dialog(
        &mut self,
        target_dialog_hwnd: usize,
        anchor_ribbon_rect: RectI,
        mode: DialogMode,
        local_ctx: DialogSearchLocalContext,
        initial_text: &str,
    ) {
        self.target_dialog_hwnd = target_dialog_hwnd;
        self.mode = mode;
        self.local_ctx = local_ctx;
        self.only_folders = matches!(mode, DialogMode::SaveFile | DialogMode::PickFolder);
        self.query = initial_text.trim().to_string();
        self.selected_index = 0;
        self.hovered_index = None;
        self.scroll_top = 0;
        self.searching_remote = false;
        self.remote_unavailable = false;
        SEARCH_QUERY_SEQ.fetch_add(1, Ordering::AcqRel);

        let scale = overlay_effective_scale_for_point((
            anchor_ribbon_rect.left,
            anchor_ribbon_rect.bottom,
        ));
        self.dpi_scale = scale;
        let work = query_monitor_work_area_for_rect(anchor_ribbon_rect);
        let w = (POPUP_BASE_WIDTH_DIP * scale).round() as i32;
        let h = (POPUP_BASE_HEIGHT_DIP * scale).round() as i32;
        let desired = RectI::from_xywh(
            anchor_ribbon_rect.left,
            anchor_ribbon_rect.bottom + (6.0 * scale).round() as i32,
            w,
            h,
        );
        self.rect = clamp_popup_rect_to_work_area(desired, Some(anchor_ribbon_rect), work, 8);
        self.results = collect_local_search_candidates(&self.local_ctx, &self.query);

        if self.ensure_window_created().is_err() {
            return;
        }
        self.visible = true;
        self.layout_edit_control();
        self.sync_edit_visuals();

        if self.edit_hwnd_raw != 0 {
            let edit = HWND(self.edit_hwnd_raw as *mut c_void);
            let wide = to_wide_null(&self.query);
            self.suppress_next_change = true;
            unsafe {
                let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
                let len = wide.len().saturating_sub(1);
                let _ = SendMessageW(edit, EM_SETSEL_MSG, Some(WPARAM(len)), Some(LPARAM(len as isize)));
            }
            self.suppress_next_change = false;
        }

        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if !cfg!(test) {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    self.rect.left,
                    self.rect.top,
                    self.rect.width(),
                    self.rect.height(),
                    SWP_SHOWWINDOW | SWP_NOZORDER,
                );
                super::dialog_ribbon::apply_relative_z_order(
                    hwnd,
                    self.target_dialog_hwnd,
                    self.rect,
                    SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(hwnd);
                if self.edit_hwnd_raw != 0 {
                    let _ = SetFocus(Some(HWND(self.edit_hwnd_raw as *mut c_void)));
                }
            }
        }
        self.invalidate();
        if !self.query.is_empty() {
            self.schedule_debounced_query();
        }
    }

    fn ensure_window_created(&mut self) -> Result<(), String> {
        if self.hwnd_raw != 0 && unsafe { IsWindow(Some(HWND(self.hwnd_raw as *mut c_void))).as_bool() }
        {
            return Ok(());
        }
        let hinst = ensure_class_registered(
            CLASS_DIALOG_SEARCH_POPUP,
            Some(dialog_search_popup_wnd_proc),
            IDC_ARROW,
        )?;
        let cls_w = to_wide_null(CLASS_DIALOG_SEARCH_POPUP);
        let title_w = to_wide_null("Tools3000 Dialog Quick Search");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                self.rect.left,
                self.rect.top,
                self.rect.width().max(240),
                self.rect.height().max(200),
                None,
                None,
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(DialogSearchPopup) failed: {e}"))?;

        let pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
        }

        let edit_cls = to_wide_null("EDIT");
        let empty_w = to_wide_null("");
        let edit_h = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(edit_cls.as_ptr()),
                PCWSTR(empty_w.as_ptr()),
                WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE((ES_AUTOHSCROLL | ES_LEFT) as u32),
                16,
                14,
                340,
                26,
                Some(hwnd),
                Some(HMENU(SEARCH_EDIT_CTRL_ID as *mut c_void)),
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(EDIT) failed: {e}"))?;

        let prev = unsafe {
            SetWindowLongPtrW(
                edit_h,
                GWLP_WNDPROC,
                search_edit_subclass_proc as *const () as usize as isize,
            )
        };
        if prev != 0 {
            ORIG_EDIT_WNDPROC.store(prev, Ordering::Release);
        }

        self.hwnd_raw = hwnd.0 as usize;
        self.edit_hwnd_raw = edit_h.0 as usize;
        Ok(())
    }

    fn layout_edit_control(&self) {
        if self.edit_hwnd_raw == 0 {
            return;
        }
        let s = self.dpi_scale.clamp(0.85, 3.0);
        let pad = (14.0 * s).round() as i32;
        let edit_x = pad + (28.0 * s).round() as i32;
        let edit_y = (16.0 * s).round() as i32;
        let filter_pill_w = (96.0 * s).round() as i32;
        let edit_w = (self.rect.width() - edit_x - pad - filter_pill_w - (10.0 * s).round() as i32)
            .max(120);
        let edit_h = (24.0 * s).round().max(20.0) as i32;
        unsafe {
            let _ = MoveWindow(
                HWND(self.edit_hwnd_raw as *mut c_void),
                edit_x,
                edit_y,
                edit_w,
                edit_h,
                true,
            );
        }
    }

    fn sync_edit_visuals(&mut self) {
        if self.edit_hwnd_raw == 0 {
            return;
        }
        let snap = OverlayThemeHub::global().snapshot();
        let is_dark = snap.effective_dark;
        let bg = if is_dark {
            0x0026_1D1Au32 // RGB(26, 29, 38)
        } else {
            0x00FC_FAF8u32 // RGB(248, 250, 252)
        };
        let fg = if is_dark {
            0x00FA_F6F4u32 // RGB(244, 246, 250)
        } else {
            0x0020_1814u32 // RGB(20, 24, 32)
        };
        if self.edit_bg_brush_raw == 0 || self.edit_bg_color != bg {
            if self.edit_bg_brush_raw != 0 {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.edit_bg_brush_raw as *mut c_void));
                }
            }
            let br = unsafe { CreateSolidBrush(COLORREF(bg)) };
            self.edit_bg_brush_raw = br.0 as isize;
            self.edit_bg_color = bg;
        }
        self.edit_fg_color = fg;

        let s = self.dpi_scale.clamp(0.85, 3.0);
        if self.edit_font_raw == 0 || (self.edit_font_dpi - s).abs() > 0.01 {
            if self.edit_font_raw != 0 {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.edit_font_raw as *mut c_void));
                }
            }
            let face = to_wide_null(OverlayI18n::global().preferred_font_family());
            let height_px = -(13.5 * s).round() as i32;
            let hf = unsafe {
                CreateFontW(
                    height_px,
                    0,
                    0,
                    0,
                    FW_MEDIUM.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    PCWSTR(face.as_ptr()),
                )
            };
            self.edit_font_raw = hf.0 as isize;
            self.edit_font_dpi = s;
            if !hf.is_invalid() {
                unsafe {
                    let _ = SendMessageW(
                        HWND(self.edit_hwnd_raw as *mut c_void),
                        WM_SETFONT,
                        Some(WPARAM(hf.0 as usize)),
                        Some(LPARAM(1)),
                    );
                }
            }
        }

        let i18n = OverlayI18n::global();
        let cue = if self.only_folders {
            i18n.tr("搜索文件夹，回车秒跳...", "Search folders, Enter to jump...")
        } else {
            i18n.tr(
                "搜索文件或文件夹，回车秒跳...",
                "Search files or folders, Enter to jump...",
            )
        };
        let cue_w = to_wide_null(&cue);
        unsafe {
            let _ = SendMessageW(
                HWND(self.edit_hwnd_raw as *mut c_void),
                EM_SETCUEBANNER_MSG,
                Some(WPARAM(1)),
                Some(LPARAM(cue_w.as_ptr() as isize)),
            );
        }
    }

    fn invalidate(&self) {
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = InvalidateRect(Some(HWND(self.hwnd_raw as *mut c_void)), None, false);
            }
        }
    }

    pub fn toggle_only_folders(&mut self) {
        self.only_folders = !self.only_folders;
        self.sync_edit_visuals();
        self.on_query_changed(&self.query.clone());
    }

    pub fn on_query_changed(&mut self, new_query: &str) {
        self.query = new_query.trim().to_string();
        self.selected_index = 0;
        self.scroll_top = 0;
        self.results = collect_local_search_candidates(&self.local_ctx, &self.query);
        self.remote_unavailable = false;
        if self.query.is_empty() {
            self.searching_remote = false;
            SEARCH_QUERY_SEQ.fetch_add(1, Ordering::AcqRel);
            if self.hwnd_raw != 0 {
                unsafe {
                    let _ = KillTimer(
                        Some(HWND(self.hwnd_raw as *mut c_void)),
                        TIMER_ID_SEARCH_DEBOUNCE,
                    );
                }
            }
        } else {
            self.schedule_debounced_query();
        }
        self.invalidate();
    }

    fn schedule_debounced_query(&mut self) {
        if self.hwnd_raw == 0 {
            return;
        }
        unsafe {
            let _ = SetTimer(
                Some(HWND(self.hwnd_raw as *mut c_void)),
                TIMER_ID_SEARCH_DEBOUNCE,
                SEARCH_DEBOUNCE_MS,
                None,
            );
        }
    }

    fn trigger_remote_search(&mut self) {
        let query = self.query.trim().to_string();
        if query.is_empty() || !OverlayIpcClient::global().has_pipe_session() {
            self.searching_remote = false;
            return;
        }
        let seq = SEARCH_QUERY_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
        self.searching_remote = true;
        let only_folders = self.only_folders;
        let hwnd_raw = self.hwnd_raw;

        // 严守 DEMAND_START 契约：仅在用户主动呼出内嵌搜索并键入词条时按需请求全盘索引
        let _ = std::thread::Builder::new()
            .name(format!("t3k-dlg-search-{seq}"))
            .spawn(move || {
                let rpc = OverlayIpcClient::global().call_host_rpc_sync(
                    "search",
                    "search.query",
                    json!({
                        "query": query,
                        "limit": 40,
                        "onlyFolders": only_folders,
                        "dirsOnly": only_folders,
                    }),
                    2500,
                );
                let (items, unavailable) = match rpc {
                    Ok(val) => {
                        let arr = val
                            .get("results")
                            .or_else(|| val.get("items"))
                            .and_then(|v| v.as_array());
                        let mut parsed = Vec::new();
                        if let Some(list) = arr {
                            for it in list {
                                let path = it
                                    .get("path")
                                    .or_else(|| it.get("fullPath"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim();
                                if path.is_empty() {
                                    continue;
                                }
                                let is_dir = it
                                    .get("isDir")
                                    .or_else(|| it.get("isDirectory"))
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                if only_folders && !is_dir {
                                    continue;
                                }
                                let (display_name, parent_dir) = split_name_and_parent(path);
                                parsed.push(InlineSearchEntry {
                                    path: path.to_string(),
                                    display_name,
                                    parent_dir,
                                    is_dir,
                                    source: InlineSearchSource::FullDiskIndex,
                                });
                            }
                        }
                        (parsed, false)
                    }
                    Err(_) => (Vec::new(), true),
                };
                if SEARCH_QUERY_SEQ.load(Ordering::Acquire) == seq {
                    if let Ok(mut slot) = pending_remote_slot().lock() {
                        *slot = Some(PendingRemoteSearch {
                            seq,
                            items,
                            unavailable,
                        });
                    }
                    if hwnd_raw != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut c_void)),
                                WM_DIALOG_SEARCH_RESULTS,
                                WPARAM(seq as usize),
                                LPARAM(0),
                            );
                        }
                    }
                }
            });
        self.invalidate();
    }

    fn apply_remote_results(&mut self, pending: PendingRemoteSearch) {
        if SEARCH_QUERY_SEQ.load(Ordering::Acquire) != pending.seq {
            return;
        }
        self.searching_remote = false;
        self.remote_unavailable = pending.unavailable;
        let mut merged = collect_local_search_candidates(&self.local_ctx, &self.query);
        let mut seen: std::collections::HashSet<String> = merged
            .iter()
            .map(|e| normalize_dedup_key(&e.path))
            .collect();
        for item in pending.items {
            let key = normalize_dedup_key(&item.path);
            if !key.is_empty() && seen.insert(key) {
                merged.push(item);
            }
        }
        self.results = merged;
        if self.selected_index >= self.results.len() {
            self.selected_index = 0;
        }
        self.invalidate();
    }

    fn visible_row_capacity(&self) -> usize {
        let s = self.dpi_scale.clamp(0.85, 3.0);
        let list_h = (self.rect.height() as f32 - 114.0 * s).max(ROW_HEIGHT_DIP * s);
        ((list_h / (ROW_HEIGHT_DIP * s)).floor() as usize).max(1)
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.results.is_empty() {
            self.selected_index = 0;
            self.scroll_top = 0;
            return;
        }
        let len = self.results.len() as isize;
        let next = (self.selected_index as isize + delta).clamp(0, len - 1) as usize;
        self.selected_index = next;
        let cap = self.visible_row_capacity();
        if self.selected_index < self.scroll_top {
            self.scroll_top = self.selected_index;
        } else if self.selected_index >= self.scroll_top + cap {
            self.scroll_top = self.selected_index + 1 - cap;
        }
        self.invalidate();
    }

    pub fn commit_selected(&mut self, ctrl_pressed: bool, shift_pressed: bool) -> bool {
        let Some(entry) = self.results.get(self.selected_index).cloned() else {
            return false;
        };
        let target_hwnd = self.target_dialog_hwnd;
        let mode = self.mode;
        self.close(true);

        let (method, payload) =
            build_search_commit_rpc(target_hwnd, mode, &entry, ctrl_pressed, shift_pressed);
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-dlg-search-nav".to_string())
                .spawn(move || {
                    let _ =
                        OverlayIpcClient::global().call_host_rpc_sync("dialog", method, payload, 1500);
                });
        }
        true
    }

    pub fn close(&mut self, restore_dialog_focus: bool) {
        SEARCH_QUERY_SEQ.fetch_add(1, Ordering::AcqRel);
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_SEARCH_DEBOUNCE);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        self.visible = false;
        self.searching_remote = false;
        if restore_dialog_focus && self.target_dialog_hwnd != 0 && !cfg!(test) {
            let dlg = HWND(self.target_dialog_hwnd as *mut c_void);
            if unsafe { IsWindow(Some(dlg)).as_bool() } {
                unsafe {
                    let _ = SetForegroundWindow(dlg);
                }
            }
        }
    }

    pub fn destroy_if_needed(&mut self) {
        self.close(false);
        if self.hwnd_raw != 0 {
            let h = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = DestroyWindow(h);
            }
            self.hwnd_raw = 0;
            self.edit_hwnd_raw = 0;
        }
        if self.edit_bg_brush_raw != 0 {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.edit_bg_brush_raw as *mut c_void));
            }
            self.edit_bg_brush_raw = 0;
        }
        if self.edit_font_raw != 0 {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.edit_font_raw as *mut c_void));
            }
            self.edit_font_raw = 0;
        }
    }

    fn filter_pill_rect(&self) -> RectF {
        let s = self.dpi_scale.clamp(0.85, 3.0);
        let pad = 14.0 * s;
        let w = 92.0 * s;
        let h = 24.0 * s;
        RectF::from_xywh(self.rect.width() as f32 - pad - w, 15.0 * s, w, h)
    }

    fn list_rect(&self) -> RectF {
        let s = self.dpi_scale.clamp(0.85, 3.0);
        let pad = 12.0 * s;
        let top = 54.0 * s;
        let footer_h = if self.mode == DialogMode::SaveFile {
            52.0 * s
        } else {
            34.0 * s
        };
        RectF::new(
            pad,
            top,
            (self.rect.width() as f32 - pad).max(pad + 80.0),
            (self.rect.height() as f32 - footer_h).max(top + 40.0),
        )
    }

    fn hit_test_row(&self, x: f32, y: f32) -> Option<usize> {
        let lr = self.list_rect();
        if x < lr.left || x > lr.right || y < lr.top || y > lr.bottom {
            return None;
        }
        let s = self.dpi_scale.clamp(0.85, 3.0);
        let row_h = ROW_HEIGHT_DIP * s;
        let rel = ((y - lr.top) / row_h).floor() as usize;
        let idx = self.scroll_top + rel;
        (idx < self.results.len()).then_some(idx)
    }

    fn paint_to_dc(&self, hdc: HDC, client_w: i32, client_h: i32) {
        if client_w <= 0 || client_h <= 0 {
            return;
        }
        let palette = OverlayThemeHub::global().current_palette();
        let i18n = OverlayI18n::global();
        let s = self.dpi_scale.clamp(0.85, 3.0);

        let _ = with_overlay_gfx(|gfx| {
            let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
            if mem_dc.is_invalid() {
                return;
            }
            let bmp = unsafe { CreateCompatibleBitmap(hdc, client_w, client_h) };
            if bmp.0.is_null() {
                unsafe {
                    let _ = DeleteDC(mem_dc);
                }
                return;
            }
            let old = unsafe { SelectObject(mem_dc, bmp.into()) };

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            if let Ok(dc_rt) = unsafe { gfx.d2d_factory.CreateDCRenderTarget(&props) } {
                let sub = RECT {
                    left: 0,
                    top: 0,
                    right: client_w,
                    bottom: client_h,
                };
                if unsafe { dc_rt.BindDC(mem_dc, &sub) }.is_ok() {
                    let rt: ID2D1RenderTarget = dc_rt.cast().unwrap();
                    unsafe { rt.BeginDraw() };
                    self.render_content_d2d(
                        gfx,
                        &rt,
                        RectF::from_xywh(0.0, 0.0, client_w as f32, client_h as f32),
                        &palette,
                        i18n,
                        s,
                    );
                    let _ = unsafe { rt.EndDraw(None, None) };
                    let _ = dc_rt;
                }
            }

            unsafe {
                let _ = BitBlt(hdc, 0, 0, client_w, client_h, Some(mem_dc), 0, 0, SRCCOPY);
                let _ = SelectObject(mem_dc, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
            }
        });
    }

    fn render_content_d2d(
        &self,
        gfx: &SharedGraphics,
        rt: &ID2D1RenderTarget,
        bounds: RectF,
        palette: &ThemePalette,
        i18n: &OverlayI18n,
        s: f32,
    ) {
        let is_rtl = i18n.is_rtl();
        unsafe {
            rt.Clear(Some(&color_to_d2d(palette.panel_bg.with_alpha(1.0))));
        }
        draw_rounded_rect(rt, bounds.inset(0.5, 0.5), 10.0 * s, 1.0, palette.panel_border);

        // 搜索图标 + EDIT 槽位背景
        let pad = 14.0 * s;
        let search_box = RectF::new(pad, 10.0 * s, bounds.right - pad, 44.0 * s);
        fill_rounded_rect(rt, search_box, 8.0 * s, palette.chip_bg);
        draw_rounded_rect(rt, search_box, 8.0 * s, 1.0, palette.accent_border);
        render_vector_icon_d2d(
            gfx,
            rt,
            VectorIconId::ActionSearch,
            RectF::from_xywh(pad + 8.0 * s, 20.0 * s, 15.0 * s, 15.0 * s),
            palette.accent,
            None,
        );

        // Tab 过滤胶囊（仅文件夹 / 全部）
        let fp = self.filter_pill_rect();
        let fp_lbl = if self.only_folders {
            i18n.tr("仅文件夹", "Folders")
        } else {
            i18n.tr("全部结果", "All")
        };
        draw_badge_pill_d2d(
            gfx,
            rt,
            fp,
            6.0 * s,
            &fp_lbl,
            if self.only_folders {
                palette.accent_soft_bg
            } else {
                palette.panel_bg
            },
            Some(palette.accent_border),
            palette.accent_text,
            11.8,
            i18n,
        );

        // 结果列表区
        let lr = self.list_rect();
        unsafe {
            rt.PushAxisAlignedClip(&rect_f_to_d2d(lr), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        if self.results.is_empty() {
            let empty_msg = if self.searching_remote {
                i18n.tr("正在检索全盘索引...", "Searching index...")
            } else {
                i18n.tr("无匹配目录或文件", "No matching files or folders")
            };
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                12.5,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, &empty_msg, &fmt, lr, fg);
            }
        } else {
            let row_h = ROW_HEIGHT_DIP * s;
            let cap = self.visible_row_capacity() + 1;
            let name_fmt = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                12.5,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok();
            let sub_fmt = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                11.8,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok();
            let fg_pri = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
            let fg_sec = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);

            for (offset, entry) in self.results.iter().skip(self.scroll_top).take(cap).enumerate() {
                let idx = self.scroll_top + offset;
                let y0 = lr.top + (offset as f32) * row_h;
                let row_rc = RectF::new(lr.left, y0 + 2.0, lr.right - 8.0 * s, y0 + row_h - 2.0);
                let selected = idx == self.selected_index;
                let hovered = self.hovered_index == Some(idx);
                if selected {
                    fill_rounded_rect(rt, row_rc, 7.0 * s, palette.accent_soft_bg);
                    draw_rounded_rect(rt, row_rc, 7.0 * s, 1.0, palette.accent_border);
                } else if hovered {
                    fill_rounded_rect(rt, row_rc, 7.0 * s, palette.hover_bg);
                }

                let icon_id = if entry.is_dir {
                    match entry.source {
                        InlineSearchSource::Favorite | InlineSearchSource::Workspace => {
                            VectorIconId::ActionStarFilled
                        }
                        _ => VectorIconId::ActionFolder,
                    }
                } else {
                    VectorIconId::ActionNote
                };
                let icon_rc = rtl_rect(
                    row_rc,
                    RectF::from_xywh(
                        row_rc.left + 8.0 * s,
                        row_rc.top + (row_rc.height() - 16.0 * s) * 0.5,
                        16.0 * s,
                        16.0 * s,
                    ),
                    is_rtl,
                );
                render_vector_icon_d2d(gfx, rt, icon_id, icon_rc, palette.accent, None);

                let text_l = row_rc.left + 32.0 * s;
                let text_r = row_rc.right - 8.0 * s;
                if let Some(ref nf) = name_fmt {
                    let nrc = rtl_rect(
                        row_rc,
                        RectF::new(text_l, row_rc.top + 2.0, text_r, row_rc.top + row_rc.height() * 0.52),
                        is_rtl,
                    );
                    draw_dwrite_text(rt, &entry.display_name, nf, nrc, fg_pri);
                }
                if let Some(ref sf) = sub_fmt {
                    let src = rtl_rect(
                        row_rc,
                        RectF::new(text_l, row_rc.top + row_rc.height() * 0.48, text_r, row_rc.bottom - 1.0),
                        is_rtl,
                    );
                    let sub_txt = if entry.parent_dir.is_empty() {
                        entry.path.as_str()
                    } else {
                        entry.parent_dir.as_str()
                    };
                    draw_dwrite_text(rt, sub_txt, sf, src, fg_sec);
                }
            }
        }
        unsafe {
            rt.PopAxisAlignedClip();
        }

        // 滚动条指示器
        let cap_vis = self.visible_row_capacity();
        if self.results.len() > cap_vis {
            let sb_w = 4.0 * s;
            let sb_x = lr.right - sb_w;
            fill_rounded_rect(
                rt,
                RectF::from_xywh(sb_x, lr.top, sb_w, lr.height()),
                sb_w * 0.5,
                palette.divider.with_alpha(0.35),
            );
            let ratio = (cap_vis as f32 / self.results.len() as f32).clamp(0.12, 1.0);
            let thumb_h = (lr.height() * ratio).max(20.0 * s);
            let max_top = self.results.len().saturating_sub(cap_vis).max(1) as f32;
            let prog = (self.scroll_top as f32 / max_top).clamp(0.0, 1.0);
            fill_rounded_rect(
                rt,
                RectF::from_xywh(sb_x, lr.top + (lr.height() - thumb_h) * prog, sb_w, thumb_h),
                sb_w * 0.5,
                palette.secondary_text.with_alpha(0.6),
            );
        }

        // 底部安全提示横幅（SaveFile 模式明确提示绝不覆写文件名）+ 快捷键引导
        let footer_top = lr.bottom + 4.0 * s;
        draw_line(
            rt,
            PointF::new(pad, footer_top),
            PointF::new(bounds.right - pad, footer_top),
            1.0,
            palette.divider,
        );
        let hint_text = if self.mode == DialogMode::SaveFile {
            i18n.tr(
                "保存模式安全保护：回车仅跳转目录，绝不覆写文件名 · Tab 切换范围",
                "Save mode safety: Enter jumps directory only, never overwrites filename · Tab filter",
            )
        } else {
            i18n.tr(
                "Enter 跳转 · Shift+Enter 直接打开 · Ctrl+Enter 跳父目录 · Tab 切换仅文件夹",
                "Enter jump · Shift+Enter open · Ctrl+Enter parent dir · Tab folders only",
            )
        };
        if let Ok(ffmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            11.8,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let col = if self.mode == DialogMode::SaveFile {
                palette.accent_text
            } else {
                resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette)
            };
            draw_dwrite_text(
                rt,
                &hint_text,
                &ffmt,
                RectF::new(pad, footer_top + 3.0 * s, bounds.right - pad, bounds.bottom - 4.0 * s),
                col,
            );
        }
        let _ = rect_f;
    }
}

unsafe extern "system" fn search_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wparam.0 as u16;
        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
        let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
        if vk == VK_ESCAPE.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.close(true);
            }
            return LRESULT(0);
        }
        if vk == VK_UP.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.move_selection(-1);
            }
            return LRESULT(0);
        }
        if vk == VK_DOWN.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.move_selection(1);
            }
            return LRESULT(0);
        }
        if vk == VK_PRIOR.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.move_selection(-5);
            }
            return LRESULT(0);
        }
        if vk == VK_NEXT.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.move_selection(5);
            }
            return LRESULT(0);
        }
        if vk == VK_TAB.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.toggle_only_folders();
            }
            return LRESULT(0);
        }
        if vk == VK_RETURN.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let _ = g.commit_selected(ctrl, shift);
            }
            return LRESULT(0);
        }
    }
    let orig = ORIG_EDIT_WNDPROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
            unsafe { std::mem::transmute(orig as usize) };
        unsafe { CallWindowProcW(Some(proc), hwnd, msg, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

unsafe extern "system" fn dialog_search_popup_wnd_proc(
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
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            if let Ok(g) = global_dialog_search_popup().lock()
                && g.edit_bg_brush_raw != 0
            {
                unsafe {
                    SetTextColor(hdc, COLORREF(g.edit_fg_color));
                    SetBkColor(hdc, COLORREF(g.edit_bg_color));
                    SetBkMode(hdc, TRANSPARENT);
                }
                return LRESULT(g.edit_bg_brush_raw);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u16;
            if id == SEARCH_EDIT_CTRL_ID && code == EN_CHANGE_CODE {
                let edit = HWND(lparam.0 as *mut c_void);
                let text = read_edit_text_utf8(edit);
                if let Ok(mut g) = global_dialog_search_popup().lock()
                    && !g.suppress_next_change
                {
                    g.on_query_changed(&text);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_SEARCH_DEBOUNCE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_SEARCH_DEBOUNCE);
            }
            if let Ok(mut g) = global_dialog_search_popup().lock()
                && g.visible
            {
                g.trigger_remote_search();
            }
            LRESULT(0)
        }
        WM_DIALOG_SEARCH_RESULTS => {
            let pending = pending_remote_slot()
                .lock()
                .ok()
                .and_then(|mut s| s.take());
            if let Some(p) = pending
                && let Ok(mut g) = global_dialog_search_popup().lock()
                && g.visible
            {
                g.apply_remote_results(p);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            if let Ok(g) = global_dialog_search_popup().lock() {
                g.paint_to_dc(hdc, rc.right - rc.left, rc.bottom - rc.top);
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let hit = g.hit_test_row(x, y);
                if hit != g.hovered_index {
                    g.hovered_index = hit;
                    g.invalidate();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let fp = g.filter_pill_rect();
                if x >= fp.left && x <= fp.right && y >= fp.top && y <= fp.bottom {
                    g.toggle_only_folders();
                } else if let Some(idx) = g.hit_test_row(x, y) {
                    g.selected_index = idx;
                    let _ = g.commit_selected(ctrl, shift);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let step = if delta > 0.0 { -1isize } else { 1isize };
                g.move_selection(step);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE
                && let Ok(mut g) = global_dialog_search_popup().lock()
                && g.visible
            {
                g.close(false);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.close(true);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn read_edit_text_utf8(edit_hwnd: HWND) -> String {
    if edit_hwnd.0.is_null() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(edit_hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = unsafe { GetWindowTextW(edit_hwnd, &mut buf) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

#[allow(dead_code)]
fn _keep_imports_used(_: POINT, _: HBRUSH, _: HFONT) {
    let _ = SWP_NOACTIVATE;
    let _ = SWP_NOMOVE;
    let _ = SWP_NOSIZE;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_search_save_mode_never_overwrites_filename_and_respects_modifiers() {
        let file_entry = InlineSearchEntry {
            path: r"D:\Projects\Specs\report.docx".to_string(),
            display_name: "report.docx".to_string(),
            parent_dir: r"D:\Projects\Specs".to_string(),
            is_dir: false,
            source: InlineSearchSource::FullDiskIndex,
        };

        // SaveFile 模式下选中文件：严禁覆写文件名，仅跳转父目录
        let (_, save_payload) =
            build_search_commit_rpc(101, DialogMode::SaveFile, &file_entry, false, false);
        assert_eq!(save_payload["path"], r"D:\Projects\Specs");
        assert_eq!(save_payload["actionKind"], "navigateFolderOnly");

        // OpenFile + Enter：跳转父目录并填入文件名
        let (_, open_payload) =
            build_search_commit_rpc(101, DialogMode::OpenFile, &file_entry, false, false);
        assert_eq!(open_payload["actionKind"], "navigateAndFillFileName");
        assert_eq!(open_payload["fileName"], "report.docx");

        // OpenFile + Shift+Enter：直接确认打开
        let (_, shift_payload) =
            build_search_commit_rpc(101, DialogMode::OpenFile, &file_entry, false, true);
        assert_eq!(shift_payload["actionKind"], "navigateFillAndConfirmOpen");
        assert_eq!(shift_payload["confirmOpen"], true);

        // OpenFile + Ctrl+Enter：仅跳转父目录
        let (_, ctrl_payload) =
            build_search_commit_rpc(101, DialogMode::OpenFile, &file_entry, true, false);
        assert_eq!(ctrl_payload["actionKind"], "navigateFolderOnly");
    }

    #[test]
    fn inline_search_collects_deduped_local_candidates_and_filters_tokens() {
        let ctx = DialogSearchLocalContext {
            explorer_folders: vec![r"D:\Workspace\Tools3000".to_string()],
            favorite_folders: vec![
                r"D:\Workspace\Tools3000\".to_string(),
                r"E:\Design\Icons".to_string(),
            ],
            workspace_folders: vec![r"C:\Repos\RustApp".to_string()],
            app_last_folder: r"D:\Exports".to_string(),
            recent_folders: vec![r"C:\Temp".to_string()],
            system_recent_folders: vec![r"D:\Archive\2026".to_string()],
        };
        let all = collect_local_search_candidates(&ctx, "");
        assert_eq!(all.len(), 6); // Tools3000 去重
        let filtered = collect_local_search_candidates(&ctx, "design icons");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].display_name, "Icons");
    }
}
