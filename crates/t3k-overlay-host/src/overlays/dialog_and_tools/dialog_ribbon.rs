//! 对话框快捷路径丝带浮条 (`Tools3000_DialogRibbonOverlay`)。
//!
//! 1:1 复刻原版 `main:src/dialog/DialogRibbonOverlay.cpp` 并全量闭环 `P0-DR-1~4` & `P1-DR-1`：
//! - **无锁二级原生菜单（根治 `[P0-DR-1 / P0-SYS-1]` 自死锁）**：点击 `[最近 N ▾]` / `[工作区 ▾]`
//!   先在锁内快照菜单数据并释放 `global_dialog_ribbon()` MutexGuard，再同步调用 `TrackPopupMenuEx`，
//!   彻底消除模态消息循环重入 `WM_SETCURSOR`/`WM_MOUSEMOVE` 导致的确定性死锁；
//! - **参数契约修复 (`[P0-DR-2]`)**：固定目录 RPC 严格发送 `workspacePath` + `isFixed: true`；
//! - **宽度实宽紧贴 & 按钮/图标 1:1 对齐 (`[P0-DR-4]`)**：按实际可见按钮宽紧贴裁切，移除冗余
//!   `PinToggle`/`CurrentFolderStar` 按钮，`Recent` 使用纯矢量时钟图标（计数含 `app_last` + `recent` +
//!   `system_recent`），`Workspaces` 使用纯矢量书签图标，补齐 `WM_LBUTTONDOWN` 按下态捕获与 `WM_LBUTTONUP` 容差确认；
//! - **High-DPI 字号 (`[P0-SYS-2]`) & 原生暗色菜单/Tooltip (`[P1-DR-1]`)**：全面按 `dpi_scale * text_scale`
//!   缩放字号与图标；菜单动态设暗色主题并按停靠位/RTL 对齐；Tooltip 设 `TTM_SETMAXTIPWIDTH`、
//!   `DarkMode_Explorer` 主题与快捷键后缀；暴露 `toggle_inline_search`/`open_inline_search_with_text` 供 `ipc_dispatch.rs` 接线。

#[path = "dialog_ribbon_menu.rs"]
pub(super) mod dialog_ribbon_menu;
#[path = "dialog_ribbon_render.rs"]
mod dialog_ribbon_render;

#[allow(unused_imports)]
pub use self::dialog_ribbon_render::{
    compute_dialog_ribbon_layout, compute_preferred_ribbon_width_px, render_dialog_ribbon_scene_d2d,
};

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_dialog::{DialogMode, ScreenRect as DialogScreenRect, compute_safe_ribbon_placement};
use t3k_graphics::{RectF, RectI, VectorIconId, rect_from_win32};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GW_HWNDPREV, GWL_EXSTYLE, GetCursorPos, GetWindow,
    GetWindowLongPtrW, GetWindowLongW, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, IsWindow, LoadCursorW, MA_NOACTIVATE, MNC_CLOSE, SC_CONTEXTHELP,
    SC_KEYMENU, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow, SetWindowLongW, SetWindowPos,
    ShowWindow, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_SETCURSOR,
    WM_SYSCOMMAND, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
};

use self::dialog_ribbon_menu::{
    NativeMenuOutcome, PendingNativeMenu, RecentMenuSnapshot, WorkspaceMenuSnapshot,
    run_native_popup_menu_unlocked,
};
use self::dialog_ribbon_render::render_dialog_ribbon_scene_d2d_internal;
use super::dialog_search_popup::{DialogSearchLocalContext, global_dialog_search_popup};
use super::global_dialog_ribbon;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    compute_floating_tooltip_rect, draw_floating_tooltip_at_rect_d2d,
    floating_tooltip_shadow_pad_px, measure_floating_tooltip_d2d,
    overlay_effective_scale_for_point, query_monitor_work_area_for_rect, split_tooltip_shortcut,
};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_DIALOG_RIBBON: &str = "Tools3000_DialogRibbonOverlay";
const CLASS_DIALOG_RIBBON_TOOLTIP: &str = "Tools3000_DialogRibbonTooltip";

/// 顶部停靠胶囊标准高度（DR-04：收紧至 26 DIP 严丝合缝贴合 Win10/11 文件对话框标题栏）。
pub const RIBBON_TOP_HEIGHT_DIP: f32 = 26.0;

const DEFAULT_INLINE_SEARCH_HOTKEY_HINT: &str = "Ctrl+G";

/// 丝带交互按钮逻辑标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RibbonButtonId {
    SearchToggle,
    ExplorerFolder(usize),
    FavoriteFolder(usize),
    RecentFolder(usize),
    WorkspaceMenu,
    CurrentFolderStar,
    CollapseToggle,
    PinToggle,
    Settings,
    Close,
}

/// 丝带胶囊项来源分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RibbonFolderKind {
    Explorer,
    Favorite,
    Recent,
}

/// 经过过滤与缩略名解析后的目录胶囊数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RibbonFolderPill {
    pub kind: RibbonFolderKind,
    pub index: usize,
    pub label: String,
    pub path: String,
}

/// 布局求值后的可见控件按钮矩形（支持 RTL 镜像与点击命中测试）。
#[derive(Debug, Clone, PartialEq)]
pub struct RibbonButtonRect {
    pub id: RibbonButtonId,
    pub rect: RectF,
    pub icon: Option<VectorIconId>,
    pub label: String,
    pub tooltip: String,
    pub accent_primary: bool,
    pub active: bool,
    pub badge_count: Option<usize>,
}

/// 点击丝带按钮产生的语义动作结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RibbonAction {
    NavigateToFolder { hwnd: usize, path: String },
    AddFavorite(String),
    RemoveFavorite(String),
    SetAppFixedWorkspace { process_name: String, path: String },
    OpenRecentMenu,
    OpenWorkspaceMenu,
    ToggleSearch(bool),
    ToggleCollapse(bool),
    TogglePin(bool),
    OpenSettings,
    Hide,
}

/// 供离线快照渲染 (`visual_snapshot_phase4.rs`) 与实机窗口共用的纯只读渲染视图快照（保持字段签名不变）。
#[derive(Debug, Clone)]
pub struct DialogRibbonSceneModel {
    pub mode: DialogMode,
    pub current_folder: String,
    pub explorer_folders: Vec<String>,
    pub favorite_folders: Vec<String>,
    pub recent_folders: Vec<String>,
    pub pinned: bool,
    pub collapsed: bool,
    pub search_open: bool,
    pub search_query: String,
    pub hovered_button: Option<RibbonButtonId>,
    pub current_starred: bool,
    pub scale: f32,
}

/// 文件对话框快捷路径丝带悬浮条 (`Tools3000_DialogRibbonOverlay`)。
#[derive(Debug, Clone)]
pub struct DialogRibbonOverlay {
    pub visible: bool,
    pub target_dialog_hwnd: usize,
    pub dismissed_dialog_hwnd: usize,
    pub ribbon_rect: RectI,
    pub mode: DialogMode,
    pub hwnd_raw: usize,
    pub tooltip_hwnd_raw: usize,
    pub current_tooltip_text: String,
    pub process_name: String,
    pub app_last_folder: String,
    pub fixed_workspace: String,
    pub current_folder: String,
    pub explorer_folders: Vec<String>,
    pub favorite_folders: Vec<String>,
    pub workspace_folders: Vec<String>,
    pub recent_folders: Vec<String>,
    pub system_recent_folders: Vec<String>,
    pub pinned: bool,
    pub collapsed: bool,
    pub search_open: bool,
    pub search_query: String,
    pub menu_open: bool,
    pub hovered_button: Option<RibbonButtonId>,
    pub pressed_button: Option<RibbonButtonId>,
    pub inline_search_hotkey: String,
    pub last_buttons: Vec<RibbonButtonRect>,
    pub last_ribbon_position: String,
    pub last_dialog_rect: RectI,
    pub last_work_area: RectI,
}

