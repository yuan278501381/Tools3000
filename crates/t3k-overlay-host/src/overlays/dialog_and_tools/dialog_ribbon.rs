//! 对话框快捷路径丝带浮条 (`Tools3000_DialogRibbonOverlay`)。
//!
//! 1:1 复刻原版 `DialogRibbonOverlay.cpp` 核心交互与视觉质感：
//! - 悬浮于 Win32 / 非标准文件对话框顶栏或底部的微晶玻璃高密度胶囊；
//! - 支持 Explorer 实时目录胶囊 (`ActionFolder`)、收藏夹胶囊 (`ActionStarFilled`)、最近目录、
//!   当前目录星标切换 (`ActionStar` / `ActionStarFilled`)、内联搜索筛选 (`ActionSearch`)、
//!   收起/展开 (`ActionCollapse` / `ActionExpand`)、钉选 (`ActionPin`) 与设置 (`ActionSettings`)；
//! - 点击目录真实经 `OverlayIpcClient::call_host_rpc_sync("dialog", "dialog.navigateToFolder", ...)`
//!   触发 Phase 1 `Win32DialogNavigationBackend`，星标切换调用 `dialog.addFavorite` / `dialog.removeFavorite`；
//! - 全程接入 `shared_ui` 五档材质、WCAG AAA 高对比度、16 语种词典与 `ar-SA` RTL 镜像。

use std::ffi::c_void;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_dialog::{DialogMode, ScreenRect as DialogScreenRect, compute_safe_ribbon_placement};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, RectI, ThemePalette, VectorIconId,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GWL_EXSTYLE, GetCursorPos, GetWindowLongW, IDC_ARROW, IDC_HAND, LoadCursorW,
    MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetCursor, SetForegroundWindow, SetWindowLongW, SetWindowPos,
    WM_CHAR, WM_CLOSE, WM_HELP, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE,
    WM_SETCURSOR, WM_SYSCOMMAND, WS_EX_NOACTIVATE,
};

use super::global_dialog_ribbon;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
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

/// 丝带交互按钮逻辑标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RibbonButtonId {
    SearchToggle,
    ExplorerFolder(usize),
    FavoriteFolder(usize),
    RecentFolder(usize),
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
    ToggleSearch(bool),
    ToggleCollapse(bool),
    TogglePin(bool),
    OpenSettings,
    Hide,
}

