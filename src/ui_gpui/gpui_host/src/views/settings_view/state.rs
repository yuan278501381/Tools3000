// ─────────────────────────────────────────────────────────────────────────────
// settings_view/state.rs — 强类型子状态结构体与设置视图共享模型 (Zed 单实体组合模式)
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{Entity, ScrollHandle, SharedString, Subscription};
use serde_json::Value;
use tools3000_settings_model::SettingsViewMode;
use tools3000_todo_engine::DetectedMicrosoftTodoDb;

use crate::i18n;
use crate::theme_bridge::SurfaceMaterial;

use super::gesture_studio;
use super::pages_control;
use super::pages_system;
use super::settings_hotkey::RecordingPauseState;
use super::settings_modals;
use super::settings_topbar::TopBarPopover;

/// 通用取色器预设调色板（含跟随系统/主题的 "auto"）
pub(in crate::views) const COLOR_PICKER_SWATCHES: &[(&str, &str, u32)] = &[
    ("auto", "跟随主题", 0x2563EB),
    ("#3B82F6", "深海蓝", 0x3B82F6),
    ("#06B6D4", "冰川青", 0x06B6D4),
    ("#8B5CF6", "极光紫", 0x8B5CF6),
    ("#10B981", "翡翠绿", 0x10B981),
    ("#F59E0B", "琥珀橙", 0xF59E0B),
    ("#F43F5E", "绯红玫", 0xF43F5E),
    ("#FFFFFF", "纯雪白", 0xFFFFFF),
    ("#111827", "曜石黑", 0x111827),
];

#[derive(Debug, Clone)]
pub(in crate::views) struct SnapZoneRect {
    pub(super) index: usize,
    pub(super) x_pct: f32,
    pub(super) y_pct: f32,
    pub(super) w_pct: f32,
    pub(super) h_pct: f32,
}

#[derive(Debug, Clone)]
pub(in crate::views) struct SnapLayoutModel {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) zones: Vec<SnapZoneRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::views) enum ActiveModal {
    Onboarding {
        step: u8,
    },
    Feedback,
    WhatsNew,
    Confirm {
        title: String,
        message: String,
        confirm_label: String,
        danger: bool,
        rpc_method: String,
        payload: Value,
        success_msg: String,
        refresh_page: String,
    },
    WindowPicker {
        /// 写入目标标签："global_excl" | "hotkey_excl:<name>" | "gesture_scope" | "rm_profile" | "rm_excl" | "wm_snap_excl" | "wm_altdrag_excl"
        target_tag: String,
        title: String,
    },
    HotkeyExclusion {
        hotkey_name: String,
    },
    DataDirMigration(settings_modals::DataDirMigrationModalState),
    AutoThemeRegistryConfirm(pages_system::auto_theme::AutoThemeRegistryConfirmModalState),
}


/// 全站设置页唯一内容区最大宽度（单一事实源 SSOT）：
/// 1280px 笔记本 / 竖屏 / 1080p@125%-150% 自动 100% 铺满；
/// 2K / 4K / 21:9 / 32:9 带鱼屏下全站 24 页页头、二级 Tab、工作台与表单卡片 100% 同一垂直边线对称居中，0px 跳动。
pub(in crate::views) const SETTINGS_CANVAS_MAX_W: f32 = 1400.0;

/// 子页面/弹窗按需懒创建的输入控件槽位（彻底消除打开设置窗瞬间急切创建 32 个未访问页面 InputState）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::views) enum LazyInputSlot {
    BackupFolder,
    BackupWebdavUrl,
    BackupWebdavUser,
    BackupWebdavPass,
    BackupS3Endpoint,
    BackupS3Region,
    BackupS3Bucket,
    BackupS3Prefix,
    BackupS3Ak,
    BackupS3Sk,
    BackupPassphrase,
    BackupRestorePass,
    GlobalExcl,
    TodoQuickAdd,
    WfName,
    WfDesc,
    WfSampleText,
    PinGroupName,
    HistorySearch,
    HotcornerKeystroke,
    TeSearch,
    TeTrigger,
    TeLabel,
    WorkspaceName,
    RmFromKey,
    RmToVal,
    RmExcl,
    SearchExcl,
    DlgFavPath,
    DlgBlacklist,
    RemoteProc,
    FeedbackTitle,
    FeedbackContact,
}

