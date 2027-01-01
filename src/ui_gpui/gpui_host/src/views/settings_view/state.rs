// ── settings_view/state.rs — SettingsAppView 单 Entity 核心状态与构造/缓存管理 ──

#![allow(unused_imports)]
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarPlacement};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _, Size, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, AnyElement, AppContext as _, Bounds, ClipboardItem,
    Context, Div, ElementId, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels,
    Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    action_label_en, build_domain_update_rpc_with_context, default_active_plugins, default_sub_tab,
    default_value, evaluate_dependency, evaluate_dependency_hints, find_page_by_id,
    float_stepper_from_hundredths, float_stepper_to_hundredths, is_modified,
    is_page_visible_in_sidebar_for_mode, is_setting_locked, normalize_plugin_id,
    normalize_setting_value, plugin_id_for_master_toggle, query_settings, resolve_domain_value,
    resolve_hotkey_display_name_i18n, write_dotted_value, ControlKind, DependencyEval,
    PageCategory, QueryFilter, SettingDef, SettingsViewMode, PAGES, PAGE_TABS,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    today_iso_date, DetectedMicrosoftTodoDb, TodoStore,
};

use crate::assets_icons::{lucide_svg, nav_icon_name};
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, detect_system_dark_mode, normalize_accent_id,
    set_current_surface_material, sync_theme_font_for_current_locale, GpuiPalette, SurfaceMaterial,
};
use crate::typography::{fpx, scale_dim, spx};
use crate::ui_primitives::{
    animated_page_enter, cache_process_icon_uri, clear_app_icon_cache, clear_search_capsule,
    desktop_status_bar, elevated_card, flat_divider, floating_shadows, get_cached_process_icon,
    hotkey_empty_prompt, hotkey_recorder_slot, hotkey_recording_prompt, kbd_combo,
    kbd_combo_compact, mono_nav_icon, paper_surface, pill_shadows, segmented_track, t3k_btn_icon,
    t3k_button, t3k_icon_button, t3k_input, t3k_input_bare, titlebar_safe_content_row, T3kButton,
    TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL, TAB_H_STANDARD,
    TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};
use super::{
    gesture_studio, pages_control, pages_media, pages_system, pages_wm_tabs,
    settings_choice_dropdown, settings_hotkey, settings_modals, settings_sticky, settings_topbar,
};
use super::primitives::*;
use super::settings_hotkey::RecordingPauseState;
use super::settings_sticky::SettingsStickyTracker;
use super::settings_topbar::TopBarPopover;

pub struct SettingsAppView {
    // ── 核心外观、导航与响应式状态 ──
    pub(in crate::views) diag: GpuiHostDiagnostics,
    pub(in crate::views) dark: bool,
    pub(in crate::views) theme_mode: String, // "system" | "light" | "dark"
    pub(in crate::views) accent: String,
    pub(in crate::views) lang: String,
    pub(in crate::views) view_mode: SettingsViewMode,
    pub(in crate::views) active_page: String,
    pub(in crate::views) active_sub_tab: String,
    pub(in crate::views) page_anim_seq: u64,
    pub(in crate::views) sidebar_user_collapsed: Option<bool>,
    pub(in crate::views) search_query: String,
    pub(in crate::views) pending_clear_search_input: bool,
    pub(in crate::views) modified_only: bool,
    pub(in crate::views) advanced_expanded: bool,
    pub(super) sticky: SettingsStickyTracker,
    pub(in crate::views) elevated: bool,
    pub(in crate::views) toast_text: Option<(String, bool)>,
    pub(super) toast_last_key: Option<(String, bool)>,
    pub(super) toast_seq: u64,
    pub(in crate::views) reset_confirm_pending: bool,

    // ── 模块启停与后端域状态 ──
    pub(in crate::views) active_plugins: HashSet<String>,
    pub(in crate::views) plugins_catalog: Vec<Value>,
    pub(in crate::views) plugins_restart_required: bool,
    pub(in crate::views) plugins_filter: &'static str,
    pub(in crate::views) quicklook_adapters: Value,
    pub(in crate::views) quicklook_image_wheel_navigates: bool,
    pub(in crate::views) quicklook_navigation_keys: String,
    pub(in crate::views) quicklook_zoom_keys: String,

    pub(in crate::views) domains: HashMap<String, Value>,
    pub(in crate::views) async_dirty: AsyncWakeFlag,
    pub(in crate::views) pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>>,
    pub(in crate::views) pending_toasts: Arc<Mutex<Vec<(String, bool)>>>,
    pub(in crate::views) pending_action_results: Arc<Mutex<Vec<(String, Value)>>>,
    pub(in crate::views) open_windows: Vec<Value>,
    /// 本会话已通过 `system.getProcessIcons` 查询过的规范化进程名（带负缓存保护，冷退场时清空）
    pub(super) proc_icon_queried: HashSet<String>,
    /// 当前正在异步查询中的规范化进程名集合（防并发重复请求）
    pub(super) proc_icon_inflight: HashSet<String>,

