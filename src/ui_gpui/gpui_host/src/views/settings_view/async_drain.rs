// ── settings_view/async_drain.rs — 异步队列排空、IPC 动作回执与设置写入回滚 ──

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

fn extract_rpc_error_raw(val: &Value) -> Option<String> {
    if let Some(s) = val.get("errorMessage").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    if let Some(err) = val.get("error") {
        if let Some(s) = err.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        if let Some(s) = err
            .get("message")
            .or_else(|| err.get("errorMessage"))
            .or_else(|| err.get("code"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    val.get("errorCode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn resolve_action_toast_entry(val: &Value) -> Option<(String, bool)> {
    let explicit_err = val.get("isError").and_then(Value::as_bool).unwrap_or(false)
        || val.get("success").and_then(Value::as_bool) == Some(false)
        || val.get("ok").and_then(Value::as_bool) == Some(false);
    let err_raw = extract_rpc_error_raw(val);
    let is_err = explicit_err || err_raw.is_some();
    let msg = val
        .get("toast")
        .or_else(|| val.get("message"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| err_raw.map(|raw| friendly_backend_error(&raw)))
        .or_else(|| {
            if is_err {
                Some(friendly_backend_error("operation_failed"))
            } else {
                None
            }
        })?;
    Some((msg, is_err))
}

fn extract_shell_dialog_outcome(val: &Value) -> (bool, Option<String>, Option<String>) {
    let cancelled = val
        .get("cancelled")
        .or_else(|| val.get("canceled"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || (val.get("accepted").and_then(Value::as_bool) == Some(false)
            && val.get("error").is_none()
            && val.get("errorCode").is_none()
            && val.get("errorMessage").is_none()
            && val.get("success").and_then(Value::as_bool) != Some(false));
    let path_opt = val
        .as_str()
        .or_else(|| val.get("selectedPath").and_then(Value::as_str))
        .or_else(|| val.get("path").and_then(Value::as_str))
        .or_else(|| val.get("exePath").and_then(Value::as_str))
        .or_else(|| val.get("filePath").and_then(Value::as_str))
        .or_else(|| {
            val.get("selectedPaths")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
        })
        .or_else(|| {
            val.get("paths")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    if cancelled {
        return (true, None, None);
    }
    let failed = val.get("success").and_then(Value::as_bool) == Some(false)
        || val.get("ok").and_then(Value::as_bool) == Some(false);
    let err_opt = extract_rpc_error_raw(val).or_else(|| {
        if failed && path_opt.is_none() {
            Some("operation_failed".to_string())
        } else {
            None
        }
    });
    (false, path_opt, err_opt)
}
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
use super::ipc_sync::parse_stats_history_value;
use super::{pages_media, pages_system, settings_modals};
use super::primitives::*;
use super::state::SettingsAppView;

impl SettingsAppView {
    pub(in crate::views) fn drain_async_queues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updates: Vec<(String, Value)> = self
            .pending_domain_updates
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();

        let mut should_prefetch_proc_icons = false;

        for (k, v) in updates {
            if k != "_proc_icons" {
                should_prefetch_proc_icons = true;
            }
            match k.as_str() {
                "_proc_icons" => {
                    if let Some(arr) = v.get("queried").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(norm) = item.as_str() {
                                self.proc_icon_inflight.remove(norm);
                                self.proc_icon_queried.insert(norm.to_string());
                            }
                        }
                    }
                    if let Some(icons_map) = v.get("icons").and_then(Value::as_object) {
                        for (proc_name, uri_val) in icons_map {
                            if let Some(uri) = uri_val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                cache_process_icon_uri(proc_name, uri);
                            }
                        }
                    }
                }
                "_autostart" => {
                    if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                        let dom = self.domains.entry("general".to_string()).or_insert_with(|| json!({}));
                        write_dotted_value(dom, "autoStart", json!(en));
                    }
                }
                "_view_mode" => {
                    let raw = v
                        .as_str()
                        .or_else(|| v.get("value").and_then(Value::as_str))
                        .unwrap_or("");
                    if !raw.is_empty() {
                        let next_vm = SettingsViewMode::from_str(raw);
                        self.view_mode = next_vm;
                        self.advanced_expanded = matches!(next_vm, SettingsViewMode::Advanced);
                        if self.active_page == "performance"
                            && !matches!(next_vm, SettingsViewMode::Advanced)
                        {
                            self.navigate("general", None, cx);
                        }
                    }
                }
                "_plugins" => {
                    if let Some(arr) = v.as_array() {
                        let mut next_active = HashSet::new();
                        let mut restart_any = false;
                        for item in arr {
                            if let Some(id) = item.get("id").and_then(Value::as_str) {
                                let norm = normalize_plugin_id(id);
                                if item.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
                                    next_active.insert(norm);
                                }
                            }
                            if item.get("restartRequired").and_then(Value::as_bool).unwrap_or(false) {
                                restart_any = true;
                            }
                        }
                        self.active_plugins = next_active;
                        self.plugins_catalog = arr.clone();
                        self.plugins_restart_required = restart_any;
                    }
                }
                "_quicklook" => {
                    if let Some(ad) = v.get("adapters") {
                        self.quicklook_adapters = ad.clone();
                    }
                }
                "_hotkeys" => {
                    if let Some(arr) = v.as_array() {
                        let mut hk_map = serde_json::Map::new();
                        self.hotkey_conflicts.clear();
                        for item in arr {
                            if let Some(name) = item.get("name").and_then(Value::as_str) {
                                let sc = item.get("shortcut").and_then(Value::as_str).unwrap_or("");
                                hk_map.insert(name.to_string(), json!(sc));
                                let registered = item.get("registered").and_then(Value::as_bool);
                                let armed = item.get("armed").and_then(Value::as_bool).unwrap_or(true);
                                let is_conflict = item.get("conflict").and_then(Value::as_bool).unwrap_or(false)
                                    || (registered == Some(false) && armed && !sc.is_empty());
                                if is_conflict {
                                    let ctype = item
                                        .get("conflictType")
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    let occupant = item
                                        .get("suspectedOccupant")
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty());
                                    let with = item
                                        .get("conflictWith")
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_string)
                                        .unwrap_or_else(|| {
                                            if ctype.eq_ignore_ascii_case("internal") {
                                                i18n::t_or_str(
                                                    "",
                                                    "软件内部快捷键冲突",
                                                    "Internal shortcut conflict",
                                                )
                                            } else if let Some(occ) = occupant {
                                                fmt_bilingual(
                                                    "可能被 {{occ}} 占用",
                                                    "Possibly occupied by {{occ}}",
                                                    &[("occ", occ)],
                                                )
                                            } else {
                                                i18n::t_or_str(
                                                    "",
                                                    "其他程序快捷键冲突",
                                                    "Conflicts with another app shortcut",
                                                )
                                            }
                                        });
                                    self.hotkey_conflicts.insert(name.to_string(), with);
                                }
                            }
                        }
                        self.domains.insert("hotkeys".to_string(), Value::Object(hk_map));
                        self.hotkeys_list = arr.clone();
                    }
                }
                "_hotkey_exclusions" => {
                    if let Some(arr) = v
                        .get("globalApps")
                        .or_else(|| v.get("global"))
                        .and_then(Value::as_array)
                    {
                        self.global_exclusions = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect();
                    }
                    if let Some(per_obj) = v
                        .get("perHotkey")
                        .or_else(|| v.get("hotkeys"))
                        .and_then(Value::as_object)
                    {
                        self.per_hotkey_exclusions.clear();
                        for (hk_k, apps_v) in per_obj {
                            if let Some(arr) = apps_v.as_array() {
                                let list: Vec<String> = arr
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect();
                                self.per_hotkey_exclusions.insert(hk_k.clone(), list);
                            }
                        }
                    }
                    if let Some(fs_arr) = v.get("fullscreenExempt").and_then(Value::as_array) {
                        self.ui_values
                            .insert("_hk_fullscreen_exempt".into(), Value::Array(fs_arr.clone()));
                    }
                }
                "_changelog_state" => {
                    self.changelog_state = v.clone();
                    if !self.startup_gate_checked
                        && self.active_modal.is_none()
                        && v.get("shouldShow").and_then(Value::as_bool).unwrap_or(false)
                    {
                        self.startup_gate_checked = true;
                        self.active_modal = Some(ActiveModal::WhatsNew);
                    }
                }
                pages_system::STAR_PROMPT_UI_KEY => {
                    self.ui_values.insert(pages_system::STAR_PROMPT_UI_KEY.into(), v);
                }
                settings_modals::FB_HISTORY_DOMAIN_KEY => {
                    self.ui_flags.remove(settings_modals::FB_HISTORY_REFRESHING_KEY);
                    let has_items = v
                        .get("items")
                        .and_then(Value::as_array)
                        .is_some_and(|a| !a.is_empty());
                    self.domains.insert(k, v);
                    if has_items
                        && !self
                            .ui_flags
                            .get(settings_modals::FB_HISTORY_AUTO_REFRESHED_KEY)
                            .copied()
                            .unwrap_or(false)
                    {
                        self.ui_flags
                            .insert(settings_modals::FB_HISTORY_AUTO_REFRESHED_KEY.into(), true);
                        self.trigger_feedback_history_refresh(false, cx);
                    }
                }
                "_onboarding_done" => {
                    let done = v
                        .get("value")
                        .and_then(Value::as_bool)
                        .or_else(|| v.as_bool())
                        .unwrap_or(true);
                    if !done && !self.startup_gate_checked && self.active_modal.is_none() {
                        self.startup_gate_checked = true;
                        self.open_onboarding_modal(cx);
                    }
                }
                "_stats_layout_pref" => {
                    let lv = v
                        .get("value")
                        .and_then(Value::as_str)
                        .or_else(|| v.as_str())
                        .unwrap_or("");
                    match lv {
                        "104" => self.stats_layout = "104",
                        "87" => self.stats_layout = "87",
                        "60" => self.stats_layout = "60",
                        _ => {}
                    }
                }
                "_stats_palette_pref" => {
                    let pv = v
                        .get("value")
                        .and_then(Value::as_str)
                        .or_else(|| v.as_str())
                        .unwrap_or("");
                    match pv {
                        "theme" => self.stats_heatmap_palette = "theme",
                        "nebula" => self.stats_heatmap_palette = "nebula",
                        "thermal" => self.stats_heatmap_palette = "thermal",
                        _ => {}
                    }
                }
                "_features_cfg" => {
                    let unpacked = v.get("value").cloned().unwrap_or(v);
                    if unpacked.is_object() {
                        self.domains.insert("features".into(), unpacked);
                    }
                }
                "_policy_locks" => {
                    let unpacked = v.get("value").cloned().unwrap_or(v);
                    if unpacked.is_object() || unpacked.is_array() {
                        self.domains.insert("_policy_locks".into(), unpacked);
                    }
                }
                "_custom_lang_packs" => {
                    let arr = v
                        .get("packs")
                        .or_else(|| v.get("items"))
                        .and_then(Value::as_array)
                        .or_else(|| v.as_array());
                    if let Some(list) = arr {
                        self.custom_lang_packs = list.clone();
                    }
                }
                "_wm_monitors" => {
                    self.ui_values.insert("wm_monitors".into(), v);
                }
                "_wm_vdesktops" => {
                    self.ui_values.insert("wm_vdesktops".into(), v);
                }
                "_wm_audit" => {
                    self.ui_values.insert("wm_audit".into(), v);
                }
                "_file_manager" => {
                    self.file_manager_config = v;
                }
                "_backup_settings" => {
                    self.on_backup_settings_received(v, window, cx);
                }
                "_backup_snapshots" => {
                    if v.get("success").and_then(Value::as_bool).unwrap_or(true)
                        && let Some(arr) = v.get("snapshots").and_then(Value::as_array) {
                            self.backup_snapshots = arr.clone();
                        }
                }
                sync_tag @ ("__bak_save_then_run"
                | "__bak_save_then_sync_auto"
                | "__bak_save_then_sync_push"
                | "__bak_save_then_sync_pull"
                | "_backup_sync_status") => {
                    let _ = self.handle_backup_sync_rpc_result(sync_tag, &v, cx);
                }
                "_workflows" => {
                    if let Some(arr) = v.get("items").and_then(Value::as_array) { self.workflows_catalog = arr.clone(); }
                    if let Some(ints) = v.get("detectedInterpreters").and_then(Value::as_array) { self.workflow_script_ui.detected_interpreters = ints.clone(); }
                    if v.get("superPanelBuiltins").is_some() || v.get("hiddenBuiltinIds").is_some() {
                        let (builtins, hidden) = pages_system::parse_superpanel_builtins_state(&v);
                        if !builtins.is_empty() {
                            self.workflow_script_ui.super_panel_builtins = builtins;
                        }
                        self.workflow_script_ui.super_panel_hidden_ids = hidden;
                    }
                }
                "_wf_dry_run" => {
                    self.ui_flags.insert("wf_dry_run_loading".into(), false);
                    self.ui_values.insert("wf_dry_run_result".into(), v);
                }
                "_wf_script_dry_run" => {
                    self.ui_flags.insert("wf_script_dry_run_loading".into(), false);
                    self.ui_values.insert("wf_script_dry_run_result".into(), v);
                }
                "_pin_groups" => {
                    self.pin_group_state = v;
                }
                "_saved_regions" => {
                    let arr = v
                        .get("regions")
                        .or_else(|| v.get("items"))
                        .and_then(Value::as_array)
                        .or_else(|| v.as_array());
                    if let Some(list) = arr {
                        self.saved_regions = list.clone();
                    }
                }
                "_rec_caps" => {
                    self.rec_capabilities = v;
                }
                "_editable_layers_stats" => {
                    self.editable_layers_stats = v;
                }
                "_history" => {
                    if let Some(arr) = v.as_array() {
                        self.history_items = arr.clone();
                    } else if let Some(arr) = v.get("items").and_then(Value::as_array) {
                        self.history_items = arr.clone();
                    }
                }
                "_ocr_status" => {
                    self.ocr_status = v;
                }
                "_inpaint_status" => {
                    self.inpaint_status = v;
                }
                "_clip_stats" => {
                    self.clipboard_stats = v;
                }
                "_gesture_profiles" => {
                    if let Some(arr) = v.as_array() {
                        self.gesture_profiles = arr.clone();
                    }
                }
                "_gesture_scopes" => {
                    let arr = v.as_array().or_else(|| v.get("rules").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.gesture_scope_rules = list.clone();
                    }
                }
                "_te_rules" => {
                    let arr = v.as_array().or_else(|| v.get("rules").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.te_rules = list.clone();
                    }
                }
                "_wm_stats" => {
                    self.wm_running = v.get("running").and_then(Value::as_bool).unwrap_or(false);
                    self.wm_pid = v.get("pid").and_then(Value::as_i64).unwrap_or(0);
                    self.wm_ram_mb = v
                        .get("workingSetBytes")
                        .and_then(Value::as_f64)
                        .map(|b| b / 1_048_576.0)
                        .or_else(|| v.get("workingSetMb").and_then(Value::as_f64))
                        .unwrap_or(0.0);
                }
                "_open_windows" => {
                    let arr = v
                        .as_array()
                        .or_else(|| v.get("windows").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.open_windows = list.clone();
                    }
                }
                "_search_status" => {
                    self.search_service_status = v;
                }
                "_search_drives" => {
                    if let Some(arr) = v.as_array() {
                        self.search_drives = arr.clone();
                    }
                }
                "_search_cli" => {
                    self.search_cli_info = v;
                }
                "_dlg_favs" => {
                    let arr = v.as_array().or_else(|| v.get("favorites").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.dialog_favorites = list.clone();
                    }
                }
                "_dlg_mems" => {
                    let arr = v.as_array().or_else(|| v.get("memories").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.dialog_app_memories = list.clone();
                    }
                }
                "_dlg_black" => {
                    let arr = v.as_array().or_else(|| v.get("blacklist").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.dialog_blacklist = list
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect();
                    }
                }
                "_remote_state" => {
                    self.remote_state = v;
                }
                "_stats_settings" => {
                    if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                        self.stats_enabled = en;
                    }
                    if let Some(rep) = v.get("countKeyRepeat").and_then(Value::as_bool) {
                        self.stats_count_key_repeat = rep;
                    }
                }
                "_stats_today" => {
                    self.stats_today = v;
                }
                "_stats_history" => {
                    self.stats_history = parse_stats_history_value(&v);
                }
                "_stats_total" => {
                    self.stats_total = v;
                }
                "_stats_locks" => {
                    self.stats_lock_states = v;
                }
                "_perf_profile" => {
                    self.perf_profile = v;
                }
                "_perf_metrics" => {
                    self.perf_metrics = v;
                }
                "_system_info" => {
                    self.system_info = v;
                }
                "_update_state" => {
                    self.update_state = v;
                }
                "_privacy_ping" => {
                    self.privacy_ping_preview = v;
                }
                other => {
                    // 常规分域配置同步与派生状态联动
                    if other == "general" {
                        if let Some(el) = v.get("elevated").and_then(Value::as_bool) {
                            self.elevated = el;
                        }
                        let mut appearance_dirty = false;
                        if let Some(th) = v.get("theme").and_then(Value::as_str)
                            && th != self.theme_mode {
                                self.theme_mode = th.to_string();
                                let resolved_dark = match th {
                                    "dark" => true,
                                    "light" => false,
                                    _ => detect_system_dark_mode(),
                                };
                                if resolved_dark != self.dark {
                                    self.dark = resolved_dark;
                                    appearance_dirty = true;
                                }
                            }
                        if let Some(ac) = v.get("accentColor").and_then(Value::as_str) {
                            let canonical = normalize_accent_id(ac);
                            if !ac.is_empty() && canonical != self.accent {
                                self.accent = canonical.to_string();
                                appearance_dirty = true;
                            }
                        }
                        if let Some(mat_str) = v.get("surfaceMaterial").and_then(Value::as_str) {
                            let mat = SurfaceMaterial::from_id(mat_str);
                            if mat != self.surface_material {
                                self.surface_material = mat;
                                set_current_surface_material(mat);
                                appearance_dirty = true;
                            }
                        }
                        if let Some(sc) = v.get("uiScale").and_then(Value::as_str) {
                            let norm = tools3000_design_tokens::ui_scale::normalize_ui_scale_pref(sc);
                            if norm != crate::typography::current_ui_scale_pref() {
                                crate::typography::set_ui_scale_pref(&norm);
                                appearance_dirty = true;
                            }
                        }
                        if appearance_dirty {
                            apply_gpui_theme(self.dark, &self.accent, Some(window), cx);
                        }
                        if let Some(lg) = v.get("language").and_then(Value::as_str) {
                            self.lang = lg.to_string();
                            let resolved = v.get("resolvedLanguage").and_then(Value::as_str);
                            let pack_id = v.get("activeCustomPackId").and_then(Value::as_str);
                            let is_rtl_flag = v.get("isRtl").and_then(Value::as_bool);
                            if crate::i18n::set_locale_state(lg, resolved, is_rtl_flag, pack_id, None) {
                                sync_theme_font_for_current_locale(cx);
                                self.refresh_localized_placeholders(window, cx);
                            }
                        }
                    } else if other == "window_manager" {
                        if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                            self.wm_enabled = en;
                        }
                        if let Some(run) = v.get("running").and_then(Value::as_bool) {
                            self.wm_running = run;
                        }
                        if let Some(aid) = v
                            .pointer("/settings/snapZones/activeLayoutId")
                            .or_else(|| v.pointer("/snapZones/activeLayoutId"))
                            .and_then(Value::as_str)
                            && !aid.is_empty() {
                                self.selected_snap_layout_id = aid.to_string();
                            }
                    } else if other == "keycast" {
                        if let Some(pos) = v.get("position").and_then(Value::as_str)
                            && !pos.is_empty() {
                                self.keycast_position = pos.to_string();
                            }
                    } else if other == "gesture" {
                        self.gesture_state_synced_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                    }
                    self.domains.insert(other.to_string(), v);
                }
            }
        }

        // 处理异步交互动作结果（文件选择框、反馈提交、配置回滚等）
        let actions: Vec<(String, Value)> = self
            .pending_action_results
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();

        for (tag, val) in actions {
            if tag == "_hotkey_reconciled" {
                let ok = val
                    .get("success")
                    .or_else(|| val.get("ok"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                if let Some(err) = extract_rpc_error_raw(&val).filter(|_| !ok || val.get("error").is_some()) {
                    self.toast_text = Some((friendly_backend_error(&err), true));
                } else {
                    let recovered = val.get("recovered").and_then(Value::as_u64).unwrap_or(0);
                    let failed = val.get("failed").and_then(Value::as_u64).unwrap_or(0);
                    if failed > 0 {
                        let rec_s = recovered.to_string();
                        let fail_s = failed.to_string();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "已重新扫描全部全局热键：恢复 {{rec}} 项，{{fail}} 项仍存在占用冲突",
                                "Re-scanned all global hotkeys: {{rec}} recovered, {{fail}} still conflicted",
                                &[("rec", rec_s.as_str()), ("fail", fail_s.as_str())],
                            ),
                            true,
                        ));
                    } else if recovered > 0 {
                        let rec_s = recovered.to_string();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "已重新扫描并恢复 {{rec}} 项全局热键注册",
                                "Re-scanned and recovered {{rec}} global hotkey registrations",
                                &[("rec", rec_s.as_str())],
                            ),
                            false,
                        ));
                    } else {
                        self.toast_text = Some((
                            i18n::tr_zh_str("已重新扫描全部全局热键注册状态"),
                            false,
                        ));
                    }
                    self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                }
            } else if tag == "_todo_import_file" {
                self.todo_importing = false;
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if cancelled {
                    continue;
                }
                if let Some(p) = path_opt {
                    match TodoStore::open(TodoStore::default_data_dir()) {
                        Ok(mut store) => match import_from_file(&mut store, std::path::Path::new(&p)) {
                            Ok(summary) => {
                                let lists_s = summary.lists_imported.to_string();
                                let tasks_s = summary.tasks_imported.to_string();
                                let steps_s = summary.steps_imported.to_string();
                                let skip_s = summary.skipped_duplicates.to_string();
                                let msg = fmt_bilingual(
                                    "文件导入成功：新增 {{lists}} 个清单、{{tasks}} 条任务、{{steps}} 个子步骤（跳过 {{skipped}} 条重复）",
                                    "File imported: {{lists}} lists, {{tasks}} tasks, {{steps}} steps ({{skipped}} duplicates skipped)",
                                    &[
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
                                        "解析导入文件失败：{{err}}",
                                        "Failed to parse import file: {{err}}",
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
                                    "无法打开待办存储：{{err}}",
                                    "Failed to open To Do storage: {{err}}",
                                    &[("err", es.as_str())],
                                ),
                                true,
                            ));
                        }
                    }
                } else if let Some(err) = err_opt {
                    self.toast_text = Some((friendly_backend_error(&err), true));
                }
            } else if matches!(
                tag.as_str(),
                "_backup_export_local"
                    | "_backup_inspect_local"
                    | "_backup_import_local"
                    | "_backup_now_done"
                    | "_backup_sync_done"
            ) {
                self.handle_backup_async_action(&tag, &val, window, cx);
            } else if tag == "_backup_browse_folder" {
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if !cancelled {
                    if let Some(owned) = path_opt {
                        let inp = self.ensure_lazy_input(LazyInputSlot::BackupFolder, window, cx);
                        inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                        self.toast_text = Some((
                            i18n::t_or_str(
                                "",
                                "已选择同步盘备份目录，点击「保存备份配置」即可持久化",
                                "Selected local backup folder. Click 'Save Backup Config' to persist.",
                            ),
                            false,
                        ));
                    } else if let Some(err) = err_opt {
                        self.toast_text = Some((friendly_backend_error(&err), true));
                    }
                }
            } else if tag == "_feedback_submit" {
                self.feedback_submitting = false;
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let is_relay_ok = val
                        .get("mode")
                        .and_then(Value::as_str)
                        .is_some_and(|m| m == "relay_submitted");
                    self.feedback_result = Some(val);
                    if is_relay_ok && is_ipc_connected() {
                        self.fetch_rpc_into(
                            settings_modals::FB_HISTORY_DOMAIN_KEY,
                            "feedback.getHistory",
                            json!({}),
                            cx,
                        );
                    }
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "诊断日志与反馈报告已生成就绪",
                            "Diagnostic logs and feedback report are ready",
                        ),
                        false,
                    ));
                } else {
                    let fallback_err = i18n::t_or_str("", "提交失败", "Submission failed");
                    let err = val
                        .get("errorMessage")
                        .or_else(|| val.get("error"))
                        .and_then(Value::as_str)
                        .unwrap_or(fallback_err.as_str());
                    self.toast_text = Some((friendly_backend_error(err), true));
                }
            } else if tag == "_file_locksmith_browse" {
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if !cancelled {
                    if let Some(p) = path_opt {
                        if let Some(inp) = self.text_inputs.get("fl-manual-path").cloned() {
                            let p_fill = p.clone();
                            inp.update(cx, |s, cx| s.set_value(p_fill, window, cx));
                        }
                        self.invoke_host_action(
                            "system.openFileLocksmith",
                            json!({ "path": p }),
                            i18n::t_or_str(
                                "",
                                "已打开文件占用解锁检测器",
                                "Opened File Locksmith inspector",
                            ),
                            cx,
                        );
                    } else if let Some(err) = err_opt {
                        self.toast_text = Some((friendly_backend_error(&err), true));
                    }
                }
            } else if tag == "_search_browse_excl" {
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if !cancelled {
                    if let Some(owned) = path_opt {
                        let inp = self.ensure_lazy_input(LazyInputSlot::SearchExcl, window, cx);
                        inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                    } else if let Some(err) = err_opt {
                        self.toast_text = Some((friendly_backend_error(&err), true));
                    }
                }
            } else if tag == "_fm_browse_exe" {
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if !cancelled {
                    let explicit_reject = val.get("accepted").and_then(Value::as_bool) == Some(false)
                        || val.get("success").and_then(Value::as_bool) == Some(false);
                    if !explicit_reject && let Some(exe) = path_opt {
                        self.invoke_host_action_and_refresh(
                            "general.updateFileManagerConfig",
                            json!({ "mode": "custom", "customExePath": exe }),
                            fmt_bilingual(
                                "已设为自定义文件管理器：{{path}}",
                                "Set custom file manager: {{path}}",
                                &[("path", exe.as_str())],
                            ),
                            "general",
                            cx,
                        );
                    } else if let Some(err) = err_opt {
                        self.toast_text = Some((friendly_backend_error(&err), true));
                    }
                }
            } else if let Some(setting_id) = tag.strip_prefix("_path_pick:") {
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if !cancelled {
                    if let Some(p) = path_opt
                        && let Some(def) = tools3000_settings_model::find_setting_by_id(setting_id) {
                            if let Some(inp) = self.text_inputs.get(setting_id).cloned() {
                                let pv = p.clone();
                                inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                            }
                            self.commit_setting(def, json!(p), cx);
                        } else if let Some(err) = err_opt {
                            self.toast_text = Some((friendly_backend_error(&err), true));
                        }
                }
            } else if let Some(rest) = tag.strip_prefix("_rollback:") {
                if let Some((dom_name, fp)) = rest.split_once('|') {
                    let dom = self.domains.entry(dom_name.to_string()).or_insert_with(|| json!({}));
                    write_dotted_value(dom, fp, val);
                }
            } else if tag == "ws_capture_save" || tag == "_ws_capture_save" {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    if let Some(mut ws) = val.get("workspace").cloned().filter(Value::is_object) {
                        let unix_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0);
                        if let Some(obj) = ws.as_object_mut() {
                            let has_id = obj
                                .get("id")
                                .and_then(Value::as_str)
                                .map(|s| !s.trim().is_empty())
                                .unwrap_or(false);
                            if !has_id {
                                obj.insert("id".into(), json!(format!("ws-{unix_ms}")));
                            }
                        }
                        let ws_id = ws
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let unnamed_ws = i18n::t_or_str("", "未命名工作区", "Untitled Workspace");
                        let ws_name = ws
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or(unnamed_ws);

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
                        if let Some(inp) = self.try_lazy_input(LazyInputSlot::WorkspaceName).cloned() {
                            inp.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        self.invoke_host_action_and_refresh(
                            "windowManager.updateSettings",
                            json!({ "settings": { "workspaces": { "items": items } } }),
                            fmt_bilingual(
                                "已捕获并保存工作区「{{name}}」",
                                "Captured and saved workspace \"{{name}}\"",
                                &[("name", ws_name.as_str())],
                            ),
                            "window_manager",
                            cx,
                        );
                    } else {
                        self.toast_text = Some((
                            i18n::t_or_str(
                                "",
                                "工作区捕获返回数据不完整，请重试",
                                "Workspace capture returned incomplete data. Please try again.",
                            ),
                            true,
                        ));
                    }
                } else {
                    let fallback_err =
                        i18n::t_or_str("", "捕获当前工作区失败", "Failed to capture current workspace");
                    let err = val
                        .get("error")
                        .or_else(|| val.get("errorCode"))
                        .or_else(|| val.get("errorMessage"))
                        .and_then(Value::as_str)
                        .unwrap_or(fallback_err.as_str());
                    self.toast_text = Some((friendly_backend_error(err), true));
                }
            } else if tag == "te_export" || tag == "_te_export" {
                match serde_json::to_string_pretty(&val) {
                    Ok(pretty_json) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(pretty_json.clone()));
                        let export_dir = tools3000_win32_shell::resolve_tools3000_data_dir()
                            .unwrap_or_else(|| std::env::temp_dir().join("Tools3000"))
                            .join("exports");
                        let export_path = export_dir.join("text_expander_export.json");
                        let write_res = std::fs::create_dir_all(&export_dir)
                            .and_then(|_| std::fs::write(&export_path, pretty_json.as_bytes()));
                        match write_res {
                            Ok(()) => {
                                let path_s = export_path.display().to_string();
                                self.toast_text = Some((
                                    fmt_bilingual(
                                        "已导出短语规则至 {{path}}（并已复制到剪贴板）",
                                        "Exported Text Expander rules to {{path}} (also copied to clipboard)",
                                        &[("path", path_s.as_str())],
                                    ),
                                    false,
                                ));
                            }
                            Err(e) => {
                                let es = e.to_string();
                                self.toast_text = Some((
                                    fmt_bilingual(
                                        "规则 JSON 已复制到剪贴板，但写入文件失败：{{err}}",
                                        "Rules JSON copied to clipboard, but writing file failed: {{err}}",
                                        &[("err", es.as_str())],
                                    ),
                                    true,
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        let es = e.to_string();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "序列化导出规则失败：{{err}}",
                                "Failed to serialize exported rules: {{err}}",
                                &[("err", es.as_str())],
                            ),
                            true,
                        ));
                    }
                }
            } else if tag == "rm_browse_program" || tag == "_rm_browse_program" {
                let (cancelled, path_opt, err_opt) = extract_shell_dialog_outcome(&val);
                if !cancelled {
                    if let Some(owned) = path_opt {
                        if let Some(inp) = self.text_inputs.get("rm-new-prog-path").cloned() {
                            let pv = owned.clone();
                            inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                        } else if let Some(inp) = self.try_lazy_input(LazyInputSlot::RmToVal).cloned() {
                            let pv = owned.clone();
                            inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                        }
                        self.toast_text = Some((
                            fmt_bilingual(
                                "已选定程序：{{path}}",
                                "Selected program: {{path}}",
                                &[("path", owned.as_str())],
                            ),
                            false,
                        ));
                    } else if let Some(err) = err_opt {
                        self.toast_text = Some((friendly_backend_error(&err), true));
                    }
                }
            } else if tag == "open_windows_list" || tag == "_open_windows_list" {
                let arr = val
                    .as_array()
                    .or_else(|| val.get("windows").and_then(Value::as_array));
                if let Some(list) = arr {
                    self.open_windows = list.clone();
                }
            } else if tag == "wf_dry_run" || tag == "_wf_dry_run" {
                self.ui_flags.insert("wf_dry_run_loading".into(), false);
                self.ui_values.insert("wf_dry_run_result".into(), val);
            } else if tag == "wf_script_dry_run" || tag == "_wf_script_dry_run" {
                self.ui_flags.insert("wf_script_dry_run_loading".into(), false);
                self.ui_values.insert("wf_script_dry_run_result".into(), val);
            } else if tag == "_action_toast" || tag == "action_toast" {
                if let Some(entry) = resolve_action_toast_entry(&val)
                    && let Ok(mut g) = self.pending_toasts.lock()
                {
                    g.push(entry);
                }
            } else if let Some(page_to_refresh) = tag.strip_prefix("_refresh_page:") {
                self.fetch_domain_for_page(page_to_refresh, cx);
            }
        }

        if let Ok(mut toasts) = self.pending_toasts.lock()
            && let Some(last) = toasts.drain(..).next_back() {
                self.toast_text = Some(last);
            }

        if should_prefetch_proc_icons {
            self.prefetch_process_icons_for_current_state(cx);
        }
    }

    pub(in crate::views) fn hydrate_backup_form(&mut self, s: &Value, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(en) = s.get("enabled").and_then(Value::as_bool) {
            self.backup_enabled = en;
        }
        if let Some(p) = s.get("provider").and_then(Value::as_str)
            && matches!(p, "folder" | "webdav" | "s3") {
                self.backup_provider = p.to_string();
            }
        if let Some(ae) = s.get("autoBackupOnExit").and_then(Value::as_bool) {
            self.backup_auto_on_exit = ae;
        }
        if let Some(enc) = s.get("encryptionEnabled").and_then(Value::as_bool) {
            self.backup_encrypt = enc;
        }
        if let Some(kc) = s.get("keepCount").and_then(Value::as_i64) {
            self.backup_keep_count = kc.clamp(1, 100) as i32;
        }
        if let Some(ps) = s.get("s3ForcePathStyle").and_then(Value::as_bool) {
            self.backup_s3_path_style = ps;
        }
        self.hydrate_backup_scope(s);
        if let Some(last) = s
            .get("lastBackupAtIso")
            .or_else(|| s.get("lastBackupTime"))
            .and_then(Value::as_str)
            && !last.is_empty() {
                self.backup_last_status = Some(fmt_bilingual(
                    "上次成功备份：{{time}}",
                    "Last successful backup: {{time}}",
                    &[("time", last)],
                ));
            }
        if !self.backup_hydrated
            && self.hydrate_backup_inputs_from_settings(s, false, window, cx)
        {
            self.backup_hydrated = true;
        }
    }

    /// 执行后端交互动作并统一经 friendly_backend_error 转换提示（接收拥有权 String，零 Box::leak）
    pub(in crate::views) fn invoke_host_action(
        &mut self,
        rpc_method: impl Into<String>,
        payload: Value,
        success_msg: String,
        cx: &mut Context<Self>,
    ) {
        let rpc_method = rpc_method.into();
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作",
                    "Standalone preview mode. Open via Tools3000.exe to run live host actions.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let q = self.pending_toasts.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", &rpc_method, payload, move |val| {
            let cancelled = val
                .get("cancelled")
                .or_else(|| val.get("canceled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if cancelled {
                dirty.store(true, Ordering::Release);
                return;
            }
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_opt = extract_rpc_error_raw(&val);
            let msg = if !ok || err_opt.is_some() {
                (
                    friendly_backend_error(err_opt.as_deref().unwrap_or("operation_failed")),
                    true,
                )
            } else {
                (success_msg, false)
            };
            if let Ok(mut g) = q.lock() {
                g.push(msg);
            }
            dirty.store(true, Ordering::Release);
        });
    }

    /// 执行后端交互动作并在完成后自动刷新指定页面的真实域数据（零 Box::leak）
    pub(in crate::views) fn invoke_host_action_and_refresh(
        &mut self,
        rpc_method: impl Into<String>,
        payload: Value,
        success_msg: impl Into<String>,
        refresh_page: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let rpc_method = rpc_method.into();
        let success_msg = success_msg.into();
        let refresh_page = refresh_page.into();
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作",
                    "Standalone preview mode. Open via Tools3000.exe to run live host actions.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let q_toast = self.pending_toasts.clone();
        let q_act = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", &rpc_method, payload, move |val| {
            let cancelled = val
                .get("cancelled")
                .or_else(|| val.get("canceled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if cancelled {
                dirty.store(true, Ordering::Release);
                return;
            }
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_opt = extract_rpc_error_raw(&val);
            let msg = if !ok || err_opt.is_some() {
                (
                    friendly_backend_error(err_opt.as_deref().unwrap_or("operation_failed")),
                    true,
                )
            } else {
                (success_msg, false)
            };
            if let Ok(mut g) = q_toast.lock() {
                g.push(msg);
            }
            if let Ok(mut g) = q_act.lock() {
                g.push((format!("_refresh_page:{refresh_page}"), val));
            }
            dirty.store(true, Ordering::Release);
        });
    }

    /// 通用设置项真实提交（乐观更新 + build_domain_update_rpc_with_context + 失败自动回滚）
    pub(in crate::views) fn commit_setting(
        &mut self,
        def: &'static SettingDef,
        val: Value,
        cx: &mut Context<Self>,
    ) {
        if self.is_def_policy_locked(def) {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "该项已受企业管理员策略强制锁定，无法修改",
                    "This setting is locked by enterprise policy and cannot be modified",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let prev_val = resolve_domain_value(&self.domains, def);
        let normalized = normalize_setting_value(def, val.clone());
        // 会话级原地保活：用户在当前页修改或重置该项后，停留本页期间原地保留绝不从鼠标下蒸发
        self.sticky.pin(def.id);

        // 构造上下文感知 RPC（先基于写前域上下文生成，保证 file_locksmith 双字段无损合并）
        let rpc_pair = build_domain_update_rpc_with_context(&self.domains, def, normalized.clone());

        let dom = self
            .domains
            .entry(def.domain.to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, def.field_path, normalized.clone());
        pages_media::sync_clipboard_optimistic_fields(dom, def, &normalized);

        // 全局「相邻分区窗口间距」变更时乐观同步各布局的 gap，
        // 让同页的显示器实时预览与布局缩略图无需等待后端刷新即可立即呈现新像素间距
        if def.id == "wm-snap-gap"
            && let Some(gap_px) = normalized
                .as_i64()
                .or_else(|| normalized.as_f64().map(|v| v.round() as i64))
            {
                let gap_px = gap_px.clamp(0, 48);
                if let Some(layouts) = dom
                    .pointer_mut("/settings/snapZones/layouts")
                    .and_then(Value::as_array_mut)
                {
                    for layout in layouts {
                        if let Some(obj) = layout.as_object_mut() {
                            let show_spacing = obj
                                .get("showSpacing")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            if show_spacing {
                                obj.insert("gap".into(), json!(gap_px));
                            }
                        }
                    }
                }
            }

        // 实时同步语言、RTL 方向与字族栈（动态输入框由渲染期幂等占位符同步自动更新，保留用户草稿）
        if def.id == "gen-language"
            && let Some(lg) = normalized.as_str() {
                self.lang = lg.to_string();
                let is_custom = lg.trim().starts_with("custom:");
                let clear_ov = if is_custom { None } else { Some(HashMap::new()) };
                i18n::set_locale_state(lg, None, None, None, clear_ov);
                sync_theme_font_for_current_locale(cx);
            }
        // 实时同步全局界面缩放倍率并刷新全部窗口
        if def.id == "gen-ui-scale"
            && let Some(sc) = normalized.as_str() {
                crate::theme_bridge::apply_appearance_ui_scale_update(sc, None, cx);
            }

        // 模块总开关同步触发 plugins.setEnabled，确保 DLL 加载/卸载、内存修剪与模块页 100% 联动
        if let (Some(pid), Some(en)) = (plugin_id_for_master_toggle(def.id), normalized.as_bool()) {
            let norm_pid = normalize_plugin_id(pid);
            if en {
                self.active_plugins.insert(norm_pid);
            } else {
                self.active_plugins.remove(&norm_pid);
            }
            if is_ipc_connected() {
                call_rpc_fire_and_forget(
                    "settings",
                    "plugins.setEnabled",
                    json!({ "id": pid, "enabled": en }),
                );
            }
        }

        // 管理员权限开关同步拉起真实提权 / 降权重启，并在用户取消 UAC 弹窗或提权失败时自动回滚开关状态
        if def.id == "gen-admin" && is_ipc_connected()
            && let Some(want_admin) = normalized.as_bool() {
                let target_rpc = if want_admin && !self.elevated {
                    Some("app.restartElevated")
                } else if !want_admin && self.elevated {
                    Some("app.restartDemoted")
                } else {
                    None
                };
                if let Some(elev_rpc) = target_rpc {
                    let q_toast = self.pending_toasts.clone();
                    let q_act = self.pending_action_results.clone();
                    let dirty = self.async_dirty.clone();
                    let rollback_val = prev_val.clone();
                    call_rpc("settings", elev_rpc, json!({}), move |resp| {
                        let cancelled = resp
                            .get("cancelled")
                            .or_else(|| resp.get("canceled"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let ok = resp
                            .get("success")
                            .or_else(|| resp.get("ok"))
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        if cancelled || !ok {
                            call_rpc_fire_and_forget(
                                "settings",
                                "general.updateSettings",
                                json!({ "runAsAdmin": rollback_val }),
                            );
                            if let Ok(mut g) = q_act.lock() {
                                g.push(("_rollback:general|runAsAdmin".into(), rollback_val));
                            }
                            if let Ok(mut g) = q_toast.lock() {
                                g.push((
                                    if cancelled {
                                        i18n::t_or_str(
                                            "",
                                            "已取消管理员权限切换，已自动恢复原状态",
                                            "Cancelled administrator privilege switch; previous state restored",
                                        )
                                    } else {
                                        i18n::t_or_str(
                                            "",
                                            "权限切换未完成，已自动恢复原状态",
                                            "Privilege switch did not complete; previous state restored",
                                        )
                                    },
                                    true,
                                ));
                            }
                            dirty.store(true, Ordering::Release);
                        }
                    });
                }
            }

        // 切换聚光灯光环动效时即刻触发真实桌面预览
        if def.id == "spot-anim-style" && is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "spotlight.trigger", json!({}));
        }

        let localized_label = i18n::t_or_str(def.label_key, def.fallback_zh, def.fallback_en);
        if is_ipc_connected() {
            if let Some((method, payload)) = rpc_pair {
                let q_toast = self.pending_toasts.clone();
                let q_act = self.pending_action_results.clone();
                let dirty = self.async_dirty.clone();
                let dom_name = def.domain.to_string();
                let field_path = def.field_path.to_string();
                let saved_toast = fmt_bilingual(
                    "已保存：{{label}}",
                    "Saved: {{label}}",
                    &[("label", localized_label.as_str())],
                );
                let is_hotkey = def.kind == ControlKind::HotkeyRow;
                let page_id = def.page_id;
                call_rpc("settings", &method, payload, move |resp| {
                    let ok = resp
                        .get("success")
                        .or_else(|| resp.get("ok"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let err_raw = resp
                        .get("error")
                        .or_else(|| resp.get("errorCode"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !ok || !err_raw.is_empty() {
                        if let Ok(mut g) = q_act.lock() {
                            g.push((format!("_rollback:{dom_name}|{field_path}"), prev_val));
                        }
                        if let Ok(mut g) = q_toast.lock() {
                            g.push((friendly_backend_error(err_raw), true));
                        }
                    } else {
                        if let Ok(mut g) = q_toast.lock() {
                            g.push((saved_toast, false));
                        }
                        if is_hotkey
                            && let Ok(mut g) = q_act.lock() {
                                g.push((format!("_refresh_page:{page_id}"), json!({})));
                            }
                    }
                    dirty.store(true, Ordering::Release);
                });
            }
        } else {
            self.toast_text = Some((
                fmt_bilingual(
                    "已预览变更：{{label}}（从主程序启动即可持久化）",
                    "Previewed change: {{label}} (launch via main app to persist)",
                    &[("label", localized_label.as_str())],
                ),
                false,
            ));
        }
        cx.notify();
    }

    pub(in crate::views) fn set_plugin_enabled(
        &mut self,
        plugin_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let norm = normalize_plugin_id(plugin_id);
        if enabled {
            self.active_plugins.insert(norm.clone());
        } else {
            self.active_plugins.remove(&norm);
        }
        // 更新缓存列表中的即时开关态
        for item in &mut self.plugins_catalog {
            if item
                .get("id")
                .and_then(Value::as_str)
                .map(normalize_plugin_id)
                .as_deref()
                == Some(norm.as_str())
                && let Some(obj) = item.as_object_mut() {
                    obj.insert("enabled".into(), json!(enabled));
                    obj.insert("active".into(), json!(enabled));
                }
        }
        let mod_title = find_page_by_id(&norm)
            .map(|p| i18n::t_or_str(p.label_key, p.fallback_zh, p.fallback_en))
            .unwrap_or_else(|| plugin_id.to_string());
        self.invoke_host_action_and_refresh(
            "plugins.setEnabled",
            json!({ "id": plugin_id, "enabled": enabled }),
            if enabled {
                fmt_bilingual(
                    "已启用模块：{{name}}",
                    "Enabled module: {{name}}",
                    &[("name", mod_title.as_str())],
                )
            } else {
                fmt_bilingual(
                    "已停用模块：{{name}}（侧边栏入口已自动收起）",
                    "Disabled module: {{name}} (hidden from sidebar)",
                    &[("name", mod_title.as_str())],
                )
            },
            "plugins",
            cx,
        );
        cx.notify();
    }

    // ── 工业级快捷键真实录制状态机（WH_KEYBOARD_LL nativeCapture + 双击修饰键 + 内联录键） ──
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_toast_resolver_handles_success_error_and_rpc_error_fallback() {
        let ok_res = resolve_action_toast_entry(&json!({
            "toast": "已保存并预览聚光高亮",
            "isError": false
        }))
        .expect("success toast should resolve");
        assert_eq!(ok_res.0, "已保存并预览聚光高亮");
        assert!(!ok_res.1);

        let err_res = resolve_action_toast_entry(&json!({
            "toast": "执行失败",
            "isError": true
        }))
        .expect("error toast should resolve");
        assert_eq!(err_res.0, "执行失败");
        assert!(err_res.1);

        let fallback_res = resolve_action_toast_entry(&json!({
            "success": false,
            "error": { "code": "E_POLICY_LOCKED", "message": "policy locked by admin" }
        }))
        .expect("structured error fallback should resolve");
        assert!(!fallback_res.0.is_empty());
        assert!(fallback_res.1);

        assert!(resolve_action_toast_entry(&json!({})).is_none());
    }
}