impl LazyInputSlot {
    pub(super) const fn spec(self) -> (&'static str, bool) {
        match self {
            Self::BackupFolder => ("选择本地同步盘目录（如 OneDrive / Dropbox 文件夹）", false),
            Self::BackupWebdavUrl => ("WebDAV 地址（如 https://dav.example.com/Tools3000）", false),
            Self::BackupWebdavUser => ("WebDAV 用户名 / 邮箱", false),
            Self::BackupWebdavPass => ("应用专用凭证（本地加密存储）", true),
            Self::BackupS3Endpoint => ("对象存储 Endpoint（如 https://<id>.r2.cloudflarestorage.com）", false),
            Self::BackupS3Region => ("区域 Region（如 auto / us-east-1）", false),
            Self::BackupS3Bucket => ("存储桶 Bucket 名称", false),
            Self::BackupS3Prefix => ("对象前缀 Prefix（默认 tools3000-backups/）", false),
            Self::BackupS3Ak => ("Access Key ID", false),
            Self::BackupS3Sk => ("Secret Access Key", true),
            Self::BackupPassphrase => ("AES-256-GCM 端到端加密口令", true),
            Self::BackupRestorePass => ("输入该备份包的 AES-256 解密口令", true),
            Self::GlobalExcl => ("输入进程名（如 valorant.exe）按回车或点击添加", false),
            Self::TodoQuickAdd => ("快速添加一条待办至「我的一天」，支持 #标签，回车即存...", false),
            Self::WfName => ("动作流名称（如：净化文本并翻译）", false),
            Self::WfDesc => ("简要描述用途（可选）", false),
            Self::WfSampleText => ("输入或粘贴测试文本，实时查看动作流处理结果...", false),
            Self::PinGroupName => ("输入贴图分组新名称...", false),
            Self::HistorySearch => ("按文件名、应用、窗口标题或日期筛选...", false),
            Self::HotcornerKeystroke => ("自定义快捷键（如 Win+Tab / Ctrl+Shift+S）", false),
            Self::TeSearch => ("搜索触发词、展开正文或标签...", false),
            Self::TeTrigger => ("触发缩写（如 ;sig 或 ;mail）", false),
            Self::TeLabel => ("短语备注标签（可选）", false),
            Self::WorkspaceName => ("输入新工作区名称（如：全栈开发 / 日常办公）...", false),
            Self::RmFromKey => ("源触发键（如 H / CapsLock+J）", false),
            Self::RmToVal => ("目标输出（如 Left / Ctrl+C / 程序路径）", false),
            Self::RmExcl => ("排除进程名（如 cs2.exe）", false),
            Self::SearchExcl => ("输入要排除索引的目录完整路径...", false),
            Self::DlgFavPath => ("输入收藏文件夹完整路径（如 D:\\Projects）", false),
            Self::DlgBlacklist => ("输入要排除对话框助手的进程名（如 notepad.exe）", false),
            Self::RemoteProc => ("添加远控软件进程名（如 todesk.exe / rustdesk.exe）", false),
            Self::FeedbackTitle => ("一句话概括您遇到的问题或体验建议...", false),
            Self::FeedbackContact => ("可选联系方式或 GitHub 用户名（便于跟进回复）", false),
        }
    }

