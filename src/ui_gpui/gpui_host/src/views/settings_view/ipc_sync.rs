// ── settings_view/ipc_sync.rs — 跨进程 IPC 域拉取、事件同步、Todo 导入与进程图标预取 ──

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
use gpui_kit::component::{h_flex, v_flex, Sizable as _, Size, TitleBar};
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
    is_valid_recorded_hotkey_combo, pages_media, pages_system, pages_wm_tabs,
    parse_invalidated_domains_payload, settings_modals, settings_topbar,
};
use super::primitives::*;
use super::state::SettingsAppView;

impl SettingsAppView {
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
        if !matches!(self.active_modal, Some(ActiveModal::Feedback)) {
            self.clear_feedback_heavy_cache();
        }
        // 冷退场同步释放全局软件图标位图缓存与会话查询记录，确保闲置/隐藏态零滞留堆内存
        clear_app_icon_cache();
        self.proc_icon_queried.clear();
        self.proc_icon_inflight.clear();
        self.text_inputs.clear();
        self.text_input_placeholders.clear();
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
            if prev_page == "text_expander" { self.te_form_open = false; }
            self.text_inputs.clear();
            self.text_input_placeholders.clear();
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
        self.stats_clear_confirm = false;
        self.stats_trend_hover_idx = None;
        self.ws_hovered_app_idx = None;
        self.active_topbar_popover = None;
        self.close_choice_dropdown(cx);
        if target == "todo" {
            self.refresh_todo_local_state();
        }
        self.fetch_domain_for_page(target, cx);
        self.prefetch_process_icons_for_current_state(cx);
        cx.notify();
    }

    pub(in crate::views) fn set_view_mode(
        &mut self,
        next_vm: SettingsViewMode,
        persist_ipc: bool,
        cx: &mut Context<Self>,
    ) {
        self.active_topbar_popover = None;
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

    pub fn handle_host_event(&mut self, event: &str, payload: Value, cx: &mut Context<Self>) {
        match event {
            "plugins:changed" => {
                if let (Some(id), Some(en)) = (
                    payload.get("id").and_then(Value::as_str),
                    payload.get("enabled").and_then(Value::as_bool),
                ) {
                    let norm = normalize_plugin_id(id);
                    if en {
                        self.active_plugins.insert(norm);
                    } else {
                        self.active_plugins.remove(&norm);
                    }
                }
                self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
            }
            "update.state" | "update:stateChanged" | "update.result" => {
                if let Some(obj) = payload.as_object() {
                    if let Some(cur) = self.update_state.as_object_mut() {
                        for (k, v) in obj {
                            cur.insert(k.clone(), v.clone());
                        }
                    } else {
                        self.update_state = payload;
                    }
                }
                cx.notify();
            }
            "hotkey:nativeKeyCaptured" => {
                let captured = payload
                    .get("hotkey")
                    .or_else(|| payload.get("combo"))
                    .or_else(|| payload.get("shortcut"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(combo) = captured {
                    if !is_valid_recorded_hotkey_combo(&combo) {
                        return;
                    }
                    if let Some(hk_name) = self.recording_hotkey.clone() {
                        self.apply_hotkey_binding(&hk_name, &combo, cx);
                    } else if let Some(target) = self.inline_hotkey_target.clone() {
                        self.finish_inline_hotkey_recording(&target, &combo, cx);
                    }
                }
            }
            "hotkeys:changed" => {
                self.invalidate_single_sync_domain("hotkeys", cx);
            }
            "pin:groupsChanged" => {
                self.fetch_rpc_into("_pin_groups", "capture.pinGroupControl", json!({}), cx);
            }
            "settings:domainsInvalidated" | "settings.domainsInvalidated" => {
                let domains = parse_invalidated_domains_payload(&payload);
                self.handle_invalidated_domains(&domains, cx);
            }
            "capture:settingsChanged"
            | "capture.settingsChanged"
            | "capture:shortcutsChanged"
            | "capture:toolbarChanged"
            | "capture.toolbarChanged"
            | "capture:toolbarConfigChanged" => {
                self.invalidate_single_sync_domain("capture", cx);
            }
            "recording:settingsChanged" | "recording.settingsChanged" => {
                self.invalidate_single_sync_domain("recording", cx);
            }
            "ui:openSettings" | "settings:open" | "settings:navigate" => {
                let target_page = payload
                    .get("page")
                    .or_else(|| payload.get("navId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let target_sub_tab = payload
                    .get("subTab")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if let Some(pg) = target_page {
                    self.navigate(pg, target_sub_tab, cx);
                }
            }
            "capture:regionHistoryChanged" => {
                if self.active_page == "capture" {
                    self.fetch_rpc_into("_saved_regions", "capture.getRegionHistory", json!({}), cx);
                } else {
                    self.domains.remove("_saved_regions");
                }
            }
            "capture:historyChanged" | "capture.historyChanged" => {
                if self.active_page == "history" {
                    self.fetch_rpc_into(
                        "_history",
                        "history.getAll",
                        json!({ "includeThumbnails": true }),
                        cx,
                    );
                } else {
                    self.domains.remove("_history");
                }
            }
            "clipboard:updated" | "clipboard:settingsChanged" => {
                self.invalidate_single_sync_domain("clipboard", cx);
            }
            "textExpander:stateChanged" | "textExpander:ruleHit" => {
                self.invalidate_single_sync_domain("text_expander", cx);
            }
            "picasa_viewer:stateChanged" => {
                self.invalidate_single_sync_domain("picasa", cx);
            }
            "gesture:stateChanged"
            | "gesture:scopeRulesChanged"
            | "gesture.stateChanged"
            | "gesture.scopeRulesChanged" => {
                self.invalidate_single_sync_domain("gesture", cx);
            }
            "hotcorner:settingsChanged" | "hotcorner:stateChanged" => {
                self.invalidate_single_sync_domain("hotcorner", cx);
            }
            "quicklook:settingsChanged" | "quicklook:stateChanged" => {
                self.invalidate_single_sync_domain("quicklook", cx);
            }
            "gesture:screenRecordCaptured" | "gesture.screenRecordCaptured" => {
                self.ui_flags.insert("gst_screen_recording".into(), false);
                let captured_code = payload
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let captured_upper = captured_code.to_ascii_uppercase();
                let is_rocker = captured_upper.contains("LCLICK")
                    || captured_upper.contains("RCLICK")
                    || captured_upper.contains("MCLICK");
                self.ui_values.insert("gst_screen_record_captured".into(), payload);
                self.gesture_editor_open = true;
                self.toast_text = Some((
                    if is_rocker {
                        i18n::t_or_str(
                            "gesture.rocker.capturedToast",
                            "已捕获双键摇杆手势，已自动填入编辑器（保存启用后将自动开启摇杆支持）",
                            "Captured rocker gesture and filled it into the editor (rocker support auto-enables on save)",
                        )
                    } else {
                        i18n::t_or_str(
                            "",
                            "已捕获屏幕绘制的手势轨迹，已自动填入编辑器",
                            "Captured on-screen gesture stroke and filled it into the editor",
                        )
                    },
                    false,
                ));
                cx.notify();
            }
            "gesture:screenRecordCancelled" | "gesture.screenRecordCancelled" => {
                self.ui_flags.insert("gst_screen_recording".into(), false);
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("cancelled");
                let msg = match reason {
                    "escape" => i18n::t_or_str(
                        "",
                        "已按 Esc 退出全屏手势录制",
                        "Exited fullscreen gesture recording via Esc",
                    ),
                    "timeout" => i18n::t_or_str(
                        "",
                        "屏幕手势录制超时已自动退出",
                        "On-screen gesture recording timed out",
                    ),
                    _ => i18n::t_or_str(
                        "",
                        "已取消屏幕手势录制",
                        "Cancelled on-screen gesture recording",
                    ),
                };
                self.toast_text = Some((msg, false));
                cx.notify();
            }
            "window:screenPicked" | "window.screenPicked" => {
                self.ui_flags.insert("screen_picking".into(), false);
                let target_tag = self
                    .ui_strings
                    .remove("screen_pick_target")
                    .or_else(|| match &self.active_modal {
                        Some(ActiveModal::WindowPicker { target_tag, .. }) => Some(target_tag.clone()),
                        _ => None,
                    });
                let proc_name = payload
                    .get("processName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if proc_name.is_empty() || settings_modals::is_tools3000_suite_process(&proc_name) {
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "未选中有效外部软件窗口，请重新抓取或从列表选择",
                            "No valid external window was selected. Please pick again or choose from the list.",
                        ),
                        true,
                    ));
                    cx.notify();
                } else if let Some(tag) = target_tag {
                    if let Some(uri) = payload
                        .get("iconDataUri")
                        .or_else(|| payload.get("icon"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        cache_process_icon_uri(&proc_name, uri);
                    }
                    self.ui_values
                        .insert(format!("picked_app_meta:{tag}"), payload);
                    self.apply_window_picker_selection(&tag, &proc_name, cx);
                    self.request_process_icons_for([proc_name], cx);
                } else {
                    self.toast_text = Some((
                        fmt_bilingual(
                            "已抓取目标进程：{{proc}}",
                            "Picked target process: {{proc}}",
                            &[("proc", proc_name.as_str())],
                        ),
                        false,
                    ));
                    cx.notify();
                }
            }
            "window:screenPickCancelled" | "window.screenPickCancelled" => {
                self.ui_flags.insert("screen_picking".into(), false);
                self.ui_strings.remove("screen_pick_target");
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("cancelled");
                let msg = match reason {
                    "escape" => i18n::t_or_str(
                        "",
                        "已按 Esc 取消屏幕窗口抓取",
                        "Cancelled screen window picker via Esc",
                    ),
                    "right_click" => i18n::t_or_str(
                        "",
                        "已通过右键取消屏幕窗口抓取",
                        "Cancelled screen window picker via right-click",
                    ),
                    "timeout" => i18n::t_or_str(
                        "",
                        "屏幕窗口抓取超时已自动退出",
                        "Screen window picker timed out",
                    ),
                    "no_target" => i18n::t_or_str(
                        "",
                        "点击位置未检测到可匹配的外部软件窗口",
                        "No matchable external application window detected at that point",
                    ),
                    "hook_failed" => i18n::t_or_str(
                        "",
                        "无法启动系统屏幕抓窗钩子，请从运行窗口列表选择",
                        "Could not start the screen picker hook. Please select from the running windows list.",
                    ),
                    _ => i18n::t_or_str(
                        "",
                        "已取消屏幕窗口抓取",
                        "Cancelled screen window picker",
                    ),
                };
                self.toast_text = Some((msg, reason == "hook_failed" || reason == "no_target"));
                cx.notify();
            }
            "windowManager:stateChanged" | "windowManager:workspaceCaptured" => {
                if event == "windowManager:workspaceCaptured" {
                    let captured = payload.get("captured").and_then(Value::as_bool).unwrap_or(false);
                    if !captured {
                        self.toast_text = Some((
                            i18n::t_or_str(
                                "",
                                "已取消桌面工作区捕获",
                                "Cancelled desktop workspace capture",
                            ),
                            false,
                        ));
                        cx.notify();
                    } else {
                        let ws_opt = payload.get("workspace").filter(|v| v.is_object()).cloned();
                        let mut toast_msg = i18n::t_or_str(
                            "",
                            "已完成工作区桌面快照捕获",
                            "Workspace desktop snapshot captured",
                        );
                        if let Some(ws) = ws_opt {
                            let ws_id = ws
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let default_ws_name =
                                i18n::t_or_str("", "新工作区", "New Workspace");
                            let ws_name = ws
                                .get("name")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .unwrap_or(default_ws_name);
                            let app_count = ws
                                .get("apps")
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            // 乐观立即合入内存缓存，消除等待 RPC 往返的 0 个空白闪烁
                            let mut items: Vec<Value> = self
                                .domains
                                .get("window_manager")
                                .and_then(|d| {
                                    d.pointer("/settings/workspaces/items")
                                        .or_else(|| d.pointer("/workspaces/items"))
                                })
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            if !ws_id.is_empty() {
                                if let Some(pos) = items
                                    .iter()
                                    .position(|it| it.get("id").and_then(Value::as_str) == Some(ws_id.as_str()))
                                {
                                    items[pos] = ws;
                                } else {
                                    items.push(ws);
                                }
                                let dom = self
                                    .domains
                                    .entry("window_manager".to_string())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, "settings.workspaces.items", json!(items));
                                // 自动展开刚捕获的工作区，便于用户立即核对窗口与改名
                                self.ui_strings.insert("wm_ws_editing_id".into(), ws_id);
                                self.ui_strings.insert("wm_ws_pending_edit_name".into(), ws_name.clone());
                            }
                            let app_count_s = app_count.to_string();
                            toast_msg = if app_count > 0 {
                                fmt_bilingual(
                                    "已捕获并保存工作区「{{name}}」（共 {{count}} 个窗口）",
                                    "Captured and saved workspace \"{{name}}\" ({{count}} windows)",
                                    &[("name", ws_name.as_str()), ("count", app_count_s.as_str())],
                                )
                            } else {
                                fmt_bilingual(
                                    "已保存工作区「{{name}}」（当前桌面暂无可捕获的外部应用窗口）",
                                    "Saved workspace \"{{name}}\" (no external desktop windows detected)",
                                    &[("name", ws_name.as_str())],
                                )
                            };
                        }
                        self.toast_text = Some((toast_msg, false));
                        self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                        self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                        cx.notify();
                    }
                } else {
                    self.invalidate_single_sync_domain("window_manager", cx);
                }
            }
            "keyboardRemapper:stateChanged" => {
                self.invalidate_single_sync_domain("keyboard_remapper", cx);
            }
            "mouseRemapper:stateChanged" => {
                self.invalidate_single_sync_domain("mouse_remapper", cx);
            }
            "dialog:configChanged" => {
                self.invalidate_single_sync_domain("dialog", cx);
            }
            "fileLocksmith:stateChanged" => {
                self.invalidate_single_sync_domain("file_locksmith", cx);
            }
            "keycast:configChanged"
            | "keycast:stateChanged"
            | "keycast.stateChanged"
            | "keycast.configChanged" => {
                self.invalidate_single_sync_domain("keycast", cx);
            }
            "spotlight:stateChanged" => {
                self.invalidate_single_sync_domain("spotlight", cx);
            }
            "screenAnnotator:stateChanged" => {
                self.invalidate_single_sync_domain("screenAnnotator", cx);
            }
            "remote:stateChanged" => {
                self.invalidate_single_sync_domain("remote", cx);
            }
            "search:settingsChanged" => {
                self.invalidate_single_sync_domain("search", cx);
            }
            "i18n:customPacksChanged" => {
                self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
            }
            "appearance:changed" => {
                if let Some(sc) = payload.get("uiScale").and_then(Value::as_str) {
                    let norm = tools3000_design_tokens::ui_scale::normalize_ui_scale_pref(sc);
                    let dom = self
                        .domains
                        .entry("general".into())
                        .or_insert_with(|| json!({}));
                    write_dotted_value(dom, "uiScale", json!(norm));
                    crate::theme_bridge::apply_appearance_ui_scale_update(&norm, None, cx);
                    cx.notify();
                }
            }
            "ocr:settingsChanged" | "ocr.settingsChanged" | "ocr:statusChanged" => {
                self.invalidate_single_sync_domain("ocr", cx);
            }
            "translate:settingsChanged" | "translate.settingsChanged" => {
                self.invalidate_single_sync_domain("translate", cx);
            }
            "policy:locksChanged" | "policy.locksChanged" => {
                let unpacked = payload
                    .get("lockedPointers")
                    .or_else(|| payload.get("pointers"))
                    .or_else(|| payload.get("policyLocks"))
                    .cloned()
                    .unwrap_or(payload);
                if unpacked.is_object() || unpacked.is_array() {
                    self.domains.insert("_policy_locks".into(), unpacked);
                    cx.notify();
                } else {
                    self.fetch_rpc_into("_policy_locks", "general.getPolicyStatus", json!({}), cx);
                }
            }
            "features:changed" | "features.changed" => {
                let unpacked = payload.get("features").cloned().unwrap_or(payload);
                if unpacked.is_object() {
                    self.domains.insert("features".into(), unpacked);
                    cx.notify();
                } else {
                    self.fetch_rpc_into("_features_cfg", "config.get", json!({ "key": "/features" }), cx);
                }
            }
            "workflow:pendingApproval" | "workflow.pendingApproval" => {
                self.enqueue_workflow_approval_payload(payload, cx);
            }
            "workflow:approvalResolved" | "workflow.approvalResolved" => {
                if let Some(id) = payload
                    .get("draftId")
                    .or_else(|| payload.get("draft_id"))
                    .and_then(Value::as_str)
                {
                    self.remove_workflow_approval_draft(id, cx);
                }
            }
            "config:changed" | "config.changed" => {
                self.reload_all_domains_for_config_changed(cx);
            }
            _ => {}
        }
    }

    pub(super) fn reload_all_domains_for_config_changed(&mut self, cx: &mut Context<Self>) {
        self.domains.clear();
        self.clear_domain_hydration_flags();
        let cur_page = self.active_page.clone();
        if cur_page != "general" {
            self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
            self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
        }
        self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
        self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        self.fetch_rpc_into("_features_cfg", "config.get", json!({ "key": "/features" }), cx);
        self.fetch_rpc_into("_policy_locks", "general.getPolicyStatus", json!({}), cx);
        self.fetch_domain_for_page(&cur_page, cx);
        let searching = !self.search_query.trim().is_empty();
        self.ensure_domains_hydrated_for_global_query(searching, self.modified_only, cx);
    }

    // ── 本地 TodoStore 实时状态刷新与快速录入 ──────────────────────────────
    pub(in crate::views) fn refresh_todo_local_state(&mut self) {
        if let Ok(mut store) = TodoStore::open(TodoStore::default_data_dir()) {
            store.refresh_my_day_for_today(&today_iso_date());
            let c = store.smart_counts();
            self.todo_counts = (c.my_day, c.important, c.planned, c.completed);
        }
        self.todo_detected_ms_dbs = detect_microsoft_todo_local_dbs();
    }

    pub(in crate::views) fn import_ms_todo_local_db(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(db) = self.todo_detected_ms_dbs.get(idx).cloned() else {
            return;
        };
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(mut store) => match import_from_microsoft_todo_sqlite(&mut store, &db.path) {
                Ok(summary) => {
                    let lists_s = summary.lists_imported.to_string();
                    let tasks_s = summary.tasks_imported.to_string();
                    let steps_s = summary.steps_imported.to_string();
                    let skip_s = summary.skipped_duplicates.to_string();
                    let msg = fmt_bilingual(
                        "从 {{account}} 导入完成：新增 {{lists}} 个清单、{{tasks}} 条任务、{{steps}} 个子步骤（跳过 {{skipped}} 条重复）",
                        "Imported from {{account}}: {{lists}} lists, {{tasks}} tasks, {{steps}} steps ({{skipped}} duplicates skipped)",
                        &[
                            ("account", db.account_hint.as_str()),
                            ("lists", lists_s.as_str()),
                            ("tasks", tasks_s.as_str()),
                            ("steps", steps_s.as_str()),
                            ("skipped", skip_s.as_str()),
                        ],
                    );
                    self.todo_last_import_summary = Some(msg.clone());
                    self.toast_text = Some((msg, false));
                    self.refresh_todo_local_state();
                }
                Err(e) => {
                    let es = e.to_string();
                    self.toast_text = Some((
                        fmt_bilingual(
                            "导入 Microsoft To Do 本地库失败：{{err}}",
                            "Failed to import Microsoft To Do database: {{err}}",
                            &[("err", es.as_str())],
                        ),
                        true,
                    ));
                }
            },
            Err(e) => {
                let es = e.to_string();
                self.toast_text = Some((
                    fmt_bilingual(
                        "无法打开本地待办存储：{{err}}",
                        "Failed to open local To Do storage: {{err}}",
                        &[("err", es.as_str())],
                    ),
                    true,
                ));
            }
        }
        cx.notify();
    }

    pub(in crate::views) fn browse_and_import_todo_file(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "请从 Tools3000.exe 主程序打开以调用系统文件选择框导入",
                    "Please open from Tools3000.exe to use the system file picker for import",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.todo_importing = true;
        let q = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", "todo.browseImportFile", json!({}), move |val| {
            if let Ok(mut g) = q.lock() {
                g.push(("_todo_import_file".to_string(), val));
            }
            dirty.store(true, Ordering::Release);
        });
        cx.notify();
    }

    // ── 全站进程真实彩色图标轻量异步预取器（去重 + 负缓存 + <=64 项分批） ──

    /// 按需异步拉取一批进程名的真实系统软件图标（命中 LRU 缓存、已查过无图标或正在查询中的进程一律跳过）
    pub(in crate::views) fn request_process_icons_for(
        &mut self,
        raw_names: impl IntoIterator<Item = String>,
        _cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let batches = plan_process_icon_batches(
            raw_names,
            &self.proc_icon_queried,
            &self.proc_icon_inflight,
            |norm| get_cached_process_icon(norm).is_some(),
        );
        for batch in batches {
            for norm in &batch {
                self.proc_icon_inflight.insert(norm.clone());
            }
            let queried_batch = batch.clone();
            let q = self.pending_domain_updates.clone();
            let dirty = self.async_dirty.clone();
            call_rpc(
                "settings",
                "system.getProcessIcons",
                json!({ "processNames": batch }),
                move |resp| {
                    let envelope = json!({
                        "queried": queried_batch,
                        "icons": resp.get("icons").cloned().unwrap_or_else(|| json!({})),
                    });
                    if let Ok(mut g) = q.lock() {
                        g.push(("_proc_icons".to_string(), envelope));
                    }
                    dirty.store(true, Ordering::Release);
                },
            );
        }
    }

    /// 收集当前全站已加载配置与当前页面中涉及的所有进程名，增量批量预取软件图标
    pub(in crate::views) fn prefetch_process_icons_for_current_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let mut names: Vec<String> = Vec::new();

        // 1. 快捷键全局排除 + 单条热键按应用避让
        names.extend(self.global_exclusions.iter().cloned());
        for apps in self.per_hotkey_exclusions.values() {
            names.extend(apps.iter().cloned());
        }

        // 2. 鼠标手势：作用域规则（专属应用 / 免打扰禁用）+ 内置专业 CAD/3D 避让名单
        for rule in &self.gesture_scope_rules {
            if let Some(p) = rule.get("processName").and_then(Value::as_str) {
                names.push(p.to_string());
            }
        }
        if let Some(arr) = self
            .domains
            .get("gesture")
            .and_then(|d| d.get("proRightClickPresetApps"))
            .and_then(Value::as_array)
        {
            for app in arr {
                if let Some(p) = app.get("processName").and_then(Value::as_str) {
                    names.push(p.to_string());
                }
            }
        }

        // 3. 窗口管理：SnapZones 与 AltDrag 排除名单
        if let Some(wm) = self.domains.get("window_manager") {
            collect_known_process_names_from_json_value(
                wm.pointer("/settings/snapZones/excludedApps")
                    .or_else(|| wm.pointer("/snapZones/excludedApps")),
                &mut names,
            );
            collect_known_process_names_from_json_value(
                wm.pointer("/settings/altDrag/excludedApps")
                    .or_else(|| wm.pointer("/altDrag/excludedApps")),
                &mut names,
            );
        }

        // 4. 键盘映射：排除应用 + 分应用配置集
        if let Some(rm) = self.domains.get("keyboard_remapper") {
            collect_known_process_names_from_json_value(rm.get("excludedApps"), &mut names);
            if let Some(profs) = rm.get("appProfiles").and_then(Value::as_array) {
                for p in profs {
                    if let Some(pn) = p.get("processName").and_then(Value::as_str) {
                        names.push(pn.to_string());
                    }
                }
            }
        }

        // 5. 剪贴板隐私排除（同时支持逗号串与数组）
        if let Some(clip) = self.domains.get("clipboard") {
            collect_known_process_names_from_json_value(clip.get("excludedApps"), &mut names);
        }

        // 6. 快捷短语：自定义排除进程 + 内置 11 个敏感进程
        if let Some(te) = self.domains.get("text_expander") {
            collect_known_process_names_from_json_value(te.get("excludedProcesses"), &mut names);
            collect_known_process_names_from_json_value(
                te.get("sensitiveProcesses")
                    .or_else(|| te.get("builtinSensitiveProcesses")),
                &mut names,
            );
        }
        if self.active_page == "text_expander" {
            for proc_n in [
                "keepass.exe",
                "keepassxc.exe",
                "1password.exe",
                "bitwarden.exe",
                "enpass.exe",
                "lastpass.exe",
                "roboform.exe",
                "dashlane.exe",
                "mstsc.exe",
                "credentialuibroker.exe",
                "consent.exe",
            ] {
                names.push(proc_n.to_string());
            }
        }

        // 7. 对话框助手：黑名单 + 应用路径记忆
        names.extend(self.dialog_blacklist.iter().cloned());
        for mem in &self.dialog_app_memories {
            if let Some(p) = mem
                .get("processName")
                .or_else(|| mem.get("appName"))
                .and_then(Value::as_str)
            {
                names.push(p.to_string());
            }
        }

        // 8. 触发角排除应用（若后端返回）
        if let Some(hc) = self.domains.get("hotcorner") {
            collect_known_process_names_from_json_value(
                hc.get("excludedApps").or_else(|| hc.get("excludedProcesses")),
                &mut names,
            );
        }

        // 9. 远控增强：受管远控客户端列表
        if let Some(rem) = self.domains.get("remote") {
            collect_known_process_names_from_json_value(rem.get("targetProcesses"), &mut names);
        }

        // 10. 截图历史来源应用 & 当前运行中窗口列表
        for item in &self.history_items {
            if let Some(app) = item.get("sourceApp").and_then(Value::as_str) {
                names.push(app.to_string());
            }
        }
        for w in &self.open_windows {
            if let Some(p) = w.get("processName").and_then(Value::as_str) {
                names.push(p.to_string());
            }
        }

        self.request_process_icons_for(names, cx);
    }

    // ── 异步 IPC 数据拉取与回包消费 ────────────────────────────────────────
    pub(in crate::views) fn notify_async_dirty(&self) {
        self.async_dirty.store(true, Ordering::Release);
    }

    pub(in crate::views) fn fetch_rpc_into(
        &self,
        domain_key: &'static str,
        rpc_method: &'static str,
        payload: Value,
        _cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.pending_domain_updates.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", rpc_method, payload, move |val| {
            if let Ok(mut g) = q.lock() {
                g.push((domain_key.to_string(), val));
            }
            dirty.store(true, Ordering::Release);
        });
    }

    pub(in crate::views) fn bootstrap_from_ipc(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
        self.fetch_rpc_into("_autostart", "autoStart.get", json!({}), cx);
        self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
        self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
        self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
        self.fetch_rpc_into("_update_state", "app.getUpdateState", json!({}), cx);
        self.fetch_rpc_into("_view_mode", "config.get", json!({ "key": "/settings/viewMode" }), cx);
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        self.fetch_rpc_into("_changelog_state", "app.getChangelogState", json!({}), cx);
        self.fetch_rpc_into(
            pages_system::STAR_PROMPT_UI_KEY,
            "app.getStarPromptState",
            json!({}),
            cx,
        );
        self.fetch_rpc_into("_onboarding_done", "config.get", json!({ "key": "/app/onboardingCompleted" }), cx);
        self.fetch_rpc_into("_stats_layout_pref", "config.get", json!({ "key": "/stats/keyboardLayout" }), cx);
        self.fetch_rpc_into("_stats_palette_pref", "config.get", json!({ "key": "/stats/heatmapPalette" }), cx);
        self.fetch_rpc_into("_features_cfg", "config.get", json!({ "key": "/features" }), cx);
        self.fetch_rpc_into("_policy_locks", "general.getPolicyStatus", json!({}), cx);
        self.fetch_rpc_into(
            settings_modals::FB_HISTORY_DOMAIN_KEY,
            "feedback.getHistory",
            json!({}),
            cx,
        );
    }

    pub(in crate::views) fn fetch_domain_for_page(&self, page: &str, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        match page {
            "general" => {
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                self.fetch_rpc_into("_autostart", "autoStart.get", json!({}), cx);
                self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
                self.fetch_rpc_into("_file_manager", "general.getFileManagerConfig", json!({}), cx);
                self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
                self.fetch_rpc_into("_privacy_ping", "general.getPrivacyPingPreview", json!({}), cx);
                self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
            }
            "backup" => {
                self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
            }
            "plugins" => {
                self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
                self.fetch_rpc_into("_quicklook", "quicklook.getSettings", json!({}), cx);
            }
            "hotkeys" => {
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
            }
            "workflows" => {
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "todo" => {
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "capture" => {
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
                self.fetch_rpc_into("_features_cfg", "config.get", json!({ "key": "/features" }), cx);
                self.fetch_rpc_into("_policy_locks", "general.getPolicyStatus", json!({}), cx);
                self.fetch_rpc_into("_editable_layers_stats", "capture.getEditableLayersStats", json!({}), cx);
                self.fetch_rpc_into("recording", "recording.getSettings", json!({}), cx);
                self.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                self.fetch_rpc_into("_rec_caps", "recording.getCapabilities", json!({}), cx);
                self.fetch_rpc_into("_pin_groups", "capture.pinGroupControl", json!({}), cx);
                self.fetch_rpc_into("_saved_regions", "capture.getRegionHistory", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "history" => {
                self.fetch_rpc_into("_history", "history.getAll", json!({ "includeThumbnails": true }), cx);
            }
            "ocr" => {
                self.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                self.fetch_rpc_into("_features_cfg", "config.get", json!({ "key": "/features" }), cx);
                self.fetch_rpc_into("_policy_locks", "general.getPolicyStatus", json!({}), cx);
                self.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                self.fetch_rpc_into("translate", "translate.getSettings", json!({}), cx);
                self.fetch_rpc_into("_inpaint_status", "capture.getInpaintModelStatus", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "clipboard" => {
                self.fetch_rpc_into("clipboard", "clipboard.getSettings", json!({}), cx);
                self.fetch_rpc_into("_clip_stats", "clipboard.getStats", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "gesture" => {
                self.fetch_rpc_into("gesture", "gesture.getState", json!({}), cx);
                self.fetch_rpc_into("_gesture_profiles", "gesture.getProfiles", json!({}), cx);
                self.fetch_rpc_into("_gesture_scopes", "gesture.getScopeRules", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "hotcorner" => {
                self.fetch_rpc_into("hotcorner", "hotcorner.getSettings", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "text_expander" => {
                self.fetch_rpc_into("text_expander", "textExpander.getSettings", json!({}), cx);
                self.fetch_rpc_into("_te_rules", "textExpander.listRules", json!({}), cx);
            }
            "window_manager" => {
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                self.fetch_rpc_into("_wm_monitors", "windowManager.getMonitors", json!({}), cx);
                self.fetch_rpc_into("_wm_vdesktops", "windowManager.getVirtualDesktops", json!({}), cx);
                self.fetch_rpc_into("_wm_audit", "windowManager.auditBindings", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "keyboard_remapper" => {
                self.fetch_rpc_into("keyboard_remapper", "keyboardRemapper.getSettings", json!({}), cx);
                self.fetch_rpc_into("_mouse_remapper", "mouseRemapper.getSettings", json!({}), cx);
                self.fetch_rpc_into("_mouse_devices", "mouseRemapper.listDevices", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "search" => {
                // 严格遵守 DEMAND_START 铁律：只做只读配置与状态观测，绝不调用 search.warmup
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                self.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                self.fetch_rpc_into("_search_drives", "search.getDrives", json!({}), cx);
                self.fetch_rpc_into("_search_cli", "search.getExternalCliInfo", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "dialog_enhancer" => {
                self.fetch_rpc_into("dialog", "dialog.getConfig", json!({}), cx);
                self.fetch_rpc_into("_dlg_favs", "dialog.getFavorites", json!({}), cx);
                self.fetch_rpc_into("_dlg_mems", "dialog.getAppMemories", json!({}), cx);
                self.fetch_rpc_into("_dlg_black", "dialog.getBlacklist", json!({}), cx);
            }
            "file_locksmith" => {
                self.fetch_rpc_into("file_locksmith", "system.getShellMenuConfig", json!({}), cx);
            }
            "picasa_viewer" => {
                self.fetch_rpc_into("picasa", "picasaViewer.getStatus", json!({}), cx);
            }
            "keycast" => {
                self.fetch_rpc_into("keycast", "keycast.getSettings", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "spotlight" => {
                self.fetch_rpc_into("spotlight", "spotlight.getSettings", json!({}), cx);
                self.fetch_rpc_into("screenAnnotator", "screenAnnotator.getSettings", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "remote_boost" => {
                self.fetch_rpc_into("remote", "remote.getSettings", json!({}), cx);
                self.fetch_rpc_into("_remote_state", "remote.getState", json!({}), cx);
            }
            "stats" => {
                self.fetch_rpc_into("_stats_settings", "stats.getSettings", json!({}), cx);
                self.fetch_rpc_into("_stats_today", "stats.getToday", json!({}), cx);
                let days = match self.stats_range {
                    "year" => 366,
                    "month" | "30d" => 31,
                    _ => 7,
                };
                self.fetch_rpc_into("_stats_history", "stats.getHistory", json!({ "days": days }), cx);
                self.fetch_rpc_into("_stats_total", "stats.getTotal", json!({}), cx);
                self.fetch_rpc_into("_stats_locks", "stats.getKeyboardLockStates", json!({}), cx);
            }
            "performance" => {
                self.fetch_rpc_into("_perf_profile", "perf.getResourceProfile", json!({}), cx);
                self.fetch_rpc_into("_perf_metrics", "perf.getMetrics", json!({}), cx);
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
            }
            "about" => {
                self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
                self.fetch_rpc_into("_update_state", "app.getUpdateState", json!({}), cx);
                self.fetch_rpc_into("_privacy_ping", "general.getPrivacyPingPreview", json!({}), cx);
            }
            _ => {}
        }
    }
}

/// 规范化进程名用于 `system.getProcessIcons` 预取去重与负缓存（过滤通配符/正则与空串）
pub(in crate::views) fn normalize_process_icon_lookup_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return None;
    }
    // 含通配符或正则元字符的规则（如 `^(chrome|msedge)\.exe$` / `*game*`）不是具体进程名
    if trimmed
        .chars()
        .any(|c| matches!(c, '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '|' | '{' | '}'))
    {
        return None;
    }
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    if base.is_empty() || base.len() > 128 {
        return None;
    }
    Some(base.to_ascii_lowercase())
}

/// 从混合 JSON 值（字符串数组或逗号/分号/换行分隔文本）中提取进程名列表
pub(in crate::views) fn collect_known_process_names_from_json_value(
    val: Option<&Value>,
    out: &mut Vec<String>,
) {
    match val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    for part in s.split([',', ';', '，', '；', '\n']) {
                        let t = part.trim();
                        if !t.is_empty() {
                            out.push(t.to_string());
                        }
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            for part in s.split([',', ';', '，', '；', '\n']) {
                let t = part.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
        }
        _ => {}
    }
}

/// 去重、应用负缓存/已缓存/在途过滤并按单批最多 64 项切分进程图标请求批次
pub(in crate::views) fn plan_process_icon_batches(
    raw_names: impl IntoIterator<Item = String>,
    queried: &HashSet<String>,
    inflight: &HashSet<String>,
    mut is_cached: impl FnMut(&str) -> bool,
) -> Vec<Vec<String>> {
    const MAX_BATCH: usize = 64;
    let mut seen: HashSet<String> = HashSet::new();
    let mut pending: Vec<String> = Vec::new();
    for raw in raw_names {
        let Some(norm) = normalize_process_icon_lookup_name(&raw) else {
            continue;
        };
        if !seen.insert(norm.clone()) {
            continue;
        }
        if queried.contains(&norm) || inflight.contains(&norm) || is_cached(&norm) {
            continue;
        }
        pending.push(norm);
    }
    pending.chunks(MAX_BATCH).map(|c| c.to_vec()).collect()
}

/// 解析 C++ stats.getHistory 返回的 JSON Object (`{ "YYYY-MM-DD": DailyStats }`) 为按日期升序数组
pub(in crate::views) fn parse_stats_history_value(v: &Value) -> Vec<Value> {
    if let Some(obj) = v.as_object() {
        let mut entries: Vec<(&String, &Value)> = obj.iter().collect();
        entries.sort_by_key(|(a, _)| *a);
        return entries
            .into_iter()
            .map(|(date_k, day_v)| {
                json!({
                    "date": date_k,
                    "totalKeys": day_v
                        .get("totalKeys")
                        .or_else(|| day_v.get("keyCount"))
                        .or_else(|| day_v.get("totalKeystrokes"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    "leftClicks": day_v.get("leftClicks").and_then(Value::as_u64).unwrap_or(0),
                    "rightClicks": day_v.get("rightClicks").and_then(Value::as_u64).unwrap_or(0),
                    "mouseDistance": day_v.get("mouseDistance").and_then(Value::as_f64).unwrap_or(0.0),
                    "scrolls": day_v.get("scrolls").and_then(Value::as_u64).unwrap_or(0),
                    "keyMap": day_v
                        .get("keyMap")
                        .or_else(|| day_v.get("keyCounts"))
                        .cloned()
                        .unwrap_or_else(|| json!({})),
                })
            })
            .collect();
    }
    if let Some(arr) = v.as_array() {
        return arr.clone();
    }
    Vec::new()
}