    // ── 通用控件惰性输入框 & 快捷键录制态 ──
    pub(in crate::views) text_inputs: HashMap<String, Entity<InputState>>,
    pub(in crate::views) textarea_inputs: HashMap<String, Entity<TextareaState>>,
    pub(in crate::views) text_input_placeholders: HashMap<String, SharedString>,
    pub(in crate::views) textarea_placeholders: HashMap<String, SharedString>,
    pub(in crate::views) text_input_last_backend: HashMap<String, String>,
    pub(in crate::views) recording_hotkey: Option<String>,
    pub(in crate::views) inline_hotkey_target: Option<String>,
    pub(in crate::views) inline_hotkey_allow_single: bool,
    pub(in crate::views) last_mod_tap: Option<(&'static str, std::time::Instant)>,
    pub(in crate::views) mouse_down_cancelled_recording: Option<(String, std::time::Instant)>,
    pub(in crate::views) hotkey_conflicts: HashMap<String, String>,
    pub(in crate::views) hotkeys_list: Vec<Value>,
    pub(in crate::views) global_exclusions: Vec<String>,
    pub(in crate::views) per_hotkey_exclusions: HashMap<String, Vec<String>>,
    pub(in crate::views) hotkey_filter_domain: &'static str,
    pub(in crate::views) hotkey_exclusions_open: bool,
    // ── 各页面模块化零冲突共享状态袋（供 system/media/control/modals 独立扩展，互不改结构体） ──
    pub(in crate::views) ui_flags: HashMap<String, bool>,
    pub(in crate::views) ui_strings: HashMap<String, String>,
    pub(in crate::views) ui_values: HashMap<String, Value>,
    pub(in crate::views) changelog_state: Value,
    pub(in crate::views) custom_lang_packs: Vec<Value>,
    pub(in crate::views) startup_gate_checked: bool,

    // ── 3 个全局模态窗状态 + 顶栏互斥弹出浮卡 ──
    pub(in crate::views) active_modal: Option<ActiveModal>,
    pub(in crate::views) modal_backdrop_guard: settings_modals::ModalBackdropDismissGuard,
    pub(super) active_topbar_popover: Option<TopBarPopover>,
    pub surface_material: SurfaceMaterial,
    pub(in crate::views) onboarding_view_mode: SettingsViewMode,
    pub(in crate::views) onboarding_theme: String,
    pub(in crate::views) onboarding_accent: String,
    pub(in crate::views) onboarding_material: SurfaceMaterial,
    pub(in crate::views) feedback_type: &'static str,
    pub(in crate::views) feedback_include_logs: bool,
    pub(in crate::views) feedback_submitting: bool,
    pub(in crate::views) feedback_result: Option<Value>,

    // ── 常规页：文件管理器 & 三通道云备份 ──
    pub(in crate::views) file_manager_config: Value,
    pub(in crate::views) backup_provider: String, // "folder" | "webdav" | "s3"
    pub(in crate::views) backup_enabled: bool,
    pub(in crate::views) backup_auto_on_exit: bool,
    pub(in crate::views) backup_encrypt: bool,
    pub(in crate::views) backup_keep_count: i32,
    pub(in crate::views) backup_s3_path_style: bool,
    pub(in crate::views) backup_snapshots: Vec<Value>,
    pub(in crate::views) backup_detected_folders: Vec<Value>,
    pub(in crate::views) backup_hydrated: bool,
    pub(in crate::views) backup_last_status: Option<String>,
    pub(in crate::views) backup_scope_settings: bool,
    pub(in crate::views) backup_scope_gesture_scripts: bool,
    pub(in crate::views) backup_scope_todo: bool,
    pub(in crate::views) backup_scope_clipboard: bool,
    pub(in crate::views) backup_scope_api_secrets: bool,
    pub(in crate::views) backup_scope_preserve_local_paths: bool,
    pub(in crate::views) backup_scope_clip_text: bool,
    pub(in crate::views) backup_scope_clip_color: bool,
    pub(in crate::views) backup_scope_clip_image: bool,
    pub(in crate::views) backup_scope_clip_file: bool,
    pub(in crate::views) backup_scope_clip_max_img_kb: i32,
    pub(in crate::views) backup_scope_clip_max_total_mb: i32,
    pub(in crate::views) backup_scope_clip_max_items: i32,
    pub(in crate::views) backup_local_inspect_path: Option<String>,
    pub(in crate::views) backup_local_inspect_summary: Option<Value>,
    pub(in crate::views) backup_local_requires_passphrase: bool,
    pub(in crate::views) backup_local_export_encrypt: bool,
    pub(in crate::views) backup_local_busy: bool,
    pub(in crate::views) backup_sync_busy: bool,
    pub(in crate::views) backup_sync_status: Option<Value>,

    // ── 动作流工作台 ──
    pub(in crate::views) workflows_catalog: Vec<Value>,
    pub(in crate::views) wf_create_open: bool,
    pub(in crate::views) wf_new_input: &'static str,
    pub(in crate::views) wf_new_step: &'static str,
    pub(in crate::views) wf_new_output: &'static str,
    pub(in crate::views) workflow_script_ui: pages_system::WorkflowScriptUiState,
    pub(in crate::views) pending_workflow_approvals: Vec<settings_modals::PendingWorkflowApprovalDraft>,

    // ── 待办工作台 (直连 TodoStore WAL 引擎) ──
    pub(in crate::views) todo_counts: (usize, usize, usize, usize), // (my_day, important, planned, completed)
    pub(in crate::views) todo_detected_ms_dbs: Vec<DetectedMicrosoftTodoDb>,
    pub(in crate::views) todo_last_import_summary: Option<String>,
    pub(in crate::views) todo_last_export_path: Option<std::path::PathBuf>,
    pub(in crate::views) todo_importing: bool,

    // ── 截图/贴图/录屏/历史/OCR/剪贴板 ──
    pub(in crate::views) pin_group_state: Value,
    pub(in crate::views) saved_regions: Vec<Value>,
    pub(in crate::views) rec_capabilities: Value,
    pub(in crate::views) editable_layers_stats: Value,
    pub(in crate::views) editing_pin_group_id: Option<i64>,
    pub(in crate::views) history_items: Vec<Value>,
    pub(in crate::views) history_filter: String,
    pub(in crate::views) history_starred_only: bool,
    pub(in crate::views) history_app_filter: String,
    pub(in crate::views) cap_tmpl_debounce_seq: u64,
    pub(in crate::views) cap_saveas_tmpl_debounce_seq: u64,
    pub(in crate::views) ocr_status: Value,
    pub(in crate::views) inpaint_status: Value,
    pub(in crate::views) clipboard_stats: Value,

    // ── 手势/触发角/快捷短语/窗口管理/键盘映射 ──
    pub(in crate::views) gesture_profiles: Vec<Value>,
    pub(in crate::views) gesture_scope_rules: Vec<Value>,
    pub(in crate::views) gesture_active_profile_name: String,
    pub(in crate::views) gesture_filter_cat: &'static str,
    pub(in crate::views) gesture_search_query: String,
    pub(in crate::views) gesture_editor_open: bool,
    pub(in crate::views) gesture_editing_idx: Option<usize>,
    pub(in crate::views) gesture_edit_action_type: i64,
    pub(in crate::views) gesture_edit_instant: bool,
    pub(in crate::views) gesture_edit_silent: bool,
    pub(in crate::views) gesture_add_scope_open: bool,
    pub(in crate::views) gesture_add_scope_effect: i64,
    pub(in crate::views) gesture_pro_apps_expanded: bool,
    pub(in crate::views) gesture_sandbox: gesture_studio::GestureSandboxState,
    pub(in crate::views) gesture_shapes_state: pages_control::GestureShapesState,
    pub(in crate::views) gesture_pause_ticker_seq: u64,
    pub(in crate::views) gesture_state_synced_ms: u64,
    pub(in crate::views) selected_hotcorner: &'static str,
    pub(in crate::views) te_rules: Vec<Value>,
    pub(in crate::views) te_filter: String,
    pub(in crate::views) te_editing_id: Option<String>,
    pub(in crate::views) te_form_open: bool,
    pub(in crate::views) selected_snap_layout_id: String,
    pub(in crate::views) wm_enabled: bool,
    pub(in crate::views) wm_running: bool,
    pub(in crate::views) wm_pid: i64,
    pub(in crate::views) wm_ram_mb: f64,
    pub(in crate::views) rm_selected_profile_idx: usize,
    pub(in crate::views) rm_new_rule_open: bool,
    pub(in crate::views) rm_new_action_type: &'static str,
    pub(in crate::views) rm_active_tab: &'static str,
    pub(in crate::views) rm_editing_rule_id: Option<String>,
    pub(in crate::views) rm_new_only_no_mod: bool,
    pub(in crate::views) rm_new_prog_hide: bool,
    pub(in crate::views) rm_new_prog_admin: bool,
    pub(in crate::views) rm_add_profile_open: bool,
    pub(in crate::views) remapper_macro_ui: pages_control::RemapperMacroUiState,

    // ── 全局搜索/对话框助手/远控/按键回显/统计/性能/关于 ──
    pub(in crate::views) search_service_status: Value,
    pub(in crate::views) search_drives: Vec<Value>,
    pub(in crate::views) search_cli_info: Value,
    pub(in crate::views) dialog_favorites: Vec<Value>,
    pub(in crate::views) dialog_app_memories: Vec<Value>,
    pub(in crate::views) dialog_blacklist: Vec<String>,
    pub(in crate::views) remote_state: Value,
    pub(in crate::views) keycast_position: String,
    pub(in crate::views) stats_range: &'static str,
    pub(in crate::views) stats_layout: &'static str,
    pub(in crate::views) stats_heatmap_palette: &'static str,
    pub(in crate::views) stats_selected_vk: Option<u32>,
    pub(in crate::views) stats_trend_hover_idx: Option<usize>,
    pub(in crate::views) ws_hovered_app_idx: Option<usize>,
    pub(in crate::views) stats_today: Value,
    pub(in crate::views) stats_history: Vec<Value>,
    pub(in crate::views) stats_total: Value,
    pub(in crate::views) stats_lock_states: Value,
    pub(in crate::views) stats_clear_confirm: bool,
    pub(in crate::views) stats_enabled: bool,
    pub(in crate::views) stats_count_key_repeat: bool,
    pub(in crate::views) perf_profile: Value,
    pub(in crate::views) perf_metrics: Value,
    pub(in crate::views) system_info: Value,
    pub(in crate::views) update_state: Value,
    pub(in crate::views) privacy_ping_preview: Value,

    // ── 顶部常驻搜索框 + 子页面/弹窗按需懒创建输入控件池 ──
    pub(in crate::views) root_focus_handle: FocusHandle,
    pub(in crate::views) window_active: bool,
    pub(super) last_sent_recording_pause: RecordingPauseState,
    pub(in crate::views) search_input: Entity<InputState>,
    pub(in crate::views) lazy_inputs: HashMap<LazyInputSlot, Entity<InputState>>,
    pub(super) lazy_input_subs: HashMap<LazyInputSlot, Subscription>,
    pub(super) main_scroll_handle: ScrollHandle,
    pub(in crate::views) whats_new_scroll: ScrollHandle,
    pub(in crate::views) choice_dropdown_anchors: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    pub(in crate::views) choice_dropdown_scroll_handle: ScrollHandle,
    pub(in crate::views) choice_dropdown_highlight_idx: Option<usize>,
    pub(super) facet_portal_host: settings_choice_dropdown::FacetPortalHost,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl gpui_kit::Focusable for SettingsAppView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.root_focus_handle.clone()
    }
}

