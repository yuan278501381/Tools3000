// ─────────────────────────────────────────────────────────────────────────────
// settings_view/async_drain.rs — 零轮询异步回包队列消费与云备份表单水合
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;

use gpui_kit::{ClipboardItem, Context, Window};
use serde_json::{json, Value};
use tools3000_settings_model::{normalize_plugin_id, write_dotted_value, SettingsViewMode};
use tools3000_todo_engine::{import_from_file, TodoStore};

use crate::host_router::is_ipc_connected;
use crate::i18n;
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    apply_gpui_theme, detect_system_dark_mode, normalize_accent_id, set_current_surface_material,
    sync_theme_font_for_current_locale, SurfaceMaterial,
};
use crate::ui_primitives::cache_process_icon_uri;

use super::pages_system;
use super::primitives::{fmt_bilingual, parse_stats_history_value};
use super::settings_modals;
use super::state::{ActiveModal, LazyInputSlot};
use super::SettingsAppView;

impl SettingsAppView {
    pub(super) fn drain_async_queues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                                self.proc_icons.proc_icon_inflight.remove(norm);
                                self.proc_icons.proc_icon_queried.insert(norm.to_string());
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
                        self.hotkey_ui.hotkey_conflicts.clear();
                        for item in arr {
                            if let Some(name) = item.get("name").and_then(Value::as_str) {
                                let sc = item.get("shortcut").and_then(Value::as_str).unwrap_or("");
                                hk_map.insert(name.to_string(), json!(sc));
                                if item.get("conflict").and_then(Value::as_bool).unwrap_or(false) {
                                    let with = item
                                        .get("conflictWith")
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                        .unwrap_or_else(|| {
                                            i18n::t_or_str(
                                                "",
                                                "其他程序快捷键冲突",
                                                "Conflicts with another app shortcut",
                                            )
                                        });
                                    self.hotkey_ui.hotkey_conflicts.insert(name.to_string(), with);
                                }
                            }
                        }
                        self.domains.insert("hotkeys".to_string(), Value::Object(hk_map));
                        self.hotkey_ui.hotkeys_list = arr.clone();
                    }
                }
                "_hotkey_exclusions" => {
                    if let Some(arr) = v
                        .get("globalApps")
                        .or_else(|| v.get("global"))
                        .and_then(Value::as_array)
                    {
                        self.hotkey_ui.global_exclusions = arr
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
                        self.hotkey_ui.per_hotkey_exclusions.clear();
                        for (hk_k, apps_v) in per_obj {
                            if let Some(arr) = apps_v.as_array() {
                                let list: Vec<String> = arr
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect();
                                self.hotkey_ui.per_hotkey_exclusions.insert(hk_k.clone(), list);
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
                        && self.modal_feedback.active_modal.is_none()
                        && v.get("shouldShow").and_then(Value::as_bool).unwrap_or(false)
                    {
                        self.startup_gate_checked = true;
                        self.modal_feedback.active_modal = Some(ActiveModal::WhatsNew);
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
                    if !done && !self.startup_gate_checked && self.modal_feedback.active_modal.is_none() {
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
                        "104" => self.stats_perf.stats_layout = "104",
                        "87" => self.stats_perf.stats_layout = "87",
                        "60" => self.stats_perf.stats_layout = "60",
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
                        "theme" => self.stats_perf.stats_heatmap_palette = "theme",
                        "nebula" => self.stats_perf.stats_heatmap_palette = "nebula",
                        "thermal" => self.stats_perf.stats_heatmap_palette = "thermal",
                        _ => {}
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
                    if v.get("success").and_then(Value::as_bool).unwrap_or(true) {
                        if let Some(arr) = v.get("snapshots").and_then(Value::as_array) {
                            self.backup_page.backup_snapshots = arr.clone();
                        }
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
                    self.media_todo.pin_group_state = v;
                }
                "_saved_regions" => {
                    let arr = v
                        .get("regions")
                        .or_else(|| v.get("items"))
                        .and_then(Value::as_array)
                        .or_else(|| v.as_array());
                    if let Some(list) = arr {
                        self.media_todo.saved_regions = list.clone();
                    }
                }
                "_rec_caps" => {
                    self.media_todo.rec_capabilities = v;
                }
                "_editable_layers_stats" => {
                    self.media_todo.editable_layers_stats = v;
                }
                "_history" => {
                    if let Some(arr) = v.as_array() {
                        self.media_todo.history_items = arr.clone();
                    } else if let Some(arr) = v.get("items").and_then(Value::as_array) {
                        self.media_todo.history_items = arr.clone();
                    }
                }
                "_ocr_status" => {
                    self.media_todo.ocr_status = v;
                }
                "_inpaint_status" => {
                    self.media_todo.inpaint_status = v;
                }
                "_clip_stats" => {
                    self.media_todo.clipboard_stats = v;
                }
                "_gesture_profiles" => {
                    if let Some(arr) = v.as_array() {
                        self.control_pages.gesture_profiles = arr.clone();
                    }
                }
                "_gesture_scopes" => {
                    let arr = v.as_array().or_else(|| v.get("rules").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.control_pages.gesture_scope_rules = list.clone();
                    }
                }
                "_te_rules" => {
                    let arr = v.as_array().or_else(|| v.get("rules").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.media_todo.te_rules = list.clone();
                    }
                }
                "_wm_stats" => {
                    self.control_pages.wm_running = v.get("running").and_then(Value::as_bool).unwrap_or(false);
                    self.control_pages.wm_pid = v.get("pid").and_then(Value::as_i64).unwrap_or(0);
                    self.control_pages.wm_ram_mb = v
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
                    self.control_pages.search_service_status = v;
                }
                "_search_drives" => {
                    if let Some(arr) = v.as_array() {
                        self.control_pages.search_drives = arr.clone();
                    }
                }
                "_search_cli" => {
                    self.control_pages.search_cli_info = v;
                }
                "_dlg_favs" => {
                    let arr = v.as_array().or_else(|| v.get("favorites").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.control_pages.dialog_favorites = list.clone();
                    }
                }
                "_dlg_mems" => {
                    let arr = v.as_array().or_else(|| v.get("memories").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.control_pages.dialog_app_memories = list.clone();
                    }
                }
                "_dlg_black" => {
                    let arr = v.as_array().or_else(|| v.get("blacklist").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.control_pages.dialog_blacklist = list
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect();
                    }
                }
                "_remote_state" => {
                    self.control_pages.remote_state = v;
                }
                "_stats_settings" => {
                    if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                        self.stats_perf.stats_enabled = en;
                    }
                    if let Some(rep) = v.get("countKeyRepeat").and_then(Value::as_bool) {
                        self.stats_perf.stats_count_key_repeat = rep;
                    }
                }
                "_stats_today" => {
                    self.stats_perf.stats_today = v;
                }
                "_stats_history" => {
                    self.stats_perf.stats_history = parse_stats_history_value(&v);
                }
                "_stats_total" => {
                    self.stats_perf.stats_total = v;
                }
                "_stats_locks" => {
                    self.stats_perf.stats_lock_states = v;
                }
                "_perf_profile" => {
                    self.stats_perf.perf_profile = v;
                }
                "_perf_metrics" => {
                    self.stats_perf.perf_metrics = v;
                }
                "_system_info" => {
                    self.stats_perf.system_info = v;
                }
                "_update_state" => {
                    self.stats_perf.update_state = v;
                }
                "_privacy_ping" => {
                    self.stats_perf.privacy_ping_preview = v;
                }
                other => {
                    // 常规分域配置同步与派生状态联动
                    if other == "general" {
                        if let Some(el) = v.get("elevated").and_then(Value::as_bool) {
                            self.elevated = el;
                        }
                        let mut appearance_dirty = false;
                        if let Some(th) = v.get("theme").and_then(Value::as_str) {
                            if th != self.theme_mode {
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
                            self.control_pages.wm_enabled = en;
                        }
                        if let Some(run) = v.get("running").and_then(Value::as_bool) {
                            self.control_pages.wm_running = run;
                        }
                        if let Some(aid) = v
                            .pointer("/settings/snapZones/activeLayoutId")
                            .or_else(|| v.pointer("/snapZones/activeLayoutId"))
                            .and_then(Value::as_str)
                        {
                            if !aid.is_empty() {
                                self.control_pages.selected_snap_layout_id = aid.to_string();
                            }
                        }
                    } else if other == "keycast" {
                        if let Some(pos) = v.get("position").and_then(Value::as_str) {
                            if !pos.is_empty() {
                                self.control_pages.keycast_position = pos.to_string();
                            }
                        }
                    } else if other == "gesture" {
                        self.control_pages.gesture_state_synced_ms = std::time::SystemTime::now()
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
            if tag == "_todo_import_file" {
                self.media_todo.todo_importing = false;
                let path_opt = val
                    .get("path")
                    .and_then(Value::as_str)
                    .or_else(|| val.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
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
                                self.media_todo.todo_last_import_summary = Some(msg.clone());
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
                if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let owned = p.to_string();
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
                }
            } else if tag == "_feedback_submit" {
                self.modal_feedback.feedback_submitting = false;
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let is_relay_ok = val
                        .get("mode")
                        .and_then(Value::as_str)
                        .is_some_and(|m| m == "relay_submitted");
                    self.modal_feedback.feedback_result = Some(val);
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
                let path_opt = val
                    .get("path")
                    .and_then(Value::as_str)
                    .or_else(|| val.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = path_opt {
                    if let Some(inp) = self.inputs.text_inputs.get("fl-manual-path").cloned() {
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
                } else if !val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(err) = val.get("error").and_then(Value::as_str) {
                        self.toast_text = Some((friendly_backend_error(err), true));
                    }
                }
            } else if tag == "_search_browse_excl" {
                if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let owned = p.to_string();
                    let inp = self.ensure_lazy_input(LazyInputSlot::SearchExcl, window, cx);
                    inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                }
            } else if tag == "_fm_browse_exe" {
                if val.get("accepted").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(exe) = val.get("exePath").and_then(Value::as_str) {
                        self.invoke_host_action_and_refresh(
                            "general.updateFileManagerConfig",
                            json!({ "mode": "custom", "customExePath": exe }),
                            fmt_bilingual(
                                "已设为自定义文件管理器：{{path}}",
                                "Set custom file manager: {{path}}",
                                &[("path", exe)],
                            ),
                            "general",
                            cx,
                        );
                    }
                }
            } else if let Some(setting_id) = tag.strip_prefix("_path_pick:") {
                let path_opt = val
                    .as_str()
                    .or_else(|| val.get("path").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = path_opt {
                    if let Some(def) = tools3000_settings_model::find_setting_by_id(setting_id) {
                        if let Some(inp) = self.inputs.text_inputs.get(setting_id).cloned() {
                            let pv = p.clone();
                            inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                        }
                        self.commit_setting(def, json!(p), cx);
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
                let cancelled = val
                    .get("cancelled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !cancelled {
                    if let Some(p) = val
                        .get("path")
                        .and_then(Value::as_str)
                        .or_else(|| val.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let owned = p.to_string();
                        if let Some(inp) = self.inputs.text_inputs.get("rm-new-prog-path").cloned() {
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
            } else if let Some(page_to_refresh) = tag.strip_prefix("_refresh_page:") {
                self.fetch_domain_for_page(page_to_refresh, cx);
            }
        }

        if let Ok(mut toasts) = self.pending_toasts.lock() {
            if let Some(last) = toasts.drain(..).last() {
                self.toast_text = Some(last);
            }
        }

        if should_prefetch_proc_icons {
            self.prefetch_process_icons_for_current_state(cx);
        }
    }

    pub(super) fn hydrate_backup_form(&mut self, s: &Value, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(en) = s.get("enabled").and_then(Value::as_bool) {
            self.backup_page.backup_enabled = en;
        }
        if let Some(p) = s.get("provider").and_then(Value::as_str) {
            if matches!(p, "folder" | "webdav" | "s3") {
                self.backup_page.backup_provider = p.to_string();
            }
        }
        if let Some(ae) = s.get("autoBackupOnExit").and_then(Value::as_bool) {
            self.backup_page.backup_auto_on_exit = ae;
        }
        if let Some(enc) = s.get("encryptionEnabled").and_then(Value::as_bool) {
            self.backup_page.backup_encrypt = enc;
        }
        if let Some(kc) = s.get("keepCount").and_then(Value::as_i64) {
            self.backup_page.backup_keep_count = kc.clamp(1, 100) as i32;
        }
        if let Some(ps) = s.get("s3ForcePathStyle").and_then(Value::as_bool) {
            self.backup_page.backup_s3_path_style = ps;
        }
        self.hydrate_backup_scope(s);
        if let Some(last) = s
            .get("lastBackupAtIso")
            .or_else(|| s.get("lastBackupTime"))
            .and_then(Value::as_str)
        {
            if !last.is_empty() {
                self.backup_page.backup_last_status = Some(fmt_bilingual(
                    "上次成功备份：{{time}}",
                    "Last successful backup: {{time}}",
                    &[("time", last)],
                ));
            }
        }
        if !self.backup_page.backup_hydrated
            && self.hydrate_backup_inputs_from_settings(s, false, window, cx)
        {
            self.backup_page.backup_hydrated = true;
        }
    }
}