impl Default for DialogRibbonOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            target_dialog_hwnd: 0,
            dismissed_dialog_hwnd: 0,
            ribbon_rect: RectI::default(),
            mode: DialogMode::OpenFile,
            hwnd_raw: 0,
            tooltip_hwnd_raw: 0,
            current_tooltip_text: String::new(),
            process_name: String::new(),
            app_last_folder: String::new(),
            fixed_workspace: String::new(),
            current_folder: String::new(),
            explorer_folders: Vec::new(),
            favorite_folders: Vec::new(),
            workspace_folders: Vec::new(),
            recent_folders: Vec::new(),
            system_recent_folders: Vec::new(),
            pinned: false,
            collapsed: false,
            search_open: false,
            search_query: String::new(),
            menu_open: false,
            hovered_button: None,
            pressed_button: None,
            inline_search_hotkey: DEFAULT_INLINE_SEARCH_HOTKEY_HINT.to_string(),
            last_buttons: Vec::new(),
            last_ribbon_position: "top-right".to_string(),
            last_dialog_rect: RectI::default(),
            last_work_area: RectI::default(),
        }
    }
}

/// 锁内点击预处理结果（将阻塞性 `TrackPopupMenuEx` 彻底移出 Mutex 作用域）。
#[derive(Debug, Clone)]
enum RibbonClickDispatch {
    None,
    Completed(RibbonAction),
    ShowNativeMenu(PendingNativeMenu),
    OpenSearchPopup {
        target_dialog_hwnd: usize,
        dialog_rect: RectI,
        ribbon_rect: RectI,
        mode: DialogMode,
        local_ctx: DialogSearchLocalContext,
        initial_text: String,
    },
    CloseSearchPopup {
        restore_focus: bool,
    },
}

fn normalize_path_key(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\").to_ascii_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

pub fn folder_display_name(raw_path: &str) -> String {
    let trimmed = raw_path.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return raw_path.trim().to_string();
    }
    Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| trimmed.to_string())
}

/// 读取目标对话框去除 7px 不可见 DWM 阴影后的真实可视边界（DR-03）。
pub fn resolve_visual_dialog_bounds(dialog_hwnd: usize, fallback_rect: RectI) -> RectI {
    if dialog_hwnd == 0 {
        return fallback_rect;
    }
    let h = HWND(dialog_hwnd as *mut c_void);
    if !unsafe { IsWindow(Some(h)).as_bool() } {
        return fallback_rect;
    }
    let mut dwm_rc = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut dwm_rc as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
    };
    if ok.is_ok() && dwm_rc.right > dwm_rc.left && dwm_rc.bottom > dwm_rc.top {
        rect_from_win32(dwm_rc)
    } else {
        fallback_rect
    }
}