    pub(super) fn localized_placeholder(self) -> SharedString {
        let (zh, _) = self.spec();
        let en = match self {
            Self::BackupFolder => "Select local sync folder (e.g. OneDrive / Dropbox)",
            Self::BackupWebdavUrl => "WebDAV URL (e.g. https://dav.example.com/Tools3000)",
            Self::BackupWebdavUser => "WebDAV username / email",
            Self::BackupWebdavPass => "App-specific password (encrypted locally)",
            Self::BackupS3Endpoint => "S3 Endpoint (e.g. https://<id>.r2.cloudflarestorage.com)",
            Self::BackupS3Region => "Region (e.g. auto / us-east-1)",
            Self::BackupS3Bucket => "Bucket name",
            Self::BackupS3Prefix => "Object prefix (default: tools3000-backups/)",
            Self::BackupS3Ak => "Access Key ID",
            Self::BackupS3Sk => "Secret Access Key",
            Self::BackupPassphrase => "AES-256-GCM end-to-end encryption passphrase",
            Self::BackupRestorePass => "Enter AES-256 passphrase for this backup package",
            Self::GlobalExcl => "Enter process name (e.g. valorant.exe) and press Enter",
            Self::TodoQuickAdd => "Quick add task to My Day, supports #tags, press Enter...",
            Self::WfName => "Workflow name (e.g. Clean text & translate)",
            Self::WfDesc => "Short description (optional)",
            Self::WfSampleText => "Enter or paste sample text to preview workflow output...",
            Self::PinGroupName => "Enter new pin group name...",
            Self::HistorySearch => "Filter by filename, app, window title, or date...",
            Self::HotcornerKeystroke => "Custom shortcut (e.g. Win+Tab / Ctrl+Shift+S)",
            Self::TeSearch => "Search triggers, expanded text, or tags...",
            Self::TeTrigger => "Trigger abbreviation (e.g. ;sig or ;mail)",
            Self::TeLabel => "Snippet label / note (optional)",
            Self::WorkspaceName => "Enter new workspace name (e.g. Full-Stack Dev)...",
            Self::RmFromKey => "Source key (e.g. H / CapsLock+J)",
            Self::RmToVal => "Target output (e.g. Left / Ctrl+C / app path)",
            Self::RmExcl => "Excluded process name (e.g. cs2.exe)",
            Self::SearchExcl => "Enter full folder path to exclude from indexing...",
            Self::DlgFavPath => "Enter full favorite folder path (e.g. D:\\Projects)",
            Self::DlgBlacklist => "Enter process name to exclude (e.g. notepad.exe)",
            Self::RemoteProc => "Add remote client process (e.g. todesk.exe / rustdesk.exe)",
            Self::FeedbackTitle => "Summarize the issue or suggestion in one sentence...",
            Self::FeedbackContact => "Optional email or GitHub username for follow-up",
        };
        let key = match self {
            Self::WfSampleText => "workflows.sandbox_sample_placeholder",
            _ => "",
        };
        i18n::t_or(key, zh, en)
    }

    pub(super) const fn backup_field_key(self) -> Option<&'static str> {
        match self {
            Self::BackupFolder => Some("folderPath"),
            Self::BackupWebdavUrl => Some("webdavUrl"),
            Self::BackupWebdavUser => Some("webdavUsername"),
            Self::BackupS3Endpoint => Some("s3Endpoint"),
            Self::BackupS3Region => Some("s3Region"),
            Self::BackupS3Bucket => Some("s3Bucket"),
            Self::BackupS3Prefix => Some("s3Prefix"),
            Self::BackupS3Ak => Some("s3AccessKeyId"),
            _ => None,
        }
    }
}

/// 零轮询事件驱动异步脏标记（写入队列后立即经 mpsc 通道 <0.1ms 唤醒主线程消费，
/// 空闲时彻底阻塞挂起零 CPU 占用；窗口销毁后 Sender 释放自动优雅退出后台协程）。
#[derive(Clone)]
pub(in crate::views) struct AsyncWakeFlag {
    dirty: Arc<AtomicBool>,
    tx: std::sync::mpsc::Sender<()>,
}

