// ─────────────────────────────────────────────────────────────────────────────
// settings_view/mod.rs — Tools3000 GPUI 0.3.0 全量 24 页设置中心主壳体 (单实体组合架构)
//
// 架构分层（Zed 同款 GPUI 模式：单一 Entity<SettingsAppView> + 8 个强类型纯 Rust 子状态）：
//   - mod.rs               : 结构体定义、生命周期/导航/Appearance 公开 API、工作台路由与 Render 根；
//   - state.rs             : 8 个强类型域子状态结构体、ActiveModal、SnapLayoutModel、LazyInputSlot；
//   - primitives.rs        : 共享纯 UI 辅助原语与唯一 icon_button 封装；
//   - ipc_sync.rs          : 宿主事件响应、按页域拉取、配置写回与进程图标预取；
//   - async_drain.rs       : 零轮询异步回包队列消费与云备份表单水合；
//   - hotkeys_and_input.rs : 惰性输入框池、快捷键录制状态机与键盘总分发；
//   - row_renderer.rs      : 10 类通用控件引擎、导航侧栏与 Toast 消隐。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarPlacement};
use gpui_kit::component::{h_flex, v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AppContext as _, Bounds, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc_fire_and_forget;
use tools3000_settings_model::{
    default_active_plugins, default_sub_tab, find_page_by_id, query_settings, QueryFilter,
    SettingsViewMode, PAGES, PAGE_TABS,
};

use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate};
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, normalize_accent_id, set_current_surface_material,
    sync_theme_font_for_current_locale, GpuiPalette, SurfaceMaterial,
};
use crate::ui_primitives::{
    animated_page_enter, clear_app_icon_cache, paper_surface, t3k_btn_icon,
    titlebar_safe_content_row, BTN_H_COMPACT, TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};

#[path = "../settings_modals/mod.rs"]
pub(super) mod settings_modals;
#[path = "../settings_topbar.rs"]
mod settings_topbar;
#[path = "../settings_sticky.rs"]
mod settings_sticky;
#[path = "../settings_choice_dropdown.rs"]
mod settings_choice_dropdown;
#[path = "../settings_hotkey.rs"]
mod settings_hotkey;
#[path = "../settings_domain_sync.rs"]
mod settings_domain_sync;
#[allow(unused_imports)]
pub use self::settings_hotkey::{
    classify_global_hotkey_safety, detect_solo_modifier, extract_shift_only_typing_key,
    is_reserved_or_invalid_hotkey_token, is_valid_recorded_hotkey_combo,
    parse_recorded_hotkey_ex, HotkeySafetyTier, RecordedHotkeyOutcome,
};
#[path = "../gesture_studio.rs"]
pub(super) mod gesture_studio;
#[path = "../settings_system/mod.rs"]
mod pages_system;
#[path = "../stats_studio.rs"]
mod stats_studio;
#[path = "../stats_policy_bar.rs"]
mod stats_policy_bar;
#[path = "../settings_media/mod.rs"]
mod pages_media;
#[path = "../settings_control/mod.rs"]
mod pages_control;
#[path = "../settings_pages_wm_tabs.rs"]
mod pages_wm_tabs;

mod async_drain;
mod hotkeys_and_input;
mod ipc_sync;
mod primitives;
mod row_renderer;
mod state;

use self::primitives::paper_ambient_sheen;
use self::settings_choice_dropdown::matches_performance_search_query;
use self::settings_hotkey::RecordingPauseState;
use self::settings_sticky::{
    collect_disabled_search_hit_pages, compute_effective_modified_count,
    group_visible_settings_into_sections, SettingsStickyTracker,
};
use self::settings_topbar::TopBarPopover;
use self::state::{
    BackupPageState, ControlPagesState, HotkeyUiState, InputRegistryState, MediaTodoPagesState,
    ModalFeedbackState, ProcIconCacheState, StatsPerfAboutState, SETTINGS_CANVAS_MAX_W,
};

// 对子域与测试重导出共享契约符号，保持 crate::views::settings_view::* 与 super::* 100% 等价
pub use self::primitives::{canonical_wm_action, extract_snap_layouts_array};
#[allow(unused_imports)]
pub(in crate::views::settings_view) use self::pages_system::{
    is_bare_single_key_hotkey, sided_space_hotkey_suggestion,
};
#[allow(unused_imports)]
pub(super) use self::primitives::{
    default_demo_snap_layouts, flat_trash_button, fmt_bilingual, format_bytes_human, icon_button,
    inline_hotkey_blocks_hard_reserved, normalize_process_icon_lookup_name, parse_hex_color,
    parse_stats_history_value, plan_process_icon_batches, resolve_setting_display_string,
    resolve_snap_layout_zones, selectable_chip, std_button,
};
#[allow(unused_imports)]
pub(super) use self::state::{
    ActiveModal, AsyncWakeFlag, COLOR_PICKER_SWATCHES, LazyInputSlot, SnapLayoutModel,
    SnapZoneRect,
};

pub struct SettingsAppView {
    // ── 核心外观、导航与响应式状态 ──
    pub(super) diag: GpuiHostDiagnostics,
    pub(super) dark: bool,
    pub(super) theme_mode: String, // "system" | "light" | "dark"
    pub(super) accent: String,
    pub(super) lang: String,
    pub(super) view_mode: SettingsViewMode,
    pub(super) active_page: String,
    pub(super) active_sub_tab: String,
    pub(super) page_anim_seq: u64,
    pub(super) sidebar_user_collapsed: Option<bool>,
    pub(super) search_query: String,
    pub(super) pending_clear_search_input: bool,
    pub(super) modified_only: bool,
    pub(super) advanced_expanded: bool,
    sticky: SettingsStickyTracker,
    pub(super) elevated: bool,
    pub(super) toast_text: Option<(String, bool)>,
    toast_last_key: Option<(String, bool)>,
    toast_seq: u64,
    pub(super) reset_confirm_pending: bool,

    // ── 模块启停与后端域状态 ──
    pub(super) active_plugins: HashSet<String>,
    pub(super) plugins_catalog: Vec<Value>,
    pub(super) plugins_restart_required: bool,
    pub(super) plugins_filter: &'static str,
    pub(super) quicklook_adapters: Value,

