//! 对话框快捷路径丝带浮条 (`Tools3000_DialogRibbonOverlay`)。
//!
//! 1:1 复刻原版 `DialogRibbonOverlay.cpp` 并全量闭环 `DR-01~04`：
//! - **DR-01 原生二级下拉菜单**：`[最近 N ▾]` 弹出双段原生 `TrackPopupMenuEx` 菜单（当前应用上次位置 +
//!   Tools3000 MRU 历史 / Windows 系统最近访问位置）；`[工作区 ▾]` 弹出原生 `TrackPopupMenuEx` 菜单
//!   （`[+] 将当前目录加入常用工作区`、`[*] 为当前软件固定此目录`、全部用户收藏夹 + 聚合项目工作区）；
//! - **DR-02 独立 Listary 风格 IME 搜索浮层**：点击搜索按钮弹出 `DialogSearchPopupWindow`（480x360 DIP，
//!   真实 Win32 `EDIT` 控件完整支持中文 IME + 40ms 防抖全盘索引 + `decide_inline_search_action`）；
//! - **DR-03 相对 Z-Order 与关闭记忆**：绝不强设全局 `WS_EX_TOPMOST`（经 `apply_relative_z_order` 精准紧贴
//!   目标对话框 `GW_HWNDPREV` 之后），关闭 `X` 强制生效并记住 `dismissed_dialog_hwnd` 防移动复弹，
//!   通过 `DWMWA_EXTENDED_FRAME_BOUNDS` 消除 7px 不可见阴影偏移，`WM_MOUSEACTIVATE => MA_NOACTIVATE`；
//! - **DR-04 视觉精校**：彻底修复「最近」按钮双图标重影 Bug、顶栏停靠胶囊收紧至 26 DIP 贴合标题栏、
//!   补齐原生 `TOOLTIPS_CLASSW` 悬停完整路径提示。

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_dialog::{DialogMode, ScreenRect as DialogScreenRect, compute_safe_ribbon_placement};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, RectI, ThemePalette, VectorIconId,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_POP, TTM_UPDATETIPTEXTW, TTTOOLINFOW,
    TTS_ALWAYSTIP, TTS_NOPREFIX, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GW_HWNDPREV, GWL_EXSTYLE, GetCursorPos, GetWindow, GetWindowLongPtrW, GetWindowLongW,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IsWindow, LoadCursorW,
    MA_NOACTIVATE, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_NOREDRAW, SWP_SHOWWINDOW, SendMessageW, SetCursor,
    SetForegroundWindow, SetWindowLongW, SetWindowPos, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_TOPALIGN, TrackPopupMenuEx, WINDOW_STYLE, WM_CLOSE, WM_HELP, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SETCURSOR, WM_SYSCOMMAND,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::PCWSTR;

use super::dialog_search_popup::{DialogSearchLocalContext, global_dialog_search_popup};
use super::global_dialog_ribbon;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, render_vector_icon_d2d, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_glass_capsule_d2d,
    draw_icon_pill_button_d2d, draw_line, fill_rounded_rect, measure_text_width_dip,
    overlay_effective_scale_for_point, overlay_text_format, query_monitor_work_area_for_rect,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_DIALOG_RIBBON: &str = "Tools3000_DialogRibbonOverlay";

