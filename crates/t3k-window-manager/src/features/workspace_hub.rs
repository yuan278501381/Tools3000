// ─────────────────────────────────────────────────────────────────────────────
// features/workspace_hub.rs — 原生 Rust Slint 工作区快捷启动与目录直达面板协调器
//
// 核心架构特性:
//   1. 亚毫秒级打开与过滤：呼出时一次性批量快照桌面窗口、Explorer 目录与去重图标，
//      搜索打字纯内存拼音评分重排，0 磁盘 I/O / 0 重复提取图标；
//   2. 零内存残留治理：关闭瞬间立即清空全部图标像素缓冲与模型引用，冷态由 Slint
//      idle purge 彻底 Drop 软件帧缓冲；
//   3. 文件对话框双向感知：呼出前若前台为打开/保存文件对话框，顶部自动高亮提示，
//      点选文件夹或 IDE 项目条目直接原子回写并通知宿主原地跳转该文件对话框！
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::{WindowKitConfig, WorkspaceAppEntry};
use crate::core::constants::{
    FILE_WORKSPACE_DIALOG_JUMP, HOST_OPEN_WORKSPACE_MANAGER_MSG_NAME,
    HOST_WORKSPACE_DIALOG_JUMP_MSG_NAME,
};
#[cfg(feature = "windows-pal")]
use crate::core::constants::HOST_MESSAGE_WINDOW_CLASS;
use crate::core::geometry::{clamp_finite_f32, clamp_i32_safe, RectI};
use crate::core::i18n::{UiKey, WindowKitLanguage};
use crate::core::json::JsonValue;
use crate::core::pinyin::score_window_match;
use crate::core::project_resolver::{
    effective_entry_directory_for_jump, effective_entry_project_path, extract_project_leaf_name,
    is_folder_workspace_entry, normalize_path_key,
};
#[cfg(feature = "windows-pal")]
use crate::core::project_resolver::{
    query_all_open_explorer_folders, window_title_matches_project,
};
use crate::core::win_utils::{write_text_file_atomic, MonitorInfo};
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{
    enumerate_monitors, enumerate_user_windows, extract_path_icon_rgba8,
    extract_window_icon_rgba8_themed, monitor_for_point, to_wide,
};
use crate::features::workspaces::SingleLaunchMode;
use crate::pal::{
    overlay_ui_host, SlintThemeSpec, SlintUiEvent, WorkspaceHubRowData, WorkspaceHubTabData,
    WorkspaceHubViewState,
};
use crate::wk_info;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetCursorPos, GetForegroundWindow, IsWindow, PostMessageW, RegisterWindowMessageW,
};

#[derive(Debug, Clone)]
pub struct OpenWorkspaceHubRequest {
    pub prev_hwnd: isize,
    pub is_file_dialog: bool,
    pub target_process_name: String,
    pub ui_lang: String,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum WorkspaceHubOutcome {
    None,
    Closed,
    LaunchWorkspace {
        workspace_id: String,
    },
    LaunchSingleItem {
        entry: WorkspaceAppEntry,
        mode: SingleLaunchMode,
        keep_hub_open: bool,
    },
    JumpFileDialog {
        dialog_hwnd: isize,
        folder_path: String,
    },
    StartWorkspaceCapture,
    OpenWorkspaceManager,
}

#[derive(Debug, Clone)]
struct CatalogEntry {
    workspace_id: String,
    workspace_name: String,
    app_index: usize,
    entry: WorkspaceAppEntry,
    title: String,
    subtitle: String,
    search_blob: String,
    is_folder: bool,
    directory_for_jump: Option<String>,
    is_running: bool,
    icon_rgba: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Debug, Clone)]
struct TabSlot {
    id: String, // "" 表示全部工作区
    label: String,
    count: usize,
}

const LAUNCH_HOLD_GRACE: Duration = Duration::from_millis(1600);
const OPEN_FOCUS_GRACE: Duration = Duration::from_millis(180);
const DEFAULT_HUB_WIDTH_DIP: f32 = 800.0;
const DEFAULT_HUB_HEIGHT_DIP: f32 = 600.0;

/// 纯策略裁决：点击/触发单行条目启动后是否应关闭工作区面板
/// - 文件对话框上下文 + 默认点击且带物理目录：立即原地跳转对话框并关闭面板；
/// - 其余场景（常规桌面打开文件夹 / 打开 IDE 项目 / 启动应用 / 终端直开 / 复制路径）：
///   一律保持面板开启，方便用户一次呼出连续定位并启动多个目录或项目！
pub const fn should_close_after_row_activation(
    is_file_dialog: bool,
    mode: SingleLaunchMode,
    has_directory_for_jump: bool,
) -> bool {
    is_file_dialog && matches!(mode, SingleLaunchMode::Default) && has_directory_for_jump
}

/// 纯策略裁决：窗口失焦时是否应自动关闭工作区面板
/// - 置顶态 (`pinned == true`) 永不因失焦关闭；
/// - 单行连续启动护盾期 (`in_launch_hold == true`) 内防新弹出窗口抢焦误关；
/// - 刚呼出 180ms 过渡护盾期 (`in_open_grace == true`) 内防 Win11 热重开瞬态焦点抖动误关；
/// - 其余未置顶常规态点击外部即刻优雅自动收起。
pub const fn should_dismiss_on_focus_loss(
    pinned: bool,
    in_launch_hold: bool,
    in_open_grace: bool,
) -> bool {
    !pinned && !in_launch_hold && !in_open_grace
}