impl AsyncWakeFlag {
    pub(super) fn new() -> (Self, std::sync::mpsc::Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            Self {
                dirty: Arc::new(AtomicBool::new(false)),
                tx,
            },
            rx,
        )
    }

    pub(super) fn store(&self, val: bool, order: Ordering) {
        self.dirty.store(val, order);
        if val {
            let _ = self.tx.send(());
        }
    }

    pub(super) fn dirty_flag(&self) -> Arc<AtomicBool> {
        self.dirty.clone()
    }
}


#[derive(Default)]
pub(in crate::views) struct ProcIconCacheState {
    /// 本会话已通过 `system.getProcessIcons` 查询过的规范化进程名（带负缓存保护，冷退场时清空）
    pub(super) proc_icon_queried: HashSet<String>,
    /// 当前正在异步查询中的规范化进程名集合（防并发重复请求）
    pub(super) proc_icon_inflight: HashSet<String>,
}

#[derive(Default)]
pub(in crate::views) struct InputRegistryState {
    pub(super) text_inputs: HashMap<String, Entity<InputState>>,
    pub(super) textarea_inputs: HashMap<String, Entity<TextareaState>>,
    pub(super) text_input_placeholders: HashMap<String, SharedString>,
    pub(super) textarea_placeholders: HashMap<String, SharedString>,
    pub(super) text_input_last_backend: HashMap<String, String>,
    pub(super) lazy_inputs: HashMap<LazyInputSlot, Entity<InputState>>,
    pub(super) lazy_input_subs: HashMap<LazyInputSlot, Subscription>,
}