/// 供离线快照渲染 (`visual_snapshot_phase4.rs`) 与实机窗口共用的纯只读渲染视图快照。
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
    pub ribbon_rect: RectI,
    pub mode: DialogMode,
    pub hwnd_raw: usize,
    pub current_folder: String,
    pub explorer_folders: Vec<String>,
    pub favorite_folders: Vec<String>,
    pub recent_folders: Vec<String>,
    pub pinned: bool,
    pub collapsed: bool,
    pub search_open: bool,
    pub search_query: String,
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
            ribbon_rect: RectI::default(),
            mode: DialogMode::OpenFile,
            hwnd_raw: 0,
            current_folder: String::new(),
            explorer_folders: Vec::new(),
            favorite_folders: Vec::new(),
            recent_folders: Vec::new(),
            pinned: false,
            collapsed: false,
            search_open: false,
            search_query: String::new(),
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
        if !self.search_open {
            self.search_query.clear();
        }
        if self.visible {
            let _ = self.recompute_rect_and_render();
            self.sync_search_keyboard_activation();
        }
    }

    /// 切换内联搜索态时临时解除 `WS_EX_NOACTIVATE` 并前置聚焦以接收键盘字符输入；退出搜索时恢复无焦点属性。
    pub fn sync_search_keyboard_activation(&self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            let no_act = WS_EX_NOACTIVATE.0 as i32;
            if self.search_open && self.visible {
                if (ex & no_act) != 0 {
                    let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, ex & !no_act);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                    );
                }
                let _ = SetForegroundWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
            } else if (ex & no_act) == 0 {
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

    /// 按内联搜索关键词筛选 Explorer / 收藏夹 / 最近目录（大小写不敏感多词匹配）。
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
        self.target_dialog_hwnd = dialog_hwnd;
        self.mode = mode;
        self.last_dialog_rect = dialog_rect;
        self.last_work_area = if work_area.is_valid() {
            work_area
        } else {
            query_monitor_work_area_for_rect(dialog_rect)
        };
        self.last_ribbon_position = if ribbon_position.trim().is_empty() {
            "top-right".to_string()
        } else {
            ribbon_position.to_string()
        };
        self.visible = true;
        let _ = self.recompute_rect_and_render();
    }

    fn recompute_rect_and_render(&mut self) -> Result<(), String> {
        let dialog_rect = self.last_dialog_rect;
        let work_area = self.last_work_area;
        let scale = overlay_effective_scale_for_point((dialog_rect.left, dialog_rect.top));

        let desired_w = if self.collapsed {
            (190.0 * scale).round() as i32
        } else if self.search_open {
            (620.0 * scale).round() as i32
        } else {
            (560.0 * scale).round() as i32
        };
        let ribbon_h = ((if self.search_open { 40.0 } else { 36.0 }) * scale).round() as i32;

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
            desired_w.min(200),
            ribbon_h,
            &self.last_ribbon_position,
        );
        let avail_w = probe.max_available_width.max(180);
        let eff_w = desired_w.min(avail_w).max(160);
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
            (dialog_rect.top + 4).clamp(work_area.top + 2, (work_area.bottom - ribbon_h - 2).max(work_area.top + 2))
        };
        self.ribbon_rect = RectI::new(final_x, final_y, final_x + eff_w, final_y + ribbon_h);
        self.render_ribbon()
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
                let bounds = RectF::from_xywh(0.0, 0.0, rect.width().max(1) as f32, rect.height().max(1) as f32);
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

    /// 执行丝带按钮点击逻辑（含导航 RPC 派发、收藏星标同步与本地 UI 状态更新）。
    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32) -> Option<RibbonAction> {
        let hit = self.hit_test(x_dip, y_dip)?;
        let action = match hit {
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
                if !self.pinned {
                    self.hide();
                }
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
            RibbonButtonId::ExplorerFolder(idx) => {
                let path = self.explorer_folders.get(idx)?.clone();
                let hwnd = self.target_dialog_hwnd;
                if self.search_open {
                    self.search_open = false;
                    self.search_query.clear();
                    self.sync_search_keyboard_activation();
                }
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                RibbonAction::NavigateToFolder { hwnd, path }
            }
            RibbonButtonId::FavoriteFolder(idx) => {
                let path = self.favorite_folders.get(idx)?.clone();
                let hwnd = self.target_dialog_hwnd;
                if self.search_open {
                    self.search_open = false;
                    self.search_query.clear();
                    self.sync_search_keyboard_activation();
                }
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                RibbonAction::NavigateToFolder { hwnd, path }
            }
            RibbonButtonId::RecentFolder(idx) => {
                let path = self.recent_folders.get(idx)?.clone();
                let hwnd = self.target_dialog_hwnd;
                if self.search_open {
                    self.search_open = false;
                    self.search_query.clear();
                    self.sync_search_keyboard_activation();
                }
                dispatch_dialog_rpc_async(
                    "dialog.navigateToFolder",
                    json!({ "hwnd": hwnd, "path": path }),
                );
                RibbonAction::NavigateToFolder { hwnd, path }
            }
        };
        Some(action)
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            self.search_open = false;
            self.search_query.clear();
            self.sync_search_keyboard_activation();
            hide_native_window("dialog_ribbon_overlay", self.hwnd_raw);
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

/// 纯函数：计算丝带胶囊内所有可见交互按钮的物理/DIP 布局（兼容 16 语种与 `ar-SA` RTL 镜像）。
pub fn compute_dialog_ribbon_layout(
    gfx: &SharedGraphics,
    bounds: RectF,
    model: &DialogRibbonSceneModel,
    i18n: &OverlayI18n,
) -> Vec<RibbonButtonRect> {
    let s = model.scale.clamp(0.85, 3.0);
    let pad_x = 6.0 * s;
    let gap = 4.0 * s;
    let _w = bounds.width();
    let h = bounds.height();
    let btn_h = (h - 8.0 * s).clamp(20.0, 32.0 * s);
    let btn_y = bounds.top + (h - btn_h) * 0.5;
    let icon_btn_w = (btn_h + 2.0 * s).min(30.0 * s);
    let is_rtl = i18n.is_rtl();

    let mut items_ltr = Vec::<RibbonButtonRect>::new();
    let fmt_opt = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.0 * s.min(1.35),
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
            (txt.chars().count() as f32) * 8.0 * s
        }
    };

    // 右侧固定控制区预留宽度：Star(当前目录) + Collapse + Pin + Settings + Close
    let has_star = !model.current_folder.trim().is_empty() && !model.collapsed;
    let mut right_ctrl_count = 3usize; // Collapse + Pin + Close
    if !model.collapsed {
        right_ctrl_count += 1; // Settings
    }
    if has_star {
        right_ctrl_count += 1;
    }
    let right_reserve =
        (right_ctrl_count as f32) * icon_btn_w + (right_ctrl_count.saturating_sub(1) as f32) * gap + pad_x;
    let mut cursor_x = bounds.left + pad_x;
    let max_left_x = (bounds.right - right_reserve - gap).max(cursor_x + 40.0);

    // 1. 搜索按钮（始终保留或作为首枚胶囊）
    if !model.collapsed {
        let search_w = if model.search_open {
            (148.0 * s).min((max_left_x - cursor_x).max(icon_btn_w))
        } else {
            icon_btn_w
        };
        let search_lbl = if model.search_open {
            if model.search_query.is_empty() {
                i18n.tr("筛选目录...", "Filter folders...")
            } else {
                model.search_query.clone()
            }
        } else {
            String::new()
        };
        items_ltr.push(RibbonButtonRect {
            id: RibbonButtonId::SearchToggle,
            rect: RectF::from_xywh(cursor_x, btn_y, search_w, btn_h),
            icon: Some(VectorIconId::ActionSearch),
            label: search_lbl,
            tooltip: i18n.tr("筛选目录...", "Filter folders..."),
            accent_primary: false,
            active: model.search_open,
            badge_count: None,
        });
        cursor_x += search_w + gap;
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
        let query_tokens: Vec<String> = model
            .search_query
            .split_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let matches = |path: &str, lbl: &str| -> bool {
            if query_tokens.is_empty() {
                return true;
            }
            let hay = format!("{} {}", lbl.to_ascii_lowercase(), path.to_ascii_lowercase());
            query_tokens.iter().all(|t| hay.contains(t))
        };

        // 2. Explorer 实时目录胶囊 (最多展示 2 枚以免溢出)
        for (idx, path) in model.explorer_folders.iter().take(2).enumerate() {
            let lbl = folder_display_name(path);
            if !matches(path, &lbl) {
                continue;
            }
            let pill_w = (measure(&lbl) + 46.0 * s).clamp(72.0 * s, 184.0 * s);
            if cursor_x + pill_w > max_left_x {
                break;
            }
            items_ltr.push(RibbonButtonRect {
                id: RibbonButtonId::ExplorerFolder(idx),
                rect: RectF::from_xywh(cursor_x, btn_y, pill_w, btn_h),
                icon: Some(VectorIconId::ActionFolder),
                label: lbl,
                tooltip: path.clone(),
                accent_primary: idx == 0,
                active: idx == 0,
                badge_count: None,
            });
            cursor_x += pill_w + gap;
        }

        // 3. 收藏夹胶囊 (`ActionStarFilled`)
        for (idx, path) in model.favorite_folders.iter().take(2).enumerate() {
            let lbl = folder_display_name(path);
            if !matches(path, &lbl) {
                continue;
            }
            let pill_w = (measure(&lbl) + 46.0 * s).clamp(70.0 * s, 176.0 * s);
            if cursor_x + pill_w > max_left_x {
                break;
            }
            items_ltr.push(RibbonButtonRect {
                id: RibbonButtonId::FavoriteFolder(idx),
                rect: RectF::from_xywh(cursor_x, btn_y, pill_w, btn_h),
                icon: Some(VectorIconId::ActionStarFilled),
                label: lbl,
                tooltip: path.clone(),
                accent_primary: false,
                active: false,
                badge_count: None,
            });
            cursor_x += pill_w + gap;
        }

        // 4. 最近目录胶囊 (`Recent` + 计数角标)
        if let Some((idx, path)) = model
            .recent_folders
            .iter()
            .enumerate()
            .find(|(_, p)| matches(p, &folder_display_name(p)))
        {
            let lbl = if model.search_query.is_empty() {
                i18n.tr("最近", "Recent")
            } else {
                folder_display_name(path)
            };
            let badge = if model.search_query.is_empty() {
                Some(model.recent_folders.len().min(99))
            } else {
                None
            };
            let extra = if badge.is_some() { 64.0 * s } else { 46.0 * s };
            let pill_w = (measure(&lbl) + extra).clamp(74.0 * s, 176.0 * s);
            if cursor_x + pill_w <= max_left_x {
                items_ltr.push(RibbonButtonRect {
                    id: RibbonButtonId::RecentFolder(idx),
                    rect: RectF::from_xywh(cursor_x, btn_y, pill_w, btn_h),
                    icon: Some(VectorIconId::ActionFolder),
                    label: lbl,
                    tooltip: path.clone(),
                    accent_primary: false,
                    active: false,
                    badge_count: badge,
                });
            }
        }
    }

    // 5. 右侧固定操作图标组（从右向左放置）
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
        i18n.tr("关闭", "Close"),
        false,
    );
    if !model.collapsed {
        push_right(
            &mut items_ltr,
            &mut right_x,
            RibbonButtonId::Settings,
            VectorIconId::ActionSettings,
            i18n.tr("对话框快捷路径设置", "Dialog Ribbon Settings"),
            false,
        );
    }
    push_right(
        &mut items_ltr,
        &mut right_x,
        RibbonButtonId::PinToggle,
        VectorIconId::ActionPin,
        i18n.tr("钉选丝带", "Pin Ribbon"),
        model.pinned,
    );
    if !model.collapsed {
        push_right(
            &mut items_ltr,
            &mut right_x,
            RibbonButtonId::CollapseToggle,
            VectorIconId::ActionCollapse,
            i18n.tr("收起丝带", "Collapse Ribbon"),
            false,
        );
    }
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
            i18n.tr("当前目录", "Current Folder"),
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
    let font_sz = (12.0 * s.min(1.25)).max(11.8);

    // 若没有任何匹配的文件夹胶囊且处于搜索模式，在剩余区域提示 "No matching folders"
    let has_folder_pills = buttons.iter().any(|b| {
        matches!(
            b.id,
            RibbonButtonId::ExplorerFolder(_)
                | RibbonButtonId::FavoriteFolder(_)
                | RibbonButtonId::RecentFolder(_)
        )
    });

    for (idx, btn) in buttons.iter().enumerate() {
        let hovered = model.hovered_button.as_ref() == Some(&btn.id);
        let pill_r = (btn.rect.height() * 0.5).min(12.0 * s);

        if btn.id == RibbonButtonId::SearchToggle && model.search_open {
            // 搜索框内联胶囊样式
            fill_rounded_rect(rt, btn.rect, pill_r, palette.chip_bg);
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionSearch,
                RectF::from_xywh(
                    if i18n.is_rtl() { btn.rect.right - 20.0 * s } else { btn.rect.left + 6.0 * s },
                    btn.rect.top + (btn.rect.height() - 14.0 * s) * 0.5,
                    14.0 * s,
                    14.0 * s,
                ),
                palette.accent_text,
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
                let text_col = if model.search_query.is_empty() {
                    resolve_wcag_accessible_fg(palette.muted_text, palette.panel_bg, palette)
                } else {
                    palette.primary_text
                };
                let trc = if i18n.is_rtl() {
                    RectF::new(btn.rect.left + 6.0 * s, btn.rect.top, btn.rect.right - 22.0 * s, btn.rect.bottom)
                } else {
                    RectF::new(btn.rect.left + 22.0 * s, btn.rect.top, btn.rect.right - 6.0 * s, btn.rect.bottom)
                };
                draw_dwrite_text(rt, &btn.label, &fmt, trc, text_col);
            }
            continue;
        }

        if let Some(count) = btn.badge_count {
            draw_icon_pill_button_d2d(
                gfx,
                rt,
                &IconPillButtonParams {
                    rect: btn.rect,
                    radius: pill_r,
                    icon: btn.icon,
                    label: None,
                    hovered,
                    active: btn.active,
                    font_size_dip: font_sz,
                    icon_size_dip: 14.0 * s.min(1.2),
                    ..Default::default()
                },
                palette,
                i18n,
            );
            let badge_w = 22.0 * s;
            let badge_h = (btn.rect.height() - 6.0 * s).max(14.0);
            let badge_x_ltr = btn.rect.right - badge_w - 5.0 * s;
            let badge_rc = rtl_rect(
                btn.rect,
                RectF::from_xywh(badge_x_ltr, btn.rect.top + (btn.rect.height() - badge_h) * 0.5, badge_w, badge_h),
                i18n.is_rtl(),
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
                        btn.rect.left + 22.0 * s,
                        btn.rect.top,
                        (badge_x_ltr - btn.rect.left - 24.0 * s).max(12.0),
                        btn.rect.height(),
                    ),
                    i18n.is_rtl(),
                );
                let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionFolder,
                    rtl_rect(
                        btn.rect,
                        RectF::from_xywh(btn.rect.left + 6.0 * s, btn.rect.top + (btn.rect.height() - 13.0 * s) * 0.5, 13.0 * s, 13.0 * s),
                        i18n.is_rtl(),
                    ),
                    fg,
                    None,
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
                label: if btn.label.is_empty() { None } else { Some(btn.label.as_str()) },
                hovered,
                active: btn.active,
                accent_override,
                font_size_dip: font_sz,
                icon_size_dip: 14.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );

        // 主 Explorer 激活胶囊后绘制精致垂直分隔线
        if btn.accent_primary && idx + 1 < buttons.len() {
            let div_x = if i18n.is_rtl() {
                btn.rect.left - 2.0 * s
            } else {
                btn.rect.right + 2.0 * s
            };
            draw_line(
                rt,
                t3k_graphics::PointF::new(div_x, bounds.top + 8.0 * s),
                t3k_graphics::PointF::new(div_x, bounds.bottom - 8.0 * s),
                1.0,
                palette.divider,
            );
        }
    }

    if model.search_open && !model.search_query.is_empty() && !has_folder_pills {
        let empty_lbl = i18n.tr("无匹配目录", "No matching folders");
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            font_sz,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let fg = resolve_wcag_accessible_fg(palette.muted_text, palette.panel_bg, palette);
            draw_dwrite_text(
                rt,
                &empty_lbl,
                &fmt,
                RectF::new(bounds.left + 160.0 * s, bounds.top, bounds.right - 130.0 * s, bounds.bottom),
                fg,
            );
        }
    }

    buttons
}