/// DR-03 相对 Z-Order 放置（1:1 对齐 `main:DialogRibbonOverlay.cpp:862-895`）：
/// 严禁强设全局 `WS_EX_TOPMOST` 穿透遮挡无关软件；当目标对话框非置顶时，剥离 `WS_EX_TOPMOST` 并精确插在
/// `GetWindow(target_dialog, GW_HWNDPREV)` 之后（紧邻目标对话框正上方）。
pub(crate) fn apply_relative_z_order(
    overlay_hwnd: HWND,
    target_dialog_hwnd: usize,
    rect: RectI,
    extra_flags: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS,
) {
    if overlay_hwnd.0.is_null() || cfg!(test) {
        return;
    }
    let dlg = HWND(target_dialog_hwnd as *mut c_void);
    let target_valid = target_dialog_hwnd != 0 && unsafe { IsWindow(Some(dlg)).as_bool() };
    let target_is_topmost = target_valid
        && ((unsafe { GetWindowLongPtrW(dlg, GWL_EXSTYLE) } as u32) & WS_EX_TOPMOST.0) != 0;

    let overlay_is_topmost =
        ((unsafe { GetWindowLongPtrW(overlay_hwnd, GWL_EXSTYLE) } as u32) & WS_EX_TOPMOST.0) != 0;

    let insert_after = if target_is_topmost {
        HWND_TOPMOST
    } else {
        if overlay_is_topmost {
            unsafe {
                let _ = SetWindowPos(
                    overlay_hwnd,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            }
        }
        if target_valid {
            let mut prev = unsafe { GetWindow(dlg, GW_HWNDPREV) }.ok();
            let mut guard = 0usize;
            while let Some(p) = prev {
                if p.0.is_null() || guard >= 16 {
                    break;
                }
                guard += 1;
                if p == overlay_hwnd {
                    prev = unsafe { GetWindow(p, GW_HWNDPREV) }.ok();
                } else {
                    break;
                }
            }
            prev.filter(|p| !p.0.is_null()).unwrap_or(HWND_TOP)
        } else {
            HWND_TOP
        }
    };

    unsafe {
        let _ = SetWindowPos(
            overlay_hwnd,
            Some(insert_after),
            rect.left,
            rect.top,
            rect.width().max(1),
            rect.height().max(1),
            SWP_NOACTIVATE | extra_flags,
        );
    }
}

impl DialogRibbonOverlay {
    /// 注入来自 P1 `dialog.showRibbon` 的实时路径数据源。
    pub fn set_folders(
        &mut self,
        current_folder: String,
        explorer_folders: Vec<String>,
        favorite_folders: Vec<String>,
        recent_folders: Vec<String>,
    ) {
        self.current_folder = current_folder;
        self.explorer_folders = explorer_folders;
        self.favorite_folders = favorite_folders;
        self.recent_folders = recent_folders;
        if self.visible && self.last_dialog_rect.is_valid() {
            let _ = self.recompute_rect_and_render();
        }
    }

    /// DR-01: 注入扩展工作区/系统最近目录/进程上下文（供 `ipc_dispatch.rs` 接线调用）。
    pub fn set_extended_context(
        &mut self,
        process_name: String,
        app_last_folder: String,
        fixed_workspace: String,
        system_recent_folders: Vec<String>,
        workspace_folders: Vec<String>,
    ) {
        self.process_name = process_name;
        self.app_last_folder = app_last_folder;
        self.fixed_workspace = fixed_workspace;
        self.system_recent_folders = system_recent_folders;
        self.workspace_folders = workspace_folders;
    }

    /// 设置搜索按钮 Tooltip 展示的快捷键后缀（默认 `"Ctrl+G"`，传空串则不显示括号）。
    pub fn set_inline_search_hotkey_hint(&mut self, hotkey: String) {
        self.inline_search_hotkey = hotkey.trim().to_string();
    }

    /// 判断某个 Win32 窗口句柄是否属于丝带自身或其 Tooltip（供搜索窗 `WM_ACTIVATE` 防止自误关）。
    pub fn is_own_overlay_hwnd(&self, candidate_hwnd: usize) -> bool {
        candidate_hwnd != 0
            && (candidate_hwnd == self.hwnd_raw || candidate_hwnd == self.tooltip_hwnd_raw)
    }

    /// 由 `DialogSearchPopupWindow` 在关闭/失焦后通知丝带同步复位 `search_open = false` 并重绘。
    pub fn on_search_popup_closed(&mut self) {
        let was_open = self.search_open || !self.search_query.is_empty();
        self.search_open = false;
        self.search_query.clear();
        if was_open && self.visible {
            let _ = self.render_ribbon();
        }
    }

    /// 供 `ipc_dispatch.rs` 一站式消费完整 `dialog.showRibbon` payload 的推荐入口。
    pub fn apply_show_ribbon_payload(&mut self, payload: &serde_json::Value, work_area: RectI) {
        let parse_vec = |key: &str| -> Vec<String> {
            payload
                .get(key)
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| {
                            x.as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let hwnd = payload.get("hwnd").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let rect = payload
            .get("rect")
            .and_then(|v| {
                let l = v.get("left").or_else(|| v.get("x"))?.as_i64()? as i32;
                let t = v.get("top").or_else(|| v.get("y"))?.as_i64()? as i32;
                let r = v
                    .get("right")
                    .and_then(|x| x.as_i64())
                    .map(|x| x as i32)
                    .or_else(|| v.get("width").and_then(|w| w.as_i64()).map(|w| l + w as i32))?;
                let b = v
                    .get("bottom")
                    .and_then(|x| x.as_i64())
                    .map(|x| x as i32)
                    .or_else(|| v.get("height").and_then(|h| h.as_i64()).map(|h| t + h as i32))?;
                Some(RectI::new(l, t, r, b))
            })
            .unwrap_or_else(|| RectI::new(200, 160, 960, 680));
        let mode = match payload.get("mode").and_then(|v| v.as_str()) {
            Some("save") => DialogMode::SaveFile,
            Some("folder") => DialogMode::PickFolder,
            _ => DialogMode::OpenFile,
        };
        let pos = payload
            .get("position")
            .and_then(|v| v.as_str())
            .unwrap_or("top-right")
            .to_string();
        let current_folder = payload
            .get("currentFolder")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if let Some(hk) = payload.get("inlineSearchHotkey").and_then(|v| v.as_str()) {
            self.set_inline_search_hotkey_hint(hk.to_string());
        }

        self.set_extended_context(
            payload
                .get("processName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            payload
                .get("appLastFolder")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            payload
                .get("fixedWorkspace")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            parse_vec("systemRecentFolders"),
            parse_vec("workspaceFolders"),
        );
        self.set_folders(
            current_folder,
            parse_vec("explorerFolders"),
            parse_vec("favoriteFolders"),
            parse_vec("recentFolders"),
        );
        self.attach_and_show(hwnd, rect, work_area, mode, &pos);
    }

    pub fn is_current_starred(&self) -> bool {
        let cur_key = normalize_path_key(&self.current_folder);
        if cur_key.is_empty() {
            return false;
        }
        self.favorite_folders
            .iter()
            .any(|p| normalize_path_key(p) == cur_key)
    }

    pub fn build_local_search_context(&self) -> DialogSearchLocalContext {
        DialogSearchLocalContext {
            explorer_folders: self.explorer_folders.clone(),
            favorite_folders: self.favorite_folders.clone(),
            workspace_folders: self.workspace_folders.clone(),
            app_last_folder: self.app_last_folder.clone(),
            recent_folders: self.recent_folders.clone(),
            system_recent_folders: self.system_recent_folders.clone(),
        }
    }

    pub fn toggle_collapse(&mut self) {
        self.collapsed = !self.collapsed;
        if self.collapsed {
            self.search_open = false;
            if let Ok(mut sp) = global_dialog_search_popup().lock() {
                sp.close(false);
            }
        }
        if self.visible {
            let _ = self.recompute_rect_and_render();
        }
    }

    pub fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        if self.visible {
            let _ = self.render_ribbon();
        }
    }

    /// 供 `ipc_dispatch.rs` 接线 `Ctrl+G` 快捷键：切换当前对话框内嵌搜索浮窗。
    pub fn toggle_inline_search(&mut self) {
        self.toggle_search();
    }

    /// 供 `ipc_dispatch.rs` 接线直接打字唤起：带初始文本打开当前对话框内嵌搜索浮窗。
    pub fn open_inline_search_with_text(&mut self, initial_text: &str) {
        if self.collapsed {
            self.collapsed = false;
        }
        self.search_query = initial_text.trim().to_string();
        self.search_open = true;
        let ctx = self.build_local_search_context();
        let target_rect = self.last_dialog_rect;
        let anchor = self.visible.then_some(self.ribbon_rect);
        if !cfg!(test)
            && let Ok(mut sp) = global_dialog_search_popup().lock()
        {
            sp.open_for_target(
                self.target_dialog_hwnd,
                target_rect,
                anchor,
                self.mode,
                false,
                ctx,
                &self.search_query,
            );
        }
        if self.visible {
            let _ = self.render_ribbon();
        }
    }

    /// 供 `ipc_dispatch.rs` 接线 Explorer / 非丝带对话框直接打字唤起内嵌搜索。
    pub fn open_inline_search_for_target(
        &mut self,
        target_dialog_hwnd: usize,
        target_rect: RectI,
        mode: DialogMode,
        is_explorer: bool,
        initial_text: &str,
    ) {
        let visual_rect = resolve_visual_dialog_bounds(target_dialog_hwnd, target_rect);
        if !is_explorer {
            self.target_dialog_hwnd = target_dialog_hwnd;
            self.last_dialog_rect = visual_rect;
            self.mode = mode;
        }
        self.search_query = initial_text.trim().to_string();
        self.search_open = true;
        let ctx = self.build_local_search_context();
        let anchor = (!is_explorer && self.visible && self.target_dialog_hwnd == target_dialog_hwnd)
            .then_some(self.ribbon_rect);
        if !cfg!(test)
            && let Ok(mut sp) = global_dialog_search_popup().lock()
        {
            sp.open_for_target(
                target_dialog_hwnd,
                visual_rect,
                anchor,
                mode,
                is_explorer,
                ctx,
                &self.search_query,
            );
        }
        if !is_explorer && self.visible {
            let _ = self.render_ribbon();
        }
    }

    pub fn toggle_search(&mut self) {
        if self.collapsed {
            self.collapsed = false;
        }
        self.search_open = !self.search_open;
        if self.search_open {
            let ctx = self.build_local_search_context();
            if self.visible
                && !cfg!(test)
                && let Ok(mut sp) = global_dialog_search_popup().lock()
            {
                sp.open_for_target(
                    self.target_dialog_hwnd,
                    self.last_dialog_rect,
                    Some(self.ribbon_rect),
                    self.mode,
                    false,
                    ctx,
                    &self.search_query,
                );
            }
        } else {
            self.search_query.clear();
            if let Ok(mut sp) = global_dialog_search_popup().lock() {
                sp.close(true);
            }
        }
        if self.visible {
            let _ = self.render_ribbon();
        }
    }

    pub fn sync_search_keyboard_activation(&self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let no_act = WS_EX_NOACTIVATE.0 as i32;
            if (ex & no_act) == 0 {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, ex | no_act);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub fn set_search_query(&mut self, query: &str) {
        self.search_query = query.to_string();
        if self.visible {
            let _ = self.render_ribbon();
        }
    }

    /// 按搜索关键词筛选 Explorer / 收藏夹 / 最近目录（大小写不敏感多词匹配）。
    pub fn filtered_folders(&self) -> Vec<RibbonFolderPill> {
        let tokens: Vec<String> = self
            .search_query
            .split_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let matches_query = |path: &str, label: &str| -> bool {
            if tokens.is_empty() {
                return true;
            }
            let hay = format!("{} {}", label.to_ascii_lowercase(), path.to_ascii_lowercase());
            tokens.iter().all(|t| hay.contains(t))
        };

        let mut out = Vec::new();
        for (idx, path) in self.explorer_folders.iter().enumerate() {
            let label = folder_display_name(path);
            if matches_query(path, &label) {
                out.push(RibbonFolderPill {
                    kind: RibbonFolderKind::Explorer,
                    index: idx,
                    label,
                    path: path.clone(),
                });
            }
        }
        for (idx, path) in self.favorite_folders.iter().enumerate() {
            let label = folder_display_name(path);
            if matches_query(path, &label) {
                out.push(RibbonFolderPill {
                    kind: RibbonFolderKind::Favorite,
                    index: idx,
                    label,
                    path: path.clone(),
                });
            }
        }
        for (idx, path) in self.recent_folders.iter().enumerate() {
            let label = folder_display_name(path);
            if matches_query(path, &label) {
                out.push(RibbonFolderPill {
                    kind: RibbonFolderKind::Recent,
                    index: idx,
                    label,
                    path: path.clone(),
                });
            }
        }
        out
    }

    /// 返回 `[最近 N ▾]` 角标去重总条数（完整包含 `app_last` + `recent` + `system_recent`，上限 99）。
    pub fn effective_recent_count(&self) -> usize {
        let (app_mru, sys_rec) = self.build_recent_menu_sections();
        (app_mru.len() + sys_rec.len()).min(99)
    }

    pub fn to_scene_model(&self, scale: f32) -> DialogRibbonSceneModel {
        // 将 app_last + recent + system_recent 去重合并进 recent_folders 供纯渲染层计算准确角标数，
        // 同时 100% 保持 DialogRibbonSceneModel 既有公开字段不变以兼容离线快照调用方。
        let (app_mru, sys_rec) = self.build_recent_menu_sections();
        let mut combined_recent = app_mru;
        combined_recent.extend(sys_rec);
        DialogRibbonSceneModel {
            mode: self.mode,
            current_folder: self.current_folder.clone(),
            explorer_folders: self.explorer_folders.clone(),
            favorite_folders: self.favorite_folders.clone(),
            recent_folders: combined_recent,
            pinned: self.pinned,
            collapsed: self.collapsed,
            search_open: self.search_open,
            search_query: self.search_query.clone(),
            hovered_button: self.hovered_button.clone(),
            current_starred: self.is_current_starred(),
            scale,
        }
    }

    pub fn attach_and_show(
        &mut self,
        dialog_hwnd: usize,
        dialog_rect: RectI,
        work_area: RectI,
        mode: DialogMode,
        ribbon_position: &str,
    ) {
        // DR-03: 用户主动点击关闭 X 后，同一对话框销毁前绝不因移动/重获焦而死灰复燃
        if dialog_hwnd != 0 && dialog_hwnd == self.dismissed_dialog_hwnd {
            return;
        }
        if self.dismissed_dialog_hwnd != 0 && dialog_hwnd != self.dismissed_dialog_hwnd {
            let prev_h = HWND(self.dismissed_dialog_hwnd as *mut c_void);
            if !unsafe { IsWindow(Some(prev_h)).as_bool() } || dialog_hwnd != 0 {
                self.dismissed_dialog_hwnd = 0;
            }
        }

        let visual_rect = resolve_visual_dialog_bounds(dialog_hwnd, dialog_rect);
        self.target_dialog_hwnd = dialog_hwnd;
        self.mode = mode;
        self.last_dialog_rect = visual_rect;
        self.last_work_area = if work_area.is_valid() {
            work_area
        } else {
            query_monitor_work_area_for_rect(visual_rect)
        };
        self.last_ribbon_position = if ribbon_position.trim().is_empty() {
            "top-right".to_string()
        } else {
            ribbon_position.to_string()
        };
        self.visible = true;
        let _ = self.recompute_rect_and_render();
    }

    /// 用户主动点击关闭 X：无论是否钉选一律强制关闭并记录 `dismissed_dialog_hwnd`（DR-03）。
    pub fn dismiss_for_current_dialog(&mut self) {
        let dlg = self.target_dialog_hwnd;
        if dlg != 0 {
            self.dismissed_dialog_hwnd = dlg;
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global()
                    .notify_host("dialog.ribbonDismissed", json!({ "hwnd": dlg }));
            }
        }
        self.hide();
    }

    fn recompute_rect_and_render(&mut self) -> Result<(), String> {
        let dialog_rect = self.last_dialog_rect;
        let work_area = self.last_work_area;
        let scale = overlay_effective_scale_for_point((dialog_rect.left, dialog_rect.top));

        // DR-04: 顶部停靠高度收紧至 26 DIP（底栏外缘 28 DIP），严密贴合 Win11 标题栏不遮地址栏
        let is_bottom = self
            .last_ribbon_position
            .to_ascii_lowercase()
            .starts_with("bottom");
        let base_h = if is_bottom {
            28.0
        } else {
            RIBBON_TOP_HEIGHT_DIP
        };
        let ribbon_h = (base_h * scale).round().max(22.0) as i32;

        let dlg_sr = DialogScreenRect::new(
            dialog_rect.left,
            dialog_rect.top,
            dialog_rect.right,
            dialog_rect.bottom,
        );
        let work_sr = DialogScreenRect::new(
            work_area.left,
            work_area.top,
            work_area.right,
            work_area.bottom,
        );

        let min_probe_w = (64.0 * scale).round() as i32;
        let probe = compute_safe_ribbon_placement(
            dlg_sr,
            work_sr,
            scale,
            min_probe_w,
            ribbon_h,
            &self.last_ribbon_position,
        );
        let avail_w = probe.max_available_width.max(min_probe_w);

        // P0-DR-4: 按实际按钮宽紧贴裁切（彻底告别硬写 460*s 右侧大片空条遮挡标题栏！）
        let model = self.to_scene_model(scale);
        let i18n = OverlayI18n::global();
        let measured_w = with_overlay_gfx(|gfx| {
            compute_preferred_ribbon_width_px(Some(gfx), &model, avail_w as f32, i18n)
        })
        .unwrap_or_else(|| compute_preferred_ribbon_width_px(None, &model, avail_w as f32, i18n));
        let eff_w = (measured_w.ceil() as i32).clamp(min_probe_w, avail_w);

        let placement = compute_safe_ribbon_placement(
            dlg_sr,
            work_sr,
            scale,
            eff_w,
            ribbon_h,
            &self.last_ribbon_position,
        );
        let final_x = placement.x;
        let final_y = if placement.fits {
            placement.y
        } else {
            (dialog_rect.top + 3).clamp(
                work_area.top + 2,
                (work_area.bottom - ribbon_h - 2).max(work_area.top + 2),
            )
        };
        self.ribbon_rect = RectI::new(final_x, final_y, final_x + eff_w, final_y + ribbon_h);
        self.render_ribbon()
    }

    fn hide_tooltip_window(&self) {
        if self.tooltip_hwnd_raw != 0 {
            hide_native_window("dialog_ribbon_tooltip", self.tooltip_hwnd_raw);
        }
    }

    /// 以纯 Direct2D 微晶玻璃气泡刷新当前悬停按钮 Tooltip（支持快捷键键帽分离、长路径折行、High-DPI 缩放与工作区防裁切）。
    fn present_tooltip_bubble(&mut self, utf8_tip: &str) {
        let trimmed = utf8_tip.trim();
        if trimmed.is_empty() || !self.visible || self.hwnd_raw == 0 || cfg!(test) {
            self.hide_tooltip_window();
            return;
        }
        let scale = overlay_effective_scale_for_point((self.ribbon_rect.left, self.ribbon_rect.top))
            .clamp(0.75, 4.0);
        let i18n = OverlayI18n::global();
        let (label, shortcut) = split_tooltip_shortcut(trimmed);
        let multiline = shortcut.is_none()
            && (label.contains('\\') || label.contains('/') || label.chars().count() > 28);
        let max_w_dip = if multiline { 420.0 } else { 320.0 };
        let Some((tip_w, tip_h)) = with_overlay_gfx(|gfx| {
            measure_floating_tooltip_d2d(gfx, label, shortcut, scale, 11.8, multiline, max_w_dip, i18n)
        })
        .flatten() else {
            self.hide_tooltip_window();
            return;
        };

        let anchor_local = self
            .hovered_button
            .as_ref()
            .and_then(|id| self.last_buttons.iter().find(|b| &b.id == id))
            .map(|b| b.rect)
            .unwrap_or_else(|| {
                RectF::from_xywh(
                    0.0,
                    0.0,
                    self.ribbon_rect.width().max(1) as f32,
                    self.ribbon_rect.height().max(1) as f32,
                )
            });
        let anchor_screen = RectF::new(
            self.ribbon_rect.left as f32 + anchor_local.left,
            self.ribbon_rect.top as f32,
            self.ribbon_rect.left as f32 + anchor_local.right,
            self.ribbon_rect.bottom as f32,
        );
        let work = query_monitor_work_area_for_rect(self.ribbon_rect);
        let margin = 8.0 * scale;
        let work_bounds = RectF::new(
            work.left as f32 + margin,
            work.top as f32 + margin,
            (work.right as f32 - margin).max(work.left as f32 + margin + tip_w),
            (work.bottom as f32 - margin).max(work.top as f32 + margin + tip_h),
        );
        let prefer_above = self
            .last_ribbon_position
            .to_ascii_lowercase()
            .starts_with("bottom");
        let tip_screen = compute_floating_tooltip_rect(
            tip_w,
            tip_h,
            anchor_screen,
            work_bounds,
            6.0 * scale,
            prefer_above,
        );
        let sp = floating_tooltip_shadow_pad_px(scale);
        let pop_rect = RectI::from_xywh(
            (tip_screen.left - sp).floor() as i32,
            (tip_screen.top - sp).floor() as i32,
            (tip_w + sp * 2.0).ceil() as i32,
            (tip_h + sp * 2.0).ceil() as i32,
        );

        let Ok(tt_hwnd) = ensure_layered_popup_window(
            &mut self.tooltip_hwnd_raw,
            CLASS_DIALOG_RIBBON_TOOLTIP,
            "Tools3000 Dialog Ribbon Tooltip",
            Some(dialog_ribbon_tooltip_wnd_proc),
            IDC_ARROW,
            pop_rect,
            true,
            true,
            false,
            0,
        ) else {
            return;
        };
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(pop_rect, &snap);
        let _ = present_layered_glass_d2d_window(
            "dialog_ribbon_tooltip",
            tt_hwnd,
            pop_rect,
            0,
            252,
            true,
            Some(&bq),
            |gfx, rt, palette, _, _| {
                let local_tip = RectF::from_xywh(sp, sp, tip_w, tip_h);
                draw_floating_tooltip_at_rect_d2d(
                    gfx,
                    rt,
                    local_tip,
                    label,
                    shortcut,
                    scale,
                    11.8,
                    multiline,
                    palette,
                    OverlayI18n::global(),
                );
            },
        );
        apply_relative_z_order(
            tt_hwnd,
            self.hwnd_raw,
            pop_rect,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
    }

    fn sync_tooltip_geometry_and_theme(&mut self) {
        if self.current_tooltip_text.is_empty() || !self.visible {
            self.hide_tooltip_window();
            return;
        }
        let tip = self.current_tooltip_text.clone();
        self.present_tooltip_bubble(&tip);
    }

    /// DR-04: 刷新悬停按钮对应的微晶玻璃 Tooltip（含快捷键键帽分离与完整路径防裁切）。
    pub fn update_tooltip_text(&mut self, utf8_tip: &str) {
        if self.current_tooltip_text == utf8_tip {
            return;
        }
        self.current_tooltip_text = utf8_tip.to_string();
        self.present_tooltip_bubble(utf8_tip);
    }

    fn render_ribbon(&mut self) -> Result<(), String> {
        let rect = self.ribbon_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_DIALOG_RIBBON,
            "Tools3000 Dialog Ribbon",
            Some(dialog_ribbon_wnd_proc),
            IDC_HAND,
            rect,
            false,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let model = self.to_scene_model(scale);
        let pressed_id = self.pressed_button.clone();
        let hotkey_hint = self.inline_search_hotkey.clone();
        let i18n = OverlayI18n::global();
        let mut computed_buttons = Vec::new();
        let res = present_layered_glass_d2d_window(
            "dialog_ribbon_overlay",
            hwnd,
            rect,
            (rect.height() / 2).max(10),
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                computed_buttons = render_dialog_ribbon_scene_d2d_internal(
                    gfx,
                    rt,
                    bounds,
                    &model,
                    pressed_id.as_ref(),
                    &hotkey_hint,
                    palette,
                    style,
                    bg_ctx,
                    i18n,
                );
            },
        );
        self.last_buttons = computed_buttons;
        // DR-03: 渲染后立即将 Z-Order 纠正为相对目标对话框正上方（彻底剥离全局 WS_EX_TOPMOST）
        apply_relative_z_order(hwnd, self.target_dialog_hwnd, rect, SWP_SHOWWINDOW);
        self.sync_tooltip_geometry_and_theme();
        res
    }

    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<RibbonButtonId> {
        self.hit_test_with_tolerance(x_dip, y_dip, 2.0)
    }

    fn hit_test_with_tolerance(
        &self,
        x_dip: f32,
        y_dip: f32,
        tol: f32,
    ) -> Option<RibbonButtonId> {
        self.last_buttons
            .iter()
            .find(|b| {
                x_dip >= b.rect.left - tol
                    && x_dip <= b.rect.right + tol
                    && y_dip >= b.rect.top - tol
                    && y_dip <= b.rect.bottom + tol
            })
            .map(|b| b.id.clone())
    }

    pub fn tooltip_for_hit(&self, hit: &Option<RibbonButtonId>) -> String {
        let Some(id) = hit else {
            return String::new();
        };
        self.last_buttons
            .iter()
            .find(|b| &b.id == id)
            .map(|b| b.tooltip.clone())
            .unwrap_or_default()
    }

    /// 构建双段「最近位置」菜单条目（纯函数，供菜单渲染与单测共用）。
    pub fn build_recent_menu_sections(&self) -> (Vec<String>, Vec<String>) {
        let mut seen = HashSet::<String>::new();
        let mut app_and_mru = Vec::<String>::new();
        let mut push_unique = |target: &mut Vec<String>, p: &str| {
            let trimmed = p.trim();
            if trimmed.is_empty() {
                return;
            }
            let key = normalize_path_key(trimmed);
            if !key.is_empty() && seen.insert(key) {
                target.push(trimmed.to_string());
            }
        };
        if !self.app_last_folder.is_empty() {
            push_unique(&mut app_and_mru, &self.app_last_folder);
        }
        for p in &self.recent_folders {
            push_unique(&mut app_and_mru, p);
        }
        let mut sys_recent = Vec::<String>::new();
        for p in &self.system_recent_folders {
            push_unique(&mut sys_recent, p);
        }
        (app_and_mru, sys_recent)
    }

    /// 构建「工作区与收藏」合并去重目录清单（纯函数，供菜单渲染与单测共用）。
    pub fn build_workspace_menu_entries(&self) -> (Vec<String>, Vec<String>) {
        let mut seen = HashSet::<String>::new();
        let mut favs = Vec::<String>::new();
        for p in &self.favorite_folders {
            let trimmed = p.trim();
            let key = normalize_path_key(trimmed);
            if !trimmed.is_empty() && seen.insert(key) {
                favs.push(trimmed.to_string());
            }
        }
        let mut workspaces = Vec::<String>::new();
        for p in &self.workspace_folders {
            let trimmed = p.trim();
            let key = normalize_path_key(trimmed);
            if !trimmed.is_empty() && seen.insert(key) {
                workspaces.push(trimmed.to_string());
            }
        }
        (favs, workspaces)
    }

    fn build_recent_menu_snapshot(&self, anchor_rect: RectF) -> RecentMenuSnapshot {
        let (app_and_mru, sys_recent) = self.build_recent_menu_sections();
        let snap = OverlayThemeHub::global().snapshot();
        let scale = overlay_effective_scale_for_point((self.ribbon_rect.left, self.ribbon_rect.top));
        RecentMenuSnapshot {
            hwnd_raw: self.hwnd_raw,
            target_dialog_hwnd: self.target_dialog_hwnd,
            process_name: self.process_name.clone(),
            app_last_folder: self.app_last_folder.clone(),
            recent_mru: app_and_mru,
            sys_recent,
            anchor_rect,
            ribbon_width: self.ribbon_rect.width().max(1) as f32,
            ribbon_height: self.ribbon_rect.height().max(1) as f32,
            dpi_scale: scale,
            ribbon_position: self.last_ribbon_position.clone(),
            is_dark: snap.effective_dark,
            is_rtl: OverlayI18n::global().is_rtl(),
        }
    }

    fn build_workspace_menu_snapshot(&self, anchor_rect: RectF) -> WorkspaceMenuSnapshot {
        let (favorites, workspaces) = self.build_workspace_menu_entries();
        let snap = OverlayThemeHub::global().snapshot();
        let scale = overlay_effective_scale_for_point((self.ribbon_rect.left, self.ribbon_rect.top));
        WorkspaceMenuSnapshot {
            hwnd_raw: self.hwnd_raw,
            target_dialog_hwnd: self.target_dialog_hwnd,
            process_name: self.process_name.clone(),
            current_folder: self.current_folder.clone(),
            fixed_workspace: self.fixed_workspace.clone(),
            is_current_starred: self.is_current_starred(),
            favorites,
            workspaces,
            anchor_rect,
            ribbon_width: self.ribbon_rect.width().max(1) as f32,
            ribbon_height: self.ribbon_rect.height().max(1) as f32,
            dpi_scale: scale,
            ribbon_position: self.last_ribbon_position.clone(),
            is_dark: snap.effective_dark,
            is_rtl: OverlayI18n::global().is_rtl(),
        }
    }

    fn apply_native_menu_outcome(&mut self, outcome: NativeMenuOutcome) -> Option<RibbonAction> {
        self.menu_open = false;
        match outcome {
            NativeMenuOutcome::Cancelled => None,
            NativeMenuOutcome::NavigateFolder {
                target_dialog_hwnd,
                path,
            } => {
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": target_dialog_hwnd, "path": path }),
                );
                Some(RibbonAction::NavigateToFolder {
                    hwnd: target_dialog_hwnd,
                    path,
                })
            }
            NativeMenuOutcome::ToggleFavoriteCurrent {
                target_dialog_hwnd,
                path,
                remove,
            } => {
                if remove && !path.is_empty() {
                    let key = normalize_path_key(&path);
                    self.favorite_folders
                        .retain(|p| normalize_path_key(p) != key);
                    dispatch_dialog_rpc_async(
                        "dialog.removeFavorite",
                        json!({ "path": path, "hwnd": target_dialog_hwnd }),
                    );
                    if self.visible {
                        let _ = self.render_ribbon();
                    }
                    Some(RibbonAction::RemoveFavorite(path))
                } else {
                    if !path.is_empty() {
                        self.favorite_folders.insert(0, path.clone());
                    }
                    dispatch_dialog_rpc_async(
                        "dialog.addFavorite",
                        json!({ "path": path, "hwnd": target_dialog_hwnd }),
                    );
                    if self.visible {
                        let _ = self.render_ribbon();
                    }
                    Some(RibbonAction::AddFavorite(path))
                }
            }
            NativeMenuOutcome::PinAppWorkspace {
                target_dialog_hwnd,
                process_name,
                path,
            } => {
                if !path.is_empty() {
                    self.fixed_workspace = path.clone();
                }
                // P0-DR-2 修复：发送标准字段 `workspacePath` + `isFixed: true`（同时保留 `hwnd`），
                // 彻底根治旧版传 `path` 缺 `isFixed` 导致反向清空固定目录的严重缺陷！
                dispatch_dialog_rpc_async(
                    "dialog.setAppFixedWorkspace",
                    json!({
                        "processName": process_name,
                        "workspacePath": path,
                        "isFixed": true,
                        "hwnd": target_dialog_hwnd,
                    }),
                );
                Some(RibbonAction::SetAppFixedWorkspace { process_name, path })
            }
        }
    }

    fn restore_target_dialog_focus(&self) {
        if self.target_dialog_hwnd != 0 && !cfg!(test) {
            let dlg = HWND(self.target_dialog_hwnd as *mut c_void);
            if unsafe { IsWindow(Some(dlg)).as_bool() } {
                unsafe {
                    let _ = SetForegroundWindow(dlg);
                }
            }
        }
    }

    /// 阶段 1（持锁内执行）：仅修改丝带本地状态并构造需无锁执行的外部动作，绝不在持锁期调 `TrackPopupMenuEx`！
    fn prepare_click_dispatch(&mut self, btn_id: &RibbonButtonId) -> RibbonClickDispatch {
        let Some(btn) = self.last_buttons.iter().find(|b| &b.id == btn_id).cloned() else {
            return RibbonClickDispatch::None;
        };

        match btn.id {
            RibbonButtonId::SearchToggle => {
                if self.collapsed {
                    self.collapsed = false;
                }
                self.search_open = !self.search_open;
                let opening = self.search_open;
                if !opening {
                    self.search_query.clear();
                }
                if self.visible {
                    let _ = self.render_ribbon();
                }
                if opening {
                    RibbonClickDispatch::OpenSearchPopup {
                        target_dialog_hwnd: self.target_dialog_hwnd,
                        dialog_rect: self.last_dialog_rect,
                        ribbon_rect: self.ribbon_rect,
                        mode: self.mode,
                        local_ctx: self.build_local_search_context(),
                        initial_text: self.search_query.clone(),
                    }
                } else {
                    RibbonClickDispatch::CloseSearchPopup {
                        restore_focus: true,
                    }
                }
            }
            RibbonButtonId::CollapseToggle => {
                self.toggle_collapse();
                RibbonClickDispatch::Completed(RibbonAction::ToggleCollapse(self.collapsed))
            }
            RibbonButtonId::PinToggle => {
                self.toggle_pin();
                RibbonClickDispatch::Completed(RibbonAction::TogglePin(self.pinned))
            }
            RibbonButtonId::Close => {
                self.dismiss_for_current_dialog();
                RibbonClickDispatch::Completed(RibbonAction::Hide)
            }
            RibbonButtonId::Settings => {
                if OverlayIpcClient::global().has_pipe_session() {
                    let _ =
                        OverlayIpcClient::global().notify_host("dialog.openSettings", json!({}));
                }
                RibbonClickDispatch::Completed(RibbonAction::OpenSettings)
            }
            RibbonButtonId::CurrentFolderStar => {
                let path = self.current_folder.trim().to_string();
                if path.is_empty() {
                    return RibbonClickDispatch::None;
                }
                if self.is_current_starred() {
                    let key = normalize_path_key(&path);
                    self.favorite_folders
                        .retain(|p| normalize_path_key(p) != key);
                    dispatch_dialog_rpc_async("dialog.removeFavorite", json!({ "path": path }));
                    if self.visible {
                        let _ = self.render_ribbon();
                    }
                    RibbonClickDispatch::Completed(RibbonAction::RemoveFavorite(path))
                } else {
                    self.favorite_folders.insert(0, path.clone());
                    dispatch_dialog_rpc_async("dialog.addFavorite", json!({ "path": path }));
                    if self.visible {
                        let _ = self.render_ribbon();
                    }
                    RibbonClickDispatch::Completed(RibbonAction::AddFavorite(path))
                }
            }
            RibbonButtonId::RecentFolder(_) => {
                if self.hwnd_raw == 0 || cfg!(test) {
                    return RibbonClickDispatch::Completed(RibbonAction::OpenRecentMenu);
                }
                self.search_open = false;
                self.menu_open = true;
                RibbonClickDispatch::ShowNativeMenu(PendingNativeMenu::Recent(
                    self.build_recent_menu_snapshot(btn.rect),
                ))
            }
            RibbonButtonId::WorkspaceMenu => {
                if self.hwnd_raw == 0 || cfg!(test) {
                    return RibbonClickDispatch::Completed(RibbonAction::OpenWorkspaceMenu);
                }
                self.search_open = false;
                self.menu_open = true;
                RibbonClickDispatch::ShowNativeMenu(PendingNativeMenu::Workspace(
                    self.build_workspace_menu_snapshot(btn.rect),
                ))
            }
            RibbonButtonId::ExplorerFolder(idx) => {
                let Some(path) = self.explorer_folders.get(idx).cloned() else {
                    return RibbonClickDispatch::None;
                };
                let hwnd = self.target_dialog_hwnd;
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                self.restore_target_dialog_focus();
                RibbonClickDispatch::Completed(RibbonAction::NavigateToFolder { hwnd, path })
            }
            RibbonButtonId::FavoriteFolder(idx) => {
                let Some(path) = self.favorite_folders.get(idx).cloned() else {
                    return RibbonClickDispatch::None;
                };
                let hwnd = self.target_dialog_hwnd;
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                self.restore_target_dialog_focus();
                RibbonClickDispatch::Completed(RibbonAction::NavigateToFolder { hwnd, path })
            }
        }
    }

    /// 同步点击入口（保留供单测与离线调用；真实 Win32 WndProc 严守两阶段无锁调度防死锁）。
    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32) -> Option<RibbonAction> {
        let hit = self.hit_test(x_dip, y_dip)?;
        match self.prepare_click_dispatch(&hit) {
            RibbonClickDispatch::None => None,
            RibbonClickDispatch::Completed(act) => Some(act),
            RibbonClickDispatch::OpenSearchPopup {
                target_dialog_hwnd,
                dialog_rect,
                ribbon_rect,
                mode,
                local_ctx,
                initial_text,
            } => {
                if !cfg!(test)
                    && let Ok(mut sp) = global_dialog_search_popup().lock()
                {
                    sp.open_for_target(
                        target_dialog_hwnd,
                        dialog_rect,
                        Some(ribbon_rect),
                        mode,
                        false,
                        local_ctx,
                        &initial_text,
                    );
                }
                Some(RibbonAction::ToggleSearch(true))
            }
            RibbonClickDispatch::CloseSearchPopup { restore_focus } => {
                if let Ok(mut sp) = global_dialog_search_popup().lock() {
                    sp.close(restore_focus);
                }
                Some(RibbonAction::ToggleSearch(false))
            }
            RibbonClickDispatch::ShowNativeMenu(pending) => {
                let outcome = run_native_popup_menu_unlocked(pending);
                self.apply_native_menu_outcome(outcome)
            }
        }
    }

    pub fn hide(&mut self) {
        self.update_tooltip_text("");
        self.pressed_button = None;
        self.hovered_button = None;
        if let Ok(mut sp) = global_dialog_search_popup().lock() {
            sp.close(false);
        }
        if self.visible {
            self.visible = false;
            self.search_open = false;
            self.search_query.clear();
            hide_native_window("dialog_ribbon_overlay", self.hwnd_raw);
        }
    }

    pub fn destroy_tooltip_if_needed(&mut self) {
        if self.tooltip_hwnd_raw != 0 {
            let tt = HWND(self.tooltip_hwnd_raw as *mut c_void);
            unsafe {
                let _ = DestroyWindow(tt);
            }
            self.tooltip_hwnd_raw = 0;
        }
    }
}

fn dispatch_dialog_rpc_async(method: &'static str, payload: serde_json::Value) {
    if !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name(format!("t3k-dlg-rpc-{method}"))
        .spawn(move || {
            let _ = OverlayIpcClient::global().call_host_rpc_sync("dialog", method, payload, 1500);
        });
}

pub(super) unsafe extern "system" fn dialog_ribbon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // DR-03: 点击导航按钮绝不抢夺目标文件对话框前景焦点
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_SETCURSOR => {
            let mut cur_id = IDC_ARROW;
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = global_dialog_ribbon().try_lock()
                && g.hit_test(pt.x as f32, pt.y as f32).is_some()
            {
                cur_id = IDC_HAND;
            }
            if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                unsafe {
                    let _ = SetCursor(Some(cur));
                }
            }
            LRESULT(1)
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
            if let Ok(mut g) = global_dialog_ribbon().try_lock() {
                let hit = g.hit_test(x, y);
                let tip = g.tooltip_for_hit(&hit);
                if hit != g.hovered_button {
                    g.hovered_button = hit;
                    let _ = g.render_ribbon();
                }
                g.update_tooltip_text(&tip);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_dialog_ribbon().try_lock() {
                g.update_tooltip_text("");
                if g.hovered_button.is_some() {
                    g.hovered_button = None;
                    let _ = g.render_ribbon();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut captured = false;
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.update_tooltip_text("");
                let hit = g.hit_test(x, y);
                if hit.is_some() {
                    g.pressed_button = hit.clone();
                    g.hovered_button = hit;
                    let _ = g.render_ribbon();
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
            if let Ok(mut g) = global_dialog_ribbon().try_lock()
                && g.pressed_button.take().is_some()
            {
                let _ = g.render_ribbon();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;

            // 阶段 1（持锁）：验证容差内抬起并构造待执行动作，随即释放 MutexGuard！
            let dispatch = {
                if let Ok(mut g) = global_dialog_ribbon().lock() {
                    let pressed = g.pressed_button.take();
                    let s = overlay_effective_scale_for_point((g.ribbon_rect.left, g.ribbon_rect.top));
                    let tol = (6.0 * s).max(4.0);
                    let up_hit = g.hit_test_with_tolerance(x, y, tol);
                    let confirmed = match (&pressed, &up_hit) {
                        (Some(p), Some(u)) if p == u => Some(p.clone()),
                        (None, Some(u)) => Some(u.clone()),
                        _ => None,
                    };
                    if let Some(btn_id) = confirmed {
                        g.prepare_click_dispatch(&btn_id)
                    } else {
                        if pressed.is_some() && g.visible {
                            let _ = g.render_ribbon();
                        }
                        RibbonClickDispatch::None
                    }
                } else {
                    RibbonClickDispatch::None
                }
            };

            // 阶段 2（完全无锁）：弹出 TrackPopupMenuEx 或切换搜索弹窗，100% 根治重入自死锁！
            match dispatch {
                RibbonClickDispatch::ShowNativeMenu(pending) => {
                    // 点击其他按钮前收起搜索框
                    if let Ok(mut sp) = global_dialog_search_popup().lock()
                        && sp.visible
                    {
                        sp.close(false);
                    }
                    let outcome = run_native_popup_menu_unlocked(pending);
                    // 阶段 3（重新加锁）：应用菜单结果并复位 menu_open
                    if let Ok(mut g) = global_dialog_ribbon().lock() {
                        let _ = g.apply_native_menu_outcome(outcome);
                    }
                }
                RibbonClickDispatch::OpenSearchPopup {
                    target_dialog_hwnd,
                    dialog_rect,
                    ribbon_rect,
                    mode,
                    local_ctx,
                    initial_text,
                } => {
                    if let Ok(mut sp) = global_dialog_search_popup().lock() {
                        sp.open_for_target(
                            target_dialog_hwnd,
                            dialog_rect,
                            Some(ribbon_rect),
                            mode,
                            false,
                            local_ctx,
                            &initial_text,
                        );
                    }
                }
                RibbonClickDispatch::CloseSearchPopup { restore_focus } => {
                    if let Ok(mut sp) = global_dialog_search_popup().lock() {
                        sp.close(restore_focus);
                    }
                }
                RibbonClickDispatch::None | RibbonClickDispatch::Completed(_) => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.hide();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.dismiss_for_current_dialog();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn dialog_ribbon_tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::dialog_ribbon_menu::ribbon_dpi_font_px;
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
    fn ribbon_compact_layout_tight_width_menus_dismissed_and_rtl_align_work() {
        let mut ribbon = DialogRibbonOverlay::default();
        ribbon.set_extended_context(
            "Code.exe".to_string(),
            r"D:\LastUsed\Repo".to_string(),
            r"D:\Fixed\AppDir".to_string(),
            vec![r"C:\Users\Dev\Documents".to_string()],
            vec![r"D:\Workspaces\Rust".to_string()],
        );
        ribbon.set_folders(
            r"D:\Workspace\Tools3000Rust".to_string(),
            vec![r"C:\Users\Dev\Downloads".to_string()],
            vec![r"D:\Projects\Design".to_string()],
            vec![r"E:\Archive\2026".to_string()],
        );
        assert!(!ribbon.is_current_starred());

        // DR-01: 双段最近菜单与工作区菜单构建去重正确，且角标数含 app_last + recent + system_recent
        let (app_mru, sys_rec) = ribbon.build_recent_menu_sections();
        assert_eq!(app_mru.len(), 2);
        assert_eq!(sys_rec.len(), 1);
        assert_eq!(ribbon.effective_recent_count(), 3);
        let (favs, ws) = ribbon.build_workspace_menu_entries();
        assert_eq!(favs.len(), 1);
        assert_eq!(ws.len(), 1);

        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let model = ribbon.to_scene_model(1.0);
        assert_eq!(model.recent_folders.len(), 3);

        // P0-DR-4: 丝带宽度按实宽紧贴，明显小于旧硬编码 460px，绝不留右侧空条
        let tight_w = compute_preferred_ribbon_width_px(Some(&gfx), &model, 600.0, &i18n);
        assert!(
            tight_w > 180.0 && tight_w < 430.0,
            "tight ribbon width {tight_w} should hug actual buttons tightly"
        );

        let bounds = RectF::from_xywh(0.0, 0.0, tight_w.ceil(), RIBBON_TOP_HEIGHT_DIP);
        let pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");

        let mut laid_out = Vec::new();
        let img = crate::visual_snapshot::render_d2d_offscreen_premul(
            &gfx,
            tight_w.ceil() as u32,
            26,
            |rt| {
                laid_out = render_dialog_ribbon_scene_d2d(
                    &gfx,
                    rt,
                    bounds,
                    &model,
                    &pal,
                    FloatingOverlayStyle::Frosted,
                    None,
                    &i18n,
                );
            },
        )
        .expect("offscreen ribbon");
        assert_eq!(img.height(), 26);
        ribbon.last_buttons = laid_out;

        // 对齐 main 5 按钮精简布局：包含 Search/ExplorerSync/Recent/WorkspaceMenu/Close，移除冗余 PinToggle/CurrentFolderStar
        assert!(ribbon
            .last_buttons
            .iter()
            .any(|b| matches!(b.id, RibbonButtonId::SearchToggle) && b.tooltip.contains("Ctrl+G")));
        let recent_btn = ribbon
            .last_buttons
            .iter()
            .find(|b| matches!(b.id, RibbonButtonId::RecentFolder(_)))
            .expect("recent menu button");
        assert_eq!(recent_btn.badge_count, Some(3));
        assert!(ribbon
            .last_buttons
            .iter()
            .any(|b| matches!(b.id, RibbonButtonId::WorkspaceMenu)));
        assert!(!ribbon
            .last_buttons
            .iter()
            .any(|b| matches!(b.id, RibbonButtonId::PinToggle | RibbonButtonId::CurrentFolderStar)));

        // P0-DR-4: 搜索关闭回调必须同步复位 search_open 并清空查询
        ribbon.search_open = true;
        ribbon.search_query = "hello".to_string();
        ribbon.on_search_popup_closed();
        assert!(!ribbon.search_open);
        assert!(ribbon.search_query.is_empty());

        // P1-DR-1: 停靠位与 RTL 菜单对齐计算正确
        let (ra_right, _, _) = dialog_ribbon_menu::compute_popup_menu_align(
            "top-right",
            RectF::from_xywh(120.0, 2.0, 80.0, 22.0),
            300.0,
            false,
        );
        assert!(ra_right);
        let (ra_center_left, _, _) = dialog_ribbon_menu::compute_popup_menu_align(
            "top-center",
            RectF::from_xywh(10.0, 2.0, 80.0, 22.0),
            300.0,
            false,
        );
        assert!(!ra_center_left);
        let (ra_rtl, _, flags_rtl) = dialog_ribbon_menu::compute_popup_menu_align(
            "top-right",
            RectF::from_xywh(120.0, 2.0, 80.0, 22.0),
            300.0,
            true,
        );
        assert!(!ra_rtl);
        assert_ne!(flags_rtl & windows::Win32::UI::WindowsAndMessaging::TPM_LAYOUTRTL.0, 0);

        // P0-SYS-2: 200% DPI 字号随 dpi_scale 同步放大而非被 1.2 截顶
        let f100 = ribbon_dpi_font_px(12.0, 1.0);
        let f200 = ribbon_dpi_font_px(12.0, 2.0);
        assert!(f200 > f100 * 1.8, "200% DPI font {f200} must scale with dpi_scale (100%={f100})");

        // DR-03: 即使 pinned == true，点击 Close 也必须强制关闭并记住 dismissed_dialog_hwnd 防复弹
        let _ui = crate::native_win::lock_test_ui();
        ribbon.pinned = true;
        ribbon.attach_and_show(
            42,
            RectI::new(-1600, 120, -800, 720),
            RectI::new(-1920, 0, 0, 1040),
            DialogMode::SaveFile,
            "top-right",
        );
        assert!(ribbon.visible);

        let close_btn = ribbon
            .last_buttons
            .iter()
            .find(|b| b.id == RibbonButtonId::Close)
            .expect("close btn")
            .clone();
        let close_act =
            ribbon.handle_click_at(close_btn.rect.center().x, close_btn.rect.center().y);
        assert_eq!(close_act, Some(RibbonAction::Hide));
        assert!(!ribbon.visible);
        assert_eq!(ribbon.dismissed_dialog_hwnd, 42);

        // 同一对话框移动再次触发 showRibbon 绝不可死灰复燃
        ribbon.attach_and_show(
            42,
            RectI::new(-1590, 120, -790, 720),
            RectI::new(-1920, 0, 0, 1040),
            DialogMode::SaveFile,
            "top-right",
        );
        assert!(!ribbon.visible);

        // WM_MOUSEACTIVATE 必须返回 MA_NOACTIVATE
        let ma = unsafe {
            dialog_ribbon_wnd_proc(HWND::default(), WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0))
        };
        assert_eq!(ma.0, MA_NOACTIVATE as isize);

        crate::native_win::destroy_native_window("dialog_ribbon_overlay", &mut ribbon.hwnd_raw);
    }
}