pub struct WorkspaceHubManager {
    open: bool,
    lang: WindowKitLanguage,
    prev_hwnd: isize,
    is_file_dialog: bool,
    target_process_name: String,
    window_rect: RectI,
    active_monitor: Option<MonitorInfo>,
    custom_size_dip: Option<(f32, f32)>,
    pinned: bool,
    maximized: bool,
    opened_grace_until: Option<Instant>,
    launch_hold_until: Option<Instant>,
    reclaimed_for_current_launch: bool,
    status_toast: String,
    tabs: Vec<TabSlot>,
    selected_tab_id: String,
    filter_text: String,
    catalog: Vec<CatalogEntry>,
    visible_indices: Vec<usize>,
    selected_row: usize,
}

impl WorkspaceHubManager {
    pub fn new() -> Self {
        Self {
            open: false,
            lang: WindowKitLanguage::EnUS,
            prev_hwnd: 0,
            is_file_dialog: false,
            target_process_name: String::new(),
            window_rect: RectI::from_xywh(160, 120, 800, 600),
            active_monitor: None,
            custom_size_dip: None,
            pinned: false,
            maximized: false,
            opened_grace_until: None,
            launch_hold_until: None,
            reclaimed_for_current_launch: false,
            status_toast: String::new(),
            tabs: Vec::new(),
            selected_tab_id: String::new(),
            filter_text: String::new(),
            catalog: Vec::new(),
            visible_indices: Vec::new(),
            selected_row: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn is_in_launch_hold(&self) -> bool {
        self.launch_hold_until
            .map(|until| Instant::now() < until)
            .unwrap_or(false)
    }

    fn is_in_open_grace(&self) -> bool {
        self.opened_grace_until
            .map(|until| Instant::now() < until)
            .unwrap_or(false)
    }

    /// 呼出或切换关闭原生工作区快捷面板
    pub fn toggle_or_open(
        &mut self,
        req: OpenWorkspaceHubRequest,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> bool {
        if self.open {
            self.close_and_release(true, trace_id);
            return true;
        }

        let prev_hwnd = if req.prev_hwnd != 0 {
            req.prev_hwnd
        } else {
            {
            #[cfg(feature = "windows-pal")]
            {
                unsafe { GetForegroundWindow().0 as isize }
            }
            #[cfg(not(feature = "windows-pal"))]
            {
                0
            }
        }
        };
        self.prev_hwnd = prev_hwnd;
        self.is_file_dialog = req.is_file_dialog && prev_hwnd != 0;
        self.target_process_name = req.target_process_name;
        self.lang = WindowKitLanguage::resolve_with_fallback(&req.ui_lang, &cfg.ui_lang);
        self.filter_text.clear();
        self.selected_tab_id.clear();
        self.selected_row = 0;
        self.launch_hold_until = None;
        self.opened_grace_until = Some(Instant::now() + OPEN_FOCUS_GRACE);
        self.reclaimed_for_current_launch = false;
        self.status_toast.clear();

        let (rect, mon) = compute_hub_centered_rect(cfg, self.custom_size_dip);
        self.window_rect = rect;
        self.active_monitor = mon;
        self.rebuild_catalog(cfg);
        self.recompute_visible_indices();

        self.open = true;
        self.push_view_state(cfg, true, true);
        wk_info!(
            trace_id,
            "workspaceHub",
            "opened native workspace hub: workspaces={} entries={} fileDialog={} pinned={} targetProc='{}'",
            cfg.workspaces.items.len(),
            self.catalog.len(),
            self.is_file_dialog,
            self.pinned,
            self.target_process_name
        );
        false
    }

    pub fn close_and_release(&mut self, restore_prev_focus: bool, trace_id: &str) {
        if !self.open {
            return;
        }
        self.open = false;
        let restore_hwnd = if restore_prev_focus { self.prev_hwnd } else { 0 };
        self.prev_hwnd = 0;
        self.is_file_dialog = false;
        self.target_process_name.clear();
        self.launch_hold_until = None;
        self.opened_grace_until = None;
        self.reclaimed_for_current_launch = false;
        self.status_toast.clear();
        self.filter_text.clear();
        self.tabs.clear();
        self.catalog.clear();
        self.visible_indices.clear();
        self.selected_row = 0;
        overlay_ui_host().hide_workspace_hub_and_restore(restore_hwnd);
        wk_info!(trace_id, "workspaceHub", "closed workspace hub and released icon buffers");
    }

    pub fn on_single_launch_completed(&mut self) {
        if !self.open {
            return;
        }
        overlay_ui_host().keep_workspace_hub_on_top(true);
    }

    pub fn on_topology_changed(&mut self, cfg: &WindowKitConfig) {
        if !self.open {
            return;
        }
        let (rect, mon) = compute_hub_centered_rect(cfg, self.custom_size_dip);
        self.window_rect = rect;
        self.active_monitor = mon;
        self.push_view_state(cfg, false, true);
    }

    pub fn refresh_theme_if_open(&mut self, cfg: &WindowKitConfig) {
        if !self.open {
            return;
        }
        self.lang = cfg.resolved_language();
        if let Some(first_tab) = self.tabs.first_mut()
            && first_tab.id.is_empty() {
                first_tab.label = self.lang.text(UiKey::WsHubTabAll).to_string();
            }
        self.push_view_state(cfg, true, false);
    }

    pub fn handle_slint_event(
        &mut self,
        event: &SlintUiEvent,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> WorkspaceHubOutcome {
        if !self.open {
            return WorkspaceHubOutcome::None;
        }

        match event {
            SlintUiEvent::WsHubDismissed => {
                self.close_and_release(true, trace_id);
                WorkspaceHubOutcome::Closed
            }
            SlintUiEvent::WsHubFocusLost => {
                let in_hold = self.is_in_launch_hold();
                let in_open_grace = self.is_in_open_grace();
                if should_dismiss_on_focus_loss(self.pinned, in_hold, in_open_grace) {
                    self.close_and_release(false, trace_id);
                    return WorkspaceHubOutcome::Closed;
                }
                if in_open_grace {
                    overlay_ui_host().keep_workspace_hub_on_top(false);
                } else if in_hold {
                    // 单行启动新窗口弹出触发的瞬态失焦：绝不关闭，保持浮顶；
                    // 若用户光标仍停留在面板内且本次尚未回焦，温和交还键盘焦点以继续连开或打字搜索！
                    let reclaim = !self.reclaimed_for_current_launch;
                    self.reclaimed_for_current_launch = true;
                    overlay_ui_host().keep_workspace_hub_on_top(reclaim);
                }
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubTogglePin => {
                self.pinned = !self.pinned;
                self.status_toast = if self.pinned {
                    self.lang.text(UiKey::WsHubToastPinned).to_string()
                } else {
                    self.lang.text(UiKey::WsHubToastUnpinned).to_string()
                };
                self.push_view_state(cfg, false, false);
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubBoundsChanged {
                rect,
                scale,
                maximized,
            } => {
                self.maximized = *maximized;
                if !*maximized && rect.width() >= 480 && rect.height() >= 340 {
                    self.window_rect = *rect;
                    let safe_scale = scale.max(1.0);
                    let dip_w = clamp_finite_f32(rect.width() as f32 / safe_scale, 560.0, 2200.0);
                    let dip_h = clamp_finite_f32(rect.height() as f32 / safe_scale, 400.0, 1500.0);
                    self.custom_size_dip = Some((dip_w, dip_h));
                }
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubSelectTab(tab_id) => {
                if self.selected_tab_id != *tab_id {
                    self.selected_tab_id = tab_id.clone();
                    self.selected_row = 0;
                    self.recompute_visible_indices();
                    self.push_view_state(cfg, true, false);
                }
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubSelectRow(idx) => {
                if *idx >= 0 && (*idx as usize) < self.visible_indices.len() {
                    let next = *idx as usize;
                    if self.selected_row != next {
                        self.selected_row = next;
                        self.push_view_state(cfg, false, false);
                    }
                }
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubFilterChanged(text) => {
                if self.filter_text != *text {
                    self.filter_text = text.clone();
                    self.selected_row = 0;
                    self.recompute_visible_indices();
                    self.push_view_state(cfg, true, false);
                }
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubClearFilter => {
                if !self.filter_text.is_empty() {
                    self.filter_text.clear();
                    self.selected_row = 0;
                    self.recompute_visible_indices();
                    self.push_view_state(cfg, true, false);
                }
                WorkspaceHubOutcome::None
            }
            SlintUiEvent::WsHubActivateRow { index, mode } => {
                self.activate_visible_row(*index, mode, cfg, trace_id)
            }
            SlintUiEvent::WsHubLaunchWorkspace(ws_id) => {
                let id = ws_id.trim().to_string();
                if id.is_empty() {
                    return WorkspaceHubOutcome::None;
                }
                if self.pinned {
                    self.launch_hold_until = Some(Instant::now() + LAUNCH_HOLD_GRACE);
                    self.reclaimed_for_current_launch = false;
                    self.status_toast = self.lang.text(UiKey::WsHubToastLaunching).to_string();
                    self.push_view_state(cfg, false, false);
                } else {
                    self.close_and_release(false, trace_id);
                }
                WorkspaceHubOutcome::LaunchWorkspace { workspace_id: id }
            }
            SlintUiEvent::WsHubRequestCapture => {
                self.close_and_release(false, trace_id);
                WorkspaceHubOutcome::StartWorkspaceCapture
            }
            SlintUiEvent::WsHubRequestManage => {
                self.close_and_release(false, trace_id);
                WorkspaceHubOutcome::OpenWorkspaceManager
            }
            SlintUiEvent::WsHubKeyCommand {
                key,
                alt,
                ctrl,
                shift,
            } => self.handle_key_command(key, *alt, *ctrl, *shift, cfg, trace_id),
            _ => WorkspaceHubOutcome::None,
        }
    }

    fn handle_key_command(
        &mut self,
        key: &str,
        alt: bool,
        ctrl: bool,
        shift: bool,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> WorkspaceHubOutcome {
        match key {
            "down" => {
                if !self.visible_indices.is_empty() {
                    self.selected_row = (self.selected_row + 1) % self.visible_indices.len();
                    self.push_view_state(cfg, false, false);
                }
                WorkspaceHubOutcome::None
            }
            "up" => {
                if !self.visible_indices.is_empty() {
                    self.selected_row = if self.selected_row == 0 {
                        self.visible_indices.len() - 1
                    } else {
                        self.selected_row - 1
                    };
                    self.push_view_state(cfg, false, false);
                }
                WorkspaceHubOutcome::None
            }
            "tab" | "right" => {
                self.cycle_tab(if shift { -1 } else { 1 }, cfg);
                WorkspaceHubOutcome::None
            }
            "left" => {
                self.cycle_tab(-1, cfg);
                WorkspaceHubOutcome::None
            }
            "enter" => {
                if alt {
                    if let Some(ws_id) = self.resolve_active_workspace_id() {
                        if self.pinned {
                            self.launch_hold_until = Some(Instant::now() + LAUNCH_HOLD_GRACE);
                            self.reclaimed_for_current_launch = false;
                            self.status_toast =
                                self.lang.text(UiKey::WsHubToastLaunching).to_string();
                            self.push_view_state(cfg, false, false);
                        } else {
                            self.close_and_release(false, trace_id);
                        }
                        return WorkspaceHubOutcome::LaunchWorkspace {
                            workspace_id: ws_id,
                        };
                    }
                    return WorkspaceHubOutcome::None;
                }
                let mode = if ctrl {
                    "terminal"
                } else if shift {
                    "copy"
                } else {
                    "default"
                };
                self.activate_visible_row(self.selected_row as i32, mode, cfg, trace_id)
            }
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                let digit = (d.as_bytes()[0] - b'0') as usize;
                if (1..=9).contains(&digit) {
                    let row_idx = digit - 1;
                    if row_idx < self.visible_indices.len() {
                        let mode = if ctrl {
                            "terminal"
                        } else if shift {
                            "copy"
                        } else {
                            "default"
                        };
                        return self.activate_visible_row(row_idx as i32, mode, cfg, trace_id);
                    }
                }
                WorkspaceHubOutcome::None
            }
            _ => WorkspaceHubOutcome::None,
        }
    }

    fn cycle_tab(&mut self, delta: i32, cfg: &WindowKitConfig) {
        if self.tabs.len() <= 1 {
            return;
        }
        let cur = self
            .tabs
            .iter()
            .position(|t| t.id == self.selected_tab_id)
            .unwrap_or(0) as i32;
        let len = self.tabs.len() as i32;
        let next = ((cur + delta) % len + len) % len;
        self.selected_tab_id = self.tabs[next as usize].id.clone();
        self.selected_row = 0;
        self.recompute_visible_indices();
        self.push_view_state(cfg, true, false);
    }

    fn resolve_active_workspace_id(&self) -> Option<String> {
        if !self.selected_tab_id.is_empty() {
            return Some(self.selected_tab_id.clone());
        }
        self.visible_indices
            .get(self.selected_row)
            .and_then(|&cat_idx| self.catalog.get(cat_idx))
            .map(|c| c.workspace_id.clone())
    }

    fn activate_visible_row(
        &mut self,
        visible_idx: i32,
        mode_str: &str,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> WorkspaceHubOutcome {
        if visible_idx < 0 || (visible_idx as usize) >= self.visible_indices.len() {
            return WorkspaceHubOutcome::None;
        }
        let cat_idx = self.visible_indices[visible_idx as usize];
        let Some(item) = self.catalog.get(cat_idx).cloned() else {
            return WorkspaceHubOutcome::None;
        };

        let mode = SingleLaunchMode::from_str_value(mode_str);
        let should_close = should_close_after_row_activation(
            self.is_file_dialog,
            mode,
            item.directory_for_jump.is_some(),
        );

        // 文件对话框上下文 + 默认点击 + 该条目拥有目录路径 -> 立即原地跳转当前文件对话框并关闭面板！
        if should_close
            && let Some(dir) = item.directory_for_jump.clone() {
                let dlg_hwnd = self.prev_hwnd;
                self.close_and_release(true, trace_id);
                return WorkspaceHubOutcome::JumpFileDialog {
                    dialog_hwnd: dlg_hwnd,
                    folder_path: dir,
                };
            }

        // 常规单行启动（打开文件夹 / IDE 项目 / 应用 / 终端 / 复制路径）：
        // 保持工作区面板开启以便用户连续定位并启动下一项！同时开启启动保活护盾防止新窗口抢焦误关面板。
        self.selected_row = visible_idx as usize;
        let mut mark_running_changed = false;
        if mode != SingleLaunchMode::CopyPath {
            if let Some(slot) = self.catalog.get_mut(cat_idx)
                && !slot.is_running {
                    slot.is_running = true;
                    mark_running_changed = true;
                }
            self.launch_hold_until = Some(Instant::now() + LAUNCH_HOLD_GRACE);
            self.reclaimed_for_current_launch = false;
        }
        self.status_toast = match mode {
            SingleLaunchMode::CopyPath => self.lang.wshub_toast_copied(&item.title),
            SingleLaunchMode::Terminal => self.lang.wshub_toast_terminal(&item.title),
            SingleLaunchMode::Default => self.lang.wshub_toast_launched(&item.title),
        };
        self.push_view_state(cfg, mark_running_changed, false);

        WorkspaceHubOutcome::LaunchSingleItem {
            entry: item.entry,
            mode,
            keep_hub_open: true,
        }
    }

    fn rebuild_catalog(&mut self, cfg: &WindowKitConfig) {
        self.tabs.clear();
        self.catalog.clear();

        #[cfg(feature = "windows-pal")]
        let (dark, live_windows, live_explorer_folders) = (
            cfg.is_dark_theme(),
            enumerate_user_windows(true, &cfg.excluded_apps),
            query_all_open_explorer_folders(),
        );
        #[cfg(not(feature = "windows-pal"))]
        let live_explorer_folders: std::collections::HashMap<isize, String> =
            std::collections::HashMap::new();
        let live_folder_keys: HashSet<String> = live_explorer_folders
            .values()
            .map(|p| normalize_path_key(p))
            .filter(|k| !k.is_empty())
            .collect();

        // 按去重键缓存 32px RGBA8 图标，避免重复提图标浪费毫秒与堆内存
        let mut icon_cache: HashMap<String, Option<(u32, u32, Vec<u8>)>> = HashMap::new();
        let mut total_entries = 0usize;

        for ws in &cfg.workspaces.items {
            for (app_idx, app) in ws.apps.iter().enumerate() {
                let is_folder = is_folder_workspace_entry(app);
                let proj_path = effective_entry_project_path(app);
                let dir_for_jump = effective_entry_directory_for_jump(app);

                let title = if !app.app_name.trim().is_empty() {
                    let base = app.app_name.trim();
                    // 存量旧工作区自动富化：若解码出具体文件/项目路径而原标题仅含应用名（如 "Notepad" / "Typora"），自动补齐 " · <文件名>"
                    if !is_folder && !proj_path.is_empty() {
                        let leaf = extract_project_leaf_name(&proj_path);
                        if !leaf.is_empty()
                            && !base.to_ascii_lowercase().contains(&leaf.to_ascii_lowercase())
                        {
                            format!("{base} · {leaf}")
                        } else {
                            base.to_string()
                        }
                    } else {
                        base.to_string()
                    }
                } else if !proj_path.is_empty() {
                    extract_project_leaf_name(&proj_path)
                } else if !app.process_name.trim().is_empty() {
                    app.process_name.trim().to_string()
                } else {
                    app.exe_path.trim().to_string()
                };

                let subtitle = if !proj_path.is_empty() {
                    proj_path.clone()
                } else if !app.process_name.trim().is_empty() {
                    app.process_name.trim().to_string()
                } else {
                    app.exe_path.trim().to_string()
                };

                let is_running = if is_folder && !proj_path.is_empty() {
                    live_folder_keys.contains(&normalize_path_key(&proj_path))
                } else {
                    #[cfg(feature = "windows-pal")]
                    {
                        if !proj_path.is_empty() {
                            live_windows.iter().any(|w| {
                                let proc_ok = (!app.process_name.is_empty()
                                    && w.process_name.eq_ignore_ascii_case(&app.process_name))
                                    || (!app.exe_path.is_empty()
                                        && w.exe_path.eq_ignore_ascii_case(&app.exe_path));
                                proc_ok && window_title_matches_project(&w.title, &proj_path)
                            })
                        } else {
                            live_windows.iter().any(|w| {
                                (!app.exe_path.is_empty()
                                    && w.exe_path.eq_ignore_ascii_case(&app.exe_path))
                                    || (!app.process_name.is_empty()
                                        && w.process_name.eq_ignore_ascii_case(&app.process_name))
                            })
                        }
                    }
                    #[cfg(not(feature = "windows-pal"))]
                    {
                        false
                    }
                };

                let cache_key = if is_folder {
                    "kind:folder".to_string()
                } else if !app.aumid.trim().is_empty() {
                    format!("aumid:{}", app.aumid.trim().to_ascii_lowercase())
                } else if !app.exe_path.trim().is_empty() {
                    format!("exe:{}", app.exe_path.trim().to_ascii_lowercase())
                } else {
                    format!("proc:{}", app.process_name.trim().to_ascii_lowercase())
                };

                let icon_rgba = if let Some(cached) = icon_cache.get(&cache_key) {
                    cached.clone()
                } else {
                    #[cfg(feature = "windows-pal")]
                    let extracted = if is_folder {
                        extract_path_icon_rgba8(&proj_path, true, 32)
                    } else {
                        extract_window_icon_rgba8_themed(
                            HWND::default(),
                            &app.exe_path,
                            &app.aumid,
                            32,
                            dark,
                        )
                        .or_else(|| {
                            if !app.exe_path.trim().is_empty() {
                                extract_path_icon_rgba8(&app.exe_path, false, 32)
                            } else {
                                None
                            }
                        })
                    };
                    #[cfg(not(feature = "windows-pal"))]
                    let extracted: Option<(u32, u32, Vec<u8>)> = None;
                    icon_cache.insert(cache_key, extracted.clone());
                    extracted
                };

                let search_blob = format!(
                    "{} {} {} {}",
                    ws.name, title, subtitle, app.process_name
                );

                self.catalog.push(CatalogEntry {
                    workspace_id: ws.id.clone(),
                    workspace_name: ws.name.clone(),
                    app_index: app_idx,
                    entry: app.clone(),
                    title,
                    subtitle,
                    search_blob,
                    is_folder,
                    directory_for_jump: dir_for_jump,
                    is_running,
                    icon_rgba,
                });
                total_entries += 1;
            }
        }

        if !cfg.workspaces.items.is_empty() {
            self.tabs.push(TabSlot {
                id: String::new(),
                label: self.lang.text(UiKey::WsHubTabAll).to_string(),
                count: total_entries,
            });
            for ws in &cfg.workspaces.items {
                self.tabs.push(TabSlot {
                    id: ws.id.clone(),
                    label: ws.name.clone(),
                    count: ws.apps.len(),
                });
            }
        }
    }

    fn recompute_visible_indices(&mut self) {
        let query = self.filter_text.trim();
        let tab_filter = self.selected_tab_id.as_str();
        let mut scored: Vec<(i32, usize)> = Vec::new();

        for (idx, item) in self.catalog.iter().enumerate() {
            if !tab_filter.is_empty() && item.workspace_id != tab_filter {
                continue;
            }
            if query.is_empty() {
                // 对话框上下文优先把带物理目录的文件夹/项目排在前面，提升一步直达效率
                let base_score = if self.is_file_dialog && item.directory_for_jump.is_some() {
                    if item.is_folder { 200 } else { 100 }
                } else {
                    0
                };
                scored.push((base_score, idx));
            } else if let Some(s) =
                score_window_match(query, &item.search_blob, &item.entry.process_name, true)
            {
                let bonus = if self.is_file_dialog && item.directory_for_jump.is_some() {
                    150
                } else {
                    0
                };
                scored.push((s + bonus, idx));
            }
        }

        if !query.is_empty() || self.is_file_dialog {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
        self.visible_indices = scored.into_iter().map(|(_, idx)| idx).collect();
        if self.selected_row >= self.visible_indices.len() {
            self.selected_row = 0;
        }
    }

    fn push_view_state(
        &self,
        cfg: &WindowKitConfig,
        items_changed: bool,
        reposition_window: bool,
    ) {
        let show_all_tabs = self.selected_tab_id.is_empty();
        let tabs: Vec<WorkspaceHubTabData> = self
            .tabs
            .iter()
            .map(|t| WorkspaceHubTabData {
                id: t.id.clone(),
                label: t.label.clone(),
                count: t.count as i32,
                selected: t.id == self.selected_tab_id,
            })
            .collect();

        let items: Vec<WorkspaceHubRowData> = if items_changed {
            self.visible_indices
                .iter()
                .enumerate()
                .filter_map(|(vis_idx, &cat_idx)| {
                    let c = self.catalog.get(cat_idx)?;
                    let kind_badge = if show_all_tabs {
                        if c.is_folder {
                            format!(
                                "{} · {}",
                                c.workspace_name,
                                self.lang.text(UiKey::WsHubKindFolder)
                            )
                        } else if c.directory_for_jump.is_some() {
                            format!(
                                "{} · {}",
                                c.workspace_name,
                                self.lang.text(UiKey::WsHubKindProject)
                            )
                        } else {
                            c.workspace_name.clone()
                        }
                    } else if c.is_folder {
                        self.lang.text(UiKey::WsHubKindFolder).to_string()
                    } else if c.directory_for_jump.is_some() {
                        self.lang.text(UiKey::WsHubKindProject).to_string()
                    } else {
                        String::new()
                    };
                    Some(WorkspaceHubRowData {
                        index: vis_idx as i32,
                        workspace_id: c.workspace_id.clone(),
                        workspace_name: c.workspace_name.clone(),
                        app_index: c.app_index as i32,
                        title: c.title.clone(),
                        subtitle: c.subtitle.clone(),
                        kind_badge,
                        number_label: if vis_idx < 9 {
                            (vis_idx + 1).to_string()
                        } else {
                            String::new()
                        },
                        icon_rgba: c.icon_rgba.clone(),
                        is_folder: c.is_folder,
                        has_directory: c.directory_for_jump.is_some(),
                        is_running: c.is_running,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        let active_ws_id = self.resolve_active_workspace_id().unwrap_or_default();
        let (active_ws_name, active_ws_count) = cfg
            .workspaces
            .items
            .iter()
            .find(|w| w.id == active_ws_id)
            .map(|w| (w.name.clone(), w.apps.len() as i32))
            .unwrap_or_default();

        let dialog_banner_text = if self.is_file_dialog {
            let proc_disp = if self.target_process_name.trim().is_empty() {
                self.lang.text(UiKey::WsHubCurrentApp).to_string()
            } else {
                Path::new(&self.target_process_name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&self.target_process_name)
                    .to_string()
            };
            self.lang.wshub_dialog_banner(&proc_disp)
        } else {
            String::new()
        };

        let ui_scale = self
            .active_monitor
            .as_ref()
            .map(|m| cfg.user_ui_scale_multiplier(m))
            .unwrap_or(1.0);

        let _ = overlay_ui_host().show_or_update_workspace_hub(WorkspaceHubViewState {
            theme: SlintThemeSpec {
                dark: cfg.is_dark_theme(),
                accent_hex: cfg.accent_color.clone(),
                lang: self.lang,
                ui_scale,
            },
            window_rect: self.window_rect,
            has_any_workspaces: !cfg.workspaces.items.is_empty(),
            tabs,
            items,
            items_changed,
            selected_index: self.selected_row as i32,
            active_workspace_id: active_ws_id,
            active_workspace_name: active_ws_name,
            active_workspace_count: active_ws_count,
            filter_text: self.filter_text.clone(),
            is_dialog_context: self.is_file_dialog,
            dialog_banner_text,
            pinned: self.pinned,
            maximized: self.maximized,
            status_toast: self.status_toast.clone(),
            reposition_window,
        });
    }
}

impl Default for WorkspaceHubManager {
    fn default() -> Self {
        Self::new()
    }
}

fn compute_hub_centered_rect(
    cfg: &WindowKitConfig,
    custom_size_dip: Option<(f32, f32)>,
) -> (RectI, Option<MonitorInfo>) {
    let (base_w_dip, base_h_dip) = custom_size_dip.unwrap_or((DEFAULT_HUB_WIDTH_DIP, DEFAULT_HUB_HEIGHT_DIP));
    #[cfg(feature = "windows-pal")]
    let mon = {
        let monitors = enumerate_monitors();
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        monitor_for_point(pt.x, pt.y, &monitors)
            .or_else(|| monitors.iter().find(|m| m.is_primary).cloned())
            .or_else(|| monitors.first().cloned())
    };
    #[cfg(not(feature = "windows-pal"))]
    let mon: Option<MonitorInfo> = {
        let _ = cfg;
        None
    };
    let Some(m) = mon else {
        return (
            RectI::from_xywh(160, 120, base_w_dip.round() as i32, base_h_dip.round() as i32),
            None,
        );
    };
    let s = cfg.effective_ui_scale(&m);
    let desired_w = (clamp_finite_f32(base_w_dip, 560.0, 2200.0) * s).round() as i32;
    let desired_h = (clamp_finite_f32(base_h_dip, 400.0, 1500.0) * s).round() as i32;
    let min_w = ((560.0 * s).round() as i32).min(m.work_rect.width().max(320));
    let min_h = ((400.0 * s).round() as i32).min(m.work_rect.height().max(240));
    let max_w = (m.work_rect.width() - (32.0 * s).round() as i32).max(min_w);
    let max_h = (m.work_rect.height() - (32.0 * s).round() as i32).max(min_h);
    let w = clamp_i32_safe(desired_w, min_w, max_w);
    let h = clamp_i32_safe(desired_h, min_h, max_h);
    let x = m.work_rect.left + (m.work_rect.width() - w) / 2;
    let y = m.work_rect.top + ((m.work_rect.height() - h) * 40 / 100);
    (RectI::from_xywh(x, y, w, h), Some(m))
}

/// 原子写文件并通过自定义窗口消息通知 Tools3000 宿主对目标文件对话框执行原地目录跳转
pub fn notify_host_workspace_dialog_jump(
    config_dir: &Path,
    dialog_hwnd: isize,
    folder_path: &str,
    trace_id: &str,
) -> bool {
    let mut payload = JsonValue::object();
    payload.insert("hwnd", JsonValue::from_i64(dialog_hwnd as i64));
    payload.insert("dialogHwnd", JsonValue::from_i64(dialog_hwnd as i64));
    payload.insert("path", JsonValue::String(folder_path.to_string()));
    payload.insert("folderPath", JsonValue::String(folder_path.to_string()));
    let file_path = config_dir.join(FILE_WORKSPACE_DIALOG_JUMP);
    if write_text_file_atomic(&file_path, &payload.to_string_compact()).is_err() {
        return false;
    }
    payload.insert(
        "resultPath",
        JsonValue::String(file_path.to_string_lossy().into_owned()),
    );
    let ipc_ok = crate::pal::emit_host_event("dialogJump", &payload.to_string_compact());
    let win_ok = if ipc_ok {
        false
    } else {
        post_message_to_host(HOST_WORKSPACE_DIALOG_JUMP_MSG_NAME, 1, dialog_hwnd)
    };
    let ok = ipc_ok || win_ok;
    wk_info!(
        trace_id,
        "workspaceHub",
        "notified host to jump file dialog hwnd=0x{:x} path='{}' ok={}",
        dialog_hwnd,
        folder_path,
        ok
    );
    ok
}

/// 通知 Tools3000 宿主打开设置窗口并深度直达「窗口管理 -> 工作区」页签
pub fn notify_host_open_workspace_manager(trace_id: &str) -> bool {
    let mut payload = JsonValue::object();
    payload.insert("tab", JsonValue::String("workspaces".to_string()));
    let ipc_ok = crate::pal::emit_host_event("openManager", &payload.to_string_compact());
    let win_ok = if ipc_ok {
        false
    } else {
        post_message_to_host(HOST_OPEN_WORKSPACE_MANAGER_MSG_NAME, 1, 0)
    };
    let ok = ipc_ok || win_ok;
    wk_info!(
        trace_id,
        "workspaceHub",
        "notified host to open workspace manager settings ok={}",
        ok
    );
    ok
}

#[cfg(feature = "windows-pal")]
fn post_message_to_host(msg_name: &str, wp: usize, lp: isize) -> bool {
    let host_cls = to_wide(HOST_MESSAGE_WINDOW_CLASS);
    let msg_wide = to_wide(msg_name);
    unsafe {
        let Ok(host_hwnd) = FindWindowW(PCWSTR(host_cls.as_ptr()), PCWSTR::null()) else {
            return false;
        };
        if host_hwnd.0.is_null() || !IsWindow(Some(host_hwnd)).as_bool() {
            return false;
        }
        let msg_id = RegisterWindowMessageW(PCWSTR(msg_wide.as_ptr()));
        if msg_id == 0 {
            return false;
        }
        PostMessageW(Some(host_hwnd), msg_id, WPARAM(wp), LPARAM(lp)).is_ok()
    }
}

#[cfg(not(feature = "windows-pal"))]
fn post_message_to_host(_msg_name: &str, _wp: usize, _lp: isize) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::WorkspaceProfile;

    fn make_test_config() -> WindowKitConfig {
        let mut cfg = WindowKitConfig::default();
        cfg.workspaces.items.push(WorkspaceProfile {
            id: "ws_dev".to_string(),
            name: "核心研发".to_string(),
            bound_layout_id: String::new(),
            move_existing_windows: true,
            minimize_unrelated: None,
            unrelated_action: None,
            apps: vec![
                WorkspaceAppEntry {
                    entry_kind: "folder".to_string(),
                    project_path: r"C:\repo\Tools3000".to_string(),
                    exe_path: r"C:\Windows\explorer.exe".to_string(),
                    args: r#""C:\repo\Tools3000""#.to_string(),
                    process_name: "explorer.exe".to_string(),
                    app_name: "Tools3000".to_string(),
                    title_hint: "Tools3000".to_string(),
                    aumid: String::new(),
                    monitor_id: String::new(),
                    monitor_friendly: String::new(),
                    monitor_orientation: None,
                    monitor_index: None,
                    zone_index: None,
                    zone_indices: Vec::new(),
                    rel_rect: None,
                    rect: None,
                    maximized: false,
                    minimized: false,
                    run_as_admin: false,
                    always_on_top: false,
                    opacity_percent: None,
                },
                WorkspaceAppEntry {
                    entry_kind: "app".to_string(),
                    project_path: r"C:\repo\SBOTerminal".to_string(),
                    exe_path: r"C:\VSCode\Code.exe".to_string(),
                    args: r#""C:\repo\SBOTerminal""#.to_string(),
                    process_name: "Code.exe".to_string(),
                    app_name: "Visual Studio Code · SBOTerminal".to_string(),
                    title_hint: "main.ts - SBOTerminal - Visual Studio Code".to_string(),
                    aumid: String::new(),
                    monitor_id: String::new(),
                    monitor_friendly: String::new(),
                    monitor_orientation: None,
                    monitor_index: None,
                    zone_index: None,
                    zone_indices: Vec::new(),
                    rel_rect: None,
                    rect: None,
                    maximized: false,
                    minimized: false,
                    run_as_admin: false,
                    always_on_top: false,
                    opacity_percent: None,
                },
            ],
        });
        cfg
    }

    #[test]
    fn workspace_hub_filters_by_pinyin_and_prioritizes_folders_in_dialog_context() {
        let cfg = make_test_config();
        let mut mgr = WorkspaceHubManager::new();
        mgr.is_file_dialog = true;
        mgr.prev_hwnd = 0x12345;
        mgr.rebuild_catalog(&cfg);
        mgr.recompute_visible_indices();

        assert_eq!(mgr.visible_indices.len(), 2);
        // 文件对话框上下文优先将纯文件夹排在首位
        assert!(mgr.catalog[mgr.visible_indices[0]].is_folder);

        // 支持工作区名拼音首字母过滤 ("hxyf" -> "核心研发") 与项目名过滤 ("sbo")
        mgr.filter_text = "hxyf".to_string();
        mgr.recompute_visible_indices();
        assert_eq!(mgr.visible_indices.len(), 2);

        mgr.filter_text = "sbo".to_string();
        mgr.recompute_visible_indices();
        assert_eq!(mgr.visible_indices.len(), 1);
        assert_eq!(
            mgr.catalog[mgr.visible_indices[0]].directory_for_jump.as_deref(),
            Some(r"C:\repo\SBOTerminal")
        );

        // 文件对话框上下文激活带目录的 IDE 项目条目，触发原地跳转并关闭面板
        mgr.open = true;
        let outcome = mgr.activate_visible_row(0, "default", &cfg, "test");
        match outcome {
            WorkspaceHubOutcome::JumpFileDialog {
                dialog_hwnd,
                folder_path,
            } => {
                assert_eq!(dialog_hwnd, 0x12345);
                assert_eq!(folder_path, r"C:\repo\SBOTerminal");
                assert!(!mgr.is_open());
            }
            other => panic!("expected JumpFileDialog outcome, got {:?}", other),
        }
    }

    #[test]
    fn workspace_hub_keeps_open_on_single_row_launch_and_respects_pin_and_bounds() {
        let cfg = make_test_config();
        let mut mgr = WorkspaceHubManager::new();
        mgr.open = true;
        mgr.is_file_dialog = false;
        mgr.rebuild_catalog(&cfg);
        mgr.recompute_visible_indices();

        // 策略纯函数验证：非对话框单行启动/终端/复制路径均不关闭，仅文件对话框目录跳转关闭
        assert!(!should_close_after_row_activation(false, SingleLaunchMode::Default, true));
        assert!(!should_close_after_row_activation(false, SingleLaunchMode::Terminal, true));
        assert!(!should_close_after_row_activation(false, SingleLaunchMode::CopyPath, true));
        assert!(should_close_after_row_activation(true, SingleLaunchMode::Default, true));
        assert!(!should_close_after_row_activation(true, SingleLaunchMode::CopyPath, true));

        // 失焦策略验证：置顶、启动护盾或刚打开 180ms 过渡护盾期间严禁误关，常规失焦才关闭
        assert!(!should_dismiss_on_focus_loss(true, false, false));
        assert!(!should_dismiss_on_focus_loss(false, true, false));
        assert!(!should_dismiss_on_focus_loss(false, false, true));
        assert!(!should_dismiss_on_focus_loss(true, true, true));
        assert!(should_dismiss_on_focus_loss(false, false, false));

        // 常规模式下激活单行（如点击目录行的“打开”）：保持面板开启 + 激活启动护盾 + 更新即时反馈
        let outcome = mgr.activate_visible_row(0, "default", &cfg, "test");
        match outcome {
            WorkspaceHubOutcome::LaunchSingleItem {
                entry,
                mode,
                keep_hub_open,
            } => {
                assert_eq!(entry.app_name, "Tools3000");
                assert_eq!(mode, SingleLaunchMode::Default);
                assert!(keep_hub_open);
                assert!(mgr.is_open());
                assert!(mgr.is_in_launch_hold());
                assert!(mgr.status_toast.contains("Tools3000"));
            }
            other => panic!("expected LaunchSingleItem, got {:?}", other),
        }

        // 启动护盾期间收到新开窗口触发的失焦事件：严禁关闭面板
        let blur_during_hold = mgr.handle_slint_event(&SlintUiEvent::WsHubFocusLost, &cfg, "test");
        assert!(matches!(blur_during_hold, WorkspaceHubOutcome::None));
        assert!(mgr.is_open());

        // 开启置顶后即使护盾结束、窗口失焦也不关闭，且 8 向缩放后的逻辑尺寸会被记忆
        let _ = mgr.handle_slint_event(&SlintUiEvent::WsHubTogglePin, &cfg, "test");
        assert!(mgr.pinned);
        mgr.launch_hold_until = None;
        let blur_pinned = mgr.handle_slint_event(&SlintUiEvent::WsHubFocusLost, &cfg, "test");
        assert!(matches!(blur_pinned, WorkspaceHubOutcome::None));
        assert!(mgr.is_open());

        let _ = mgr.handle_slint_event(
            &SlintUiEvent::WsHubBoundsChanged {
                rect: RectI::from_xywh(100, 100, 1500, 960),
                scale: 1.5,
                maximized: false,
            },
            &cfg,
            "test",
        );
        let (w_dip, h_dip) = mgr.custom_size_dip.expect("custom dip size must be remembered");
        assert!((w_dip - 1000.0).abs() < 0.5);
        assert!((h_dip - 640.0).abs() < 0.5);

        // 取消置顶且无护盾时失焦自动收起
        let _ = mgr.handle_slint_event(&SlintUiEvent::WsHubTogglePin, &cfg, "test");
        assert!(!mgr.pinned);
        let blur_unpinned = mgr.handle_slint_event(&SlintUiEvent::WsHubFocusLost, &cfg, "test");
        assert!(matches!(blur_unpinned, WorkspaceHubOutcome::Closed));
        assert!(!mgr.is_open());
    }
}