pub(super) unsafe extern "system" fn dialog_ribbon_wnd_proc(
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
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                let hit = g.hit_test(x, y);
                if hit != g.hovered_button {
                    g.hovered_button = hit;
                    let _ = g.render_ribbon();
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_dialog_ribbon().lock()
                && g.hovered_button.is_some()
            {
                g.hovered_button = None;
                let _ = g.render_ribbon();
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
        WM_CHAR => {
            let ch_code = wparam.0 as u32;
            if let Ok(mut g) = global_dialog_ribbon().lock()
                && g.search_open
                && ch_code >= 0x20
                && let Some(ch) = char::from_u32(ch_code)
            {
                g.search_query.push(ch);
                let _ = g.render_ribbon();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                if vk == VK_ESCAPE.0 {
                    if g.search_open {
                        g.toggle_search();
                    } else {
                        g.hide();
                    }
                    return LRESULT(0);
                }
                if vk == VK_BACK.0 && g.search_open {
                    g.search_query.pop();
                    let _ = g.render_ribbon();
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 && g.search_open {
                    if let Some(first) = g.filtered_folders().first().cloned() {
                        let hwnd_dlg = g.target_dialog_hwnd;
                        g.search_open = false;
                        g.search_query.clear();
                        g.sync_search_keyboard_activation();
                        let _ = g.recompute_rect_and_render();
                        dispatch_dialog_rpc_async(
                            "dialog.navigateToFolder",
                            json!({ "hwnd": hwnd_dlg, "path": first.path }),
                        );
                    }
                    return LRESULT(0);
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Ok(mut g) = global_dialog_ribbon().lock()
                && g.search_open
            {
                g.search_open = false;
                g.search_query.clear();
                g.sync_search_keyboard_activation();
                let _ = g.recompute_rect_and_render();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.hide();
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
    fn ribbon_search_filter_star_toggle_and_hit_test_work() {
        let mut ribbon = DialogRibbonOverlay::default();
        ribbon.set_folders(
            r"D:\Workspace\Tools3000Rust".to_string(),
            vec![r"C:\Users\Dev\Downloads".to_string()],
            vec![r"D:\Projects\Design".to_string()],
            vec![r"E:\Archive\2026".to_string()],
        );
        assert!(!ribbon.is_current_starred());
        assert_eq!(ribbon.filtered_folders().len(), 3);

        ribbon.toggle_search();
        assert!(ribbon.search_open);
        ribbon.set_search_query("design");
        let matched = ribbon.filtered_folders();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].kind, RibbonFolderKind::Favorite);
        assert_eq!(matched[0].label, "Design");

        // 清空搜索并在 D2D 离线管线下验证按钮布局 + 星标切换命中
        ribbon.set_search_query("");
        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let bounds = RectF::from_xywh(0.0, 0.0, 560.0, 36.0);
        let pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");

        let model = ribbon.to_scene_model(1.0);
        let mut laid_out = Vec::new();
        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 560, 36, |rt| {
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
        assert_eq!((img.width(), img.height()), (560, 36));
        ribbon.last_buttons = laid_out;

        let star_btn = ribbon
            .last_buttons
            .iter()
            .find(|b| b.id == RibbonButtonId::CurrentFolderStar)
            .expect("current star button");
        let center = star_btn.rect.center();
        let act = ribbon.handle_click_at(center.x, center.y);
        assert!(matches!(act, Some(RibbonAction::AddFavorite(_))));
        assert!(ribbon.is_current_starred());

        // 负坐标副屏 attach_and_show + 清理
        let _ui = crate::native_win::lock_test_ui();
        ribbon.attach_and_show(
            42,
            RectI::new(-1600, 120, -800, 720),
            RectI::new(-1920, 0, 0, 1040),
            DialogMode::SaveFile,
            "top-right",
        );
        assert!(ribbon.visible);
        assert!(ribbon.ribbon_rect.left >= -1600);
        ribbon.hide();
        crate::native_win::destroy_native_window("dialog_ribbon_overlay", &mut ribbon.hwnd_raw);
    }
}