impl SettingsAppView {
    pub fn new(
        diag: GpuiHostDiagnostics,
        initial_page: Option<String>,
        initial_sub_tab: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let root_focus_handle = cx.focus_handle();
        let search_ph = i18n::t_or(
            "sidebar.searchPlaceholder",
            "搜索设置或快捷键...",
            "Search settings or shortcuts...",
        );
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(search_ph));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&search_input, window, |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        }));

        let win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let ctrl = ev.keystroke.modifiers.control;
            let is_ctrl_v = ctrl
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
                && key.eq_ignore_ascii_case("v");
            let is_ui_scale_shortcut = crate::typography::parse_ui_scale_shortcut_delta(
                key, ctrl, ev.keystroke.modifiers.alt, ev.keystroke.modifiers.shift, ev.keystroke.modifiers.platform,
            ).is_some();
            let is_global_shortcut = (ctrl && !ev.keystroke.modifiers.alt
                && (key.eq_ignore_ascii_case("b") || key.eq_ignore_ascii_case("k")))
                || is_ui_scale_shortcut
                || key.eq_ignore_ascii_case("escape");
            let (is_recording, should_handle, feedback_form_active, choice_dd_key, fb_lightbox_key) = weak_self
                .upgrade()
                .map(|ent| {
                    let s = ent.read(cx);
                    let rec = s.recording_hotkey.is_some() || s.inline_hotkey_target.is_some();
                    let modal_esc = (s.active_modal.is_some() || s.gesture_editor_open || s.wf_create_open || s.te_form_open)
                        && key.eq_ignore_ascii_case("escape");
                    let fb_form = !rec
                        && matches!(s.active_modal, Some(ActiveModal::Feedback))
                        && s.feedback_result.is_none()
                        && !s.ui_flags.get("fb_preview_open").copied().unwrap_or(false);
                    let dd_active = !rec && s.should_intercept_choice_dropdown_key(key);
                    let lb_active = !rec && s.should_intercept_feedback_lightbox_key(key);
                    (rec, rec || modal_esc || is_global_shortcut, fb_form, dd_active, lb_active)
                })
                .unwrap_or((false, false, false, false, false));

            if choice_dd_key {
                let _ = weak_self.update(cx, |this, cx| { this.handle_choice_dropdown_key_down(key, window, cx); });
                cx.stop_propagation();
                return;
            }
            if fb_lightbox_key {
                let _ = weak_self.update(cx, |this, cx| { this.handle_feedback_lightbox_key_down(key, cx); });
                cx.stop_propagation();
                return;
            }

            // 反馈弹窗表单态单点 Ctrl+V 快捷贴图：
            // 1) 剪贴板有纯文本时完全放行给输入框，绝不劫持文字粘贴；
            // 2) 剪贴板无纯文本时拦截并 stop_propagation，避免向下冒泡到 settings_modals.rs 造成一次贴出两张图，
            //    同时保证刚打开弹窗未点输入框时也能一键 Ctrl+V 贴图。
            if feedback_form_active && is_ctrl_v {
                let has_clipboard_text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|t| !t.is_empty());
                if !has_clipboard_text {
                    let _ = weak_self.update(cx, |this, cx| {
                        this.trigger_feedback_clipboard_image_paste(cx);
                    });
                    cx.stop_propagation();
                    return;
                }
            }

            if should_handle {
                let kd = KeyDownEvent {
                    keystroke: ev.keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                };
                let _ = weak_self.update(cx, |this, cx| {
                    this.handle_key_down(&kd, window, cx);
                });
                // 快捷键录制态消费任意按键时强制 stop_propagation，阻止底层继续调用
                // TranslateMessage 触发 Windows 中文 IME 切换（如 Ctrl+Space）或二次冒泡到 .on_key_down。
                if is_recording || is_global_shortcut {
                    cx.stop_propagation();
                }
            }
        }));

        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            // 窗口跨屏拖动时实时同步当前显示器 ICC 色彩空间与高分屏自适应 UI 缩放；
            // 严禁在 120Hz 拖缩放热路径同步写盘，位置持久化由失焦与关闭事件负责，保障零掉帧丝滑缩放！
            let color_changed =
                crate::window_shell::sync_color_profile_for_window_title("Tools3000 设置中心");
            let scale_changed =
                crate::window_shell::sync_ui_scale_for_window_title("Tools3000 设置中心");
            if color_changed || scale_changed {
                apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                cx.notify();
            }
        }));

        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.window_active = true;
                this.sync_recording_pause_state();
                let color_changed =
                    crate::window_shell::sync_color_profile_for_window_title("Tools3000 设置中心");
                let scale_changed =
                    crate::window_shell::sync_ui_scale_for_window_title("Tools3000 设置中心");
                if color_changed || scale_changed {
                    apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                    cx.notify();
                }
                if this.active_page == "history" && is_ipc_connected() {
                    this.fetch_rpc_into(
                        "_history",
                        "history.getAll",
                        json!({ "includeThumbnails": true }),
                        cx,
                    );
                }
            } else {
                this.window_active = false;
                this.cancel_all_input_recordings(cx);
                crate::window_shell::save_settings_window_placement("Tools3000 设置中心");
            }
        }));

        // 拦截关闭按钮：托管模式先落盘跨屏位置、释放瞬态重型缓存再温和隐藏（0ms 秒开复用 + 零句柄泄漏 + 纳入空闲 SwapChain 回收）；
        // 独立 CLI 预览模式仍直接关闭退出。
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            crate::window_shell::save_settings_window_placement("Tools3000 设置中心");
            if !is_ipc_connected() {
                let _ = weak_close
                    .update(cx, |this, cx| {
                        this.window_active = false;
                        this.cancel_all_input_recordings(cx);
                    });
                return true;
            }
            if let Some(ent) = weak_close.upgrade() {
                ent.update(cx, |this, cx| {
                    this.hide_self(cx);
                });
                return false;
            }
            call_rpc_fire_and_forget(
                "settings",
                "hotkey.setPaused",
                RecordingPauseState::default().to_rpc_params(),
            );
            true
        });

        let page = initial_page.unwrap_or_else(|| "general".to_string());
        let open_toolbar_customizer = page == "capture"
            && initial_sub_tab.as_deref() == Some("toolbar_customizer");
        let sub_tab = if open_toolbar_customizer {
            "screenshot".to_string()
        } else {
            initial_sub_tab
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| default_sub_tab(&page).to_string())
        };
        let initial_theme = if dark { "dark".to_string() } else { "light".to_string() };

        let (async_dirty, async_wake_rx) = AsyncWakeFlag::new();
        let pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_toasts: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_action_results: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));

        // 零轮询事件驱动异步回包泵：
        // - 任意异步 IPC 写入队列并调用 `async_dirty.store(true, ...)` 时 <0.1ms 瞬间唤醒主线程消费，
        //   彻底消除旧版 0~45ms 首屏与交互尾延迟；
        // - 空队列无限阻塞休眠（0% CPU），仅持有 `dirty_flag: Arc<AtomicBool>` 与 `Receiver`，绝不保活 `Sender`，关窗自动退出零泄漏。
        {
            let pump_dirty = async_dirty.dirty_flag();
            let pump_win_handle = window.window_handle();
            let rx_shared = Arc::new(Mutex::new(async_wake_rx));
            cx.spawn(async move |this, cx| loop {
                let rx_bg = rx_shared.clone();
                let woken = cx
                    .background_executor()
                    .spawn(async move {
                        let Ok(guard) = rx_bg.lock() else {
                            return false;
                        };
                        match guard.recv() {
                            Ok(()) => {
                                while guard.try_recv().is_ok() {}
                                true
                            }
                            Err(_) => false,
                        }
                    })
                    .await;
                if !woken {
                    break;
                }
                let should_drain = pump_dirty.swap(false, Ordering::AcqRel);
                if should_drain {
                    let Some(entity) = this.upgrade() else {
                        break;
                    };
                    let mut alive = false;
                    cx.update(|app| {
                        alive = pump_win_handle
                            .update(app, |_, window, app| {
                                entity.update(app, |view, cx| {
                                    view.drain_async_queues(window, cx);
                                    cx.notify();
                                });
                            })
                            .is_ok();
                    });
                    if !alive {
                        break;
                    }
                } else if this.upgrade().is_none() {
                    break;
                }
            })
            .detach();
        }

        // 管理员提权 UIPI 穿透文件拖放桥（WM_DROPFILES）：
        // - 非管理员态：100% 保留 GPUI 原生 OLE `.on_drop::<ExternalPaths>` 零干扰；
        // - 管理员提权态：从普通权限资源管理器/桌面/Arke 拖入文件穿透 UIPI 按当前弹窗与页面智能分发。
        {
            let (drop_tx, drop_rx) = std::sync::mpsc::channel::<Vec<std::path::PathBuf>>();
            let drop_rx = Arc::new(Mutex::new(drop_rx));
            let tx_bridge = drop_tx.clone();
            let drop_win_handle = window.window_handle();
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                let installed = crate::window_shell::install_elevated_uipi_drop_bridge(
                    "Tools3000 设置中心",
                    move |paths| {
                        let _ = tx_bridge.send(paths);
                    },
                );
                if !installed {
                    return;
                }
                loop {
                    let rx_clone = drop_rx.clone();
                    let next = cx
                        .background_executor()
                        .spawn(async move {
                            rx_clone.lock().ok().and_then(|g| g.recv().ok())
                        })
                        .await;
                    let Some(paths) = next else {
                        break;
                    };
                    let Some(entity) = weak.upgrade() else {
                        break;
                    };
                    let mut alive = false;
                    cx.update(|app| {
                        alive = drop_win_handle
                            .update(app, |_, window, app| {
                                entity.update(app, |view, cx| {
                                    view.handle_elevated_dropped_paths(&paths, window, cx);
                                });
                            })
                            .is_ok();
                    });
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
            let _ = drop_tx;
        }

        let initial_sidebar_collapsed = if std::env::args().any(|a| a == "--sidebar-collapsed") {
            Some(true)
        } else {
            None
        };
        let initial_topbar_popover = std::env::args()
            .find_map(|a| a.strip_prefix("--settings-popover=").map(|s| s.to_ascii_lowercase()))
            .and_then(|v| match v.as_str() {
                "lang" | "language" => Some(TopBarPopover::Lang),
                "theme" | "appearance" | "material" => Some(TopBarPopover::Theme),
                _ => None,
            });
        let initial_active_modal = std::env::args()
            .find_map(|a| a.strip_prefix("--onboarding-step=").and_then(|s| s.parse::<u8>().ok()))
            .map(|step| ActiveModal::Onboarding { step: step.min(4) });

        let mut view = Self {
            diag,
            dark,
            theme_mode: initial_theme.clone(),
            accent: accent.clone(),
            lang: i18n::configured_tag(),
            view_mode: SettingsViewMode::Standard,
            active_page: page.clone(),
            active_sub_tab: sub_tab.clone(),
            page_anim_seq: 1,
            sidebar_user_collapsed: initial_sidebar_collapsed,
            search_query: String::new(),
            pending_clear_search_input: false,
            modified_only: false,
            advanced_expanded: false,
            sticky: SettingsStickyTracker::new(&page, &sub_tab),
            elevated: false,
            toast_text: None,
            toast_last_key: None,
            toast_seq: 0,
            reset_confirm_pending: false,
            active_plugins: default_active_plugins(),
            plugins_catalog: Vec::new(),
            plugins_restart_required: false,
            plugins_filter: "all",
            quicklook_image_wheel_navigates: false,
            quicklook_navigation_keys: "default".to_owned(),
            quicklook_zoom_keys: "default".to_owned(),
            quicklook_adapters: json!({
                "fileDialog": true,
                "totalCommander": true,
                "coodesker": true,
                "oneCommander": true,
                "arke": true,
                "directoryOpus": true,
                "xyplorer": true,
                "desktop360": true,
                "contextMenuPreview": false,
            }),
            domains: HashMap::new(),
            async_dirty,
            pending_domain_updates,
            pending_toasts,
            pending_action_results,
            open_windows: Vec::new(),
            proc_icon_queried: HashSet::new(),
            proc_icon_inflight: HashSet::new(),
            text_inputs: HashMap::new(),
            textarea_inputs: HashMap::new(),
            text_input_placeholders: HashMap::new(),
            textarea_placeholders: HashMap::new(),
            text_input_last_backend: HashMap::new(),
            recording_hotkey: None,
            inline_hotkey_target: None,
            inline_hotkey_allow_single: false,
            last_mod_tap: None,
            mouse_down_cancelled_recording: None,
            hotkey_conflicts: HashMap::new(),
            hotkeys_list: Vec::new(),
            global_exclusions: Vec::new(),
            per_hotkey_exclusions: HashMap::new(),
            hotkey_filter_domain: "all",
            hotkey_exclusions_open: false,
            ui_flags: HashMap::new(),
            ui_strings: HashMap::new(),
            ui_values: HashMap::new(),
            changelog_state: json!({}),
            custom_lang_packs: Vec::new(),
            startup_gate_checked: false,
            active_modal: initial_active_modal,
            modal_backdrop_guard: settings_modals::ModalBackdropDismissGuard::new(),
            active_topbar_popover: initial_topbar_popover,
            surface_material: current_surface_material(),
            onboarding_view_mode: SettingsViewMode::Standard,
            onboarding_theme: initial_theme,
            onboarding_accent: normalize_accent_id(&accent).to_string(),
            onboarding_material: current_surface_material(),
            feedback_type: "bug",
            feedback_include_logs: true,
            feedback_submitting: false,
            feedback_result: None,
            file_manager_config: json!({}),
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
            workflows_catalog: Vec::new(),
            wf_create_open: false,
            wf_new_input: "selected_text",
            wf_new_step: "clean_newlines",
            wf_new_output: "copy_clipboard", workflow_script_ui: pages_system::WorkflowScriptUiState::default(),
            pending_workflow_approvals: Vec::new(),
            todo_counts: (0, 0, 0, 0),
            todo_detected_ms_dbs: Vec::new(),
            todo_last_import_summary: None,
            todo_last_export_path: None,
            todo_importing: false,
            pin_group_state: json!({}),
            saved_regions: Vec::new(),
            rec_capabilities: json!({}),
            editable_layers_stats: json!({}),
            editing_pin_group_id: None,
            history_items: Vec::new(),
            history_filter: String::new(),
            history_starred_only: false,
            history_app_filter: String::new(),
            cap_tmpl_debounce_seq: 0,
            cap_saveas_tmpl_debounce_seq: 0,
            ocr_status: json!({}),
            inpaint_status: json!({}),
            clipboard_stats: json!({}),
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
            gesture_sandbox: gesture_studio::GestureSandboxState::default(), gesture_shapes_state: pages_control::GestureShapesState::default(),
            gesture_pause_ticker_seq: 0,
            gesture_state_synced_ms: 0,
            selected_hotcorner: "topRight",
            te_rules: Vec::new(),
            te_filter: String::new(),
            te_editing_id: None,
            te_form_open: false,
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
            rm_add_profile_open: false, remapper_macro_ui: pages_control::RemapperMacroUiState::default(),
            search_service_status: json!({}),
            search_drives: Vec::new(),
            search_cli_info: json!({}),
            dialog_favorites: Vec::new(),
            dialog_app_memories: Vec::new(),
            dialog_blacklist: Vec::new(),
            remote_state: json!({}),
            keycast_position: "bottom_center".into(),
            stats_range: "today",
            stats_layout: "104",
            stats_heatmap_palette: "theme",
            stats_selected_vk: None,
            stats_trend_hover_idx: None,
            ws_hovered_app_idx: None,
            stats_today: json!({}),
            stats_history: Vec::new(),
            stats_total: json!({}),
            stats_lock_states: json!({}),
            stats_clear_confirm: false,
            stats_enabled: true,
            stats_count_key_repeat: false,
            perf_profile: json!({}),
            perf_metrics: json!({}),
            system_info: json!({}),
            update_state: json!({}),
            privacy_ping_preview: json!({}),
            root_focus_handle,
            window_active: true,
            last_sent_recording_pause: RecordingPauseState::default(),
            search_input,
            lazy_inputs: HashMap::new(),
            lazy_input_subs: HashMap::new(),
            main_scroll_handle: ScrollHandle::new(),
            whats_new_scroll: ScrollHandle::new(),
            choice_dropdown_anchors: std::rc::Rc::new(std::cell::RefCell::new(HashMap::new())),
            choice_dropdown_scroll_handle: ScrollHandle::new(),
            choice_dropdown_highlight_idx: None,
            facet_portal_host: settings_choice_dropdown::FacetPortalHost::new(),
            _subscriptions: subs,
        };
        view.refresh_todo_local_state();
        view.bootstrap_from_ipc(cx);
        view.fetch_domain_for_page(&page, cx);
        view
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let canonical = normalize_accent_id(&accent).to_string();
        if self.dark == dark && self.accent == canonical {
            return;
        }
        self.dark = dark;
        self.accent = canonical.clone();
        apply_gpui_theme(dark, &self.accent, Some(window), cx);
        // 立即广播给宿主主循环（同步 cur_dark/cur_accent 及托盘/搜索/待办等全部已开窗口，零空窗滞后）
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(dark),
            accent: Some(canonical),
            surface_material: Some(self.surface_material.as_str().to_string()),
            ui_scale: None,
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    pub fn set_surface_material(
        &mut self,
        material: SurfaceMaterial,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.surface_material == material && current_surface_material() == material {
            return;
        }
        self.surface_material = material;
        set_current_surface_material(material);
        apply_gpui_theme(self.dark, &self.accent, Some(window), cx);
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(self.dark),
            accent: Some(self.accent.clone()),
            surface_material: Some(material.as_str().to_string()),
            ui_scale: None,
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    /// 来自宿主广播的轻量化外观同步（全局主题已由 main.rs 原子施加一次，这里仅做变更同步避免回声重刷）
    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        let canonical = normalize_accent_id(&accent).to_string();
        if self.dark == dark && self.accent == canonical && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = canonical;
        self.surface_material = material;
        cx.notify();
    }

    pub(in crate::views) fn scroll_main_to_top(&self) {
        self.main_scroll_handle.set_offset(point(px(0.0), px(0.0)));
    }

    pub(in crate::views) fn close_gesture_editor(&mut self, cx: &mut Context<Self>) {
        self.cancel_hotkey_recording(cx);
        self.gesture_editor_open = false;
        self.gesture_editing_idx = None;
        self.ui_flags.insert("gst_screen_recording".into(), false);
        self.ui_flags.insert("gst_manual_tweak_open".into(), false);
        if is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "gesture.cancelScreenRecord", json!({}));
            call_rpc_fire_and_forget(
                "settings",
                "gesture.setRecordingMode",
                json!({ "recording": false }),
            );
        }
        cx.notify();
    }

    pub fn apply_language_tag(&mut self, lang_tag: &str, cx: &mut Context<Self>) {
        let trimmed = lang_tag.trim();
        if !trimmed.is_empty() {
            let changed = self.lang != trimmed;
            self.lang = trimmed.to_string();
            if crate::i18n::set_locale_state(trimmed, None, None, None, None) || changed {
                sync_theme_font_for_current_locale(cx);
                cx.notify();
            }
        }
    }

    /// 语言切换后即时刷新顶部搜索框与全部已创建懒输入框的多语言占位符
    pub(in crate::views) fn refresh_localized_placeholders(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search_ph = i18n::t_or(
            "sidebar.searchPlaceholder",
            "搜索设置或快捷键...",
            "Search settings or shortcuts...",
        );
        self.search_input
            .update(cx, |st, cx| st.set_placeholder(search_ph, window, cx));
        let slots: Vec<(LazyInputSlot, Entity<InputState>)> = self
            .lazy_inputs
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (slot, ent) in slots {
            let ph = slot.localized_placeholder();
            ent.update(cx, |st, cx| st.set_placeholder(ph, window, cx));
        }
        // 注：所有动态 text_inputs / textarea_inputs 均由惰性工厂内的幂等同步原语
        // (`sync_cached_input_placeholder` / `sync_cached_textarea_placeholder`) 在渲染帧按当前语种自动无损刷新，
        // 无需人工维护易遗漏的硬编码 key 列表，也不破坏用户正在输入的草稿内容。
    }

    /// 判断设置窗口当前是否持有外部交互/后台操作租约（屏幕准星抓窗、屏幕手势录制、按键录制、弹窗或提交中）。
    /// 当存在活跃租约时，内存治理器绝不意外回收设置窗口或触发退场。
    pub fn has_active_external_lease(&self) -> bool {
        self.ui_flags.get("screen_picking").copied().unwrap_or(false)
            || self.ui_flags.get("gst_screen_recording").copied().unwrap_or(false)
            || self.recording_hotkey.is_some()
            || self.inline_hotkey_target.is_some()
            || self.is_workflow_drag_recording()
            || self.active_modal.is_some()
            || self.gesture_editor_open
            || self.wf_create_open
            || self.te_form_open
            || self.feedback_submitting
    }

    /// 清理所有进程级设置静态位图/图标解码缓存（关窗与显式内存修剪统一调用）
    pub fn clear_all_settings_static_caches() {
        pages_media::clear_history_thumbnail_cache();
        pages_wm_tabs::clear_ws_app_icon_cache();
    }

    pub(in crate::views) fn ensure_lazy_input(
        &mut self,
        slot: LazyInputSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.lazy_inputs.get(&slot) {
            return existing.clone();
        }
        let (_, masked) = slot.spec();
        let ph = slot.localized_placeholder();
        let initial_val = self.backup_cached_field(slot).filter(|v| !v.is_empty());
        let entity = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(ph);
            if masked {
                st = st.masked(true);
            }
            if let Some(val) = initial_val {
                st.set_value(val, window, cx);
            }
            st
        });
        match slot {
            LazyInputSlot::HistorySearch => {
                let sub = cx.subscribe_in(&entity, window, |this, state, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.history_filter = state.read(cx).value().to_string();
                        cx.notify();
                    }
                });
                self.lazy_input_subs.insert(slot, sub);
            }
            LazyInputSlot::TeSearch => {
                let sub = cx.subscribe_in(&entity, window, |this, state, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.te_filter = state.read(cx).value().to_string();
                        cx.notify();
                    }
                });
                self.lazy_input_subs.insert(slot, sub);
            }
            LazyInputSlot::TodoQuickAdd => {
                let sub = cx.subscribe_in(&entity, window, |this, state, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        let raw = state.read(cx).value().trim().to_string();
                        if !raw.is_empty() {
                            this.quick_add_todo_task(&raw, cx);
                            state.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                    }
                });
                self.lazy_input_subs.insert(slot, sub);
            }
            _ => {}
        }
        self.lazy_inputs.insert(slot, entity.clone());
        entity
    }

    pub(in crate::views) fn lazy_input(&self, slot: LazyInputSlot) -> &Entity<InputState> {
        self.lazy_inputs
            .get(&slot)
            .expect("lazy input slot must be ensured for active page/modal before render")
    }

    pub(in crate::views) fn try_lazy_input(&self, slot: LazyInputSlot) -> Option<&Entity<InputState>> {
        self.lazy_inputs.get(&slot)
    }

    pub(in crate::views) fn lazy_input_value(&self, slot: LazyInputSlot, cx: &gpui_kit::App) -> String {
        if let Some(ent) = self.lazy_inputs.get(&slot) {
            return ent.read(cx).value().to_string();
        }
        if let Some(val) = self.backup_cached_field(slot) {
            return val;
        }
        String::new()
    }

    /// 纯函数 SSOT：按页面/视图模式/模态状态计算必须保活的懒加载输入槽位集合
    pub(in crate::views) fn required_lazy_inputs_for_context(
        page: &str,
        is_simple: bool,
        open_excl: bool,
        hotkey_exclusions_open: bool,
        feedback_modal_open: bool,
    ) -> Vec<LazyInputSlot> {
        let mut needed: Vec<LazyInputSlot> = Vec::with_capacity(14);
        match page {
            "general" => {
                if !is_simple || open_excl {
                    needed.push(LazyInputSlot::GlobalExcl);
                }
            }
            "backup" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::BackupFolder,
                    LazyInputSlot::BackupWebdavUrl,
                    LazyInputSlot::BackupWebdavUser,
                    LazyInputSlot::BackupWebdavPass,
                    LazyInputSlot::BackupS3Endpoint,
                    LazyInputSlot::BackupS3Region,
                    LazyInputSlot::BackupS3Bucket,
                    LazyInputSlot::BackupS3Prefix,
                    LazyInputSlot::BackupS3Ak,
                    LazyInputSlot::BackupS3Sk,
                    LazyInputSlot::BackupPassphrase,
                    LazyInputSlot::BackupRestorePass,
                ]);
            }
            "hotkeys" => {
                if hotkey_exclusions_open {
                    needed.push(LazyInputSlot::GlobalExcl);
                }
            }
            "workflows" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::WfName,
                    LazyInputSlot::WfDesc,
                    LazyInputSlot::WfSampleText,
                ]);
            }
            "todo" => { needed.push(LazyInputSlot::TodoQuickAdd); }
            "capture" => { needed.push(LazyInputSlot::PinGroupName); }
            "history" => { needed.push(LazyInputSlot::HistorySearch); }
            "hotcorner" => { needed.push(LazyInputSlot::HotcornerKeystroke); }
            "text_expander" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::TeSearch,
                    LazyInputSlot::TeTrigger,
                    LazyInputSlot::TeLabel,
                ]);
            }
            "window_manager" => { needed.push(LazyInputSlot::WorkspaceName); }
            "keyboard_remapper" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::RmFromKey,
                    LazyInputSlot::RmToVal,
                    LazyInputSlot::RmExcl,
                ]);
            }
            "search" => { needed.push(LazyInputSlot::SearchExcl); }
            "dialog_enhancer" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::DlgFavPath,
                    LazyInputSlot::DlgBlacklist,
                ]);
            }
            "remote_boost" => { needed.push(LazyInputSlot::RemoteProc); }
            _ => {}
        }
        if feedback_modal_open {
            needed.extend_from_slice(&[
                LazyInputSlot::FeedbackTitle,
                LazyInputSlot::FeedbackContact,
            ]);
        }
        needed
    }

    /// 依据当前激活页与模态窗按需懒创建本页输入实体，并自动回收非当前页的空闲输入实体与订阅
    pub(super) fn ensure_inputs_for_active_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_simple = matches!(self.view_mode, SettingsViewMode::Simple);
        let open_excl = self.ui_flags.get("gen_simple_open_excl").copied().unwrap_or(false);
        let needed = Self::required_lazy_inputs_for_context(
            self.active_page.as_str(),
            is_simple,
            open_excl,
            self.hotkey_exclusions_open,
            matches!(self.active_modal, Some(ActiveModal::Feedback)),
        );

        // 先淘汰不再属于当前页/弹窗的懒输入实体及其事件订阅
        self.lazy_inputs.retain(|slot, _| needed.contains(slot));
        self.lazy_input_subs.retain(|slot, _| needed.contains(slot));
        let has_backup_inputs = needed.contains(&LazyInputSlot::BackupFolder);
        // 若离开云备份区域，下次重进可重新按最新后端域水合
        if !has_backup_inputs {
            self.backup_hydrated = false;
        }
        for slot in needed {
            let _ = self.ensure_lazy_input(slot, window, cx);
        }
        if has_backup_inputs {
            self.sync_backup_inputs_hydration_state(window, cx);
        }
    }

    pub fn hide_self(&mut self, cx: &mut Context<Self>) {
        self.window_active = false;
        self.cancel_all_input_recordings(cx);
        self.active_modal = None;
        self.modal_backdrop_guard.reset();
        self.active_topbar_popover = None;
        crate::window_shell::save_settings_window_placement("Tools3000 设置中心");
        self.release_transient_caches(cx);
        Self::clear_all_settings_static_caches();
        let _ = crate::window_shell::hide_own_window_by_title("Tools3000 设置中心");
        // 关窗隐藏 450ms 后在冷路径执行一次温和工作集修剪（避开隐藏动画热路径并遵守 HDD 护栏），
        // 兼得二次秒开零句柄泄漏与关窗后低物理内存占用。
        let is_hdd = crate::memory_governor::current_host_is_hdd();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            if !crate::window_shell::is_own_window_visible("Tools3000 设置中心") {
                let _ = crate::memory_governor::trim_own_working_set(false, is_hdd);
            }
        })
        .detach();
        cx.notify();
    }

    /// 检查给定 JSON Pointer 是否命中企业策略锁（支持 `_policy_locks` 全局锁表与域内锁前缀继承）
    pub(in crate::views) fn is_pointer_policy_locked(&self, pointer: &str) -> bool {
        let norm = normalize_policy_pointer(pointer);
        if norm.is_empty() {
            return false;
        }
        if let Some(locks) = self.domains.get("_policy_locks")
            && value_locks_policy_pointer(locks, &norm) {
                return true;
            }
        let domain_name = norm.trim_start_matches('/').split('/').next().unwrap_or("");
        if let Some(dom) = self.domains.get(domain_name)
            && let Some(locks) = dom
                .get("_policyLocks")
                .or_else(|| dom.get("policyLocks"))
                .or_else(|| dom.get("policyLockedPaths"))
                && value_locks_policy_pointer(locks, &norm) {
                    return true;
                }
        false
    }

    /// 统一检查 Schema 设置项是否受策略锁控制（兼容旧 `locked_by_flag` 与通用 JSON Pointer 策略锁）
    pub(in crate::views) fn is_def_policy_locked(&self, def: &SettingDef) -> bool {
        if is_setting_locked(&self.domains, def) {
            return true;
        }
        let ptr = format!("/{}/{}", def.domain, def.field_path.replace('.', "/"));
        self.is_pointer_policy_locked(&ptr)
    }

    /// R3.1 读取独立功能开关状态（`screenshot` / `recording` / `pin` 优先读 `features.{k}.enabled`，缺省继承旧 `capture` 插件状态；`ocr` 读 `ocr.enabled`）
    pub(in crate::views) fn is_feature_enabled(&self, feature_key: &str) -> bool {
        if feature_key == "ocr" {
            if let Some(b) = self
                .domains
                .get("ocr")
                .and_then(|d| d.get("enabled"))
                .and_then(Value::as_bool)
            {
                return b;
            }
            if let Some(b) = self
                .domains
                .get("features")
                .and_then(|f| f.get("ocr"))
                .and_then(|o| o.get("enabled"))
                .and_then(Value::as_bool)
            {
                return b;
            }
            return self.active_plugins.contains("ocr")
                || self.active_plugins.contains("capture")
                || self.active_plugins.is_empty();
        }
        if let Some(b) = self
            .domains
            .get("features")
            .and_then(|f| f.get(feature_key))
            .and_then(|o| o.get("enabled"))
            .and_then(Value::as_bool)
        {
            return b;
        }
        // R3.1 迁移继承规则：旧配置未显式写入 features.<k>.enabled 时继承 plugins.capture.enabled
        self.active_plugins.contains("capture") || self.active_plugins.is_empty()
    }

    /// R3.1 写入独立功能开关状态（受 R3.4 企业策略锁保护，拦截并提示 `E_POLICY_LOCKED`）
    pub(in crate::views) fn set_feature_enabled(
        &mut self,
        feature_key: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let ptr = if feature_key == "ocr" {
            "/ocr/enabled".to_string()
        } else {
            format!("/features/{feature_key}/enabled")
        };
        if self.is_pointer_policy_locked(&ptr) {
            self.toast_text = Some((friendly_backend_error("E_POLICY_LOCKED"), true));
            cx.notify();
            return;
        }

        let patch = if feature_key == "ocr" {
            let dom = self.domains.entry("ocr".into()).or_insert_with(|| json!({}));
            write_dotted_value(dom, "enabled", json!(enabled));
            json!({ "ocr": { "enabled": enabled } })
        } else {
            let dom = self
                .domains
                .entry("features".into())
                .or_insert_with(|| json!({}));
            let path = format!("{feature_key}.enabled");
            write_dotted_value(dom, &path, json!(enabled));
            json!({ "features": { feature_key: { "enabled": enabled } } })
        };

        if is_ipc_connected() {
            let dirty = self.async_dirty.clone();
            let toasts = self.pending_toasts.clone();
            let q = self.pending_domain_updates.clone();
            let fk = feature_key.to_string();
            call_rpc("settings", "config.update", json!({ "patch": patch }), move |res| {
                let is_err = res.get("error").is_some()
                    || res.get("ok").and_then(Value::as_bool) == Some(false);
                if is_err {
                    let raw = res
                        .get("error")
                        .and_then(|e| e.as_str().or_else(|| e.get("message").and_then(Value::as_str)))
                        .unwrap_or("E_POLICY_LOCKED");
                    if let Ok(mut tg) = toasts.lock() {
                        tg.push((friendly_backend_error(raw), true));
                    }
                    let rollback_domain = if fk == "ocr" { "ocr" } else { "features" };
                    let get_key = if fk == "ocr" { "/ocr" } else { "/features" };
                    let q2 = q.clone();
                    let d2 = dirty.clone();
                    call_rpc("settings", "config.get", json!({ "key": get_key }), move |cur| {
                        let unpacked = cur.get("value").cloned().unwrap_or(cur);
                        if unpacked.is_object() {
                            if let Ok(mut dg) = q2.lock() {
                                dg.push((rollback_domain.to_string(), unpacked));
                            }
                            d2.store(true, Ordering::Release);
                        }
                    });
                }
                dirty.store(true, Ordering::Release);
            });
        }
        cx.notify();
    }

    /// 渲染 R3.1 独立开关卡片条（带 R3.4 企业策略只读锁徽标）
    pub(in crate::views) fn render_feature_toggle_strip(
        &self,
        feature_key: &'static str,
        title: SharedString,
        desc: SharedString,
        icon_name: &'static str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = self.is_feature_enabled(feature_key);
        let ptr = if feature_key == "ocr" {
            "/ocr/enabled".to_string()
        } else {
            format!("/features/{feature_key}/enabled")
        };
        let policy_locked = self.is_pointer_policy_locked(&ptr);
        let sw_id: SharedString = format!("r31-feature-toggle-{feature_key}").into();

        elevated_card(pal)
            .p(px(14.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex_shrink_0()
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.control_track)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(icon_name, 15.0).text_color(if enabled {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(title),
                                            )
                                            .when(policy_locked, |r| {
                                                r.child(render_policy_lock_badge(pal))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .text_color(pal.text_muted)
                                            .child(desc),
                                    ),
                            ),
                    )
                    .child(
                        gpui_kit::component::switch::Switch::new(sw_id)
                            .checked(enabled)
                            .disabled(policy_locked)
                            .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                this.set_feature_enabled(feature_key, *next, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}