    pub(super) domains: HashMap<String, Value>,
    pub(super) async_dirty: AsyncWakeFlag,
    pub(super) pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>>,
    pub(super) pending_toasts: Arc<Mutex<Vec<(String, bool)>>>,
    pub(super) pending_action_results: Arc<Mutex<Vec<(String, Value)>>>,
    pub(super) open_windows: Vec<Value>,

    // ── 各页面模块化零冲突共享状态袋（供 system/media/control/modals 独立扩展，互不改结构体） ──
    pub(super) ui_flags: HashMap<String, bool>,
    pub(super) ui_strings: HashMap<String, String>,
    pub(super) ui_values: HashMap<String, Value>,
    pub(super) changelog_state: Value,
    pub(super) custom_lang_packs: Vec<Value>,
    pub(super) startup_gate_checked: bool,

    pub surface_material: SurfaceMaterial,

    // ── 常规页：文件管理器 & 动作流工作台 ──
    pub(super) file_manager_config: Value,
    pub(super) workflows_catalog: Vec<Value>,
    pub(super) wf_create_open: bool,
    pub(super) wf_new_input: &'static str,
    pub(super) wf_new_step: &'static str,
    pub(super) wf_new_output: &'static str,
    pub(super) workflow_script_ui: pages_system::WorkflowScriptUiState,

    // ── 8 个强类型域子状态组合（Zed 同款 GPUI 单实体模式） ──
    pub(super) proc_icons: ProcIconCacheState,
    pub(super) inputs: InputRegistryState,
    pub(super) hotkey_ui: HotkeyUiState,
    pub(super) modal_feedback: ModalFeedbackState,
    pub(super) backup_page: BackupPageState,
    pub(super) media_todo: MediaTodoPagesState,
    pub(super) control_pages: ControlPagesState,
    pub(super) stats_perf: StatsPerfAboutState,

