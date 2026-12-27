// ─────────────────────────────────────────────────────────────────────────────
// settings_view/ipc_sync.rs — 宿主机事件响应、按页域拉取、配置写回与进程图标预取
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use gpui_kit::Context;
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    build_domain_update_rpc_with_context, find_page_by_id, is_setting_locked,
    normalize_plugin_id, normalize_setting_value, plugin_id_for_master_toggle,
    resolve_domain_value, write_dotted_value, ControlKind, SettingDef,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_microsoft_todo_sqlite, today_iso_date, TodoStore,
};

use crate::host_router::is_ipc_connected;
use crate::i18n;
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::sync_theme_font_for_current_locale;
use crate::ui_primitives::{cache_process_icon_uri, get_cached_process_icon};

use super::pages_media;
use super::pages_system;
use super::primitives::{
    collect_known_process_names_from_json_value, fmt_bilingual, plan_process_icon_batches,
};
use super::settings_domain_sync::parse_invalidated_domains_payload;
use super::settings_hotkey::is_valid_recorded_hotkey_combo;
use super::settings_modals;
use super::state::ActiveModal;
use super::SettingsAppView;

impl SettingsAppView {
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
                    if let Some(cur) = self.stats_perf.update_state.as_object_mut() {
                        for (k, v) in obj {
                            cur.insert(k.clone(), v.clone());
                        }
                    } else {
                        self.stats_perf.update_state = payload;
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
                    if let Some(hk_name) = self.hotkey_ui.recording_hotkey.clone() {
                        self.apply_hotkey_binding(&hk_name, &combo, cx);
                    } else if let Some(target) = self.hotkey_ui.inline_hotkey_target.clone() {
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
                self.control_pages.gesture_editor_open = true;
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
                    .or_else(|| match &self.modal_feedback.active_modal {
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
            "keycast:configChanged" => {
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
        self.fetch_domain_for_page(&cur_page, cx);
        let searching = !self.search_query.trim().is_empty();
        self.ensure_domains_hydrated_for_global_query(searching, self.modified_only, cx);
    }

    // ── 本地 TodoStore 实时状态刷新与快速录入 ──────────────────────────────
    pub(super) fn refresh_todo_local_state(&mut self) {
        if let Ok(mut store) = TodoStore::open(TodoStore::default_data_dir()) {
            store.refresh_my_day_for_today(&today_iso_date());
            let c = store.smart_counts();
            self.media_todo.todo_counts = (c.my_day, c.important, c.planned, c.completed);
        }
        self.media_todo.todo_detected_ms_dbs = detect_microsoft_todo_local_dbs();
    }

    pub(super) fn import_ms_todo_local_db(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(db) = self.media_todo.todo_detected_ms_dbs.get(idx).cloned() else {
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
                    self.media_todo.todo_last_import_summary = Some(msg.clone());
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

    pub(super) fn browse_and_import_todo_file(&mut self, cx: &mut Context<Self>) {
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
        self.media_todo.todo_importing = true;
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
    pub(super) fn request_process_icons_for(
        &mut self,
        raw_names: impl IntoIterator<Item = String>,
        _cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let batches = plan_process_icon_batches(
            raw_names,
            &self.proc_icons.proc_icon_queried,
            &self.proc_icons.proc_icon_inflight,
            |norm| get_cached_process_icon(norm).is_some(),
        );
        for batch in batches {
            for norm in &batch {
                self.proc_icons.proc_icon_inflight.insert(norm.clone());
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
    pub(super) fn prefetch_process_icons_for_current_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let mut names: Vec<String> = Vec::new();

        // 1. 快捷键全局排除 + 单条热键按应用避让
        names.extend(self.hotkey_ui.global_exclusions.iter().cloned());
        for apps in self.hotkey_ui.per_hotkey_exclusions.values() {
            names.extend(apps.iter().cloned());
        }

        // 2. 鼠标手势：作用域规则（专属应用 / 免打扰禁用）+ 内置专业 CAD/3D 避让名单
        for rule in &self.control_pages.gesture_scope_rules {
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
        names.extend(self.control_pages.dialog_blacklist.iter().cloned());
        for mem in &self.control_pages.dialog_app_memories {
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
        for item in &self.media_todo.history_items {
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
    pub(super) fn notify_async_dirty(&self) {
        self.async_dirty.store(true, Ordering::Release);
    }

    pub(super) fn fetch_rpc_into(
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

    pub(super) fn bootstrap_from_ipc(&mut self, cx: &mut Context<Self>) {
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
        self.fetch_rpc_into(
            settings_modals::FB_HISTORY_DOMAIN_KEY,
            "feedback.getHistory",
            json!({}),
            cx,
        );
    }

    pub(super) fn fetch_domain_for_page(&self, page: &str, cx: &mut Context<Self>) {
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
                let days = match self.stats_perf.stats_range {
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

    pub(super) fn invoke_host_action(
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
            let err_raw = val
                .get("error")
                .or_else(|| val.get("errorCode"))
                .or_else(|| val.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = if !ok || !err_raw.is_empty() {
                (friendly_backend_error(err_raw), true)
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
    pub(super) fn invoke_host_action_and_refresh(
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
            let err_raw = val
                .get("error")
                .or_else(|| val.get("errorCode"))
                .or_else(|| val.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = if !ok || !err_raw.is_empty() {
                (friendly_backend_error(err_raw), true)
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
    pub(super) fn commit_setting(
        &mut self,
        def: &'static SettingDef,
        val: Value,
        cx: &mut Context<Self>,
    ) {
        if is_setting_locked(&self.domains, def) {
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
        if def.id == "wm-snap-gap" {
            if let Some(gap_px) = normalized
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
        }

        // 实时同步语言、RTL 方向与字族栈（动态输入框由渲染期幂等占位符同步自动更新，保留用户草稿）
        if def.id == "gen-language" {
            if let Some(lg) = normalized.as_str() {
                self.lang = lg.to_string();
                let is_custom = lg.trim().starts_with("custom:");
                let clear_ov = if is_custom { None } else { Some(HashMap::new()) };
                i18n::set_locale_state(lg, None, None, None, clear_ov);
                sync_theme_font_for_current_locale(cx);
            }
        }
        // 实时同步全局界面缩放倍率并刷新全部窗口
        if def.id == "gen-ui-scale" {
            if let Some(sc) = normalized.as_str() {
                crate::theme_bridge::apply_appearance_ui_scale_update(sc, None, cx);
            }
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
        if def.id == "gen-admin" && is_ipc_connected() {
            if let Some(want_admin) = normalized.as_bool() {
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
                        if is_hotkey {
                            if let Ok(mut g) = q_act.lock() {
                                g.push((format!("_refresh_page:{page_id}"), json!({})));
                            }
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

    pub(super) fn set_plugin_enabled(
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
            {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("enabled".into(), json!(enabled));
                    obj.insert("active".into(), json!(enabled));
                }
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

}
