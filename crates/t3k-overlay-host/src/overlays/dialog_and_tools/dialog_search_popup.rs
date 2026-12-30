//! 对话框助手内嵌极速搜索浮层 (`Tools3000_DialogSearchPopup`) — DR-02 1:1 复刻实现。
//!
//! 严格对齐 `main:src/dialog/DialogRibbonOverlay.cpp:2245-3315` 并全量闭环 `P0-SYS-2 / P0-DR-3~4 / P1-DR-1`：
//! - **自适应高度 & Win10/11 通用圆角降级**：宽度随目标对话框在 `420~560 DIP` 钳位、高度随结果行数
//!   (`1..=6` 行) 实时自适应收缩，走 `apply_overlay_rounded_corners` 兼顾 Win11 DWM 圆角与 Win10 RGN 降级；
//! - **High-DPI 全链路字号 (`[P0-SYS-2]`)**：96-DPI D2D 目标下 DWrite 标题/路径/标签/空态/底栏与 `EDIT` 控件
//!   统一经 `ribbon_dpi_font_px(base, s)` 按 `dpi_scale * text_scale_factor` 缩放，彻底消除高分屏蚂蚁字；
//! - **`WM_CTLCOLOREDIT` 零色块融合**：从当前 5 档材质 `ThemePalette` 将 `chip_bg` 合成至不透明 `panel_bg`，
//!   与 D2D 输入框底色逐像素一致，绝无硬编码色块贴片；
//! - **零蜂鸣音 & 完整微交互 (`[P0-DR-4 / P1-DR-1]`)**：子类化 `EDIT` 吞掉 `Enter`/`Esc`/`Tab` `WM_CHAR`；
//!   关闭/失焦单向无锁通知丝带复位 `search_open = false` 并重绘；补 `WM_SETCURSOR` 手型光标、`WM_MOUSELEAVE`
//!   清悬停、`WM_LBUTTONDOWN` 捕获按下态 + `WM_LBUTTONUP` 容差确认；方向键取模循环、滚轮纯滚动；
//! - **列表 1:1 视觉与服务预热重试**：选中左 3px 强调竖条、右侧 `68x18` 来源标签胶囊、Recent 时钟图标、
//!   收藏书签图标、文件折角图标（次级灰而非强调色）、`service_starting` 450ms 自动预热重试与 `remote_unavailable` 底栏提示。

#[path = "dialog_search_popup_render.rs"]
mod dialog_search_popup_render;

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_dialog::{DialogMode, SearchActionKind, decide_inline_search_action};
use t3k_graphics::{ColorF, RectF, RectI, ThemePalette};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DeleteObject, EndPaint, FF_SWISS, FW_MEDIUM, HBRUSH, HDC,
    HFONT, HGDIOBJ, InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, ScreenToClient, SetBkColor,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL, ES_LEFT,
    GWLP_WNDPROC, GetClientRect, GetCursorPos, GetWindowTextLengthW, GetWindowTextW, HMENU,
    IDC_ARROW, IDC_HAND, IsWindow, KillTimer, LoadCursorW, MNC_CLOSE, MoveWindow, PostMessageW,
    SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT,
    WM_ERASEBKGND, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SYSCOMMAND, WM_TIMER, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::PCWSTR;

use super::dialog_ribbon::dialog_ribbon_menu::ribbon_dpi_font_px;
use super::global_dialog_ribbon;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{ensure_class_registered, to_wide_null};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    clamp_popup_rect_to_work_area, overlay_effective_scale_for_point,
    query_monitor_work_area_for_rect, resolve_wcag_accessible_fg,
};
use crate::theme_sync::{OverlayThemeHub, apply_overlay_rounded_corners};

pub const CLASS_DIALOG_SEARCH_POPUP: &str = "Tools3000_DialogSearchPopup";

const SEARCH_EDIT_CTRL_ID: usize = 0x5101;
const EN_CHANGE_CODE: u16 = 0x0300;
const EM_SETCUEBANNER_MSG: u32 = 0x1501;
const EM_SETSEL_MSG: u32 = 0x00B1;
const TIMER_ID_SEARCH_DEBOUNCE: usize = 0x5102;
const TIMER_ID_WARMUP_RETRY: usize = 0x5103;
const SEARCH_DEBOUNCE_MS: u32 = 40;
const WARMUP_RETRY_DELAY_MS: u32 = 450;
const MAX_WARMUP_RETRIES: u8 = 2;
const WM_DIALOG_SEARCH_RESULTS: u32 = WM_APP + 72;

