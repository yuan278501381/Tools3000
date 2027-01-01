// ─────────────────────────────────────────────────────────────────────────────
// settings_control/async_queue.rs — 操控工作台私有异步回包、窗口拾取与录键队列消费
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 消费控制页私有异步回包队列、窗口拾取结果与内联录键结果
    pub(super) fn drain_control_async_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 1. 消费 CONTROL_ASYNC_QUEUE
        let items: Vec<(String, Value)> = CONTROL_ASYNC_QUEUE
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();

        for (tag, val) in items {
            if tag == "srch_browse_excl" {
                let canceled = val
                    .get("canceled")
                    .or_else(|| val.get("cancelled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if canceled {
                    continue;
                }
                let raw_path = val
                    .as_str()
                    .or_else(|| {
                        val.get("selectedPath")
                            .or_else(|| val.get("path"))
                            .or_else(|| val.get("filePath"))
                            .and_then(Value::as_str)
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = raw_path {
                    let norm = normalize_windows_path(&p);
                    if !norm.is_empty() {
                        let existing: Vec<String> = self
                            .domains
                            .get("search")
                            .and_then(|v| {
                                v.get("customExcludedPaths")
                                    .or_else(|| v.pointer("/uiPreferences/customExcludedPaths"))
                                    .or_else(|| v.get("excludedPaths"))
                            })
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                            .unwrap_or_default();
                        let (next, added, dup, capped) =
                            merge_excluded_paths(&existing, std::slice::from_ref(&norm), MAX_CUSTOM_EXCLUDED_PATHS);
                        if added > 0 {
                            let dom = self.domains.entry("search".into()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, "customExcludedPaths", json!(next));
                            self.invoke_host_action_and_refresh(
                                "search.saveSettings",
                                json!({ "customExcludedPaths": next }),
                                i18n::tr_zh_fmt_str("已添加排除索引目录：{{norm}}", &[("norm", &norm.to_string())]),
                                "search",
                                cx,
                            );
                        } else if capped {
                            self.toast_text = Some((
                                i18n::tr_zh_fmt_str("最多仅支持配置 {{MAX_CUSTOM_EXCLUDED_PATHS}} 个自定义排除目录", &[("MAX_CUSTOM_EXCLUDED_PATHS", &format!("{}", MAX_CUSTOM_EXCLUDED_PATHS))]),
                                true,
                            ));
                        } else if dup > 0 {
                            self.toast_text = Some((i18n::tr_zh_fmt_str("该目录已在排除列表中：{{norm}}", &[("norm", &norm.to_string())]), false));
                        }
                    }
                }
            } else if tag == "srch_browse_custom_shortcut_dir" {
                let canceled = val
                    .get("canceled")
                    .or_else(|| val.get("cancelled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if canceled {
                    continue;
                }
                let raw_path = val
                    .as_str()
                    .or_else(|| {
                        val.get("selectedPath")
                            .or_else(|| val.get("path"))
                            .or_else(|| val.get("filePath"))
                            .and_then(Value::as_str)
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = raw_path {
                    let norm = normalize_windows_path(&p);
                    if !norm.is_empty() {
                        let existing: Vec<String> = self
                            .domains
                            .get("search")
                            .and_then(|v| v.get("customShortcutDirs"))
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                            .unwrap_or_default();
                        let (next, added, dup, capped) = merge_excluded_paths(&existing, std::slice::from_ref(&norm), 32);
                        if added > 0 {
                            let dom = self.domains.entry("search".into()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, "customShortcutDirs", json!(next));
                            self.invoke_host_action_and_refresh(
                                "search.saveSettings",
                                json!({ "customShortcutDirs": next }),
                                fmt_bilingual(
                                    "已添加自定义快捷方式目录：{{norm}}",
                                    "Added custom shortcut directory: {{norm}}",
                                    &[("norm", &norm)],
                                ),
                                "search",
                                cx,
                            );
                        } else if capped {
                            self.toast_text = Some((
                                i18n::t_or_str("", "自定义快捷方式目录已达 32 个上限", "Reached maximum of 32 custom shortcut directories"),
                                true,
                            ));
                        } else if dup > 0 {
                            self.toast_text = Some((
                                fmt_bilingual(
                                    "该目录已在自定义快捷方式列表中：{{norm}}",
                                    "Directory already in custom shortcut list: {{norm}}",
                                    &[("norm", &norm)],
                                ),
                                false,
                            ));
                        }
                    }
                }
            } else if tag == "srch_browse_ext_allowed" || tag == "srch_browse_ext_excl" {
                let canceled = val
                    .get("canceled")
                    .or_else(|| val.get("cancelled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if canceled {
                    continue;
                }
                let raw_path = val
                    .as_str()
                    .or_else(|| {
                        val.get("selectedPath")
                            .or_else(|| val.get("path"))
                            .or_else(|| val.get("filePath"))
                            .and_then(Value::as_str)
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = raw_path {
                    let norm = normalize_windows_path(&p);
                    if !norm.is_empty() {
                        let is_allowed = tag == "srch_browse_ext_allowed";
                        let field_key = if is_allowed {
                            "externalApiAllowedRoots"
                        } else {
                            "externalApiExcludePaths"
                        };
                        let existing_raw = self
                            .domains
                            .get("search")
                            .and_then(|v| v.get(field_key))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let existing = parse_multi_windows_paths(existing_raw);
                        let (next, added, dup, _) =
                            merge_excluded_paths(&existing, std::slice::from_ref(&norm), usize::MAX);
                        if added > 0 {
                            let joined = join_semicolon_paths(&next);
                            let dom = self.domains.entry("search".into()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, field_key, json!(joined));
                            let toast_msg = if is_allowed {
                                fmt_bilingual(
                                    "已添加允许访问根目录：{{path}}",
                                    "Added allowed root directory: {{path}}",
                                    &[("path", &norm)],
                                )
                            } else {
                                fmt_bilingual(
                                    "已添加额外禁止访问路径：{{path}}",
                                    "Added excluded path: {{path}}",
                                    &[("path", &norm)],
                                )
                            };
                            self.invoke_host_action_and_refresh(
                                "search.saveSettings",
                                json!({ field_key: joined }),
                                toast_msg,
                                "search",
                                cx,
                            );
                        } else if dup > 0 {
                            self.toast_text = Some((
                                fmt_bilingual(
                                    "该路径已在列表中：{{path}}",
                                    "Path is already in the list: {{path}}",
                                    &[("path", &norm)],
                                ),
                                false,
                            ));
                        }
                    }
                }
            } else if tag == "dlg_browse_fav" {
                let canceled = val
                    .get("canceled")
                    .or_else(|| val.get("cancelled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if canceled {
                    continue;
                }
                let raw_path = val
                    .as_str()
                    .or_else(|| {
                        val.get("selectedPath")
                            .or_else(|| val.get("path"))
                            .or_else(|| val.get("filePath"))
                            .and_then(Value::as_str)
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = raw_path {
                    let norm = normalize_windows_path(&p);
                    let owned = norm.clone();
                    if let Some(inp) = self.try_lazy_input(super::LazyInputSlot::DlgFavPath).cloned() {
                        inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                    }
                    self.toast_text = Some((
                        i18n::tr_zh_fmt_str("已选择目录：{{norm}}，点击「添加收藏目录」即可保存", &[("norm", &norm.to_string())]),
                        false,
                    ));
                }
            } else if tag == "wm_import_pt" {
                let count = val.get("importedCount").and_then(Value::as_u64).unwrap_or(0);
                if let Some(incoming) = val.get("layouts").and_then(Value::as_array) {
                    if !incoming.is_empty() {
                        let mut merged: Vec<Value> = self
                            .domains
                            .get("window_manager")
                            .and_then(extract_snap_layouts_array)
                            .cloned()
                            .unwrap_or_default();
                        for lay in incoming {
                            let lid = lay.get("id").and_then(Value::as_str).unwrap_or("");
                            if let Some(pos) = merged
                                .iter()
                                .position(|x| x.get("id").and_then(Value::as_str) == Some(lid))
                            {
                                merged[pos] = lay.clone();
                            } else {
                                merged.push(lay.clone());
                            }
                        }
                        let dom = self
                            .domains
                            .entry("window_manager".into())
                            .or_insert_with(|| json!({}));
                        write_dotted_value(dom, "settings.snapZones.layouts", json!(merged));
                        self.invoke_host_action_and_refresh(
                            "windowManager.updateSettings",
                            json!({ "settings": { "snapZones": { "layouts": merged } } }),
                            i18n::tr_zh_fmt_str("已从 PowerToys FancyZones 导入 {{count}} 套分屏布局", &[("count", &format!("{}", count))]),
                            "window_manager",
                            cx,
                        );
                    } else {
                        self.toast_text = Some((
                            i18n::tr_zh_str("本机未检测到 PowerToys FancyZones 自定义布局"),
                            false,
                        ));
                    }
                } else {
                    self.toast_text = Some((
                        if count > 0 {
                            i18n::tr_zh_fmt_str("已从 PowerToys FancyZones 导入 {{count}} 套分屏布局", &[("count", &format!("{}", count))])
                        } else {
                            i18n::tr_zh_str("本机未检测到 PowerToys FancyZones 自定义布局")
                        },
                        false,
                    ));
                    self.fetch_domain_for_page("window_manager", cx);
                }
            } else if tag == "wm_clean_stale" {
                let removed = val.get("removedCount").and_then(Value::as_u64).unwrap_or(0);
                self.toast_text = Some((i18n::tr_zh_fmt_str("已清理 {{removed}} 条过期屏幕/虚拟桌面绑定", &[("removed", &format!("{}", removed))]), false));
                self.fetch_domain_for_page("window_manager", cx);
            } else if tag == "wm_create_shortcut" {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let sp = val
                        .get("shortcutPath")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    self.toast_text = Some((
                        if sp.is_empty() {
                            i18n::tr_zh_str("已在桌面创建工作区快捷方式")
                        } else {
                            i18n::tr_zh_fmt_str("已创建桌面快捷方式：{{sp}}", &[("sp", sp)])
                        },
                        false,
                    ));
                } else {
                    let err_msg = val
                        .get("error")
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("创建桌面快捷方式失败"));
                    self.toast_text = Some((err_msg, true));
                }
            } else if tag == "wm_runtime_stats_full" {
                self.wm_running = val.get("running").and_then(Value::as_bool).unwrap_or(self.wm_running);
                self.wm_pid = val.get("pid").and_then(Value::as_i64).unwrap_or(self.wm_pid);
                if let Some(wb) = val.get("workingSetBytes").and_then(Value::as_f64) {
                    self.wm_ram_mb = wb / 1_048_576.0;
                }
                self.ui_values.insert("wm_runtime_stats".into(), val);
            } else if let Some(ws_id) = tag.strip_prefix("wm_browse_exe:") {
                let canceled = val
                    .get("canceled")
                    .or_else(|| val.get("cancelled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let exe_path = val
                    .get("exePath")
                    .or_else(|| val.get("selectedPath"))
                    .or_else(|| val.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let accepted = val
                    .get("accepted")
                    .or_else(|| val.get("success"))
                    .and_then(Value::as_bool)
                    .unwrap_or(!canceled && !exe_path.is_empty());
                if accepted && !exe_path.is_empty() {
                    let app_name = val
                        .get("appName")
                        .or_else(|| val.get("processName"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| i18n::tr_zh_str("应用程序"));
                    let proc_name = val.get("processName").and_then(Value::as_str).unwrap_or("");
                    let args = val.get("args").and_then(Value::as_str).unwrap_or("");
                    let proj = val.get("projectPath").and_then(Value::as_str).unwrap_or("");
                    let title_hint = val
                        .get("titleHint")
                        .and_then(Value::as_str)
                        .unwrap_or(app_name.as_str());
                    let unix_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let entry = json!({
                        "id": format!("entry-{unix_ms}"),
                        "entryKind": "app",
                        "appName": app_name,
                        "exePath": exe_path,
                        "processName": proc_name,
                        "args": args,
                        "projectPath": proj,
                        "titleHint": title_hint,
                        "monitorId": "primary",
                        "monitorIndex": 0,
                        "runAsAdmin": false,
                        "alwaysOnTop": false,
                    });
                    self.append_entry_to_workspace(ws_id, entry, i18n::tr_zh_fmt_str("已添加应用「{{app_name}}」到工作区", &[("app_name", &app_name.to_string())]), cx);
                }
            } else if let Some(ws_id) = tag.strip_prefix("wm_browse_folder:") {
                let canceled = val
                    .get("canceled")
                    .or_else(|| val.get("cancelled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let proj_path = val
                    .get("projectPath")
                    .or_else(|| val.get("selectedPath"))
                    .or_else(|| val.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let accepted = val
                    .get("accepted")
                    .or_else(|| val.get("success"))
                    .and_then(Value::as_bool)
                    .unwrap_or(!canceled && !proj_path.is_empty());
                if accepted && !proj_path.is_empty() {
                    let app_name = val
                        .get("appName")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(proj_path);
                    let exe_path = val
                        .get("exePath")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("explorer.exe");
                    let args = val
                        .get("args")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| format!("\"{proj_path}\""));
                    let unix_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let entry = json!({
                        "id": format!("folder-{unix_ms}"),
                        "entryKind": "folder",
                        "appName": app_name,
                        "exePath": exe_path,
                        "processName": "explorer.exe",
                        "args": args,
                        "projectPath": proj_path,
                        "titleHint": app_name,
                        "monitorId": "primary",
                        "monitorIndex": 0,
                        "runAsAdmin": false,
                        "alwaysOnTop": false,
                    });
                    self.append_entry_to_workspace(ws_id, entry, i18n::tr_zh_fmt_str("已添加文件夹「{{app_name}}」到工作区", &[("app_name", app_name)]), cx);
                }
            } else if tag == "gst_export_profile" {
                let cancelled = val
                    .get("cancelled")
                    .or_else(|| val.get("canceled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !cancelled {
                    let ok = val
                        .get("success")
                        .or_else(|| val.get("ok"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let err_raw = val
                        .get("error")
                        .or_else(|| val.get("errorMessage"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !ok || !err_raw.is_empty() {
                        self.toast_text = Some((friendly_backend_error(err_raw), true));
                    } else {
                        let out_path = val
                            .get("path")
                            .or_else(|| val.get("filePath"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        let count = val
                            .get("exportedCount")
                            .or_else(|| val.get("ruleCount"))
                            .or_else(|| val.get("count"))
                            .and_then(Value::as_u64);
                        let msg = match (count, out_path.is_empty()) {
                            (Some(n), false) => {
                                let ns = n.to_string();
                                fmt_bilingual(
                                    "已导出手势配置包（{{count}} 条规则）：{{path}}",
                                    "Exported gesture pack ({{count}} rules): {{path}}",
                                    &[("count", ns.as_str()), ("path", out_path)],
                                )
                            }
                            (Some(n), true) => {
                                let ns = n.to_string();
                                fmt_bilingual(
                                    "已导出手势配置包（共 {{count}} 条规则）",
                                    "Exported gesture pack ({{count}} rules)",
                                    &[("count", ns.as_str())],
                                )
                            }
                            (None, false) => fmt_bilingual(
                                "已导出手势配置包：{{path}}",
                                "Exported gesture pack: {{path}}",
                                &[("path", out_path)],
                            ),
                            (None, true) => i18n::t_or_str(
                                "",
                                "已导出手势配置包 (.t3kgesture.json)",
                                "Exported gesture pack (.t3kgesture.json)",
                            ),
                        };
                        self.toast_text = Some((msg, false));
                    }
                }
            } else if tag == "gst_import_profile" {
                let cancelled = val
                    .get("cancelled")
                    .or_else(|| val.get("canceled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !cancelled {
                    let ok = val
                        .get("success")
                        .or_else(|| val.get("ok"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let err_raw = val
                        .get("error")
                        .or_else(|| val.get("errorMessage"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !ok || !err_raw.is_empty() {
                        self.toast_text = Some((friendly_backend_error(err_raw), true));
                    } else {
                        let imported = val
                            .get("importedMappings")
                            .or_else(|| val.get("importedProfiles"))
                            .or_else(|| val.get("importedCount"))
                            .or_else(|| val.get("addedCount"))
                            .or_else(|| val.get("mergedCount"))
                            .or_else(|| val.get("ruleCount"))
                            .or_else(|| val.get("count"))
                            .and_then(Value::as_u64);
                        let msg = if let Some(n) = imported {
                            let ns = n.to_string();
                            fmt_bilingual(
                                "手势包导入成功：已合并 {{count}} 条手势规则",
                                "Gesture pack imported: merged {{count}} rules",
                                &[("count", ns.as_str())],
                            )
                        } else {
                            i18n::t_or_str(
                                "",
                                "手势配置包导入成功，规则列表已自动刷新",
                                "Gesture pack imported; rule list refreshed",
                            )
                        };
                        self.toast_text = Some((msg, false));
                        self.fetch_domain_for_page("gesture", cx);
                    }
                }
            } else if tag == "gst_sandbox_recognize" {
                let resp_code = val
                    .get("code")
                    .or_else(|| val.get("gestureCode"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let current_matches = self
                    .gesture_sandbox
                    .result
                    .as_ref()
                    .map(|r| resp_code.is_empty() || r.code.eq_ignore_ascii_case(resp_code))
                    .unwrap_or(false);
                if current_matches {
                    let matched = val
                        .get("matched")
                        .or_else(|| val.get("found"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let prof = val
                        .get("profileName")
                        .or_else(|| val.get("profileId"))
                        .or_else(|| val.get("profile"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(String::from)
                        .unwrap_or_else(|| self.gesture_sandbox.profile_name.clone());
                    let (aname, adet) = if let Some(act_obj) = val.get("action").filter(|v| v.is_object()) {
                        let (n, b, d) = format_gesture_action_summary(act_obj, &self.domains);
                        (n, if d.is_empty() { b } else { d })
                    } else {
                        let n = val
                            .get("actionName")
                            .or_else(|| val.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let d = val
                            .get("actionDetail")
                            .or_else(|| val.get("detail"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        (n, d)
                    };
                    if let Some(res) = self.gesture_sandbox.result.as_mut() {
                        res.matched = matched;
                        if matched {
                            if !aname.is_empty() {
                                res.action_name = aname;
                            }
                            res.action_detail = adet;
                        } else {
                            res.action_name.clear();
                            res.action_detail.clear();
                        }
                        res.profile_name = prof;
                        res.backend_verified = true;
                    }
                }
            }
        }

        // 2. 消费通用窗口拾取器 / 原生屏幕准星抓窗返回结果 (`picked_app:<target_tag>`)
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:gesture_scope") {
            let meta = self.ui_values.remove("picked_app_meta:gesture_scope");
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() && !super::settings_modals::is_tools3000_suite_process(&norm) {
                self.gesture_add_scope_open = true;
                let meta_title = meta
                    .as_ref()
                    .and_then(|m| m.get("title").and_then(Value::as_str))
                    .unwrap_or("");
                let friendly = super::settings_modals::friendly_app_label_for_window(&norm, meta_title);
                let proc_inp = self.get_or_create_input(
                    "gst-scope-proc",
                    &i18n::tr_zh_str("目标进程名（如 chrome.exe / code.exe）"),
                    window,
                    cx,
                );
                let name_inp = self.get_or_create_input(
                    "gst-scope-name",
                    &i18n::tr_zh_str("显示名称（如 Google Chrome，可选）"),
                    window,
                    cx,
                );
                let cls_inp = self.get_or_create_input(
                    "gst-scope-winclass",
                    &i18n::tr_zh_str("可选窗口类名（如 CabinetWClass，留空则匹配该进程全部窗口）"),
                    window,
                    cx,
                );
                let title_inp = self.get_or_create_input(
                    "gst-scope-wintitle",
                    &i18n::t_or_str(
                        "",
                        "窗口标题匹配（可选，如 *YouTube* / *Figma*）",
                        "Window title match (optional, e.g. *YouTube* / *Figma*)",
                    ),
                    window,
                    cx,
                );
                let v_proc = norm.clone();
                proc_inp.update(cx, |s, cx| s.set_value(v_proc, window, cx));
                let v_name = friendly.clone();
                name_inp.update(cx, |s, cx| s.set_value(v_name, window, cx));
                cls_inp.update(cx, |s, cx| s.set_value("", window, cx));
                title_inp.update(cx, |s, cx| s.set_value("", window, cx));
                self.toast_text = Some((i18n::tr_zh_fmt_str("已锁定目标应用：{{friendly}} ({{norm}})，点击「保存并切换」生效", &[("friendly", &friendly.to_string()), ("norm", &norm.to_string())]), false));
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:wm_snap_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur: Vec<String> = self
                    .domains
                    .get("window_manager")
                    .and_then(|d| {
                        d.pointer("/settings/snapZones/excludedApps")
                            .or_else(|| d.pointer("/snapZones/excludedApps"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                    cur.push(norm.clone());
                }
                let dom = self.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                write_dotted_value(dom, "settings.snapZones.excludedApps", json!(cur));
                self.invoke_host_action_and_refresh(
                    "windowManager.updateSettings",
                    json!({ "settings": { "snapZones": { "excludedApps": cur } } }),
                    i18n::tr_zh_fmt_str("已将 {{norm}} 加入 SnapZones 排除名单", &[("norm", &norm.to_string())]),
                    "window_manager",
                    cx,
                );
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:wm_altdrag_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur: Vec<String> = self
                    .domains
                    .get("window_manager")
                    .and_then(|d| {
                        d.pointer("/settings/altDrag/excludedApps")
                            .or_else(|| d.pointer("/altDrag/excludedApps"))
                    })
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                    cur.push(norm.clone());
                }
                let dom = self.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                write_dotted_value(dom, "settings.altDrag.excludedApps", json!(cur));
                self.invoke_host_action_and_refresh(
                    "windowManager.updateSettings",
                    json!({ "settings": { "altDrag": { "excludedApps": cur } } }),
                    i18n::tr_zh_fmt_str("已将 {{norm}} 加入 Alt 拖拽排除名单", &[("norm", &norm.to_string())]),
                    "window_manager",
                    cx,
                );
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:rm_profile") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                self.rm_add_profile_open = true;
                if let Some(inp) = self.text_inputs.get("rm-add-prof-proc").cloned() {
                    let v = norm.clone();
                    inp.update(cx, |s, cx| s.set_value(v, window, cx));
                }
                if let Some(ninp) = self.text_inputs.get("rm-add-prof-name").cloned()
                    && ninp.read(cx).value().trim().is_empty() {
                        let v = norm.clone();
                        ninp.update(cx, |s, cx| s.set_value(v, window, cx));
                    }
                self.toast_text = Some((i18n::tr_zh_fmt_str("已拾取进程：{{norm}}", &[("norm", &norm.to_string())]), false));
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:rm_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur: Vec<String> = self
                    .domains
                    .get("keyboard_remapper")
                    .and_then(|d| d.get("excludedApps"))
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                if !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                    cur.push(norm.clone());
                }
                self.invoke_host_action_and_refresh(
                    "keyboardRemapper.updateSettings",
                    json!({ "excludedApps": cur }),
                    i18n::tr_zh_fmt_str("已将 {{norm}} 加入键盘映射排除名单", &[("norm", &norm.to_string())]),
                    "keyboard_remapper",
                    cx,
                );
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:dlg_blacklist") {
            let _ = self.ui_values.remove("picked_app_meta:dlg_blacklist");
            let parsed = parse_multi_process_names(&proc_raw);
            if !parsed.is_empty() {
                let mut next = self.dialog_blacklist.clone();
                let mut added: Vec<String> = Vec::new();
                for p in parsed {
                    if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                        next.push(p.clone());
                        added.push(p);
                    }
                }
                if added.is_empty() {
                    self.toast_text = Some((i18n::tr_zh_str("所选进程已在对话框黑名单中"), false));
                } else {
                    self.dialog_blacklist = next.clone();
                    let label = added.join("、");
                    self.invoke_host_action_and_refresh(
                        "dialog.setBlacklist",
                        json!({ "blacklist": next }),
                        i18n::tr_zh_fmt_str("已将 {{label}} 加入对话框黑名单", &[("label", &label.to_string())]),
                        "dialog_enhancer",
                        cx,
                    );
                }
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:remote_dual") {
            let meta = self.ui_values.remove("picked_app_meta:remote_dual");
            let raw_proc = meta
                .as_ref()
                .and_then(|m| m.get("processName").and_then(Value::as_str))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(proc_raw.as_str());
            let norm_proc = normalize_remote_process_name(raw_proc);
            let win_cls = meta
                .as_ref()
                .and_then(|m| {
                    m.get("windowClass")
                        .or_else(|| m.get("className"))
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);

            let rdom = self.domains.get("remote");
            let raw_procs: Vec<String> = rdom
                .and_then(|v| v.get("targetProcesses"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut next_procs: Vec<String> = if raw_procs.is_empty() {
                DEFAULT_REMOTE_PROCESSES.iter().map(|s| (*s).to_string()).collect()
            } else {
                raw_procs
            };
            let raw_classes: Vec<String> = rdom
                .and_then(|v| v.get("targetClasses"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut next_classes: Vec<String> = if raw_classes.is_empty() {
                DEFAULT_REMOTE_CLASSES.iter().map(|s| (*s).to_string()).collect()
            } else {
                raw_classes
            };

            let mut proc_added = false;
            if !norm_proc.is_empty()
                && !next_procs.iter().any(|x| x.eq_ignore_ascii_case(&norm_proc))
            {
                next_procs.push(norm_proc.clone());
                proc_added = true;
            }
            let mut cls_added = false;
            if let Some(ref cls) = win_cls
                && !next_classes.iter().any(|x| x.eq_ignore_ascii_case(cls)) {
                    next_classes.push(cls.clone());
                    cls_added = true;
                }

            if proc_added || cls_added {
                let mut patch = serde_json::Map::new();
                let dom = self.domains.entry("remote".into()).or_insert_with(|| json!({}));
                if proc_added {
                    write_dotted_value(dom, "targetProcesses", json!(next_procs));
                    patch.insert("targetProcesses".into(), json!(next_procs));
                }
                if cls_added {
                    write_dotted_value(dom, "targetClasses", json!(next_classes));
                    patch.insert("targetClasses".into(), json!(next_classes));
                }
                let toast_msg = match (proc_added, cls_added, win_cls.as_deref()) {
                    (true, true, Some(cls)) => {
                        i18n::tr_zh_fmt_str("已双采远控窗口并加入白名单：进程 {{norm_proc}} + 窗口类名 {{cls}}", &[("norm_proc", &norm_proc.to_string()), ("cls", cls)])
                    }
                    (true, false, Some(cls)) => {
                        i18n::tr_zh_fmt_str("已添加远控进程 {{norm_proc}}（窗口类名 {{cls}} 已在白名单中）", &[("norm_proc", &norm_proc.to_string()), ("cls", cls)])
                    }
                    (false, true, Some(cls)) => {
                        i18n::tr_zh_fmt_str("已添加远控窗口类名 {{cls}}（进程 {{norm_proc}} 已在白名单中）", &[("cls", cls), ("norm_proc", &norm_proc.to_string())])
                    }
                    (true, false, None) => {
                        i18n::tr_zh_fmt_str("已采集并添加远控进程：{{norm_proc}}", &[("norm_proc", &norm_proc.to_string())])
                    }
                    _ => i18n::tr_zh_str("已更新远控白名单"),
                };
                self.invoke_host_action_and_refresh(
                    "remote.updateSettings",
                    Value::Object(patch),
                    toast_msg,
                    "remote_boost",
                    cx,
                );
            } else if !norm_proc.is_empty() {
                let msg = if let Some(cls) = win_cls {
                    i18n::tr_zh_fmt_str("已识别远控窗口：进程 {{norm_proc}} 与窗口类名 {{cls}} 均已在受管名单中", &[("norm_proc", &norm_proc.to_string()), ("cls", &cls.to_string())])
                } else {
                    i18n::tr_zh_fmt_str("进程 {{norm_proc}} 已在受管远控名单中", &[("norm_proc", &norm_proc.to_string())])
                };
                self.toast_text = Some((msg, false));
            }
        }
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:remote_proc") {
            let _ = self.ui_values.remove("picked_app_meta:remote_proc");
            let norm_proc = normalize_remote_process_name(&proc_raw);
            if !norm_proc.is_empty() {
                let raw_procs: Vec<String> = self
                    .domains
                    .get("remote")
                    .and_then(|v| v.get("targetProcesses"))
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut next_procs: Vec<String> = if raw_procs.is_empty() {
                    DEFAULT_REMOTE_PROCESSES.iter().map(|s| (*s).to_string()).collect()
                } else {
                    raw_procs
                };
                if next_procs.iter().any(|x| x.eq_ignore_ascii_case(&norm_proc)) {
                    self.toast_text = Some((i18n::tr_zh_fmt_str("进程 {{norm_proc}} 已在受管远控名单中", &[("norm_proc", &norm_proc.to_string())]), false));
                } else {
                    next_procs.push(norm_proc.clone());
                    let dom = self.domains.entry("remote".into()).or_insert_with(|| json!({}));
                    write_dotted_value(dom, "targetProcesses", json!(next_procs));
                    self.invoke_host_action_and_refresh(
                        "remote.updateSettings",
                        json!({ "targetProcesses": next_procs }),
                        i18n::tr_zh_fmt_str("已添加远控客户端进程：{{norm_proc}}", &[("norm_proc", &norm_proc.to_string())]),
                        "remote_boost",
                        cx,
                    );
                }
            }
        }

        // 3. 消费通用内联录键器返回结果 (`recorded_hk:<target>`)
        if let Some(combo) = self.ui_strings.remove("recorded_hk:gst-hotkey")
            && let Some(inp) = self.text_inputs.get("gst-edit-keystroke").cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:hc-hotkey")
            && let Some(inp) = self.try_lazy_input(super::LazyInputSlot::HotcornerKeystroke).cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:rm-from")
            && let Some(inp) = self.try_lazy_input(super::LazyInputSlot::RmFromKey).cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:rm-to")
            && let Some(inp) = self.try_lazy_input(super::LazyInputSlot::RmToVal).cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        if let Some(combo) = self.ui_strings.remove("recorded_hk:rm-pt")
            && let Some(inp) = self.text_inputs.get("rm-passthrough-input").cloned() {
                inp.update(cx, |s, cx| s.set_value(combo, window, cx));
            }
        let wm_hk_keys: Vec<(String, String)> = self
            .ui_strings
            .iter()
            .filter_map(|(k, v)| {
                k.strip_prefix("recorded_hk:wm-hk:")
                    .map(|hk_field| (k.clone(), format!("{hk_field}|{v}")))
            })
            .collect();
        for (full_key, packed) in wm_hk_keys {
            self.ui_strings.remove(&full_key);
            if let Some((hk_field, combo)) = packed.split_once('|') {
                self.save_wm_hotkey_field(hk_field, combo, cx);
            }
        }
    }

}