    // ── 顶部常驻搜索框与全局交互宿主句柄 ──
    pub(super) root_focus_handle: FocusHandle,
    pub(super) window_active: bool,
    pub(super) search_input: Entity<InputState>,
    main_scroll_handle: ScrollHandle,
    pub(super) choice_dropdown_anchors: std::rc::Rc<std::cell::RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    pub(super) choice_dropdown_scroll_handle: ScrollHandle,
    pub(super) choice_dropdown_highlight_idx: Option<usize>,
    facet_portal_host: settings_choice_dropdown::FacetPortalHost,
    _subscriptions: Vec<Subscription>,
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
                    let rec = s.hotkey_ui.recording_hotkey.is_some() || s.hotkey_ui.inline_hotkey_target.is_some();
                    let modal_esc = (s.modal_feedback.active_modal.is_some() || s.control_pages.gesture_editor_open || s.wf_create_open || s.media_todo.te_form_open)
                        && key.eq_ignore_ascii_case("escape");
                    let fb_form = !rec
                        && matches!(s.modal_feedback.active_modal, Some(ActiveModal::Feedback))
                        && s.modal_feedback.feedback_result.is_none()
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
                if weak_close
                    .update(cx, |this, cx| {
                        this.window_active = false;
                        this.cancel_all_input_recordings(cx);
                    })
                    .is_err()
                {}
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
                    let _ = cx.update(|app| {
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
                    let _ = cx.update(|app| {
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
            ui_flags: HashMap::new(),
            ui_strings: HashMap::new(),
            ui_values: HashMap::new(),
            changelog_state: json!({}),
            custom_lang_packs: Vec::new(),
            startup_gate_checked: false,
            surface_material: current_surface_material(),
            file_manager_config: json!({}),
            workflows_catalog: Vec::new(),
            wf_create_open: false,
            wf_new_input: "selected_text",
            wf_new_step: "clean_newlines",
            wf_new_output: "copy_clipboard",
            workflow_script_ui: pages_system::WorkflowScriptUiState::default(),
            proc_icons: ProcIconCacheState::default(),
            inputs: InputRegistryState::default(),
            hotkey_ui: HotkeyUiState::default(),
            modal_feedback: ModalFeedbackState::new(
                initial_active_modal,
                initial_topbar_popover,
                initial_theme,
                normalize_accent_id(&accent).to_string(),
                current_surface_material(),
            ),
            backup_page: BackupPageState::default(),
            media_todo: MediaTodoPagesState::default(),
            control_pages: ControlPagesState::default(),
            stats_perf: StatsPerfAboutState::default(),
            root_focus_handle,
            window_active: true,
            search_input,
            main_scroll_handle: ScrollHandle::new(),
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

    pub(super) fn scroll_main_to_top(&self) {
        self.main_scroll_handle.set_offset(point(px(0.0), px(0.0)));
    }

    pub(super) fn close_gesture_editor(&mut self, cx: &mut Context<Self>) {
        self.cancel_hotkey_recording(cx);
        self.control_pages.gesture_editor_open = false;
        self.control_pages.gesture_editing_idx = None;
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
    pub(super) fn refresh_localized_placeholders(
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
            .inputs.lazy_inputs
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
            || self.hotkey_ui.recording_hotkey.is_some()
            || self.hotkey_ui.inline_hotkey_target.is_some()
            || self.is_workflow_drag_recording()
            || self.modal_feedback.active_modal.is_some()
            || self.control_pages.gesture_editor_open
            || self.wf_create_open
            || self.media_todo.te_form_open
            || self.modal_feedback.feedback_submitting
    }

    /// 清理所有进程级设置静态位图/图标解码缓存（关窗与显式内存修剪统一调用）
    pub fn clear_all_settings_static_caches() {
        pages_media::clear_history_thumbnail_cache();
        pages_wm_tabs::clear_ws_app_icon_cache();
    }


    pub fn hide_self(&mut self, cx: &mut Context<Self>) {
        self.window_active = false;
        self.cancel_all_input_recordings(cx);
        self.modal_feedback.active_modal = None;
        self.modal_feedback.modal_backdrop_guard.reset();
        self.modal_feedback.active_topbar_popover = None;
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

    pub fn refresh_current_page_on_reopen(&mut self, cx: &mut Context<Self>) {
        self.clear_domain_hydration_flags();
        let cur = self.active_page.clone();
        self.fetch_domain_for_page(&cur, cx);
        let searching = !self.search_query.trim().is_empty();
        self.ensure_domains_hydrated_for_global_query(searching, self.modified_only, cx);
        self.prefetch_process_icons_for_current_state(cx);
        cx.notify();
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        if self.active_page != "history" {
            self.domains.remove("_history");
            self.domains.remove("_capture_history");
            pages_media::clear_history_thumbnail_cache();
        }
        if self.active_page != "window_manager" {
            pages_wm_tabs::clear_ws_app_icon_cache();
        }
        if self.active_page != "stats" {
            self.domains.remove("_stats_history");
        }
        if !matches!(self.modal_feedback.active_modal, Some(ActiveModal::Feedback)) {
            self.clear_feedback_heavy_cache();
        }
        // 冷退场同步释放全局软件图标位图缓存与会话查询记录，确保闲置/隐藏态零滞留堆内存
        clear_app_icon_cache();
        self.proc_icons.proc_icon_queried.clear();
        self.proc_icons.proc_icon_inflight.clear();
        self.inputs.text_inputs.clear();
        self.inputs.text_input_placeholders.clear();
        cx.notify();
    }

    pub fn navigate(&mut self, page: &str, sub_tab: Option<String>, cx: &mut Context<Self>) {
        self.cancel_all_input_recordings(cx);
        self.close_choice_dropdown(cx);
        let prev_page = self.active_page.clone();
        let target = if find_page_by_id(page).is_some() { page } else { "general" };
        if prev_page != target {
            // 离开重型视图时立即卸下缩略图/图标缓存与上一页动态输入框，杜绝跨页常驻堆内存膨胀
            if prev_page == "history" {
                self.domains.remove("_history");
                self.domains.remove("_capture_history");
                pages_media::clear_history_thumbnail_cache();
            }
            if prev_page == "window_manager" {
                pages_wm_tabs::clear_ws_app_icon_cache();
            }
            if prev_page == "text_expander" { self.media_todo.te_form_open = false; }
            self.inputs.text_inputs.clear();
            self.inputs.text_input_placeholders.clear();
            self.page_anim_seq = self.page_anim_seq.wrapping_add(1);
        }
        self.active_page = target.to_string();
        if target == "capture" && sub_tab.as_deref() == Some("toolbar_customizer") {
            self.active_sub_tab = "screenshot".to_string();
        } else {
            self.active_sub_tab = sub_tab.unwrap_or_else(|| default_sub_tab(target).to_string());
        }
        self.main_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.search_query.clear();
        self.pending_clear_search_input = true;
        self.modified_only = false;
        self.advanced_expanded = matches!(self.view_mode, SettingsViewMode::Advanced);
        self.sticky.reset(&self.active_page, &self.active_sub_tab, self.view_mode);
        self.reset_confirm_pending = false;
        self.stats_perf.stats_clear_confirm = false;
        self.stats_perf.stats_trend_hover_idx = None;
        self.stats_perf.ws_hovered_app_idx = None;
        self.modal_feedback.active_topbar_popover = None;
        self.close_choice_dropdown(cx);
        if target == "todo" {
            self.refresh_todo_local_state();
        }
        self.fetch_domain_for_page(target, cx);
        self.prefetch_process_icons_for_current_state(cx);
        cx.notify();
    }

    pub(super) fn set_view_mode(
        &mut self,
        next_vm: SettingsViewMode,
        persist_ipc: bool,
        cx: &mut Context<Self>,
    ) {
        self.modal_feedback.active_topbar_popover = None;
        self.close_choice_dropdown(cx);
        self.view_mode = next_vm;
        self.advanced_expanded = matches!(next_vm, SettingsViewMode::Advanced);
        // 「性能与内存」仅在高级模式显示于侧栏；切回简洁/标准模式时平滑跳回常规设置防悬空
        if self.active_page == "performance" && !matches!(next_vm, SettingsViewMode::Advanced) {
            self.navigate("general", None, cx);
        } else if self.active_page == "search"
            && self.active_sub_tab == "integrations"
            && !matches!(next_vm, SettingsViewMode::Advanced)
        {
            self.active_sub_tab = "general".to_string();
        }
        if persist_ipc && is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "config.set",
                json!({ "key": "/settings/viewMode", "value": next_vm.as_str() }),
            );
        }
        cx.notify();
    }


    fn render_page_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        match self.active_page.as_str() {
            // 系统与洞察 7 页
            "general" => Some(self.render_general_page(pal, is_narrow, window, cx).into_any_element()),
            "plugins" => Some(self.render_plugins_page(pal, is_narrow, window, cx).into_any_element()),
            "hotkeys" => Some(self.render_hotkeys_page(pal, is_narrow, window, cx).into_any_element()),
            "workflows" => Some(self.render_workflows_page(pal, is_narrow, window, cx).into_any_element()),
            "backup" => Some(self.render_backup_page(pal, is_narrow, window, cx).into_any_element()),
            "stats" => Some(self.render_stats_page(pal, is_narrow, window, cx).into_any_element()),
            "performance" => Some(self.render_performance_page(pal, is_narrow, window, cx).into_any_element()),
            "about" => Some(self.render_about_page(pal, is_narrow, window, cx).into_any_element()),
            // 效率工具 17 页（media 7 页 + control 10 页）
            "todo" => Some(self.render_todo_page(pal, is_narrow, window, cx).into_any_element()),
            "capture" => Some(self.render_capture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "history" => Some(self.render_history_page(pal, is_narrow, window, cx).into_any_element()),
            "ocr" => Some(self.render_ocr_workbench(pal, is_narrow, window, cx).into_any_element()),
            "clipboard" => Some(self.render_clipboard_workbench(pal, is_narrow, window, cx).into_any_element()),
            "gesture" => Some(self.render_gesture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "hotcorner" => Some(self.render_hotcorner_workbench(pal, is_narrow, window, cx).into_any_element()),
            "text_expander" => Some(self.render_text_expander_workbench(pal, is_narrow, window, cx).into_any_element()),
            "window_manager" => Some(self.render_window_manager_stage(pal, is_narrow, window, cx).into_any_element()),
            "keyboard_remapper" => Some(self.render_keyboard_remapper_workbench(pal, is_narrow, window, cx).into_any_element()),
            "search" => Some(self.render_search_workbench(pal, is_narrow, window, cx).into_any_element()),
            "dialog_enhancer" => {
                if self.active_sub_tab == "lists"
                    || self.domains.get("dialog").and_then(|d| d.get("hotkeyConflict")).and_then(Value::as_bool).unwrap_or(false)
                {
                    Some(self.render_dialog_enhancer_workbench(pal, is_narrow, window, cx).into_any_element())
                } else {
                    None
                }
            }
            "file_locksmith" => Some(self.render_file_locksmith_workbench(pal, is_narrow, window, cx).into_any_element()),
            "picasa_viewer" => Some(self.render_picasa_viewer_workbench(pal, is_narrow, window, cx).into_any_element()),
            "keycast" => Some(self.render_keycast_stage(pal, is_narrow, window, cx).into_any_element()),
            "spotlight" => Some(self.render_spotlight_workbench(pal, is_narrow, window, cx).into_any_element()),
            "remote_boost" => Some(self.render_remote_boost_workbench(pal, is_narrow, window, cx).into_any_element()),
            _ => None,
        }
    }
}

impl Render for SettingsAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        self.facet_portal_host.clear_frame_portal();
        // 按当前激活页面与模态窗按需懒建输入控件，并自动淘汰非活跃页的输入实体与订阅
        self.ensure_inputs_for_active_context(window, cx);
        // 若导航刚触发了清空搜索（如全局搜索态下点击左侧菜单/IPC 跳页），先同步重置输入实体，避免旧文本反写覆盖
        if self.pending_clear_search_input {
            self.pending_clear_search_input = false;
            self.search_query.clear();
            self.search_input.update(cx, |st, cx| st.set_value(String::new(), window, cx));
        } else {
            let live_search = self.search_input.read(cx).value().to_string();
            if live_search != self.search_query {
                self.search_query = live_search;
            }
        }
        self.drain_async_queues(window, cx);
        self.sync_toast_auto_dismiss(cx);

        let viewport_w = window.viewport_size().width;
        let viewport_h = window.viewport_size().height;
        let collapsed = self.sidebar_user_collapsed.unwrap_or(viewport_w < px(900.0));
        let is_narrow = viewport_w < px(980.0);
        let is_compact_titlebar = f32::from(viewport_w) < 960.0;

        let rtl = is_rtl();
        let pal = crate::window_shell::palette_for_main_window(self.dark, &self.accent, window);
        let ipc_online = is_ipc_connected();
        let settings_i18n = i18n::current_settings_i18n();
        let page_meta = find_page_by_id(&self.active_page).unwrap_or(&PAGES[0]);
        let is_advanced_vm = matches!(self.view_mode, SettingsViewMode::Advanced);
        let page_tabs: Vec<_> = PAGE_TABS
            .iter()
            .filter(|t| {
                t.page_id == self.active_page
                    && (t.page_id != "search"
                        || is_advanced_vm
                        || (t.id != "integrations"
                            && (t.id != "syntax" || self.active_sub_tab == "syntax")))
            })
            .collect();
        let searching = !self.search_query.trim().is_empty();
        self.ensure_domains_hydrated_for_global_query(searching, self.modified_only, cx);
        let cur_sub_tab = if page_tabs.is_empty() { "" } else { self.active_sub_tab.as_str() };
        self.sticky.sync_scope(
            &self.active_page,
            cur_sub_tab,
            self.view_mode,
            self.modified_only,
            searching,
        );

        let filter = QueryFilter {
            page_id: &self.active_page,
            sub_tab: cur_sub_tab,
            search_query: &self.search_query,
            modified_only: self.modified_only,
            view_mode: self.view_mode,
            page_advanced_expanded: self.advanced_expanded,
            sticky_ids: Some(self.sticky.ids()),
        };
        let query_res = query_settings(&self.domains, &settings_i18n, &filter);
        let modified_count = compute_effective_modified_count(
            &self.domains,
            &settings_i18n,
            &self.active_page,
            cur_sub_tab,
            &self.search_query,
            self.view_mode,
            searching,
        );
        let show_modified_filter_btn = modified_count > 0 || self.modified_only;
        let disabled_hit_pages = collect_disabled_search_hit_pages(
            searching,
            &self.search_query,
            &self.active_plugins,
            &query_res.primary_items,
        );
        let grouped_sections = group_visible_settings_into_sections(
            &query_res.ordered_visible_items,
            searching,
            self.modified_only,
            &self.active_page,
            &self.active_sub_tab,
        );

        // 窗口管理后 3 个子页签（workspaces / quick_switch / utilities）采用经用户验证的 WebView2 完整卡片编排，
        // 直接内嵌统一 Schema 行并抑制底部重复 Schema 卡片（全局搜索与「仅看已修改」筛选时仍走通用 Schema 精确展示）
        let is_custom_wm_tab = self.active_page == "window_manager"
            && matches!(
                self.active_sub_tab.as_str(),
                "workspaces" | "quick_switch" | "utilities"
            );
        let suppress_schema_sections = !searching && !self.modified_only && is_custom_wm_tab;

        let perf_passthrough_card = if searching
            && !matches!(self.view_mode, SettingsViewMode::Advanced)
            && matches_performance_search_query(&self.search_query)
        {
            self.render_performance_search_passthrough_card(pal, cx)
        } else {
            None
        };
        let has_perf_passthrough = perf_passthrough_card.is_some();
        let has_disabled_hits = !disabled_hit_pages.is_empty();

        // 先构建通用设置卡片列表（统一按连续禁用子组注入顶部单条 dependent_group_banner）
        let rendered_section_cards = if suppress_schema_sections {
            Vec::new()
        } else {
            self.build_rendered_section_cards(grouped_sections, pal, is_narrow, window, cx)
        };

        let workbench_el = if !searching && !self.modified_only {
            self.render_page_workbench(pal, is_narrow, window, cx)
        } else {
            None
        };

        // SnapZones 排除应用名单已移至页签最末，位于全部自定义设置与通用 Schema 设置卡之后
        let wm_snap_excluded_tail = if !searching && !self.modified_only {
            self.render_wm_snap_excluded_tail(pal, window, cx)
        } else {
            None
        };

        // 全站唯一 1400px 流体对称居中容器（页头、二级 Tab、工作台、表单与排除名单 100% 同一垂线到底）

        // 打破「工作台永远压顶」一刀切：核心总开关与行为偏好应首屏直出的页面优先展示 Schema 卡片
        let schema_first = !searching
            && matches!(
                self.active_page.as_str(),
                "dialog_enhancer"
                    | "remote_boost"
                    | "hotcorner"
                    | "text_expander"
                    | "picasa_viewer"
            );
        let (top_section_cards, bottom_section_cards) = if schema_first {
            (rendered_section_cards, Vec::new())
        } else {
            (Vec::new(), rendered_section_cards)
        };

        let inner_canvas = v_flex()
            .w_full()
            .min_w_0()
            .max_w(px(SETTINGS_CANVAS_MAX_W))
            .mx_auto()
            .px(px(if is_narrow { 20.0 } else { 28.0 }))
            .pt(px(14.0))
            .pb(px(48.0))
            .gap(px(16.0))
            .when_some(
                if !searching { self.render_nav_return_banner(pal, cx) } else { None },
                |c, el| c.child(el),
            )
            // 搜索命中已停用模块一键启用卡片（扁平无套盒，全面支持 RTL）
            .when(!disabled_hit_pages.is_empty(), |col| {
                col.child(self.render_disabled_search_hits_card(disabled_hit_pages, pal, cx))
            })
            // 高级模式专属页面搜索穿透卡片（「性能与内存」在非高级模式下仍可通过 Ctrl+K 搜到并直达）
            .when_some(perf_passthrough_card, |c, card| c.child(card))
            // 按页面主次决定专属工作台与核心设置卡呈现顺序，彻底消除主次倒置
            .children(top_section_cards)
            .when_some(workbench_el, |c, el| c.child(el))
            .children(bottom_section_cards)
            .when_some(wm_snap_excluded_tail, |c, el| c.child(el))
            // 价值兑现后的非模态 GitHub Star 轻横幅（零弹窗打断、零红点、点击即全局收敛）
            .when_some(
                if !searching && !self.modified_only {
                    self.render_settings_star_prompt_banner(pal, cx)
                } else {
                    None
                },
                |c, el| c.child(el),
            )
            // 仅看已修改态下本页已全部恢复默认时的友好空态引导（避免留下空白画布）
            .when(
                !searching
                    && self.modified_only
                    && query_res.ordered_visible_items.is_empty(),
                |c| c.child(self.render_modified_empty_card(pal, cx)),
            )
            // 空搜索结果友好提示
            .when(
                searching
                    && query_res.ordered_visible_items.is_empty()
                    && !has_disabled_hits
                    && !has_perf_passthrough,
                |c| c.child(self.render_search_empty_card(pal)),
            )
            // 高信息密度「更多可调选项」折叠揭示卡（附隐藏项多语言名摘要，支持 RTL）
            .when(
                !suppress_schema_sections && query_res.hidden_advanced_count > 0 && !self.advanced_expanded,
                |c| c.child(self.render_expand_advanced_card(&settings_i18n, !page_tabs.is_empty(), query_res.hidden_advanced_count, pal, cx)),
            )
            .when(
                query_res.hidden_advanced_count > 0
                    && self.advanced_expanded
                    && !matches!(self.view_mode, SettingsViewMode::Advanced),
                |c| {
                    c.child(
                        h_flex().w_full().justify_center().pt(px(2.0)).child(
                            std_button(
                                "collapse-advanced",
                                i18n::t_or("", "收起更多选项", "Hide Extra Options"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("chevron-up"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced_expanded = false;
                                this.sticky.clear();
                                cx.notify();
                            })),
                        ),
                    )
                },
            );

        let gpui_ram_mb = current_working_set_mb();
        let page_title_header = if !searching {
            i18n::t_or_str(page_meta.label_key, page_meta.fallback_zh, page_meta.fallback_en)
        } else {
            fmt_bilingual(
                "全局搜索：{{query}}",
                "Global Search: {{query}}",
                &[("query", self.search_query.trim())],
            )
        };
        let page_subtitle_header = if !searching {
            i18n::t_or(
                page_meta.subtitle_key,
                page_meta.sub_fallback_zh,
                page_meta.sub_fallback_en,
            )
        } else {
            i18n::t_or(
                "",
                "跨全部功能模块实时检索设置项，结果同步真实后端状态",
                "Live search across all modules synced with real backend state",
            )
        };
        let modified_filter_label = if modified_count > 0 {
            let cnt_s = modified_count.to_string();
            fmt_bilingual(
                "仅看已修改 ({{count}})",
                "Modified Only ({{count}})",
                &[("count", cnt_s.as_str())],
            )
        } else {
            i18n::t_or_str("sidebar.modifiedOnly", "仅看已修改", "Modified Only")
        };
        let host_ver = self
            .stats_perf.system_info
            .get("appVersion")
            .or_else(|| self.stats_perf.system_info.get("version"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let ver_str = format!(
            "Tools3000 v{}",
            host_ver.unwrap_or(env!("CARGO_PKG_VERSION"))
        );
        let status_left_text = if ipc_online {
            ltr_isolate(&ver_str).to_string()
        } else {
            let preview_lbl = i18n::t_or_str("", "独立预览", "Standalone Preview");
            format!("{} · {preview_lbl}", ltr_isolate(&ver_str))
        };
        let status_mat_text = format!(
            "{} · {}",
            ltr_isolate("GPUI 0.3"),
            self::settings_topbar::localized_material_label(self.surface_material)
        );
        let ram_val_s = format!("{gpui_ram_mb:.1}");
        let status_mem_text = fmt_bilingual(
            "物理内存 {{mb}} MB",
            "Memory {{mb}} MB",
            &[("mb", ram_val_s.as_str())],
        );

        self.sync_recording_pause_state();

        v_flex()
            .id("settings-root-container")
            .track_focus(&self.root_focus_handle)
            .size_full()
            .relative()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.cancel_hotkey_recording_from_outside_mouse_down(cx);
                this.close_choice_dropdown(cx);
            }))
            .on_mouse_down(gpui_kit::MouseButton::Middle, cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back), cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward), cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极净 36px 外框一体顶栏（统一防溢出安全预算 + 窄窗紧凑收窄，绝不挤压原生三键，全面支持 RTL）
            .child(
                TitleBar::new()
                    .h(crate::typography::spx(TITLEBAR_H))
                    .bg(pal.titlebar_bg)
                    .border_0()
                    .child(
                        titlebar_safe_content_row(viewport_w)
                            .gap(px(if is_compact_titlebar { 6.0 } else { 8.0 }))
                            .when(!rtl, |d| d.pr(px(8.0)))
                            .when(rtl, |d| d.pl(px(8.0)))
                            .child(self.render_titlebar_brand_and_sidebar_toggle(
                                pal,
                                collapsed,
                                is_compact_titlebar,
                                cx,
                            ))
                            .child(self.render_titlebar_quick_actions(
                                pal,
                                is_compact_titlebar,
                                cx,
                            )),
                    ),
            )
            // 2. 主工作区：[Sidebar | MainContent] 按 h_dir() 自动镜像，RTL 下侧栏居右、主内容区居左
            .child(
                h_dir()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_sidebar(pal, collapsed, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pb(px(4.0))
                            .px(px(4.0))
                            .overflow_hidden()
                            .child(
                                paper_surface(pal)
                                    .relative()
                                    .size_full()
                                    // 对标 WebView2 `--surface-sheen`：顶部极轻柔主题色环境光泽，消除白底发死感
                                    .child(paper_ambient_sheen(pal))
                                    // 极净页头区（支持 RTL 与长语种自动折行防重叠）
                                    .child(self.render_page_header_row(
                                        pal,
                                        is_narrow,
                                        searching,
                                        !page_tabs.is_empty(),
                                        page_title_header,
                                        page_subtitle_header,
                                        show_modified_filter_btn,
                                        modified_filter_label,
                                        cx,
                                    ))
                                    // 紧凑高质感自适应子分页导航栏（支持 RTL 逻辑流与多语言自动换行）
                                    .when(!searching && !page_tabs.is_empty(), |col| {
                                        col.child(self.render_sub_tabs_bar(
                                            pal,
                                            is_narrow,
                                            &page_tabs,
                                            cx,
                                        ))
                                    })
                                    // 主滚动内容画布（LTR 滚动条贴合右侧，RTL 自动翻转贴合纸张最左侧！）
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_0()
                                            .w_full()
                                            .child(
                                                v_flex()
                                                    .id("settings-page-scroll-body")
                                                    .size_full()
                                                    .overflow_y_scroll()
                                                    .track_scroll(&self.main_scroll_handle)
                                                    .child(animated_page_enter(
                                                        ("page-enter", self.page_anim_seq),
                                                        inner_canvas,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .child(
                                                        Scrollbar::vertical(&self.main_scroll_handle)
                                                            .id("settings-main-scrollbar")
                                                            .placement(if rtl {
                                                                ScrollbarPlacement::BottomLeft
                                                            } else {
                                                                ScrollbarPlacement::BottomRight
                                                            })
                                                            .viewport_from_layout(),
                                                    ),
                                            ),
                                    ),
                            )
                            // 悬浮 Toast（LTR 右下角 / RTL 左下角，限宽 420px；模态窗打开时自动隐藏防叠层）
                            .when_some(
                                if self.modal_feedback.active_modal.is_none() {
                                    self.toast_text.clone()
                                } else {
                                    None
                                },
                                |overlay, (msg, is_err)| {
                                    overlay.child(
                                        self.render_toast_overlay(msg, is_err, rtl, pal, cx),
                                    )
                                },
                            ),
                    ),
            )
            // 3. 极简底部 26px 状态栏（支持 RTL 逻辑镜像 + 16 语种文案）
            .child(self.render_desktop_status_bar_row(
                pal,
                status_left_text,
                status_mat_text,
                status_mem_text,
                is_narrow,
            ))
            // 4. 顶栏语言 / 外观与材质实体浮卡层（严防 Mica 透字重影，与模态窗互斥）
            .when_some(
                if self.modal_feedback.active_modal.is_none() && !self.control_pages.gesture_editor_open && !self.wf_create_open && !self.media_todo.te_form_open {
                    self.render_topbar_popover_overlay(
                        pal,
                        f32::from(viewport_w),
                        f32::from(viewport_h),
                        cx,
                    )
                } else {
                    None
                },
                |root, pop_el| root.child(pop_el),
            )
            // 4.5 设置项下拉器 / 全站声明式筛选菜单顶层 Portal（0 布局抖动 / 0 裁切 / 自动翻转）
            .when_some(
                self.render_inline_dropdown_overlays(pal, f32::from(viewport_w), f32::from(viewport_h), cx),
                |root, dd_el| root.child(dd_el),
            )
            // 5. 手势规则新建 / 编辑居中悬浮模态窗（独立于列表滚动条，随时点击即在屏幕正中呈现）
            .when_some(
                if self.modal_feedback.active_modal.is_none() {
                    self.render_gesture_editor_modal(pal, window, cx)
                } else {
                    None
                },
                |root, gst_modal_el| root.child(gst_modal_el),
            )
            // 5.5 动作流 / 快捷短语可拖动居中悬浮编辑模态窗（独立于列表滚动条，保留底层浏览位置）
            .when_some(
                if self.modal_feedback.active_modal.is_none() {
                    self.render_workflow_editor_modal(pal, window, cx)
                        .or_else(|| self.render_text_expander_editor_modal(pal, window, cx))
                } else {
                    None
                },
                |root, modal_el| root.child(modal_el),
            )
            // 6. 全局内嵌模态窗层 (Onboarding / Feedback / WhatsNew / Confirm / WindowPicker / HotkeyExclusion)
            .when_some(self.render_active_modal(pal, window, cx), |root, modal_el| {
                root.child(modal_el)
            })
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::settings_view::primitives::tab_icon_name;
    use crate::views::settings_view::settings_hotkey::{
        format_recorded_hotkey_ex, inline_hotkey_allows_system_combos,
    };

    fn format_recorded_hotkey(ev: &KeyDownEvent) -> Option<String> {
        format_recorded_hotkey_ex(ev, false)
    }

    #[test]
    fn snap_layout_grid_parser_resolves_real_cpp_zone_geometry_never_zero() {
        let lay = json!({
            "id": "priority_grid",
            "name": "Priority Grid",
            "type": "grid",
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [25, 50, 25],
            "cellMap": [[0, 1, 2]]
        });
        let zones = resolve_snap_layout_zones(&lay);
        assert_eq!(zones.len(), 3);
        assert!((zones[0].w_pct - 0.25).abs() < 0.01);
        assert!((zones[1].w_pct - 0.50).abs() < 0.01);
        assert!((zones[2].w_pct - 0.25).abs() < 0.01);
    }

    #[test]
    fn window_manager_action_and_nested_layout_contract_match_cpp() {
        assert_eq!(canonical_wm_action("openLayoutEditor"), "open_layout_editor");
        assert_eq!(canonical_wm_action("showZonesPreview"), "show_zones_preview");
        let nested = json!({
            "enabled": true,
            "settings": {
                "snapZones": {
                    "layouts": [
                        { "id": "col3", "name": "三列", "type": "grid", "rows": 1, "columns": 3 }
                    ]
                }
            }
        });
        let arr = extract_snap_layouts_array(&nested).expect("must read /settings/snapZones/layouts");
        assert_eq!(arr.len(), 1);
    }

    #[test]
    fn all_page_tab_icons_resolve_to_embedded_svg() {
        use crate::assets_icons::Tools3000Assets;
        use gpui_kit::AssetSource as _;
        for tab in PAGE_TABS {
            let name = tab_icon_name(tab.icon_id);
            let path = crate::assets_icons::t3k_icon_path(name);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("load ok");
            assert!(loaded.is_some(), "missing svg for tab {} -> {path}", tab.id);
        }
    }

    #[test]
    fn format_recorded_hotkey_builds_canonical_strings_and_blocks_bare_letters() {
        let mut ev = KeyDownEvent {
            keystroke: gpui_kit::Keystroke {
                modifiers: gpui_kit::Modifiers {
                    control: true,
                    alt: true,
                    shift: false,
                    platform: false,
                    function: false,
                },
                key: "x".to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("Ctrl+Alt+X"));

        // 单字母无修饰键应拒绝，防打字劫持
        ev.keystroke.modifiers.control = false;
        ev.keystroke.modifiers.alt = false;
        assert_eq!(format_recorded_hotkey(&ev), None);

        // 单独 F1 允许
        ev.keystroke.key = "f1".to_string();
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("F1"));

        // #249 Ctrl+Space 规范格式化（配合 intercept_keystrokes 的 stop_propagation 阻止 IME 劫持）
        ev.keystroke.modifiers.control = true;
        ev.keystroke.key = "space".to_string();
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("Ctrl+Space"));

        // #475 方案 B：全局模式 (!allow_single_key) 放行纯 Shift + 字母/数字/空格（随后由高危二次确认弹窗拦截确认），
        // 同时继续放行 Shift+F1 与 Ctrl+Shift+A，仅拦截无任何修饰符的裸普通输入键。
        ev.keystroke.modifiers.control = false;
        ev.keystroke.modifiers.alt = false;
        ev.keystroke.modifiers.platform = false;
        ev.keystroke.modifiers.shift = true;
        ev.keystroke.key = "a".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+A"));
        assert_eq!(format_recorded_hotkey_ex(&ev, true).as_deref(), Some("Shift+A"));
        assert_eq!(classify_global_hotkey_safety("Shift+A"), HotkeySafetyTier::DangerousCommon);
        ev.keystroke.key = "1".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+1"));
        ev.keystroke.key = "space".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+Space"));
        ev.keystroke.key = "f1".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+F1"));
        ev.keystroke.modifiers.control = true;
        ev.keystroke.key = "a".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Ctrl+Shift+A"));
    }

    #[test]
    fn classify_global_hotkey_safety_matches_backend_tiers() {
        for blocked in [
            "Win+L",
            "win+l",
            "Ctrl+Alt+Delete",
            "Ctrl+Alt+Del",
            "Alt+Tab",
            "Ctrl+Shift+Esc",
            "Ctrl+Shift+Escape",
            "Alt+F4",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(blocked),
                HotkeySafetyTier::HardBlocked,
                "expected HardBlocked for {blocked}"
            );
        }

        for dangerous in [
            "Ctrl+A", "Ctrl+C", "Ctrl+F", "Ctrl+N", "Ctrl+P", "Ctrl+R", "Ctrl+S",
            "Ctrl+T", "Ctrl+V", "Ctrl+W", "Ctrl+X", "Ctrl+Y", "Ctrl+Z",
            "Ctrl+Tab", "Ctrl+Enter", "Ctrl+Backspace",
            "Shift+A", "Shift+1", "Shift+Space",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(dangerous),
                HotkeySafetyTier::DangerousCommon,
                "expected DangerousCommon for {dangerous}"
            );
        }

        for safe in [
            "",
            "F1",
            "Shift+F1",
            "Alt+Shift+D",
            "Ctrl+Shift+F",
            "Ctrl+Alt+S",
            "Ctrl+Space",
            "Double+Ctrl",
            "Win+V",
            "Ctrl+1",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(safe),
                HotkeySafetyTier::Safe,
                "expected Safe for {safe}"
            );
        }