const POPUP_MIN_WIDTH_DIP: f32 = 420.0;
const POPUP_DEFAULT_WIDTH_DIP: f32 = 480.0;
const POPUP_MAX_WIDTH_DIP: f32 = 560.0;
const HEADER_HEIGHT_DIP: f32 = 44.0;
const ROW_HEIGHT_DIP: f32 = 44.0;
const FOOTER_HEIGHT_DIP: f32 = 28.0;
const MAX_VISIBLE_SEARCH_ROWS: usize = 6;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchPopupHit {
    FilterPill,
    Row(usize),
}

struct PendingRemoteSearch {
    seq: u64,
    items: Vec<InlineSearchEntry>,
    starting: bool,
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

/// 释放 `global_dialog_search_popup()` 锁之后调用，单向通知丝带复位 `search_open = false` 并重绘。
fn notify_ribbon_search_closed() {
    if let Ok(mut ribbon) = global_dialog_ribbon().lock() {
        ribbon.on_search_popup_closed();
    }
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

/// 将半透明前景 (`fg`) 合成到不透明背景 (`bg`) 上，供 GDI `WM_CTLCOLOREDIT` 与 D2D 输入框底色逐像素一致。
fn composite_opaque_color(fg: ColorF, bg: ColorF) -> ColorF {
    let a = fg.a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    ColorF::rgba(
        (fg.r * a + bg.r * inv).clamp(0.0, 1.0),
        (fg.g * a + bg.g * inv).clamp(0.0, 1.0),
        (fg.b * a + bg.b * inv).clamp(0.0, 1.0),
        1.0,
    )
}

fn color_to_colorref_u32(c: ColorF) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    r | (g << 8) | (b << 16)
}

/// 纯函数：依据结果条数与 DPI 计算自适应弹窗像素高度（1:1 对齐 `main:2504-2540`）。
pub fn compute_adaptive_search_popup_height_px(result_count: usize, dpi_scale: f32) -> i32 {
    let s = dpi_scale.clamp(0.75, 4.0);
    let visible_rows = if result_count == 0 {
        1
    } else {
        result_count.min(MAX_VISIBLE_SEARCH_ROWS)
    };
    let h = (HEADER_HEIGHT_DIP + (visible_rows as f32) * ROW_HEIGHT_DIP + FOOTER_HEIGHT_DIP + 8.0)
        * s;
    h.round().max(116.0) as i32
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

fn dialog_mode_wire_str(mode: DialogMode) -> &'static str {
    match mode {
        DialogMode::OpenFile => "open",
        DialogMode::SaveFile => "save",
        DialogMode::PickFolder => "folder",
        DialogMode::Unknown => "unknown",
    }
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
    let target_dir =
        if (decision.use_parent_directory || !entry.is_dir) && !entry.parent_dir.is_empty() {
            entry.parent_dir.clone()
        } else {
            entry.path.clone()
        };
    let mode_str = dialog_mode_wire_str(mode);

    match decision.kind {
        SearchActionKind::NavigateFolderOnly => (
            "dialog.navigateToFolder",
            json!({
                "hwnd": target_dialog_hwnd,
                "path": target_dir,
                "dialogMode": mode_str,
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
                "dialogMode": mode_str,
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
                "dialogMode": mode_str,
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
    pub target_dialog_rect: RectI,
    pub anchor_ribbon_rect: Option<RectI>,
    pub target_is_explorer: bool,
    pub mode: DialogMode,
    pub rect: RectI,
    pub dpi_scale: f32,
    pub query: String,
    pub only_folders: bool,
    pub local_ctx: DialogSearchLocalContext,
    pub results: Vec<InlineSearchEntry>,
    pub selected_index: usize,
    pub hovered_index: Option<usize>,
    pub filter_pill_hovered: bool,
    pressed_target: Option<SearchPopupHit>,
    pub scroll_top: usize,
    pub searching_remote: bool,
    pub service_starting: bool,
    pub remote_unavailable: bool,
    warmup_retry_count: u8,
    suppress_next_change: bool,
    edit_bg_brush_raw: isize,
    edit_bg_color: u32,
    edit_fg_color: u32,
    edit_font_raw: isize,
    edit_font_px: i32,
}

impl Default for DialogSearchPopupWindow {
    fn default() -> Self {
        Self {
            visible: false,
            hwnd_raw: 0,
            edit_hwnd_raw: 0,
            target_dialog_hwnd: 0,
            target_dialog_rect: RectI::default(),
            anchor_ribbon_rect: None,
            target_is_explorer: false,
            mode: DialogMode::OpenFile,
            rect: RectI::from_xywh(300, 200, 480, 124),
            dpi_scale: 1.0,
            query: String::new(),
            only_folders: false,
            local_ctx: DialogSearchLocalContext::default(),
            results: Vec::new(),
            selected_index: 0,
            hovered_index: None,
            filter_pill_hovered: false,
            pressed_target: None,
            scroll_top: 0,
            searching_remote: false,
            service_starting: false,
            remote_unavailable: false,
            warmup_retry_count: 0,
            suppress_next_change: false,
            edit_bg_brush_raw: 0,
            edit_bg_color: 0,
            edit_fg_color: 0,
            edit_font_raw: 0,
            edit_font_px: 0,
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
        self.open_for_target(
            target_dialog_hwnd,
            RectI::default(),
            Some(anchor_ribbon_rect),
            mode,
            false,
            local_ctx,
            initial_text,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_for_target(
        &mut self,
        target_dialog_hwnd: usize,
        target_dialog_rect: RectI,
        anchor_ribbon_rect: Option<RectI>,
        mode: DialogMode,
        is_explorer: bool,
        local_ctx: DialogSearchLocalContext,
        initial_text: &str,
    ) {
        self.target_dialog_hwnd = target_dialog_hwnd;
        self.target_dialog_rect = target_dialog_rect;
        self.anchor_ribbon_rect = anchor_ribbon_rect;
        self.target_is_explorer = is_explorer;
        self.mode = mode;
        self.local_ctx = local_ctx;
        self.only_folders =
            !is_explorer && matches!(mode, DialogMode::SaveFile | DialogMode::PickFolder);
        self.query = initial_text.trim().to_string();
        self.selected_index = 0;
        self.hovered_index = None;
        self.filter_pill_hovered = false;
        self.pressed_target = None;
        self.scroll_top = 0;
        self.searching_remote = false;
        self.service_starting = false;
        self.remote_unavailable = false;
        self.warmup_retry_count = 0;
        SEARCH_QUERY_SEQ.fetch_add(1, Ordering::AcqRel);

        let ref_rect = anchor_ribbon_rect
            .filter(|r| r.is_valid())
            .or_else(|| target_dialog_rect.is_valid().then_some(target_dialog_rect))
            .unwrap_or_else(|| RectI::from_xywh(300, 200, 640, 480));
        self.dpi_scale = overlay_effective_scale_for_point((ref_rect.left, ref_rect.bottom));
        self.results = collect_local_search_candidates(&self.local_ctx, &self.query);

        if self.ensure_window_created().is_err() {
            return;
        }
        self.visible = true;
        self.recompute_popup_layout_and_resize(true);
        self.sync_edit_visuals();

        if self.edit_hwnd_raw != 0 {
            let edit = HWND(self.edit_hwnd_raw as *mut c_void);
            let wide = to_wide_null(&self.query);
            self.suppress_next_change = true;
            unsafe {
                let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
                let len = wide.len().saturating_sub(1);
                let _ = SendMessageW(
                    edit,
                    EM_SETSEL_MSG,
                    Some(WPARAM(len)),
                    Some(LPARAM(len as isize)),
                );
            }
            self.suppress_next_change = false;
        }

        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if !cfg!(test) {
            unsafe {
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

    fn recompute_popup_layout_and_resize(&mut self, show_window_flag: bool) {
        let s = self.dpi_scale.clamp(0.75, 4.0);
        let ref_rect = self
            .anchor_ribbon_rect
            .filter(|r| r.is_valid())
            .or_else(|| {
                self.target_dialog_rect
                    .is_valid()
                    .then_some(self.target_dialog_rect)
            })
            .unwrap_or(self.rect);
        let work = query_monitor_work_area_for_rect(ref_rect);

        let min_w = (POPUP_MIN_WIDTH_DIP * s).round() as i32;
        let max_w = (POPUP_MAX_WIDTH_DIP * s).round() as i32;
        let desired_w = if self.target_dialog_rect.is_valid() {
            ((self.target_dialog_rect.width() as f32 * 0.72).round() as i32).clamp(min_w, max_w)
        } else {
            (POPUP_DEFAULT_WIDTH_DIP * s).round() as i32
        };
        let desired_h = compute_adaptive_search_popup_height_px(self.results.len(), s);
        let gap = (6.0 * s).round() as i32;

        let desired = if !self.target_is_explorer
            && let Some(anchor) = self.anchor_ribbon_rect.filter(|r| r.is_valid())
        {
            let mut pop_x = anchor.right - desired_w;
            if self.target_dialog_rect.is_valid()
                && pop_x < self.target_dialog_rect.left + (12.0 * s).round() as i32
            {
                pop_x = anchor.left;
            }
            RectI::from_xywh(pop_x, anchor.bottom + gap, desired_w, desired_h)
        } else if self.target_dialog_rect.is_valid() {
            let pop_x = self.target_dialog_rect.left
                + (self.target_dialog_rect.width() - desired_w) / 2;
            let top_off = if self.target_is_explorer { 88.0 } else { 42.0 };
            let pop_y = self.target_dialog_rect.top + (top_off * s).round() as i32;
            RectI::from_xywh(pop_x, pop_y, desired_w, desired_h)
        } else {
            RectI::from_xywh(self.rect.left, self.rect.top, desired_w, desired_h)
        };

        self.rect = clamp_popup_rect_to_work_area(desired, self.anchor_ribbon_rect, work, 8);
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return;
        }
        let flags = if show_window_flag {
            SWP_SHOWWINDOW
        } else {
            SWP_NOACTIVATE
        };
        super::dialog_ribbon::apply_relative_z_order(
            hwnd,
            self.target_dialog_hwnd,
            self.rect,
            flags,
        );
        // P1-DR-1: 使用全仓统一圆角双保险（Win11 硬件圆角 / Win10 SetWindowRgn 降级）
        let _ = apply_overlay_rounded_corners(
            hwnd,
            self.rect.width(),
            self.rect.height(),
            (10.0 * s).round() as i32,
        );
        self.layout_edit_control();
    }

    fn ensure_window_created(&mut self) -> Result<(), String> {
        if self.hwnd_raw != 0
            && unsafe { IsWindow(Some(HWND(self.hwnd_raw as *mut c_void))).as_bool() }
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
                self.rect.height().max(116),
                None,
                None,
                Some(hinst),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(DialogSearchPopup) failed: {e}"))?;

        let s = self.dpi_scale.clamp(0.75, 4.0);
        let _ = apply_overlay_rounded_corners(
            hwnd,
            self.rect.width().max(240),
            self.rect.height().max(116),
            (10.0 * s).round() as i32,
        );

        let edit_cls = to_wide_null("EDIT");
        let empty_w = to_wide_null("");
        let edit_h = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(edit_cls.as_ptr()),
                PCWSTR(empty_w.as_ptr()),
                WS_CHILD
                    | WS_VISIBLE
                    | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                        (ES_AUTOHSCROLL | ES_LEFT) as u32,
                    ),
                16,
                12,
                340,
                24,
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
        let s = self.dpi_scale.clamp(0.75, 4.0);
        let pad = (12.0 * s).round() as i32;
        let edit_x = pad + (24.0 * s).round() as i32;
        let header_h = (HEADER_HEIGHT_DIP * s).round() as i32;
        let filter_pill_w = (82.0 * s).round() as i32;
        let edit_w =
            (self.rect.width() - edit_x - pad - filter_pill_w - (10.0 * s).round() as i32).max(100);
        let edit_h = (22.0 * s).round().max(18.0) as i32;
        let edit_y = ((header_h - edit_h) / 2 + (1.0 * s).round() as i32).max(4);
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

    fn resolve_edit_colors(&self, palette: &ThemePalette) -> (ColorF, ColorF) {
        let opaque_panel = palette.panel_bg.with_alpha(1.0);
        let edit_bg = composite_opaque_color(palette.chip_bg, opaque_panel);
        let edit_fg = resolve_wcag_accessible_fg(palette.primary_text, edit_bg, palette);
        (edit_bg, edit_fg)
    }

    fn sync_edit_visuals(&mut self) {
        if self.edit_hwnd_raw == 0 {
            return;
        }
        let hub = OverlayThemeHub::global();
        let is_dark = hub.snapshot().effective_dark;
        if self.hwnd_raw != 0 && !cfg!(test) {
            let dark_flag: i32 = if is_dark { 1 } else { 0 };
            unsafe {
                let _ = DwmSetWindowAttribute(
                    HWND(self.hwnd_raw as *mut c_void),
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&dark_flag as *const i32).cast(),
                    size_of::<i32>() as u32,
                );
            }
        }

        // P1-DR-1: `WM_CTLCOLOREDIT` 背景色严格由 `palette.chip_bg` 合成至 `panel_bg`，消除色块贴片
        let palette = hub.current_palette();
        let (edit_bg_col, edit_fg_col) = self.resolve_edit_colors(&palette);
        let bg = color_to_colorref_u32(edit_bg_col);
        let fg = color_to_colorref_u32(edit_fg_col);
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

        let s = self.dpi_scale.clamp(0.75, 4.0);
        let desired_px = ribbon_dpi_font_px(13.5, s).min(20.0 * s).round() as i32;
        if self.edit_font_raw == 0 || self.edit_font_px != desired_px {
            if self.edit_font_raw != 0 {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.edit_font_raw as *mut c_void));
                }
            }
            let face = to_wide_null(OverlayI18n::global().preferred_font_family());
            let height_px = -desired_px.max(12);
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
            self.edit_font_px = desired_px;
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
        let q = self.query.clone();
        self.on_query_changed(&q);
    }

    pub fn on_query_changed(&mut self, new_query: &str) {
        self.query = new_query.trim().to_string();
        self.selected_index = 0;
        self.hovered_index = None;
        self.scroll_top = 0;
        self.results = collect_local_search_candidates(&self.local_ctx, &self.query);
        self.service_starting = false;
        self.remote_unavailable = false;
        self.warmup_retry_count = 0;
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_ID_WARMUP_RETRY,
                );
            }
        }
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
        self.recompute_popup_layout_and_resize(false);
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

    fn schedule_warmup_retry(&mut self) {
        if self.hwnd_raw == 0 || self.warmup_retry_count >= MAX_WARMUP_RETRIES {
            return;
        }
        self.warmup_retry_count += 1;
        unsafe {
            let _ = SetTimer(
                Some(HWND(self.hwnd_raw as *mut c_void)),
                TIMER_ID_WARMUP_RETRY,
                WARMUP_RETRY_DELAY_MS,
                None,
            );
        }
    }

    fn trigger_remote_search(&mut self) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            self.searching_remote = false;
            self.service_starting = false;
            return;
        }
        if !OverlayIpcClient::global().has_pipe_session() {
            self.searching_remote = false;
            self.service_starting = false;
            self.remote_unavailable = true;
            self.invalidate();
            return;
        }
        let seq = SEARCH_QUERY_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
        self.searching_remote = true;
        let only_folders = self.only_folders;
        let hwnd_raw = self.hwnd_raw;
        let can_retry = self.warmup_retry_count < MAX_WARMUP_RETRIES;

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
                let (items, starting, unavailable) = match rpc {
                    Ok(val) => {
                        let status_str = val
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let is_starting = status_str == "starting"
                            || status_str == "warming_up"
                            || val.get("serviceStarting").and_then(|v| v.as_bool()).unwrap_or(false)
                            || val.get("starting").and_then(|v| v.as_bool()).unwrap_or(false);
                        let is_unavail = status_str == "unavailable"
                            || val
                                .get("serviceUnavailable")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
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
                        (parsed, is_starting, is_unavail && !is_starting)
                    }
                    Err(_) => {
                        // 首次服务按需拉起可能短暂未就绪，触发预热自动重试；耗尽后展示底栏不可用提示
                        if can_retry {
                            (Vec::new(), true, false)
                        } else {
                            (Vec::new(), false, true)
                        }
                    }
                };
                if SEARCH_QUERY_SEQ.load(Ordering::Acquire) == seq {
                    if let Ok(mut slot) = pending_remote_slot().lock() {
                        *slot = Some(PendingRemoteSearch {
                            seq,
                            items,
                            starting,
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
        self.service_starting = pending.starting;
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
        let cap = self.visible_row_capacity();
        let max_scroll = self.results.len().saturating_sub(cap);
        if self.scroll_top > max_scroll {
            self.scroll_top = max_scroll;
        }
        if self.service_starting {
            if self.warmup_retry_count < MAX_WARMUP_RETRIES {
                self.schedule_warmup_retry();
            } else {
                self.service_starting = false;
                self.remote_unavailable = true;
            }
        }
        self.recompute_popup_layout_and_resize(false);
        self.invalidate();
    }

    fn visible_row_capacity(&self) -> usize {
        let s = self.dpi_scale.clamp(0.75, 4.0);
        let lr = self.list_rect();
        let list_h = lr.height().max(ROW_HEIGHT_DIP * s);
        ((list_h / (ROW_HEIGHT_DIP * s)).floor() as usize).clamp(1, MAX_VISIBLE_SEARCH_ROWS)
    }

    /// 方向键取模循环选择结果（1:1 对齐 `main:2772-2783`）。
    pub fn move_selection(&mut self, delta: isize) {
        if self.results.is_empty() {
            self.selected_index = 0;
            self.scroll_top = 0;
            return;
        }
        let len = self.results.len() as isize;
        let next = (self.selected_index as isize + delta).rem_euclid(len) as usize;
        self.selected_index = next;
        let cap = self.visible_row_capacity();
        if self.selected_index < self.scroll_top {
            self.scroll_top = self.selected_index;
        } else if self.selected_index >= self.scroll_top + cap {
            self.scroll_top = self.selected_index + 1 - cap;
        }
        self.invalidate();
    }

    /// 滚轮纯滚动列表视图（1:1 对齐 `main:2917-2927`，不改 `selected_index`，无溢出不重绘）。
    pub fn scroll_by_rows(&mut self, delta: isize) -> bool {
        let cap = self.visible_row_capacity();
        if self.results.len() <= cap {
            return false;
        }
        let max_scroll = self.results.len() - cap;
        let next = (self.scroll_top as isize + delta).clamp(0, max_scroll as isize) as usize;
        if next != self.scroll_top {
            self.scroll_top = next;
            self.invalidate();
            true
        } else {
            false
        }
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
                    let _ = OverlayIpcClient::global()
                        .call_host_rpc_sync("dialog", method, payload, 1500);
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
                let _ = KillTimer(Some(hwnd), TIMER_ID_WARMUP_RETRY);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        self.visible = false;
        self.searching_remote = false;
        self.service_starting = false;
        self.hovered_index = None;
        self.filter_pill_hovered = false;
        self.pressed_target = None;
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
        let s = self.dpi_scale.clamp(0.75, 4.0);
        let pad = 10.0 * s;
        let header_h = HEADER_HEIGHT_DIP * s;
        let w = 78.0 * s;
        let h = 22.0 * s;
        RectF::from_xywh(
            self.rect.width() as f32 - pad - w,
            (header_h - h) * 0.5,
            w,
            h,
        )
    }

    fn list_rect(&self) -> RectF {
        let s = self.dpi_scale.clamp(0.75, 4.0);
        let pad = 6.0 * s;
        let top = (HEADER_HEIGHT_DIP + 4.0) * s;
        let footer_h = FOOTER_HEIGHT_DIP * s;
        RectF::new(
            pad,
            top,
            (self.rect.width() as f32 - pad).max(pad + 80.0),
            (self.rect.height() as f32 - footer_h - 4.0 * s).max(top + ROW_HEIGHT_DIP * s),
        )
    }

    fn hit_test_row(&self, x: f32, y: f32) -> Option<usize> {
        let lr = self.list_rect();
        if x < lr.left || x > lr.right || y < lr.top || y > lr.bottom {
            return None;
        }
        let s = self.dpi_scale.clamp(0.75, 4.0);
        let row_h = ROW_HEIGHT_DIP * s;
        let rel = ((y - lr.top) / row_h).floor() as usize;
        if rel >= MAX_VISIBLE_SEARCH_ROWS {
            return None;
        }
        let idx = self.scroll_top + rel;
        (idx < self.results.len()).then_some(idx)
    }

    fn hit_test_target(&self, x: f32, y: f32, tol: f32) -> Option<SearchPopupHit> {
        let fp = self.filter_pill_rect();
        if x >= fp.left - tol && x <= fp.right + tol && y >= fp.top - tol && y <= fp.bottom + tol {
            return Some(SearchPopupHit::FilterPill);
        }
        self.hit_test_row(x, y).map(SearchPopupHit::Row)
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
            notify_ribbon_search_closed();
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
                g.move_selection(-4);
            }
            return LRESULT(0);
        }
        if vk == VK_NEXT.0 {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.move_selection(4);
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
            let closed = {
                if let Ok(mut g) = global_dialog_search_popup().lock() {
                    if !g.commit_selected(ctrl, shift) {
                        g.close(true);
                    }
                    true
                } else {
                    false
                }
            };
            if closed {
                notify_ribbon_search_closed();
            }
            return LRESULT(0);
        }
    }
    // P1-DR-1: 吞掉单行 EDIT 的 Enter/Esc/Tab WM_CHAR，彻底消除刺耳系统蜂鸣提示音！
    if msg == WM_CHAR {
        let ch = wparam.0 as u16;
        if ch == VK_RETURN.0 || ch == VK_ESCAPE.0 || ch == VK_TAB.0 {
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
        WM_SETCURSOR => {
            // 仅处理弹窗自身客户区光标，放行子 EDIT 控件保留标准 I-Beam 输入光标
            if wparam.0 == hwnd.0 as usize && (lparam.0 & 0xFFFF) == 1 {
                let mut cur_id = IDC_ARROW;
                let mut pt = POINT::default();
                if unsafe {
                    GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool()
                } && let Ok(g) = global_dialog_search_popup().try_lock()
                    && g.hit_test_target(pt.x as f32, pt.y as f32, 0.0).is_some()
                {
                    cur_id = IDC_HAND;
                }
                if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            if let Ok(g) = global_dialog_search_popup().try_lock()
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
                // SetWindowTextW 会同步派发 EN_CHANGE，必须 try_lock 避免与 open_for_target 同线程自死锁
                if let Ok(mut g) = global_dialog_search_popup().try_lock()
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
        WM_TIMER if wparam.0 == TIMER_ID_WARMUP_RETRY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_WARMUP_RETRY);
            }
            if let Ok(mut g) = global_dialog_search_popup().lock()
                && g.visible
                && !g.query.is_empty()
            {
                g.trigger_remote_search();
            }
            LRESULT(0)
        }
        WM_DIALOG_SEARCH_RESULTS => {
            let pending = pending_remote_slot().lock().ok().and_then(|mut s| s.take());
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
            if let Ok(g) = global_dialog_search_popup().try_lock() {
                dialog_search_popup_render::paint_search_popup_to_dc(
                    &g,
                    hdc,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                );
            }
            unsafe {
                let _ = EndPaint(hwnd, &ps);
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
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let fp = g.filter_pill_rect();
                let next_fp = x >= fp.left && x <= fp.right && y >= fp.top && y <= fp.bottom;
                let next_row = g.hit_test_row(x, y);
                let mut dirty = false;
                if next_fp != g.filter_pill_hovered {
                    g.filter_pill_hovered = next_fp;
                    dirty = true;
                }
                if next_row != g.hovered_index {
                    g.hovered_index = next_row;
                    dirty = true;
                }
                if dirty {
                    g.invalidate();
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_dialog_search_popup().lock()
                && (g.hovered_index.is_some() || g.filter_pill_hovered)
            {
                g.hovered_index = None;
                g.filter_pill_hovered = false;
                g.invalidate();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut captured = false;
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let hit = g.hit_test_target(x, y, 0.0);
                if hit.is_some() {
                    g.pressed_target = hit;
                    g.invalidate();
                    captured = true;
                }
            }
            if captured {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Ok(mut g) = global_dialog_search_popup().try_lock()
                && g.pressed_target.take().is_some()
            {
                g.invalidate();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };

            let mut need_notify_ribbon_closed = false;
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let pressed = g.pressed_target.take();
                let tol = (4.0 * g.dpi_scale.clamp(0.75, 4.0)).max(3.0);
                let up_hit = g.hit_test_target(x, y, tol);
                let confirmed = match (pressed, up_hit) {
                    (Some(p), Some(u)) if p == u => Some(p),
                    (None, Some(u)) => Some(u),
                    _ => None,
                };
                match confirmed {
                    Some(SearchPopupHit::FilterPill) => {
                        g.toggle_only_folders();
                        if g.edit_hwnd_raw != 0 {
                            unsafe {
                                let _ = SetFocus(Some(HWND(g.edit_hwnd_raw as *mut c_void)));
                            }
                        }
                    }
                    Some(SearchPopupHit::Row(idx)) => {
                        g.selected_index = idx;
                        if g.commit_selected(ctrl, shift) {
                            need_notify_ribbon_closed = true;
                        }
                    }
                    None => {
                        g.invalidate();
                    }
                }
            }
            if need_notify_ribbon_closed {
                notify_ribbon_search_closed();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                let step = if delta > 0.0 { -1isize } else { 1isize };
                let _ = g.scroll_by_rows(step);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                let next_active = lparam.0 as usize;
                let is_ribbon_own = global_dialog_ribbon()
                    .try_lock()
                    .map(|r| r.is_own_overlay_hwnd(next_active))
                    .unwrap_or(false);
                let mut closed = false;
                if let Ok(mut g) = global_dialog_search_popup().try_lock() {
                    let is_self_child = next_active != 0
                        && (next_active == g.hwnd_raw || next_active == g.edit_hwnd_raw);
                    if g.visible && !is_self_child && !is_ribbon_own {
                        g.close(false);
                        closed = true;
                    }
                }
                if closed {
                    notify_ribbon_search_closed();
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_dialog_search_popup().lock() {
                g.close(true);
            }
            notify_ribbon_search_closed();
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
    let _ = SWP_NOZORDER;
    let _ = SetWindowPos;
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

    #[test]
    fn inline_search_wraps_selection_scrolls_purely_and_shrinks_height_adaptively() {
        // 1. 窗体高度随结果条数自适应收缩（0/1 行 < 3 行 < 6+ 行封顶）
        let h0 = compute_adaptive_search_popup_height_px(0, 1.0);
        let h1 = compute_adaptive_search_popup_height_px(1, 1.0);
        let h3 = compute_adaptive_search_popup_height_px(3, 1.0);
        let h6 = compute_adaptive_search_popup_height_px(6, 1.0);
        let h20 = compute_adaptive_search_popup_height_px(20, 1.0);
        assert_eq!(h0, h1);
        assert!(h1 < h3 && h3 < h6);
        assert_eq!(h6, h20);

        // 2. 方向键取模循环，滚轮纯滚动不改变选中项
        let mut popup = DialogSearchPopupWindow::default();
        popup.dpi_scale = 1.0;
        popup.results = (0..10)
            .map(|i| InlineSearchEntry {
                path: format!(r"D:\Folder{i}"),
                display_name: format!("Folder{i}"),
                parent_dir: r"D:\".to_string(),
                is_dir: true,
                source: InlineSearchSource::Recent,
            })
            .collect();
        popup.rect = RectI::from_xywh(
            100,
            100,
            480,
            compute_adaptive_search_popup_height_px(popup.results.len(), 1.0),
        );

        assert_eq!(popup.selected_index, 0);
        popup.move_selection(-1);
        assert_eq!(popup.selected_index, 9);
        popup.move_selection(1);
        assert_eq!(popup.selected_index, 0);

        let before_sel = popup.selected_index;
        assert!(popup.scroll_by_rows(2));
        assert_eq!(popup.scroll_top, 2);
        assert_eq!(popup.selected_index, before_sel);
    }
}