pub(in crate::views) struct HotkeyUiState {
    pub(super) recording_hotkey: Option<String>,
    pub(super) inline_hotkey_target: Option<String>,
    pub(super) inline_hotkey_allow_single: bool,
    pub(super) last_mod_tap: Option<(&'static str, std::time::Instant)>,
    pub(super) mouse_down_cancelled_recording: Option<(String, std::time::Instant)>,
    pub(super) last_sent_recording_pause: RecordingPauseState,
    pub(super) hotkey_conflicts: HashMap<String, String>,
    pub(super) hotkeys_list: Vec<Value>,
    pub(super) global_exclusions: Vec<String>,
    pub(super) per_hotkey_exclusions: HashMap<String, Vec<String>>,
    pub(super) hotkey_filter_domain: &'static str,
    pub(super) hotkey_exclusions_open: bool,
}

impl Default for HotkeyUiState {
    fn default() -> Self {
        Self {
            recording_hotkey: None,
            inline_hotkey_target: None,
            inline_hotkey_allow_single: false,
            last_mod_tap: None,
            mouse_down_cancelled_recording: None,
            last_sent_recording_pause: RecordingPauseState::default(),
            hotkey_conflicts: HashMap::new(),
            hotkeys_list: Vec::new(),
            global_exclusions: Vec::new(),
            per_hotkey_exclusions: HashMap::new(),
            hotkey_filter_domain: "all",
            hotkey_exclusions_open: false,
        }
    }
}

pub(in crate::views) struct ModalFeedbackState {
    pub(super) active_modal: Option<ActiveModal>,
    pub(super) modal_backdrop_guard: settings_modals::ModalBackdropDismissGuard,
    pub(super) active_topbar_popover: Option<TopBarPopover>,
    pub(super) onboarding_view_mode: SettingsViewMode,
    pub(super) onboarding_theme: String,
    pub(super) onboarding_accent: String,
    pub(super) onboarding_material: SurfaceMaterial,
    pub(super) feedback_type: &'static str,
    pub(super) feedback_include_logs: bool,
    pub(super) feedback_submitting: bool,
    pub(super) feedback_result: Option<Value>,
    pub(super) whats_new_scroll: ScrollHandle,
}

impl ModalFeedbackState {
    pub(super) fn new(
        initial_active_modal: Option<ActiveModal>,
        initial_topbar_popover: Option<TopBarPopover>,
        initial_theme: String,
        onboarding_accent: String,
        surface_material: SurfaceMaterial,
    ) -> Self {
        Self {
            active_modal: initial_active_modal,
            modal_backdrop_guard: settings_modals::ModalBackdropDismissGuard::new(),
            active_topbar_popover: initial_topbar_popover,
            onboarding_view_mode: SettingsViewMode::Standard,
            onboarding_theme: initial_theme,
            onboarding_accent,
            onboarding_material: surface_material,
            feedback_type: "bug",
            feedback_include_logs: true,
            feedback_submitting: false,
            feedback_result: None,
            whats_new_scroll: ScrollHandle::new(),
        }
    }
}

pub(in crate::views) struct BackupPageState {
    pub(super) backup_provider: String,
    pub(super) backup_enabled: bool,
    pub(super) backup_auto_on_exit: bool,
    pub(super) backup_encrypt: bool,
    pub(super) backup_keep_count: i32,
    pub(super) backup_s3_path_style: bool,
    pub(super) backup_snapshots: Vec<Value>,
    pub(super) backup_detected_folders: Vec<Value>,
    pub(super) backup_hydrated: bool,
    pub(super) backup_last_status: Option<String>,
    pub(super) backup_scope_settings: bool,
    pub(super) backup_scope_gesture_scripts: bool,
    pub(super) backup_scope_todo: bool,
    pub(super) backup_scope_clipboard: bool,
    pub(super) backup_scope_api_secrets: bool,
    pub(super) backup_scope_preserve_local_paths: bool,
    pub(super) backup_scope_clip_text: bool,
    pub(super) backup_scope_clip_color: bool,
    pub(super) backup_scope_clip_image: bool,
    pub(super) backup_scope_clip_file: bool,
    pub(super) backup_scope_clip_max_img_kb: i32,
    pub(super) backup_scope_clip_max_total_mb: i32,
    pub(super) backup_scope_clip_max_items: i32,
    pub(super) backup_local_inspect_path: Option<String>,
    pub(super) backup_local_inspect_summary: Option<Value>,
    pub(super) backup_local_requires_passphrase: bool,
    pub(super) backup_local_export_encrypt: bool,
    pub(super) backup_local_busy: bool,
    pub(super) backup_sync_busy: bool,
    pub(super) backup_sync_status: Option<Value>,
}

impl Default for BackupPageState {
    fn default() -> Self {
        Self {
            backup_provider: "folder".into(),
            backup_enabled: false,
            backup_auto_on_exit: false,
            backup_encrypt: false,
            backup_keep_count: 10,
            backup_s3_path_style: true,
            backup_snapshots: Vec::new(),
            backup_detected_folders: Vec::new(),
            backup_hydrated: false,
            backup_last_status: None,
            backup_scope_settings: true,
            backup_scope_gesture_scripts: true,
            backup_scope_todo: true,
            backup_scope_clipboard: false,
            backup_scope_api_secrets: false,
            backup_scope_preserve_local_paths: true,
            backup_scope_clip_text: true,
            backup_scope_clip_color: true,
            backup_scope_clip_image: false,
            backup_scope_clip_file: false,
            backup_scope_clip_max_img_kb: 2048,
            backup_scope_clip_max_total_mb: 16,
            backup_scope_clip_max_items: 500,
            backup_local_inspect_path: None,
            backup_local_inspect_summary: None,
            backup_local_requires_passphrase: false,
            backup_local_export_encrypt: false,
            backup_local_busy: false,
            backup_sync_busy: false,
            backup_sync_status: None,
        }
    }
}

pub(in crate::views) struct MediaTodoPagesState {
    pub(super) todo_counts: (usize, usize, usize, usize),
    pub(super) todo_detected_ms_dbs: Vec<DetectedMicrosoftTodoDb>,
    pub(super) todo_last_import_summary: Option<String>,
    pub(super) todo_last_export_path: Option<std::path::PathBuf>,
    pub(super) todo_importing: bool,
    pub(super) pin_group_state: Value,
    pub(super) saved_regions: Vec<Value>,
    pub(super) rec_capabilities: Value,
    pub(super) editable_layers_stats: Value,
    pub(super) editing_pin_group_id: Option<i64>,
    pub(super) history_items: Vec<Value>,
    pub(super) history_filter: String,
    pub(super) history_starred_only: bool,
    pub(super) history_app_filter: String,
    pub(super) cap_tmpl_debounce_seq: u64,
    pub(super) cap_saveas_tmpl_debounce_seq: u64,
    pub(super) ocr_status: Value,
    pub(super) inpaint_status: Value,
    pub(super) clipboard_stats: Value,
    pub(super) te_rules: Vec<Value>,
    pub(super) te_filter: String,
    pub(super) te_editing_id: Option<String>,
    pub(super) te_form_open: bool,
}

impl Default for MediaTodoPagesState {
    fn default() -> Self {
        Self {
            todo_counts: (0, 0, 0, 0),
            todo_detected_ms_dbs: Vec::new(),
            todo_last_import_summary: None,
            todo_last_export_path: None,
            todo_importing: false,
            pin_group_state: serde_json::json!({}),
            saved_regions: Vec::new(),
            rec_capabilities: serde_json::json!({}),
            editable_layers_stats: serde_json::json!({}),
            editing_pin_group_id: None,
            history_items: Vec::new(),
            history_filter: String::new(),
            history_starred_only: false,
            history_app_filter: String::new(),
            cap_tmpl_debounce_seq: 0,
            cap_saveas_tmpl_debounce_seq: 0,
            ocr_status: serde_json::json!({}),
            inpaint_status: serde_json::json!({}),
            clipboard_stats: serde_json::json!({}),
            te_rules: Vec::new(),
            te_filter: String::new(),
            te_editing_id: None,
            te_form_open: false,
        }
    }
}

pub(in crate::views) struct ControlPagesState {
    pub(super) gesture_profiles: Vec<Value>,
    pub(super) gesture_scope_rules: Vec<Value>,
    pub(super) gesture_active_profile_name: String,
    pub(super) gesture_filter_cat: &'static str,
    pub(super) gesture_search_query: String,
    pub(super) gesture_editor_open: bool,
    pub(super) gesture_editing_idx: Option<usize>,
    pub(super) gesture_edit_action_type: i64,
    pub(super) gesture_edit_instant: bool,
    pub(super) gesture_edit_silent: bool,
    pub(super) gesture_add_scope_open: bool,
    pub(super) gesture_add_scope_effect: i64,
    pub(super) gesture_pro_apps_expanded: bool,
    pub(super) gesture_sandbox: gesture_studio::GestureSandboxState,
    pub(super) gesture_shapes_state: pages_control::GestureShapesState,
    pub(super) gesture_pause_ticker_seq: u64,
    pub(super) gesture_state_synced_ms: u64,
    pub(super) selected_hotcorner: &'static str,
    pub(super) selected_snap_layout_id: String,
    pub(super) wm_enabled: bool,
    pub(super) wm_running: bool,
    pub(super) wm_pid: i64,
    pub(super) wm_ram_mb: f64,
    pub(super) rm_selected_profile_idx: usize,
    pub(super) rm_new_rule_open: bool,
    pub(super) rm_new_action_type: &'static str,
    pub(super) rm_active_tab: &'static str,
    pub(super) rm_editing_rule_id: Option<String>,
    pub(super) rm_new_only_no_mod: bool,
    pub(super) rm_new_prog_hide: bool,
    pub(super) rm_new_prog_admin: bool,
    pub(super) rm_add_profile_open: bool,
    pub(super) remapper_macro_ui: pages_control::RemapperMacroUiState,
    pub(super) search_service_status: Value,
    pub(super) search_drives: Vec<Value>,
    pub(super) search_cli_info: Value,
    pub(super) dialog_favorites: Vec<Value>,
    pub(super) dialog_app_memories: Vec<Value>,
    pub(super) dialog_blacklist: Vec<String>,
    pub(super) remote_state: Value,
    pub(super) keycast_position: String,
}

impl Default for ControlPagesState {
    fn default() -> Self {
        Self {
            gesture_profiles: Vec::new(),
            gesture_scope_rules: Vec::new(),
            gesture_active_profile_name: "default".to_string(),
            gesture_filter_cat: "all",
            gesture_search_query: String::new(),
            gesture_editor_open: false,
            gesture_editing_idx: None,
            gesture_edit_action_type: 0,
            gesture_edit_instant: false,
            gesture_edit_silent: false,
            gesture_add_scope_open: false,
            gesture_add_scope_effect: 2,
            gesture_pro_apps_expanded: false,
            gesture_sandbox: gesture_studio::GestureSandboxState::default(),
            gesture_shapes_state: pages_control::GestureShapesState::default(),
            gesture_pause_ticker_seq: 0,
            gesture_state_synced_ms: 0,
            selected_hotcorner: "topRight",
            selected_snap_layout_id: "template_priority_grid".into(),
            wm_enabled: false,
            wm_running: false,
            wm_pid: 0,
            wm_ram_mb: 0.0,
            rm_selected_profile_idx: 0,
            rm_new_rule_open: false,
            rm_new_action_type: "key",
            rm_active_tab: "caps",
            rm_editing_rule_id: None,
            rm_new_only_no_mod: false,
            rm_new_prog_hide: true,
            rm_new_prog_admin: false,
            rm_add_profile_open: false,
            remapper_macro_ui: pages_control::RemapperMacroUiState::default(),
            search_service_status: serde_json::json!({}),
            search_drives: Vec::new(),
            search_cli_info: serde_json::json!({}),
            dialog_favorites: Vec::new(),
            dialog_app_memories: Vec::new(),
            dialog_blacklist: Vec::new(),
            remote_state: serde_json::json!({}),
            keycast_position: "bottom_center".into(),
        }
    }
}

pub(in crate::views) struct StatsPerfAboutState {
    pub(super) stats_range: &'static str,
    pub(super) stats_layout: &'static str,
    pub(super) stats_heatmap_palette: &'static str,
    pub(super) stats_selected_vk: Option<u32>,
    pub(super) stats_trend_hover_idx: Option<usize>,
    pub(super) ws_hovered_app_idx: Option<usize>,
    pub(super) stats_today: Value,
    pub(super) stats_history: Vec<Value>,
    pub(super) stats_total: Value,
    pub(super) stats_lock_states: Value,
    pub(super) stats_clear_confirm: bool,
    pub(super) stats_enabled: bool,
    pub(super) stats_count_key_repeat: bool,
    pub(super) perf_profile: Value,
    pub(super) perf_metrics: Value,
    pub(super) system_info: Value,
    pub(super) update_state: Value,
    pub(super) privacy_ping_preview: Value,
}

impl Default for StatsPerfAboutState {
    fn default() -> Self {
        Self {
            stats_range: "today",
            stats_layout: "104",
            stats_heatmap_palette: "theme",
            stats_selected_vk: None,
            stats_trend_hover_idx: None,
            ws_hovered_app_idx: None,
            stats_today: serde_json::json!({}),
            stats_history: Vec::new(),
            stats_total: serde_json::json!({}),
            stats_lock_states: serde_json::json!({}),
            stats_clear_confirm: false,
            stats_enabled: true,
            stats_count_key_repeat: false,
            perf_profile: serde_json::json!({}),
            perf_metrics: serde_json::json!({}),
            system_info: serde_json::json!({}),
            update_state: serde_json::json!({}),
            privacy_ping_preview: serde_json::json!({}),
        }
    }
}