/// 顶部停靠胶囊标准高度（DR-04：收紧至 26 DIP 严丝合缝贴合 Win10/11 文件对话框标题栏）。
pub const RIBBON_TOP_HEIGHT_DIP: f32 = 26.0;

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
            last_buttons: Vec::new(),
            last_ribbon_position: "top-right".to_string(),
            last_dialog_rect: RectI::default(),
            last_work_area: RectI::default(),
        }
    }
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
        RectI::from(dwm_rc)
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

    /// 供 `ipc_dispatch.rs` 一站式消费完整 `dialog.showRibbon` payload 的推荐入口。
    pub fn apply_show_ribbon_payload(&mut self, payload: &serde_json::Value, work_area: RectI) {
        let parse_vec = |key: &str| -> Vec<String> {
            payload
                .get(key)
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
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

    pub fn toggle_search(&mut self) {
        if self.collapsed {
            self.collapsed = false;
        }
        self.search_open = !self.search_open;
        if self.search_open {
            let ctx = DialogSearchLocalContext {
                explorer_folders: self.explorer_folders.clone(),
                favorite_folders: self.favorite_folders.clone(),
                workspace_folders: self.workspace_folders.clone(),
                app_last_folder: self.app_last_folder.clone(),
                recent_folders: self.recent_folders.clone(),
                system_recent_folders: self.system_recent_folders.clone(),
            };
            if self.visible
                && !cfg!(test)
                && let Ok(mut sp) = global_dialog_search_popup().lock()
            {
                sp.open_for_dialog(
                    self.target_dialog_hwnd,
                    self.ribbon_rect,
                    self.mode,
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
            let _ = self.recompute_rect_and_render();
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

    pub fn to_scene_model(&self, scale: f32) -> DialogRibbonSceneModel {
        DialogRibbonSceneModel {
            mode: self.mode,
            current_folder: self.current_folder.clone(),
            explorer_folders: self.explorer_folders.clone(),
            favorite_folders: self.favorite_folders.clone(),
            recent_folders: self.recent_folders.clone(),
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

        let desired_w = if self.collapsed {
            (184.0 * scale).round() as i32
        } else {
            (460.0 * scale).round() as i32
        };
        // DR-04: 顶部停靠高度收紧至 26 DIP（底栏外缘 28 DIP），严密贴合 Win11 标题栏不遮地址栏
        let is_bottom = self.last_ribbon_position.to_ascii_lowercase().starts_with("bottom");
        let base_h = if is_bottom { 28.0 } else { RIBBON_TOP_HEIGHT_DIP };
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

        let probe = compute_safe_ribbon_placement(
            dlg_sr,
            work_sr,
            scale,
            desired_w.min(180),
            ribbon_h,
            &self.last_ribbon_position,
        );
        let avail_w = probe.max_available_width.max(160);
        let eff_w = desired_w.min(avail_w).max(148);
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

    fn ensure_native_tooltip_created(&mut self) {
        if self.hwnd_raw == 0 || self.tooltip_hwnd_raw != 0 || cfg!(test) {
            return;
        }
        let owner = HWND(self.hwnd_raw as *mut c_void);
        let Ok(hinst) = (unsafe { GetModuleHandleW(PCWSTR::null()) }) else {
            return;
        };
        let Ok(tt) = (unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX | TTS_ALWAYSTIP),
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                Some(hinst.into()),
                None,
            )
        }) else {
            return;
        };

        let mut empty_w = [0u16; 1];
        let mut ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_SUBCLASS,
            hwnd: owner,
            uId: 1,
            rect: RECT {
                left: 0,
                top: 0,
                right: 4096,
                bottom: 256,
            },
            hinst: hinst.into(),
            lpszText: windows::core::PWSTR(empty_w.as_mut_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = SendMessageW(
                tt,
                TTM_ADDTOOLW,
                Some(WPARAM(0)),
                Some(LPARAM((&mut ti as *mut TTTOOLINFOW) as isize)),
            );
        }
        self.tooltip_hwnd_raw = tt.0 as usize;
    }

    /// DR-04: 刷新悬停按钮对应的完整路径原生 Tooltip。
    pub fn update_tooltip_text(&mut self, utf8_tip: &str) {
        if self.current_tooltip_text == utf8_tip {
            return;
        }
        self.current_tooltip_text = utf8_tip.to_string();
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        self.ensure_native_tooltip_created();
        if self.tooltip_hwnd_raw == 0 {
            return;
        }
        let tt = HWND(self.tooltip_hwnd_raw as *mut c_void);
        let owner = HWND(self.hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(tt)).as_bool() && IsWindow(Some(owner)).as_bool() } {
            return;
        }
        let mut tip_w = to_wide_null(utf8_tip);
        let Ok(hinst) = (unsafe { GetModuleHandleW(PCWSTR::null()) }) else {
            return;
        };
        let mut ti = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            hwnd: owner,
            uId: 1,
            hinst: hinst.into(),
            lpszText: windows::core::PWSTR(tip_w.as_mut_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = SendMessageW(
                tt,
                TTM_UPDATETIPTEXTW,
                Some(WPARAM(0)),
                Some(LPARAM((&mut ti as *mut TTTOOLINFOW) as isize)),
            );
            if utf8_tip.is_empty() {
                let _ = SendMessageW(tt, TTM_POP, Some(WPARAM(0)), Some(LPARAM(0)));
            }
        }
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
                computed_buttons = render_dialog_ribbon_scene_d2d(
                    gfx,
                    rt,
                    bounds,
                    &model,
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
        res
    }

    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<RibbonButtonId> {
        self.last_buttons
            .iter()
            .find(|b| {
                x_dip >= b.rect.left - 2.0
                    && x_dip <= b.rect.right + 2.0
                    && y_dip >= b.rect.top - 2.0
                    && y_dip <= b.rect.bottom + 2.0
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

    /// DR-01: 弹出双段原生「最近位置」菜单 (`TrackPopupMenuEx`)，选中即导航并归还焦点给目标对话框。
    pub fn show_recent_popup_menu(&mut self, anchor_rect: RectF) -> Option<RibbonAction> {
        if self.hwnd_raw == 0 || cfg!(test) {
            return Some(RibbonAction::OpenRecentMenu);
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return None;
        };
        let i18n = OverlayI18n::global();
        let (app_and_mru, sys_recent) = self.build_recent_menu_sections();
        let mut cmd_paths: Vec<String> = Vec::new();
        const BASE_CMD: usize = 2000;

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
        let mut append_path = |path: &str| {
            let id = BASE_CMD + cmd_paths.len();
            let display = format!("{}  [{}]", folder_display_name(path), path);
            let w = to_wide_null(&escape_win32_menu_text(&display));
            unsafe {
                let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(w.as_ptr()));
            }
            cmd_paths.push(path.to_string());
        };

        if !app_and_mru.is_empty() {
            let hdr = if !self.process_name.is_empty() {
                i18n.tr_fmt(
                    "{0} 上次位置与历史记录",
                    "Last used in {0} & MRU",
                    &[&self.process_name],
                )
            } else {
                i18n.tr("最近使用的文件夹", "Recent folders")
            };
            append_header(&hdr);
            for p in &app_and_mru {
                append_path(p);
            }
        }
        if !sys_recent.is_empty() {
            if !app_and_mru.is_empty() {
                unsafe {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
            }
            append_header(&i18n.tr("Windows 系统最近访问位置", "Windows recent locations"));
            for p in &sys_recent {
                append_path(p);
            }
        }
        if cmd_paths.is_empty() {
            append_header(&i18n.tr("暂无最近使用的文件夹", "No recent folders yet"));
        }

        let mut pt = POINT {
            x: anchor_rect.left.round() as i32,
            y: (anchor_rect.bottom + 4.0).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
        }
        self.menu_open = true;
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY).0;
        let chosen = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
        unsafe {
            let _ = DestroyMenu(menu);
        }
        self.menu_open = false;

        self.restore_target_dialog_focus();
        let cmd_id = chosen.0 as usize;
        if cmd_id >= BASE_CMD && (cmd_id - BASE_CMD) < cmd_paths.len() {
            let path = cmd_paths[cmd_id - BASE_CMD].clone();
            let dlg = self.target_dialog_hwnd;
            dispatch_dialog_rpc_async(
                "dialog.navigateToFolder",
                json!({ "hwnd": dlg, "path": path }),
            );
            return Some(RibbonAction::NavigateToFolder { hwnd: dlg, path });
        }
        Some(RibbonAction::OpenRecentMenu)
    }

    /// DR-01: 弹出原生「工作区与收藏」菜单 (`TrackPopupMenuEx`)：
    /// `[+] 将当前目录加入常用工作区` + `[*] 为当前软件固定此目录` + 全部收藏夹 + 项目工作区目录。
    pub fn show_workspace_popup_menu(&mut self, anchor_rect: RectF) -> Option<RibbonAction> {
        if self.hwnd_raw == 0 || cfg!(test) {
            return Some(RibbonAction::OpenWorkspaceMenu);
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return None;
        };
        let i18n = OverlayI18n::global();
        const CMD_ADD_CURRENT: usize = 3001;
        const CMD_FIX_APP_WORKSPACE: usize = 3002;
        const CMD_PATH_BASE: usize = 3100;

        let cur_trimmed = self.current_folder.trim().to_string();
        if !cur_trimmed.is_empty() {
            let add_lbl = if self.is_current_starred() {
                i18n.tr("[-] 从常用工作区移除当前目录", "[-] Remove current folder from favorites")
            } else {
                i18n.tr("[+] 将当前目录加入常用工作区", "[+] Add current folder to workspace")
            };
            let w_add = to_wide_null(&escape_win32_menu_text(&add_lbl));
            unsafe {
                let _ = AppendMenuW(menu, MF_STRING, CMD_ADD_CURRENT, PCWSTR(w_add.as_ptr()));
            }

            let is_fixed = !self.fixed_workspace.is_empty()
                && normalize_path_key(&self.fixed_workspace) == normalize_path_key(&cur_trimmed);
            let fix_lbl = if !self.process_name.is_empty() {
                i18n.tr_fmt(
                    "[*] 为 {0} 固定此目录",
                    "[*] Pin this folder for {0}",
                    &[&self.process_name],
                )
            } else {
                i18n.tr("[*] 为当前软件固定此目录", "[*] Pin this folder for current app")
            };
            let w_fix = to_wide_null(&escape_win32_menu_text(&fix_lbl));
            unsafe {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING | if is_fixed { MF_CHECKED } else { MF_UNCHECKED },
                    CMD_FIX_APP_WORKSPACE,
                    PCWSTR(w_fix.as_ptr()),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }

        let (favs, workspaces) = self.build_workspace_menu_entries();
        let mut cmd_paths: Vec<String> = Vec::new();
        let mut append_path = |path: &str| {
            let id = CMD_PATH_BASE + cmd_paths.len();
            let display = format!("{}  [{}]", folder_display_name(path), path);
            let w = to_wide_null(&escape_win32_menu_text(&display));
            unsafe {
                let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(w.as_ptr()));
            }
            cmd_paths.push(path.to_string());
        };

        for p in &favs {
            append_path(p);
        }
        if !workspaces.is_empty() {
            if !favs.is_empty() {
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
            for p in &workspaces {
                append_path(p);
            }
        }
        if cmd_paths.is_empty() && cur_trimmed.is_empty() {
            let empty_w = to_wide_null(&i18n.tr("暂无常用工作区", "No favorites yet"));
            unsafe {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING | MF_GRAYED | MF_DISABLED,
                    0,
                    PCWSTR(empty_w.as_ptr()),
                );
            }
        }

        let mut pt = POINT {
            x: anchor_rect.right.round() as i32,
            y: (anchor_rect.bottom + 4.0).round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
        }
        self.menu_open = true;
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let flags = (TPM_RIGHTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY).0;
        let chosen = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
        unsafe {
            let _ = DestroyMenu(menu);
        }
        self.menu_open = false;

        self.restore_target_dialog_focus();
        let cmd_id = chosen.0 as usize;
        if cmd_id == CMD_ADD_CURRENT && !cur_trimmed.is_empty() {
            if self.is_current_starred() {
                let key = normalize_path_key(&cur_trimmed);
                self.favorite_folders.retain(|p| normalize_path_key(p) != key);
                dispatch_dialog_rpc_async("dialog.removeFavorite", json!({ "path": cur_trimmed }));
                let _ = self.render_ribbon();
                return Some(RibbonAction::RemoveFavorite(cur_trimmed));
            }
            self.favorite_folders.insert(0, cur_trimmed.clone());
            dispatch_dialog_rpc_async("dialog.addFavorite", json!({ "path": cur_trimmed }));
            let _ = self.render_ribbon();
            return Some(RibbonAction::AddFavorite(cur_trimmed));
        }
        if cmd_id == CMD_FIX_APP_WORKSPACE && !cur_trimmed.is_empty() {
            self.fixed_workspace = cur_trimmed.clone();
            let proc_name = self.process_name.clone();
            dispatch_dialog_rpc_async(
                "dialog.setAppFixedWorkspace",
                json!({
                    "processName": proc_name,
                    "path": cur_trimmed,
                    "hwnd": self.target_dialog_hwnd,
                }),
            );
            return Some(RibbonAction::SetAppFixedWorkspace {
                process_name: proc_name,
                path: cur_trimmed,
            });
        }
        if cmd_id >= CMD_PATH_BASE && (cmd_id - CMD_PATH_BASE) < cmd_paths.len() {
            let path = cmd_paths[cmd_id - CMD_PATH_BASE].clone();
            let dlg = self.target_dialog_hwnd;
            dispatch_dialog_rpc_async(
                "dialog.navigateToFolder",
                json!({ "hwnd": dlg, "path": path }),
            );
            return Some(RibbonAction::NavigateToFolder { hwnd: dlg, path });
        }
        Some(RibbonAction::OpenWorkspaceMenu)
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

    /// 执行丝带按钮点击逻辑（含二级原生菜单、独立搜索窗、收藏星标同步与强制关闭记忆）。
    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32) -> Option<RibbonAction> {
        let btn = self
            .last_buttons
            .iter()
            .find(|b| {
                x_dip >= b.rect.left - 2.0
                    && x_dip <= b.rect.right + 2.0
                    && y_dip >= b.rect.top - 2.0
                    && y_dip <= b.rect.bottom + 2.0
            })?
            .clone();

        let action = match btn.id {
            RibbonButtonId::SearchToggle => {
                self.toggle_search();
                RibbonAction::ToggleSearch(self.search_open)
            }
            RibbonButtonId::CollapseToggle => {
                self.toggle_collapse();
                RibbonAction::ToggleCollapse(self.collapsed)
            }
            RibbonButtonId::PinToggle => {
                self.toggle_pin();
                RibbonAction::TogglePin(self.pinned)
            }
            RibbonButtonId::Close => {
                // DR-03: 无论是否 pinned 均强制关闭并记住 dismissed_dialog_hwnd
                self.dismiss_for_current_dialog();
                RibbonAction::Hide
            }
            RibbonButtonId::Settings => {
                if OverlayIpcClient::global().has_pipe_session() {
                    let _ = OverlayIpcClient::global().notify_host("dialog.openSettings", json!({}));
                }
                RibbonAction::OpenSettings
            }
            RibbonButtonId::CurrentFolderStar => {
                let path = self.current_folder.trim().to_string();
                if path.is_empty() {
                    return None;
                }
                if self.is_current_starred() {
                    let key = normalize_path_key(&path);
                    self.favorite_folders.retain(|p| normalize_path_key(p) != key);
                    dispatch_dialog_rpc_async("dialog.removeFavorite", json!({ "path": path }));
                    if self.visible {
                        let _ = self.render_ribbon();
                    }
                    RibbonAction::RemoveFavorite(path)
                } else {
                    self.favorite_folders.insert(0, path.clone());
                    dispatch_dialog_rpc_async("dialog.addFavorite", json!({ "path": path }));
                    if self.visible {
                        let _ = self.render_ribbon();
                    }
                    RibbonAction::AddFavorite(path)
                }
            }
            RibbonButtonId::RecentFolder(_) => {
                return self.show_recent_popup_menu(btn.rect);
            }
            RibbonButtonId::WorkspaceMenu => {
                return self.show_workspace_popup_menu(btn.rect);
            }
            RibbonButtonId::ExplorerFolder(idx) => {
                let path = self.explorer_folders.get(idx)?.clone();
                let hwnd = self.target_dialog_hwnd;
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                self.restore_target_dialog_focus();
                RibbonAction::NavigateToFolder { hwnd, path }
            }
            RibbonButtonId::FavoriteFolder(idx) => {
                let path = self.favorite_folders.get(idx)?.clone();
                let hwnd = self.target_dialog_hwnd;
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                self.restore_target_dialog_focus();
                RibbonAction::NavigateToFolder { hwnd, path }
            }
        };
        Some(action)
    }

    pub fn hide(&mut self) {
        self.update_tooltip_text("");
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

/// 纯函数：计算紧凑丝带胶囊内所有可见交互按钮的物理/DIP 布局（对齐 `main`：`[搜索] [当前Explorer] [最近 N ▾] [工作区 ▾] [星标] [钉选] [关闭]`）。
pub fn compute_dialog_ribbon_layout(
    gfx: &SharedGraphics,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    i18n: &OverlayI18n,
) -> Vec<RibbonButtonRect> {
    let s = model.scale.clamp(0.85, 3.0);
    let pad_x = 4.0 * s;
    let gap = 3.0 * s;
    let h = bounds.height();
    let btn_h = (h - 4.0 * s).clamp(18.0, 28.0 * s);
    let btn_y = bounds.top + (h - btn_h) * 0.5;
    let icon_btn_w = (btn_h + 2.0 * s).min(26.0 * s);
    let is_rtl = i18n.is_rtl();

    let mut items_ltr = Vec::<RibbonButtonRect>::new();
    let fmt_opt = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        11.8 * s.min(1.25),
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    )
    .ok();

    let measure = |txt: &str| -> f32 {
        if let Some(ref fmt) = fmt_opt {
            measure_text_width_dip(&gfx.dwrite_factory, txt, fmt)
        } else {
            (txt.chars().count() as f32) * 7.5 * s
        }
    };

    // 右侧固定控制区预留宽度：Star(当前目录) + Pin + Close
    let has_star = !model.current_folder.trim().is_empty() && !model.collapsed;
    let mut right_ctrl_count = 2usize; // Pin + Close
    if has_star {
        right_ctrl_count += 1;
    }
    let right_reserve = (right_ctrl_count as f32) * icon_btn_w
        + (right_ctrl_count.saturating_sub(1) as f32) * gap
        + pad_x;
    let mut cursor_x = bounds.left + pad_x;
    let max_left_x = (bounds.right - right_reserve - gap).max(cursor_x + 40.0);

    // 1. 搜索按钮（点击弹出独立 IME 搜索浮窗 `Tools3000_DialogSearchPopup`）
    if !model.collapsed {
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::SearchToggle,
            rect: RectF::from_xywh(cursor_x, btn_y, icon_btn_w, btn_h),
            icon: Some(VectorIconId::ActionSearch),
            label: String::new(),
            tooltip: i18n.tr("极速搜索文件与目录...", "Quick search files & folders..."),
            accent_primary: false,
            active: model.search_open,
            badge_count: None,
        });
        cursor_x += icon_btn_w + gap;
    }

    if model.collapsed {
        let title = i18n.tr("快捷路径跳转", "Quick Jump");
        let title_w = (measure(&title) + 26.0 * s).min((max_left_x - cursor_x).max(60.0));
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::CollapseToggle,
            rect: RectF::from_xywh(cursor_x, btn_y, title_w, btn_h),
            icon: Some(VectorIconId::ActionFolder),
            label: title,
            tooltip: i18n.tr("展开丝带", "Expand Ribbon"),
            accent_primary: true,
            active: true,
            badge_count: None,
        });
    } else {
        // 2. 当前活跃 Explorer 快捷跳（主高亮胶囊）
        if let Some(first_exp) = model.explorer_folders.first() {
            let lbl = folder_display_name(first_exp);
            let pill_w = (measure(&lbl) + 34.0 * s).clamp(64.0 * s, 148.0 * s);
            if cursor_x + pill_w <= max_left_x {
                items_ltr.push(RibbonButtonRect {
                    id: RibbonButtonId::ExplorerFolder(0),
                    rect: RectF::from_xywh(cursor_x, btn_y, pill_w, btn_h),
                    icon: Some(VectorIconId::ActionFolder),
                    label: lbl,
                    tooltip: first_exp.clone(),
                    accent_primary: true,
                    active: true,
                    badge_count: None,
                });
                cursor_x += pill_w + gap;
            }
        }

        // 3. [最近 N ▾] 二级原生下拉菜单胶囊（为左图标 21 + 右数字角标 20 + 下拉箭 14 留足空间防中文截断）
        let recent_lbl = i18n.tr("最近", "Recent");
        let recent_count = model.recent_folders.len().min(99);
        let badge = (recent_count > 0).then_some(recent_count);
        let extra = if badge.is_some() { 68.0 * s } else { 44.0 * s };
        let min_w = if badge.is_some() { 86.0 * s } else { 68.0 * s };
        let recent_w = (measure(&recent_lbl) + extra).clamp(min_w, 140.0 * s);
        if cursor_x + recent_w <= max_left_x {
            items_ltr.push(RibbonButtonRect {
                id: RibbonButtonId::RecentFolder(0),
                rect: RectF::from_xywh(cursor_x, btn_y, recent_w, btn_h),
                icon: Some(VectorIconId::ActionFolder),
                label: recent_lbl,
                tooltip: i18n.tr("最近使用的文件夹（展开菜单）", "Recent folders menu"),
                accent_primary: false,
                active: false,
                badge_count: badge,
            });
            cursor_x += recent_w + gap;
        }

        // 4. [工作区 ▾] 二级原生下拉菜单胶囊（含收藏夹 + 固定当前软件工作区 + 项目目录）
        let ws_lbl = i18n.tr("工作区", "Workspace");
        let ws_w = (measure(&ws_lbl) + 38.0 * s).clamp(70.0 * s, 128.0 * s);
        if cursor_x + ws_w <= max_left_x {
            items_ltr.push(RibbonButtonRect {
                id: RibbonButtonId::WorkspaceMenu,
                rect: RectF::from_xywh(cursor_x, btn_y, ws_w, btn_h),
                icon: Some(VectorIconId::ActionStarFilled),
                label: ws_lbl,
                tooltip: i18n.tr("收藏与常用工作区菜单", "Favorites & workspace menu"),
                accent_primary: false,
                active: false,
                badge_count: None,
            });
        }
    }

    // 5. 右侧固定操作图标组
    let mut right_x = bounds.right - pad_x;
    let push_right = |items: &mut Vec<RibbonButtonRect>,
                      rx: &mut f32,
                      id: RibbonButtonId,
                      icon: VectorIconId,
                      tip: String,
                      active: bool| {
        let left = *rx - icon_btn_w;
        items.push(RibbonButtonRect {
            id,
            rect: RectF::from_xywh(left, btn_y, icon_btn_w, btn_h),
            icon: Some(icon),
            label: String::new(),
            tooltip: tip,
            accent_primary: false,
            active,
            badge_count: None,
        });
        *rx = left - gap;
    };

    push_right(
        &mut items_ltr,
        &mut right_x,
        RibbonButtonId::Close,
        VectorIconId::ActionClose,
        i18n.tr("关闭当前对话框快捷条", "Close ribbon for this dialog"),
        false,
    );
    push_right(
        &mut items_ltr,
        &mut right_x,
        RibbonButtonId::PinToggle,
        VectorIconId::ActionPin,
        i18n.tr("钉选丝带", "Pin Ribbon"),
        model.pinned,
    );
    if has_star {
        push_right(
            &mut items_ltr,
            &mut right_x,
            RibbonButtonId::CurrentFolderStar,
            if model.current_starred {
                VectorIconId::ActionStarFilled
            } else {
                VectorIconId::ActionStar
            },
            if model.current_folder.is_empty() {
                i18n.tr("收藏当前目录", "Star current folder")
            } else {
                model.current_folder.clone()
            },
            model.current_starred,
        );
    }

    if is_rtl {
        for item in &mut items_ltr {
            item.rect = rtl_rect(bounds, item.rect, true);
        }
    }
    items_ltr
}

fn draw_small_down_chevron(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    half_w: f32,
    color: ColorF,
) {
    let p1 = t3k_graphics::PointF::new(cx - half_w, cy - half_w * 0.45);
    let p2 = t3k_graphics::PointF::new(cx, cy + half_w * 0.55);
    let p3 = t3k_graphics::PointF::new(cx + half_w, cy - half_w * 0.45);
    draw_line(rt, p1, p2, 1.25, color);
    draw_line(rt, p2, p3, 1.25, color);
}

/// 纯 D2D 场景渲染函数：同时服务实机 `DialogRibbonOverlay` HWND 与 `--snapshot-phase4` 离线快照。
#[allow(clippy::too_many_arguments)]
pub fn render_dialog_ribbon_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<RibbonButtonRect> {
    if !bounds.is_valid() {
        return Vec::new();
    }
    let radius = (bounds.height() * 0.5).max(8.0);
    draw_glass_capsule_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);

    let buttons = compute_dialog_ribbon_layout(gfx, bounds, model, i18n);
    let s = model.scale.clamp(0.85, 3.0);
    let font_sz = (11.8 * s.min(1.2)).max(11.8);
    let is_rtl = i18n.is_rtl();

    for (idx, btn) in buttons.iter().enumerate() {
        let hovered = model.hovered_button.as_ref() == Some(&btn.id);
        let pill_r = (btn.rect.height() * 0.5).min(11.0 * s);

        // DR-04 核心修复：带角标的「最近」按钮外层底板绝不传 icon（传 None），杜绝双文件夹图标重影！
        if let Some(count) = btn.badge_count {
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: btn.rect,
                    radius: pill_r,
                    icon: None,
                    label: None,
                    hovered,
                    active: btn.active,
                    font_size_dip: font_sz,
                    icon_size_dip: 12.5 * s.min(1.2),
                    ..Default::default()
                },
                palette,
                i18n,
            );
            let badge_w = 20.0 * s;
            let badge_h = (btn.rect.height() - 4.0 * s).max(14.0);
            let chev_reserve = 11.0 * s;
            let badge_x_ltr = btn.rect.right - chev_reserve - badge_w - 3.0 * s;
            let badge_rc = rtl_rect(
                btn.rect,
                RectF::from_xywh(
                    badge_x_ltr,
                    btn.rect.top + (btn.rect.height() - badge_h) * 0.5,
                    badge_w,
                    badge_h,
                ),
                is_rtl,
            );
            let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionFolder,
                rtl_rect(
                    btn.rect,
                    RectF::from_xywh(
                        btn.rect.left + 6.0 * s,
                        btn.rect.top + (btn.rect.height() - 12.0 * s) * 0.5,
                        12.0 * s,
                        12.0 * s,
                    ),
                    is_rtl,
                ),
                fg,
                None,
            );
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                font_sz,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let text_rc = rtl_rect(
                    btn.rect,
                    RectF::from_xywh(
                        btn.rect.left + 21.0 * s,
                        btn.rect.top,
                        (badge_x_ltr - btn.rect.left - 23.0 * s).max(12.0),
                        btn.rect.height(),
                    ),
                    is_rtl,
                );
                draw_dwrite_text(rt, &btn.label, &fmt, text_rc, fg);
            }
            draw_badge_pill_d2d(
                gfx,
                rt,
                badge_rc,
                badge_h * 0.5,
                &count.to_string(),
                palette.accent_soft_bg,
                Some(palette.accent_border),
                palette.accent_text,
                11.8,
                i18n,
            );
            let chev_cx = if is_rtl {
                btn.rect.left + 6.5 * s
            } else {
                btn.rect.right - 6.5 * s
            };
            draw_small_down_chevron(
                rt,
                chev_cx,
                btn.rect.top + btn.rect.height() * 0.5,
                3.0 * s,
                palette.secondary_text,
            );
            continue;
        }

        // 「工作区 ▾」下拉胶囊（右侧绘制小下箭头指示原生二级菜单）
        if matches!(btn.id, RibbonButtonId::WorkspaceMenu) {
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: btn.rect,
                    radius: pill_r,
                    icon: None,
                    label: None,
                    hovered,
                    active: btn.active,
                    font_size_dip: font_sz,
                    icon_size_dip: 12.5 * s.min(1.2),
                    ..Default::default()
                },
                palette,
                i18n,
            );
            let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionStarFilled,
                rtl_rect(
                    btn.rect,
                    RectF::from_xywh(
                        btn.rect.left + 6.0 * s,
                        btn.rect.top + (btn.rect.height() - 12.0 * s) * 0.5,
                        12.0 * s,
                        12.0 * s,
                    ),
                    is_rtl,
                ),
                ColorF::from_hex(0xF59E0B, 1.0),
                None,
            );
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                font_sz,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let text_rc = rtl_rect(
                    btn.rect,
                    RectF::from_xywh(
                        btn.rect.left + 21.0 * s,
                        btn.rect.top,
                        (btn.rect.width() - 32.0 * s).max(16.0),
                        btn.rect.height(),
                    ),
                    is_rtl,
                );
                draw_dwrite_text(rt, &btn.label, &fmt, text_rc, fg);
            }
            let chev_cx = if is_rtl {
                btn.rect.left + 6.5 * s
            } else {
                btn.rect.right - 6.5 * s
            };
            draw_small_down_chevron(
                rt,
                chev_cx,
                btn.rect.top + btn.rect.height() * 0.5,
                3.0 * s,
                palette.secondary_text,
            );
            continue;
        }

        let accent_override = if btn.accent_primary {
            Some(palette.accent)
        } else if matches!(btn.id, RibbonButtonId::CurrentFolderStar) && model.current_starred {
            Some(ColorF::from_hex(0xF59E0B, 1.0))
        } else {
            None
        };

        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: btn.rect,
                radius: pill_r,
                icon: btn.icon,
                label: if btn.label.is_empty() {
                    None
                } else {
                    Some(btn.label.as_str())
                },
                hovered,
                active: btn.active,
                accent_override,
                font_size_dip: font_sz,
                icon_size_dip: 13.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );

        if btn.accent_primary && idx + 1 < buttons.len() {
            let div_x = if is_rtl {
                btn.rect.left - 1.5 * s
            } else {
                btn.rect.right + 1.5 * s
            };
            draw_line(
                rt,
                t3k_graphics::PointF::new(div_x, bounds.top + 5.0 * s),
                t3k_graphics::PointF::new(div_x, bounds.bottom - 5.0 * s),
                1.0,
                palette.divider,
            );
        }
    }

    let _ = fill_rounded_rect;
    buttons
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
                && let Ok(g) = global_dialog_ribbon().lock()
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
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                let hit = g.hit_test(x, y);
                let tip = g.tooltip_for_hit(&hit);
                g.update_tooltip_text(&tip);
                if hit != g.hovered_button {
                    g.hovered_button = hit;
                    let _ = g.render_ribbon();
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.update_tooltip_text("");
                if g.hovered_button.is_some() {
                    g.hovered_button = None;
                    let _ = g.render_ribbon();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                let _ = g.handle_click_at(x, y);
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
    fn ribbon_compact_layout_menus_dismissed_memory_and_star_toggle_work() {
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

        // DR-01: 双段最近菜单与工作区菜单构建去重正确
        let (app_mru, sys_rec) = ribbon.build_recent_menu_sections();
        assert_eq!(app_mru.len(), 2);
        assert_eq!(sys_rec.len(), 1);
        let (favs, ws) = ribbon.build_workspace_menu_entries();
        assert_eq!(favs.len(), 1);
        assert_eq!(ws.len(), 1);

        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let bounds = RectF::from_xywh(0.0, 0.0, 460.0, RIBBON_TOP_HEIGHT_DIP);
        let pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");

        let model = ribbon.to_scene_model(1.0);
        let mut laid_out = Vec::new();
        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 460, 26, |rt| {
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
        })
        .expect("offscreen ribbon");
        assert_eq!((img.width(), img.height()), (460, 26));
        ribbon.last_buttons = laid_out;

        // 必须包含最近菜单与工作区菜单按钮
        assert!(ribbon
            .last_buttons
            .iter()
            .any(|b| matches!(b.id, RibbonButtonId::RecentFolder(_))));
        assert!(ribbon
            .last_buttons
            .iter()
            .any(|b| matches!(b.id, RibbonButtonId::WorkspaceMenu)));

        let star_btn = ribbon
            .last_buttons
            .iter()
            .find(|b| b.id == RibbonButtonId::CurrentFolderStar)
            .expect("current star button");
        let act = ribbon.handle_click_at(star_btn.rect.center().x, star_btn.rect.center().y);
        assert!(matches!(act, Some(RibbonAction::AddFavorite(_))));
        assert!(ribbon.is_current_starred());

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
        let test_scale = overlay_effective_scale_for_point((-1200, 120)).clamp(0.85, 3.0);
        let expected_h = (RIBBON_TOP_HEIGHT_DIP * test_scale).round() as i32;
        assert!(
            (ribbon.ribbon_rect.height() - expected_h).abs() <= 2,
            "ribbon height {} should match compact 26 DIP * scale ({})",
            ribbon.ribbon_rect.height(),
            expected_h
        );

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