        assert!(inline_hotkey_allows_system_combos("gst-hotkey"));
        assert!(inline_hotkey_allows_system_combos("hc-hotkey"));
        assert!(inline_hotkey_allows_system_combos("rm-to"));
        assert!(inline_hotkey_allows_system_combos("rm-pt"));
        assert!(!inline_hotkey_allows_system_combos("rm-from"));
        assert!(!inline_hotkey_allows_system_combos("wm-hk:sameAppHotkey"));
        assert!(!inline_hotkey_allows_system_combos("workflow:preset.clean_copy"));
        assert!(!inline_hotkey_allows_system_combos("setting:cap-sc-pin"));
        assert!(inline_hotkey_blocks_hard_reserved("wm-hk:sameAppHotkey"));
        assert!(inline_hotkey_blocks_hard_reserved("workflow:preset.clean_copy"));
        assert!(inline_hotkey_blocks_hard_reserved("setting:rem-shortcut"));
        assert!(!inline_hotkey_blocks_hard_reserved("gst-hotkey"));
    }

    #[test]
    fn async_wake_flag_notifies_immediately_and_exits_cleanly_when_dropped() {
        let (flag, rx) = AsyncWakeFlag::new();
        let raw_dirty = flag.dirty_flag();
        assert!(!raw_dirty.load(Ordering::Acquire));

        flag.store(true, Ordering::Release);
        assert!(raw_dirty.load(Ordering::Acquire));
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_ok());

        // 释放全部 Sender 后接收端自动感知 Disconnected，确保关窗零线程泄漏
        drop(flag);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn parse_stats_history_value_normalizes_and_sorts_object_map() {
        let raw = json!({
            "2026-12-10": {
                "totalKeys": 420,
                "leftClicks": 80,
                "rightClicks": 12,
                "mouseDistance": 9600.0,
                "scrolls": 35,
                "keyMap": { "65": 50, "32": 90 }
            },
            "2026-12-08": {
                "totalKeys": 150,
                "leftClicks": 20,
                "rightClicks": 5,
                "mouseDistance": 3200.0,
                "scrolls": 10,
                "keyMap": { "13": 18 }
            }
        });
        let rows = parse_stats_history_value(&raw);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("date").and_then(Value::as_str), Some("2026-12-08"));
        assert_eq!(rows[0].get("totalKeys").and_then(Value::as_u64), Some(150));
        assert_eq!(rows[1].get("date").and_then(Value::as_str), Some("2026-12-10"));
        assert_eq!(rows[1].get("leftClicks").and_then(Value::as_u64), Some(80));
        assert_eq!(rows[1].pointer("/keyMap/32").and_then(Value::as_u64), Some(90));
    }

    #[test]
    fn process_icon_prefetch_normalizes_dedupes_neg_caches_and_chunks_at_64() {
        assert_eq!(
            normalize_process_icon_lookup_name("  \"C:\\Program Files\\VSCode\\Code.EXE\" "),
            Some("code.exe".to_string())
        );
        assert_eq!(normalize_process_icon_lookup_name(""), None);
        assert_eq!(normalize_process_icon_lookup_name("^(chrome|msedge)\\.exe$"), None);
        assert_eq!(normalize_process_icon_lookup_name("*game*.exe"), None);

        let mut queried = HashSet::new();
        queried.insert("already_queried.exe".to_string());
        let mut inflight = HashSet::new();
        inflight.insert("in_flight.exe".to_string());

        let mut inputs = vec![
            "Code.exe".to_string(),
            "code.exe".to_string(),
            "already_queried.exe".to_string(),
            "in_flight.exe".to_string(),
            "cached.exe".to_string(),
            "*wildcard*".to_string(),
        ];
        for i in 0..70 {
            inputs.push(format!("app_{i}.exe"));
        }

        let batches = plan_process_icon_batches(inputs, &queried, &inflight, |n| n == "cached.exe");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 64);
        assert_eq!(batches[1].len(), 7); // 1 (code.exe) + 70 (app_0..69) = 71 -> 64 + 7
        assert_eq!(batches[0][0], "code.exe");
    }

    #[test]
    fn substructs_default_and_modal_feedback_state_invariants() {
        let proc_icons = ProcIconCacheState::default();
        assert!(proc_icons.proc_icon_queried.is_empty());
        assert!(proc_icons.proc_icon_inflight.is_empty());

        let inputs = InputRegistryState::default();
        assert!(inputs.text_inputs.is_empty());
        assert!(inputs.lazy_inputs.is_empty());

        let hotkey_ui = HotkeyUiState::default();
        assert_eq!(hotkey_ui.hotkey_filter_domain, "all");
        assert!(!hotkey_ui.hotkey_exclusions_open);

        let modal_fb = ModalFeedbackState::new(
            None,
            None,
            "dark".to_string(),
            "blue".to_string(),
            SurfaceMaterial::Mica,
        );
        assert_eq!(modal_fb.feedback_type, "bug");
        assert!(modal_fb.feedback_include_logs);
        assert_eq!(modal_fb.onboarding_theme, "dark");
        assert_eq!(modal_fb.onboarding_accent, "blue");

        let backup = BackupPageState::default();
        assert_eq!(backup.backup_provider, "folder");
        assert_eq!(backup.backup_keep_count, 10);
        assert!(backup.backup_scope_settings);

        let media = MediaTodoPagesState::default();
        assert_eq!(media.todo_counts, (0, 0, 0, 0));
        assert!(!media.te_form_open);

        let ctrl = ControlPagesState::default();
        assert_eq!(ctrl.gesture_active_profile_name, "default");
        assert_eq!(ctrl.selected_hotcorner, "topRight");
        assert_eq!(ctrl.keycast_position, "bottom_center");

        let stats = StatsPerfAboutState::default();
        assert_eq!(stats.stats_range, "today");
        assert_eq!(stats.stats_layout, "104");
        assert!(stats.stats_enabled);
    }

    #[test]
    fn settings_view_module_files_stay_modular_and_single_entity() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("views")
            .join("settings_view");
        for name in [
            "mod.rs",
            "state.rs",
            "primitives.rs",
            "ipc_sync.rs",
            "async_drain.rs",
            "hotkeys_and_input.rs",
            "row_renderer.rs",
        ] {
            let p = dir.join(name);
            let src = std::fs::read_to_string(&p)
                .unwrap_or_else(|e| panic!("missing settings_view/{name}: {e}"));
            let line_count = src.lines().count();
            assert!(
                line_count <= 1800,
                "settings_view/{name} has {line_count} lines (must be <= 1800)"
            );
            if name != "mod.rs" {
                assert!(
                    !src.contains("Entity<SubStore>") && !src.contains("impl Render for SettingsAppView"),
                    "settings_view/{name} must not define nested Entity<SubStore> or duplicate Render impl"
                );
            }
        }
    }
}

