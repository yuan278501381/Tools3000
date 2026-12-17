// ─────────────────────────────────────────────────────────────────────────────
// settings_control/window_manager.rs — 窗口管理工作台（分屏布局 / 工作区 / 快捷键）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 将内置分屏模板英文原名映射为直观中文标签（保留用户自定义名称），大幅降低认知负担
pub(in crate::views::settings_view) fn friendly_snap_layout_name(raw_name: &str, zone_count: usize) -> String {
    match raw_name.trim().to_ascii_lowercase().as_str() {
        "priority grid" => i18n::tr_zh_str("主次三栏"),
        "columns" => {
            if zone_count == 2 {
                i18n::tr_zh_str("左右双列")
            } else if zone_count == 3 {
                i18n::tr_zh_str("等宽三列")
            } else {
                i18n::tr_zh_fmt_str("{{zone_count}} 列纵排", &[("zone_count", &format!("{}", zone_count))])
            }
        }
        "rows" => i18n::tr_zh_str("上下横排"),
        "grid" => i18n::tr_zh_str("均匀网格"),
        "focus" => i18n::tr_zh_str("聚焦居中"),
        _ => raw_name.trim().to_string(),
    }
}

/// 生成人类可读的屏幕/桌面生效范围摘要（彻底隐藏底层 `DISPLAY#...#{GUID}` 硬件长串与 `template_*` ID）
pub(super) fn friendly_wm_scope_summary(
    monitors: &[Value],
    sel_mon_id: &str,
    vdesktops: &[Value],
    sel_vd_id: &str,
    per_vd_enabled: bool,
) -> String {
    let mon_label = monitors
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id))
        .or_else(|| monitors.first())
        .map(|m| {
            let name = m
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr_zh_str("主显示器"));
            let prim = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
            let mw = m.get("width").and_then(Value::as_u64).unwrap_or(0);
            let mh = m.get("height").and_then(Value::as_u64).unwrap_or(0);
            let tag = if prim { i18n::tr_zh_str(" 主屏") } else { String::new() };
            if mw > 0 && mh > 0 {
                format!("{name}{tag} ({mw}×{mh})")
            } else {
                format!("{name}{tag}")
            }
        })
        .unwrap_or_else(|| i18n::tr_zh_str("主显示器"));

    if per_vd_enabled && !vdesktops.is_empty() {
        let vd_label = vdesktops
            .iter()
            .enumerate()
            .find(|(_, d)| d.get("id").and_then(Value::as_str) == Some(sel_vd_id))
            .or_else(|| vdesktops.iter().enumerate().next())
            .map(|(vi, d)| {
                d.get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| i18n::tr_zh_fmt_str("桌面 {{num}}", &[("num", &format!("{}", vi + 1))]))
            })
            .unwrap_or_else(|| i18n::tr_zh_str("当前桌面"));
        format!("{mon_label} · {vd_label}")
    } else {
        mon_label
    }
}

/// 渲染 56×34 真实几何比例微型分屏缩略图（让用户一眼看懂每个布局形态，零英文术语猜谜成本）
pub(super) fn render_mini_snap_thumbnail(
    lay: &SnapLayoutModel,
    active: bool,
    pal: GpuiPalette,
) -> Div {
    let tw = 62.0f32;
    let th = 36.0f32;
    let zone_bg = if active {
        pal.accent_soft
    } else if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hex_alpha(0x18181B, 0x0D)
    };
    let zone_bd = if active {
        pal.accent_border
    } else {
        pal.border_subtle
    };
    div()
        .relative()
        .w(px(tw))
        .h(px(th))
        .rounded(px(5.0))
        .bg(if pal.dark {
            hsla(0.0, 0.0, 0.0, 0.28)
        } else {
            hex_alpha(0x18181B, 0x06)
        })
        .border_1()
        .border_color(if active { pal.accent_border } else { pal.border_hairline })
        .overflow_hidden()
        .children(lay.zones.iter().map(|z| {
            let gap = 1.6f32;
            let x = (z.x_pct * tw + gap).max(1.5);
            let y = (z.y_pct * th + gap).max(1.5);
            let w = (z.w_pct * tw - gap * 2.0).max(5.0);
            let h = (z.h_pct * th - gap * 2.0).max(5.0);
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(2.5))
                .bg(zone_bg)
                .border_1()
                .border_color(zone_bd)
        }))
}

/// 构造标准均匀网格布局 JSON（用于 SnapZones 新建网格布局）
pub(super) fn build_grid_layout_json(id: String, name: String, rows: usize, cols: usize) -> Value {
    let r = rows.clamp(1, 6);
    let c = cols.clamp(1, 6);
    let r_base = (1000.0 / r as f64).floor() / 10.0;
    let mut row_pcts = vec![r_base; r];
    if let Some(last) = row_pcts.last_mut() {
        let sum_prev: f64 = r_base * (r - 1) as f64;
        *last = ((100.0 - sum_prev) * 10.0).round() / 10.0;
    }
    let c_base = (1000.0 / c as f64).floor() / 10.0;
    let mut col_pcts = vec![c_base; c];
    if let Some(last) = col_pcts.last_mut() {
        let sum_prev: f64 = c_base * (c - 1) as f64;
        *last = ((100.0 - sum_prev) * 10.0).round() / 10.0;
    }
    let mut cell_map: Vec<Vec<usize>> = Vec::with_capacity(r);
    let mut idx = 0usize;
    for _ in 0..r {
        let mut row = Vec::with_capacity(c);
        for _ in 0..c {
            row.push(idx);
            idx += 1;
        }
        cell_map.push(row);
    }
    json!({
        "id": id,
        "name": name,
        "type": "grid",
        "builtin": false,
        "templateKind": "grid",
        "zoneCount": r * c,
        "showSpacing": true,
        "gap": 16,
        "highlightDistance": 20,
        "rows": r,
        "columns": c,
        "rowPercents": row_pcts,
        "colPercents": col_pcts,
        "cellMap": cell_map,
    })
}


/// 从 `ui_values["wm_monitors"]` 提取显示器列表
pub(super) fn extract_wm_monitors(ui_values: &std::collections::HashMap<String, Value>) -> Vec<Value> {
    ui_values
        .get("wm_monitors")
        .and_then(|v| {
            v.as_array()
                .or_else(|| v.get("monitors").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default()
}

/// 从 `ui_values["wm_vdesktops"]` 提取虚拟桌面列表
pub(super) fn extract_wm_vdesktops(ui_values: &std::collections::HashMap<String, Value>) -> Vec<Value> {
    ui_values
        .get("wm_vdesktops")
        .and_then(|v| {
            v.as_array()
                .or_else(|| v.get("desktops").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default()
}


impl SettingsAppView {
    pub(super) fn append_entry_to_workspace(
        &mut self,
        ws_id: &str,
        entry: Value,
        toast_msg: String,
        cx: &mut Context<Self>,
    ) {
        let mut items: Vec<Value> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(ws) = items
            .iter_mut()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(ws_id))
        {
            let mut apps = ws
                .get("apps")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            apps.push(entry);
            if let Some(obj) = ws.as_object_mut() {
                obj.insert("apps".into(), json!(apps));
            }
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.workspaces.items", json!(items));
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "workspaces": { "items": items } } }),
                toast_msg,
                "window_manager",
                cx,
            );
        }
    }

    pub(in crate::views::settings_view) fn save_wm_hotkey_field(&mut self, hk_field: &str, combo: &str, cx: &mut Context<Self>) {
        if hk_field == "sameAppHotkey" {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.quickSwitch.sameAppHotkey", json!(combo));
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "quickSwitch": { "sameAppHotkey": combo } } }),
                if combo.is_empty() {
                    i18n::tr_zh_str("已清空同应用速切热键")
                } else {
                    i18n::tr_zh_fmt_str("已更新同应用速切热键：{{combo}}", &[("combo", &format!("{}", combo))])
                },
                "window_manager",
                cx,
            );
            return;
        }
        if hk_field == "openWorkspaceHub" {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.hotkeys.openWorkspaceHub", json!(combo));
            self.invoke_host_action_and_refresh(
                "hotkey.rebind",
                json!({ "name": "WindowKit: Open Workspace Hub", "hotkey": combo }),
                if combo.is_empty() {
                    i18n::tr_zh_str("已清空工作区中枢热键")
                } else {
                    i18n::tr_zh_fmt_str("已绑定工作区中枢热键：{{combo}}", &[("combo", &format!("{}", combo))])
                },
                "window_manager",
                cx,
            );
            return;
        }
        let mut hk_obj = self
            .domains
            .get("window_manager")
            .and_then(|d| d.pointer("/settings/hotkeys"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        hk_obj.insert(hk_field.to_string(), json!(combo));
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "settings.hotkeys", Value::Object(hk_obj.clone()));
        self.invoke_host_action_and_refresh(
            "windowManager.updateSettings",
            json!({ "settings": { "hotkeys": hk_obj } }),
            if combo.is_empty() {
                i18n::tr_zh_str("已清空该窗口管理热键")
            } else {
                i18n::tr_zh_fmt_str("已更新窗口管理热键：{{combo}}", &[("combo", &format!("{}", combo))])
            },
            "window_manager",
            cx,
        );
    }


    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 窗口管理工作台 (window_manager) — 完整 4 页签零遗漏重铸
    //    - Hero: pinnedCount / trayMinimizedCount / !exeAvailable 告警 / 刷新状态
    //    - snap_zones: 多屏+虚桌绑定 / 过期审计清理 / 4入口按钮 / 布局CRUD / snapZones.excludedApps
    //    - workspaces: 搜索+排序 / 新建空白 / 红框捕获 / 单项启动+终端打开 / 内嵌全量编辑器 / 快捷方式 / 确认删除
    //    - quick_switch: 呼出 / 重置面板位置与尺寸 / 9 项切窗快捷键速查表
    //    - utilities: 4 快捷动作 / 2 边框实时预览 / altDrag.excludedApps / 完整窗口热键录制网格
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_window_manager_stage(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        // 预先初始化本页全部惰性输入控件（防止在 .when 闭包内借用冲突）
        let wm_new_lay_name_inp = self.get_or_create_input(
            "wm-new-layout-name",
            &i18n::tr_zh_str("新网格布局名称（如：双屏代码 2×2 / 三列文档）"),
            window,
            cx,
        );
        let wm_rename_lay_inp = self.get_or_create_input(
            "wm-rename-layout-name",
            &i18n::tr_zh_str("输入新的布局名称..."),
            window,
            cx,
        );
        let wm_snap_excl_inp = self.get_or_create_input(
            "wm-snap-excl-input",
            &i18n::tr_zh_str("输入 SnapZones 排除进程名（如 photoshop.exe）"),
            window,
            cx,
        );
        let wm_altdrag_excl_inp = self.get_or_create_input(
            "wm-altdrag-excl-input",
            &i18n::tr_zh_str("输入 Alt 拖拽排除进程名（如 blender.exe / acad.exe）"),
            window,
            cx,
        );
        let wm_ws_search_inp = self.get_or_create_input(
            "wm-ws-search-input",
            &i18n::tr_zh_str("搜索工作区名称、应用或文件夹路径..."),
            window,
            cx,
        );
        let wm_ws_edit_name_inp = self.get_or_create_input(
            "wm-ws-edit-name",
            &i18n::tr_zh_str("工作区名称"),
            window,
            cx,
        );
        if let Some(pending_ws_name) = self.ui_strings.remove("wm_ws_pending_edit_name") {
            wm_ws_edit_name_inp.update(cx, |s, cx| s.set_value(pending_ws_name, window, cx));
        }

        let wm_dom = self.domains.get("window_manager");
        let exe_available = wm_dom
            .and_then(|d| d.get("exeAvailable"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let raw_layouts: Vec<Value> = wm_dom
            .and_then(extract_snap_layouts_array)
            .cloned()
            .unwrap_or_default();
        let layouts: Vec<SnapLayoutModel> = if !raw_layouts.is_empty() {
            let parsed: Vec<SnapLayoutModel> = raw_layouts
                .iter()
                .map(|l| SnapLayoutModel {
                    id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    name: l.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| i18n::tr_zh_str("未命名布局")),
                    zones: resolve_snap_layout_zones(l),
                })
                .filter(|l| !l.zones.is_empty())
                .collect();
            if parsed.is_empty() {
                default_demo_snap_layouts()
            } else {
                parsed
            }
        } else {
            default_demo_snap_layouts()
        };

        let monitors = extract_wm_monitors(&self.ui_values);
        let vdesktops = extract_wm_vdesktops(&self.ui_values);
        let per_vd_enabled = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/perVirtualDesktop")
                    .or_else(|| d.pointer("/snapZones/perVirtualDesktop"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let monitor_bindings: serde_json::Map<String, Value> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/monitorBindings")
                    .or_else(|| d.pointer("/snapZones/monitorBindings"))
            })
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let sel_mon_id = self
            .ui_strings
            .get("wm_sel_mon")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                monitors
                    .iter()
                    .find(|m| m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false))
                    .or_else(|| monitors.first())
                    .and_then(|m| m.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
            .unwrap_or_else(|| "primary".to_string());
        let sel_vd_id = self
            .ui_strings
            .get("wm_sel_vd")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                vdesktops
                    .iter()
                    .find(|d| d.get("isCurrent").and_then(Value::as_bool).unwrap_or(false))
                    .or_else(|| vdesktops.first())
                    .and_then(|d| d.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
            .unwrap_or_default();
        let binding_key = if per_vd_enabled && !sel_vd_id.is_empty() {
            format!("{sel_mon_id}@{sel_vd_id}")
        } else {
            sel_mon_id.clone()
        };
        let bound_layout_id = monitor_bindings
            .get(&binding_key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let effective_active_id = if !bound_layout_id.is_empty() {
            bound_layout_id.clone()
        } else {
            self.selected_snap_layout_id.clone()
        };
        let active_layout = layouts
            .iter()
            .find(|l| l.id == effective_active_id)
            .or_else(|| layouts.iter().find(|l| l.id == self.selected_snap_layout_id))
            .or_else(|| layouts.first())
            .cloned();
        let active_is_builtin = active_layout
            .as_ref()
            .and_then(|a| {
                raw_layouts
                    .iter()
                    .find(|r| r.get("id").and_then(Value::as_str) == Some(a.id.as_str()))
            })
            .and_then(|r| r.get("builtin").and_then(Value::as_bool))
            .unwrap_or_else(|| {
                active_layout
                    .as_ref()
                    .map(|a| a.id.starts_with("template_"))
                    .unwrap_or(true)
            });

        let audit_val = self.ui_values.get("wm_audit");
        let stale_mon_cnt = audit_val
            .and_then(|a| a.get("offlineMonitorCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let stale_vd_cnt = audit_val
            .and_then(|a| a.get("removedDesktopCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let stale_total = stale_mon_cnt + stale_vd_cnt;

        let snap_excluded_apps: Vec<String> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/excludedApps")
                    .or_else(|| d.pointer("/snapZones/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let altdrag_excluded_apps: Vec<String> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/altDrag/excludedApps")
                    .or_else(|| d.pointer("/altDrag/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();

        let saved_workspaces: Vec<Value> = wm_dom
            .and_then(|v| {
                v.pointer("/settings/workspaces/items")
                    .or_else(|| v.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // 为正在编辑的工作区每个 app 提前创建 args 输入框
        let editing_ws_id = self.ui_strings.get("wm_ws_editing_id").cloned().unwrap_or_default();
        let editing_ws_app_args_inputs: Vec<gpui_kit::Entity<gpui_kit::component::input::InputState>> =
            if self.active_sub_tab == "workspaces" && !editing_ws_id.is_empty() {
                if let Some(ws) = saved_workspaces
                    .iter()
                    .find(|w| w.get("id").and_then(Value::as_str) == Some(editing_ws_id.as_str()))
                {
                    let apps = ws.get("apps").and_then(Value::as_array).cloned().unwrap_or_default();
                    let mut out = Vec::with_capacity(apps.len());
                    for (ai, app) in apps.iter().enumerate() {
                        let k = format!("wm-ws-app-args-{editing_ws_id}-{ai}");
                        let inp = self.get_or_create_input(&k, &i18n::tr_zh_str("启动参数（可选）"), window, cx);
                        let backend_args = app.get("args").and_then(Value::as_str).unwrap_or("");
                        sync_input_from_backend(
                            &mut self.text_input_last_backend,
                            &k,
                            backend_args,
                            &inp,
                            window,
                            cx,
                        );
                        out.push(inp);
                    }
                    out
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

        let wm_dom_snap = self.domains.get("window_manager").cloned().unwrap_or_else(|| json!({}));
        let new_grid_open = *self.ui_flags.get("wm_new_grid_open").unwrap_or(&false);
        let new_grid_rows = self
            .ui_strings
            .get("wm_new_grid_rows")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .clamp(1, 6);
        let new_grid_cols = self
            .ui_strings
            .get("wm_new_grid_cols")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .clamp(1, 6);
        let rename_lay_open = *self.ui_flags.get("wm_rename_lay_open").unwrap_or(&false);
        let ws_sort_mode = self
            .ui_strings
            .get("wm_ws_sort")
            .cloned()
            .unwrap_or_else(|| "recent".to_string());
        let ws_search_q = wm_ws_search_inp.read(cx).value().trim().to_ascii_lowercase();

        // 后 3 个子页签委托至高内聚模块 `settings_pages_wm_tabs.rs`（1:1 对照经用户验证的 WebView2 架构）
        let custom_tab_el: Option<AnyElement> = match self.active_sub_tab.as_str() {
            "workspaces" => Some(self.render_wm_workspaces_tab(
                &wm_dom_snap,
                &saved_workspaces,
                &monitors,
                &layouts,
                active_layout.as_ref(),
                &editing_ws_id,
                &editing_ws_app_args_inputs,
                &wm_ws_search_inp,
                &wm_ws_edit_name_inp,
                &ws_sort_mode,
                &ws_search_q,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            "quick_switch" => Some(self.render_wm_quick_switch_tab(
                &wm_dom_snap,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            "utilities" => Some(self.render_wm_utilities_tab(
                &wm_dom_snap,
                &altdrag_excluded_apps,
                &wm_altdrag_excl_inp,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            _ => None,
        };

        v_flex()
            .gap(px(14.0))
            // 0. !exeAvailable 引擎文件缺失告警（仅组件缺失时显示，自带重新检测动作；模块总开关统一归属「功能模块」）
            .when(!exe_available, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .border_color(pal.danger)
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(10.0))
                                        .items_start()
                                        .child(
                                            lucide_svg("circle-alert", 16.0)
                                                .flex_shrink_0()
                                                .mt(px(2.0))
                                                .text_color(pal.danger),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh_str("未检测到 WindowKit 引擎组件 (Tools3000_WindowKit.exe)")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("请检查安装目录是否完整或被安全软件隔离；修复文件后点击右侧「重新检测」即可恢复全部窗口管理能力。")),
                                                ),
                                        ),
                                )
                                .child(
                                    std_button("wm-recheck-exe", i18n::tr_zh_str("重新检测"), BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_domain_for_page("window_manager", cx);
                                            if is_ipc_connected() {
                                                let dirty = this.async_dirty.clone();
                                                call_rpc(
                                                    "settings",
                                                    "windowManager.getRuntimeStats",
                                                    json!({}),
                                                    move |v| {
                                                        push_control_async(
                                                            "wm_runtime_stats_full",
                                                            v,
                                                            &dirty,
                                                        );
                                                    },
                                                );
                                            }
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("已重新检测窗口管理组件与显示器拓扑"),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            // ── TAB 1: snap_zones ──────────────────────────────────────────────
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                // 按当前选中显示器的真实物理分辨率比例动态驱动虚拟显示器宽高（原生兼容 16:10 / 16:9 / 21:9 / 9:16 竖屏）
                let sel_mon_obj = monitors
                    .iter()
                    .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id.as_str()))
                    .or_else(|| monitors.first());
                let (sel_mon_phys_w, sel_mon_phys_h) = sel_mon_obj
                    .and_then(|m| {
                        let w = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let h = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                        if w > 0 && h > 0 { Some((w, h)) } else { None }
                    })
                    .unwrap_or_else(crate::window_shell::primary_monitor_physical_resolution);
                let sel_mon_aspect = format_monitor_aspect_badge(sel_mon_phys_w, sel_mon_phys_h);
                let sel_mon_name = sel_mon_obj
                    .and_then(|m| m.get("name").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("主显示器"));
                let (stage_w, stage_h) = compute_monitor_mockup_size(
                    sel_mon_phys_w,
                    sel_mon_phys_h,
                    if is_narrow { 360.0 } else { 480.0 },
                    276.0,
                );
                let mon_for_edit = sel_mon_id.clone();
                let vd_for_edit = sel_vd_id.clone();
                let lay_for_edit = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let bkey_reset = binding_key.clone();
                let bindings_reset = monitor_bindings.clone();
                let raw_lays_create = raw_layouts.clone();
                let raw_lays_rename = raw_layouts.clone();
                let raw_lays_dup = raw_layouts.clone();
                let raw_lays_del = raw_layouts.clone();
                let new_lay_inp_save = wm_new_lay_name_inp.clone();
                let rename_inp_save = wm_rename_lay_inp.clone();
                let rename_inp_open = wm_rename_lay_inp.clone();
                let active_lay_id_ops = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let active_lay_name_ops = active_layout.as_ref().map(|l| l.name.clone()).unwrap_or_default();
                let active_lay_friendly = active_layout
                    .as_ref()
                    .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                    .unwrap_or_else(|| i18n::tr_zh_str("主次三栏"));
                let bound_lay_friendly = if bound_layout_id.is_empty() {
                    String::new()
                } else {
                    layouts
                        .iter()
                        .find(|l| l.id == bound_layout_id)
                        .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                        .unwrap_or_else(|| i18n::tr_zh_str("自定义布局"))
                };
                let scope_summary = friendly_wm_scope_summary(
                    &monitors,
                    &sel_mon_id,
                    &vdesktops,
                    &sel_vd_id,
                    per_vd_enabled,
                );
                let snap_trigger_mode = wm_dom_snap
                    .pointer("/settings/snapZones/triggerMode")
                    .or_else(|| wm_dom_snap.pointer("/snapZones/triggerMode"))
                    .and_then(Value::as_str)
                    .unwrap_or("shift");
                let snap_trigger_hint = match snap_trigger_mode {
                    "right_click" => i18n::tr_zh_str("拖动窗口时轻点右键即可吸附热区，点击下方缩略卡片实时切换"),
                    "edge" => i18n::tr_zh_str("拖动窗口贴近屏幕边缘即可自动吸附热区，点击下方缩略卡片实时切换"),
                    _ => i18n::tr_zh_str("拖动窗口按住 Shift 即可吸附热区，点击下方缩略卡片实时切换"),
                };
                let snap_excl_add = snap_excluded_apps.clone();
                let snap_excl_all = snap_excluded_apps.clone();
                let snap_excl_inp_save = wm_snap_excl_inp.clone();

                col
                    // 过期绑定审计清理横幅
                    .when(stale_total > 0, |c| {
                        c.child(
                            elevated_card(pal)
                                .p(px(14.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(10.0))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("circle-alert", 15.0)
                                                        .flex_shrink_0()
                                                        .text_color(pal.warning),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "wm-stale-bindings-msg",
                                                        i18n::tr_zh_fmt_str("检测到 {{stale_total}} 条过期分屏绑定（离线显示器 {{stale_mon_cnt}} 条 / 已删除桌面 {{stale_vd_cnt}} 条）", &[("stale_total", &format!("{}", stale_total)), ("stale_mon_cnt", &format!("{}", stale_mon_cnt)), ("stale_vd_cnt", &format!("{}", stale_vd_cnt))]),
                                                        12.4,
                                                        FontWeight::SEMIBOLD,
                                                        pal.text_primary,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            std_button("wm-clean-stale", i18n::tr_zh_str("一键清理"), BTN_H_COMPACT)
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("trash-2"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法执行清理"), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "windowManager.cleanStaleBindings",
                                                        json!({ "cleanOfflineMonitors": true, "cleanRemovedDesktops": true }),
                                                        move |v| {
                                                            push_control_async("wm_clean_stale", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 主视觉舞台：现代铝合金微晶屏幕 + 可视化布局画廊 + 渐进式披露多屏范围
                    .child(
                        elevated_card(pal)
                            .p(px(18.0))
                            .gap(px(14.0))
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.5))
                                            .child(
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh_str("磁吸分屏布局")),
                                                    )
                                                    .child(micro_tag(
                                                        active_lay_friendly.clone(),
                                                        true,
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    "wm-snap-trigger-hint",
                                                    snap_trigger_hint,
                                                    12.0,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    // 精炼操作集群：1 主钮 + 1 次钮 + 2 图标快捷钮（告别 4 枚长文按钮墙）
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                std_button("wm-open-direct-ed", i18n::tr_zh_str("全屏可视化编辑"), BTN_H_COMPACT)
                                                    .primary()
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.execAction",
                                                            json!({
                                                                "action": "open_layout_editor_direct",
                                                                "directEditor": true,
                                                                "monitorId": mon_for_edit,
                                                                "desktopId": vd_for_edit,
                                                                "layoutId": lay_for_edit,
                                                            }),
                                                            i18n::tr_zh_str("已拉起 1:1 全屏交互式分屏编辑器"),
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                std_button("preview-snap-zones", i18n::tr_zh_str("预览热区"), BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("eye"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.execAction",
                                                            json!({ "action": canonical_wm_action("show_zones_preview") }),
                                                            i18n::tr_zh_str("已在当前屏幕触发分屏热区叠层预览"),
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                icon_button(
                                                    "wm-open-lay-center",
                                                    "layout-grid",
                                                    i18n::tr_zh_str("打开桌面布局管理中心"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("open_layout_editor") }),
                                                        i18n::tr_zh_str("已打开桌面布局管理中心"),
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    "wm-import-pt",
                                                    "download",
                                                    i18n::tr_zh_str("从 PowerToys FancyZones 导入已有分屏布局"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("请从主程序启动以导入 PowerToys 布局"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "windowManager.importPowerToysLayouts",
                                                        json!({}),
                                                        move |v| {
                                                            push_control_async("wm_import_pt", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                            ),
                                    ),
                            )
                            // 渐进式披露的生效范围轻条（彻底隐藏 DISPLAY#...#{GUID} 硬件串，零溢出）
                            .when(!monitors.is_empty() || !vdesktops.is_empty(), |card| {
                                card.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .px(px(11.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(8.0))
                                        // 1. 显示器选择行：常驻展示当前检测到的物理屏幕、真实分辨率与宽高比（多屏可一键切换）
                                        .when(!monitors.is_empty(), |box_c| {
                                            box_c.child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("显示器：")),
                                                    )
                                                    .children(monitors.iter().enumerate().map(|(mi, m)| {
                                                        let mid = m.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                        let mname = m
                                                            .get("name")
                                                            .and_then(Value::as_str)
                                                            .map(str::to_string)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("显示器"));
                                                        let mw = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                                                        let mh = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                                                        let prim = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
                                                        let aspect = format_monitor_aspect_badge(mw, mh);
                                                        let prim_tag = if prim { i18n::tr_zh_str(" · 主屏") } else { String::new() };
                                                        let lbl = if mw > 0 && mh > 0 {
                                                            format!("{mname}{prim_tag} ({mw}×{mh} · {aspect})")
                                                        } else {
                                                            format!("{mname}{prim_tag}")
                                                        };
                                                        let active = mid == sel_mon_id;
                                                        let mid_clk = mid.clone();
                                                        selectable_chip(
                                                            SharedString::from(format!("wm-mon-{mi}")),
                                                            lbl,
                                                            active,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.ui_strings.insert("wm_sel_mon".into(), mid_clk.clone());
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                        })
                                        // 2. 虚拟桌面选择行：常驻呈现全部 Windows 虚拟桌面 + 一键「按桌面独立绑定」微开关
                                        .when(!vdesktops.is_empty(), |box_c| {
                                            box_c.child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .flex_wrap()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_dir()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(6.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::tr_zh_str("虚拟桌面：")),
                                                            )
                                                            .children(vdesktops.iter().enumerate().map(|(vi, vd)| {
                                                                let vid = vd.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                                let vname = vd
                                                                    .get("name")
                                                                    .and_then(Value::as_str)
                                                                    .map(str::trim)
                                                                    .filter(|s| !s.is_empty())
                                                                    .map(String::from)
                                                                    .unwrap_or_else(|| i18n::tr_zh_fmt_str("桌面 {{num}}", &[("num", &format!("{}", vi + 1))]));
                                                                let is_cur = vd.get("isCurrent").and_then(Value::as_bool).unwrap_or(false);
                                                                let lbl = if is_cur {
                                                                    i18n::tr_zh_fmt_str("{{vname}} (当前)", &[("vname", &format!("{}", vname))])
                                                                } else {
                                                                    vname
                                                                };
                                                                let active = per_vd_enabled && vid == sel_vd_id;
                                                                let vid_clk = vid.clone();
                                                                let enable_vd_on_click = !per_vd_enabled;
                                                                selectable_chip(
                                                                    SharedString::from(format!("wm-vd-{vi}")),
                                                                    lbl,
                                                                    active,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert("wm_sel_vd".into(), vid_clk.clone());
                                                                    if enable_vd_on_click {
                                                                        let dom = this
                                                                            .domains
                                                                            .entry("window_manager".into())
                                                                            .or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "settings.snapZones.perVirtualDesktop",
                                                                            json!(true),
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "windowManager.updateSettings",
                                                                            json!({ "settings": { "snapZones": { "perVirtualDesktop": true } } }),
                                                                            i18n::tr_zh_str("已开启按虚拟桌面独立绑定，可为每个桌面指定专属分屏布局"),
                                                                            "window_manager",
                                                                            cx,
                                                                        );
                                                                    } else {
                                                                        cx.notify();
                                                                    }
                                                                }))
                                                            })),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .id("wm-toggle-per-vd-quick")
                                                            .flex_shrink_0()
                                                            .h(px(24.0))
                                                            .px(px(9.0))
                                                            .gap(px(5.0))
                                                            .items_center()
                                                            .rounded(px(99.0))
                                                            .cursor_pointer()
                                                            .bg(if per_vd_enabled {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_bg
                                                            })
                                                            .border_1()
                                                            .border_color(if per_vd_enabled {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_subtle
                                                            })
                                                            .hover(move |s| s.border_color(pal.accent_border))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let next_val = !per_vd_enabled;
                                                                let dom = this
                                                                    .domains
                                                                    .entry("window_manager".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "settings.snapZones.perVirtualDesktop",
                                                                    json!(next_val),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "windowManager.updateSettings",
                                                                    json!({ "settings": { "snapZones": { "perVirtualDesktop": next_val } } }),
                                                                    if next_val {
                                                                        i18n::tr_zh_str("已开启按虚拟桌面独立绑定布局")
                                                                    } else {
                                                                        i18n::tr_zh_str("已切换为全部虚拟桌面共用当前显示器布局")
                                                                    },
                                                                    "window_manager",
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(
                                                                lucide_svg(
                                                                    if per_vd_enabled { "check" } else { "layers" },
                                                                    12.0,
                                                                )
                                                                .flex_shrink_0()
                                                                .text_color(if per_vd_enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(if per_vd_enabled {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_secondary
                                                                    })
                                                                    .child(if per_vd_enabled {
                                                                        i18n::tr_zh_str("按虚拟桌面独立绑定：开")
                                                                    } else {
                                                                        i18n::tr_zh_str("按虚拟桌面独立绑定")
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                        })
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("monitor", 13.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                "wm-scope-summary-text",
                                                                if bound_lay_friendly.is_empty() {
                                                                    i18n::tr_zh_fmt_str("当前生效：{{scope_summary}} · 跟随全局默认布局", &[("scope_summary", &format!("{}", scope_summary))])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("当前生效：{{scope_summary}} · 已独立绑定「{{bound_lay_friendly}}」", &[("scope_summary", &format!("{}", scope_summary)), ("bound_lay_friendly", &format!("{}", bound_lay_friendly))])
                                                                },
                                                                12.0,
                                                                FontWeight::MEDIUM,
                                                                pal.text_secondary,
                                                            )
                                                            .flex_1(),
                                                        ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(4.0))
                                                        .items_center()
                                                        .when(!bound_layout_id.is_empty(), |r| {
                                                            r.child(
                                                                std_button("wm-reset-binding", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                                                    .ghost()
                                                                    .icon(t3k_btn_icon("rotate-ccw"))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        let mut next_map = bindings_reset.clone();
                                                                        next_map.remove(&bkey_reset);
                                                                        let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "settings.snapZones.monitorBindings",
                                                                            Value::Object(next_map.clone()),
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "windowManager.updateSettings",
                                                                            json!({ "settings": { "snapZones": { "monitorBindings": next_map } } }),
                                                                            i18n::tr_zh_str("已恢复该屏幕跟随全局默认布局"),
                                                                            "window_manager",
                                                                            cx,
                                                                        );
                                                                    })),
                                                            )
                                                        })
                                                        .child(
                                                            icon_button(
                                                                "wm-refresh-stats",
                                                                "refresh-cw",
                                                                i18n::tr_zh_str("刷新显示器与虚拟桌面拓扑"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.fetch_domain_for_page("window_manager", cx);
                                                                if is_ipc_connected() {
                                                                    let dirty = this.async_dirty.clone();
                                                                    call_rpc(
                                                                        "settings",
                                                                        "windowManager.getRuntimeStats",
                                                                        json!({}),
                                                                        move |v| {
                                                                            push_control_async(
                                                                                "wm_runtime_stats_full",
                                                                                v,
                                                                                &dirty,
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                                this.toast_text = Some((
                                                                    i18n::tr_zh_str("已刷新显示器与虚拟桌面拓扑"),
                                                                    false,
                                                                ));
                                                                cx.notify();
                                                            })),
                                                        ),
                                                ),
                                        ),
                                )
                            })
                            // 现代阳极氧化超窄边微晶显示器预览舞台（1:1 遵循当前选中显示器的真实物理宽高比）
                            .child({
                                let usable_h = (stage_h - 10.0).max(60.0);
                                let zones_canvas = div()
                                    .relative()
                                    .w_full()
                                    .h_full()
                                    .when_some(active_layout.clone(), |stage, lay| {
                                        stage.children(lay.zones.into_iter().map(|z| {
                                            let gap = 5.0f32;
                                            let x = z.x_pct * stage_w + gap;
                                            let y = z.y_pct * usable_h + gap;
                                            let w = (z.w_pct * stage_w - gap * 2.0).max(28.0);
                                            let h = (z.h_pct * usable_h - gap * 2.0).max(28.0);
                                            let pct_w = (z.w_pct * 100.0).round() as u32;
                                            let pct_h = (z.h_pct * 100.0).round() as u32;
                                            let show_dim = w >= 82.0 && h >= 58.0;
                                            let zone_bg = if pal.dark {
                                                hex_alpha(pal.accent_hex, 0x22)
                                            } else {
                                                hex_alpha(0xFFFFFF, 0xDE)
                                            };
                                            div()
                                                .absolute()
                                                .left(px(x))
                                                .top(px(y))
                                                .w(px(w))
                                                .h(px(h))
                                                .rounded(px(7.0))
                                                .bg(zone_bg)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .size(px(24.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(pal.accent_text)
                                                        .child(z.index.to_string()),
                                                )
                                                .when(show_dim, |z_el| {
                                                    z_el.child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(format!("{pct_w}% × {pct_h}%")),
                                                    )
                                                })
                                        }))
                                    });
                                aluminum_monitor_mockup(
                                    stage_w,
                                    stage_h,
                                    Some(i18n::tr_zh_fmt_str("{{sel_mon_name}} 实际比例 · {{sel_mon_phys_w}}×{{sel_mon_phys_h}} ({{sel_mon_aspect}})", &[("sel_mon_name", &format!("{}", sel_mon_name)), ("sel_mon_phys_w", &format!("{}", sel_mon_phys_w)), ("sel_mon_phys_h", &format!("{}", sel_mon_phys_h)), ("sel_mon_aspect", &format!("{}", sel_mon_aspect))])),
                                    zones_canvas,
                                    pal,
                                )
                            })
                            // 可视化迷你缩略图布局画廊（含末尾「新建网格」卡片，一眼即懂零学习成本）
                            .child({
                                let bkey_clk_base = binding_key.clone();
                                let binds_clk_base = monitor_bindings.clone();
                                let has_mon_or_vd = !monitors.is_empty() || per_vd_enabled;
                                h_dir()
                                    .w_full()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(layouts.clone().into_iter().map(|lay| {
                                        let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                        let lid = lay.id.clone();
                                        let friendly = friendly_snap_layout_name(&lay.name, lay.zones.len());
                                        let friendly_click = friendly.clone();
                                        let zone_cnt = lay.zones.len();
                                        let bkey_c = bkey_clk_base.clone();
                                        let binds_c = binds_clk_base.clone();
                                        let thumb = render_mini_snap_thumbnail(&lay, active, pal);
                                        v_flex()
                                            .id(SharedString::from(format!("snap-lay-{}", lay.id)))
                                            .min_w(px(118.0))
                                            .max_w(px(156.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                            .border_1()
                                            .border_color(if active { pal.accent } else { pal.border_hairline })
                                            .when(!active, |el| el.hover(move |s| s.bg(pal.wash).border_color(pal.border_strong)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_snap_layout_id = lid.clone();
                                                let mut snap_patch = json!({ "activeLayoutId": lid });
                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(lid));
                                                if has_mon_or_vd && !bkey_c.is_empty() {
                                                    let mut next_b = binds_c.clone();
                                                    next_b.insert(bkey_c.clone(), json!(lid));
                                                    write_dotted_value(
                                                        dom,
                                                        "settings.snapZones.monitorBindings",
                                                        Value::Object(next_b.clone()),
                                                    );
                                                    if let Some(m) = snap_patch.as_object_mut() {
                                                        m.insert("monitorBindings".into(), Value::Object(next_b));
                                                    }
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "snapZones": snap_patch } }),
                                                    i18n::tr_zh_fmt_str("已切换分屏布局：{{friendly_click}}", &[("friendly_click", &format!("{}", friendly_click))]),
                                                    "window_manager",
                                                    cx,
                                                );
                                                cx.notify();
                                            }))
                                            .child(thumb)
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap(px(1.5))
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("snap-lay-name-{}", lay.id)),
                                                            friendly.clone(),
                                                            12.0,
                                                            if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM },
                                                            if active { pal.accent_text } else { pal.text_primary },
                                                        )
                                                        .w_full()
                                                        .text_center(),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_fmt_str("{{zone_cnt}} 分区", &[("zone_cnt", &format!("{}", zone_cnt))])),
                                                    ),
                                            )
                                    }))
                                    // 画廊末尾：新建自定义网格卡片
                                    .child(
                                        v_flex()
                                            .id("wm-toggle-new-grid")
                                            .min_w(px(118.0))
                                            .max_w(px(156.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if new_grid_open { pal.accent_soft } else { gpui_kit::transparent_black() })
                                            .border_1()
                                            .border_color(if new_grid_open { pal.accent } else { pal.border_strong })
                                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert("wm_new_grid_open".into(), !new_grid_open);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(62.0))
                                                    .h(px(36.0))
                                                    .rounded(px(5.0))
                                                    .bg(pal.control_track)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        lucide_svg(if new_grid_open { "x" } else { "plus" }, 16.0)
                                                            .text_color(if new_grid_open { pal.accent_text } else { pal.text_secondary }),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .items_center()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if new_grid_open { pal.accent_text } else { pal.text_secondary })
                                                            .child(if new_grid_open { i18n::tr_zh_str("收起创建") } else { i18n::tr_zh_str("新建网格") }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("自定义行列")),
                                                    ),
                                            ),
                                    )
                            })
                            // 轻量次操作行：重命名 / 复制 / 删除（已清除双加号，无冗余视觉噪音）
                            .child(flat_divider(pal))
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                std_button("wm-lay-rename-btn", i18n::tr_zh_str("重命名"), BTN_H_COMPACT)
                                                    .ghost()
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .on_click(cx.listener({
                                                        let cur_n = active_lay_name_ops.clone();
                                                        move |this, _, window, cx| {
                                                            let next_open = !rename_lay_open;
                                                            this.ui_flags.insert("wm_rename_lay_open".into(), next_open);
                                                            if next_open {
                                                                rename_inp_open.update(cx, |s, cx| s.set_value(cur_n.clone(), window, cx));
                                                            }
                                                            cx.notify();
                                                        }
                                                    })),
                                            )
                                            .child(
                                                std_button("wm-lay-dup-btn", i18n::tr_zh_str("复制副本"), BTN_H_COMPACT)
                                                    .ghost()
                                                    .icon(t3k_btn_icon("copy"))
                                                    .on_click(cx.listener({
                                                        let aid = active_lay_id_ops.clone();
                                                        let aname = active_lay_name_ops.clone();
                                                        move |this, _, _, cx| {
                                                            let mut next_lays = raw_lays_dup.clone();
                                                            let unix_ms = std::time::SystemTime::now()
                                                                .duration_since(std::time::UNIX_EPOCH)
                                                                .map(|d| d.as_millis())
                                                                .unwrap_or(0);
                                                            let new_id = format!("custom_grid_{unix_ms}");
                                                            let new_name = i18n::tr_zh_fmt_str("{{aname}} (副本)", &[("aname", &format!("{}", aname))]);
                                                            let mut cloned = next_lays
                                                                .iter()
                                                                .find(|l| l.get("id").and_then(Value::as_str) == Some(aid.as_str()))
                                                                .cloned()
                                                                .unwrap_or_else(|| build_grid_layout_json(new_id.clone(), new_name.clone(), 2, 2));
                                                            if let Some(obj) = cloned.as_object_mut() {
                                                                obj.insert("id".into(), json!(new_id));
                                                                obj.insert("name".into(), json!(new_name));
                                                                obj.insert("builtin".into(), json!(false));
                                                            }
                                                            next_lays.push(cloned);
                                                            this.selected_snap_layout_id = new_id.clone();
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
                                                                i18n::tr_zh_fmt_str("已复制并创建新布局「{{new_name}}」", &[("new_name", &format!("{}", new_name))]),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        }
                                                    })),
                                            )
                                            .when(!active_is_builtin && !active_lay_id_ops.is_empty(), |r| {
                                                let aid = active_lay_id_ops.clone();
                                                let aname = active_lay_name_ops.clone();
                                                r.child(
                                                    std_button("wm-lay-del-btn", i18n::tr_zh_str("删除布局"), BTN_H_COMPACT)
                                                        .ghost()
                                                        .icon(t3k_btn_icon("trash-2"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut next_lays = raw_lays_del.clone();
                                                            next_lays.retain(|l| l.get("id").and_then(Value::as_str) != Some(aid.as_str()));
                                                            let fallback_id = next_lays
                                                                .first()
                                                                .and_then(|l| l.get("id").and_then(Value::as_str))
                                                                .unwrap_or("template_priority_grid")
                                                                .to_string();
                                                            this.open_confirm_modal(
                                                                i18n::tr_zh_str("删除自定义分屏布局"),
                                                                i18n::tr_zh_fmt_str("确定要删除分屏布局「{{aname}}」吗？删除后绑定此布局的屏幕将回退默认布局。", &[("aname", &format!("{}", aname))]),
                                                                i18n::tr_zh_str("确认删除"),
                                                                true,
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": fallback_id } } }),
                                                                i18n::tr_zh_fmt_str("已删除分屏布局「{{aname}}」", &[("aname", &format!("{}", aname))]),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt_str("共 {{count}} 套分屏模板", &[("count", &format!("{}", layouts.len()))])),
                                    ),
                            )
                            // 重命名内联行
                            .when(rename_lay_open, |card| {
                                let aid = active_lay_id_ops.clone();
                                card.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(div().flex_1().min_w_0().child(Input::new(&wm_rename_lay_inp).cleanable(true)))
                                        .child(
                                            std_button("wm-lay-rename-ok", i18n::tr_zh_str("保存名称"), BTN_H_STANDARD)
                                                .flex_shrink_0()
                                                .primary()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let new_n = rename_inp_save.read(cx).value().trim().to_string();
                                                    if new_n.is_empty() {
                                                        this.toast_text = Some((i18n::tr_zh_str("布局名称不能为空"), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let mut next_lays = raw_lays_rename.clone();
                                                    if let Some(obj) = next_lays
                                                        .iter_mut()
                                                        .find(|l| l.get("id").and_then(Value::as_str) == Some(aid.as_str()))
                                                        .and_then(Value::as_object_mut)
                                                    {
                                                        obj.insert("name".into(), json!(new_n));
                                                    }
                                                    this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                    let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.updateSettings",
                                                        json!({ "settings": { "snapZones": { "layouts": next_lays } } }),
                                                        i18n::tr_zh_fmt_str("已重命名布局为「{{new_n}}」", &[("new_n", &format!("{}", new_n))]),
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                            })
                            // 新建网格布局面板（4 套快捷网格模板 + 行列 1..6 调整）
                            .when(new_grid_open, |card| {
                                let grid_tpls: [(String, usize, usize); 4] = [
                                    (i18n::tr_zh_str("左右双分 (1x2)"), 1, 2),
                                    (i18n::tr_zh_str("等宽三列 (1x3)"), 1, 3),
                                    (i18n::tr_zh_str("四宫格 (2x2)"), 2, 2),
                                    (i18n::tr_zh_str("六宫格 (2x3)"), 2, 3),
                                ];
                                card.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(10.0))
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("快捷网格模板：")))
                                                .children(grid_tpls.iter().enumerate().map(|(ti, (tlbl, tr, tc))| {
                                                    let r_v = *tr;
                                                    let c_v = *tc;
                                                    selectable_chip(
                                                        SharedString::from(format!("wm-ng-tpl-{ti}")),
                                                        tlbl.clone(),
                                                        new_grid_rows == r_v && new_grid_cols == c_v,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ui_strings.insert("wm_new_grid_rows".into(), r_v.to_string());
                                                        this.ui_strings.insert("wm_new_grid_cols".into(), c_v.to_string());
                                                        cx.notify();
                                                    }))
                                                })),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(14.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).child(i18n::tr_zh_str("行数 (1-6)：")))
                                                        .child(
                                                            std_button("wm-ng-r-dec", "-", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_rows <= 1)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_rows".into(),
                                                                        new_grid_rows.saturating_sub(1).max(1).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(micro_tag(i18n::tr_zh_fmt_str("{{count}} 行", &[("count", &format!("{}", new_grid_rows))]), true, pal))
                                                        .child(
                                                            std_button("wm-ng-r-inc", "+", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_rows >= 6)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_rows".into(),
                                                                        (new_grid_rows + 1).min(6).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).child(i18n::tr_zh_str("列数 (1-6)：")))
                                                        .child(
                                                            std_button("wm-ng-c-dec", "-", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_cols <= 1)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_cols".into(),
                                                                        new_grid_cols.saturating_sub(1).max(1).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(micro_tag(i18n::tr_zh_fmt_str("{{new_grid_cols}} 列", &[("new_grid_cols", &format!("{}", new_grid_cols))]), true, pal))
                                                        .child(
                                                            std_button("wm-ng-c-inc", "+", BTN_H_COMPACT)
                                                                .outline()
                                                                .disabled(new_grid_cols >= 6)
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert(
                                                                        "wm_new_grid_cols".into(),
                                                                        (new_grid_cols + 1).min(6).to_string(),
                                                                    );
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                                .child(micro_tag(i18n::tr_zh_fmt_str("共 {{v1}} 区", &[("v1", &format!("{}", new_grid_rows * new_grid_cols))]), false, pal)),
                                        )
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .child(div().flex_1().min_w_0().child(Input::new(&wm_new_lay_name_inp).cleanable(true)))
                                                .child(
                                                    std_button("wm-ng-save", i18n::tr_zh_str("创建并启用布局"), BTN_H_STANDARD)
                                                        .flex_shrink_0()
                                                        .primary()
                                                        .icon(t3k_btn_icon("check"))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let raw_n = new_lay_inp_save.read(cx).value().trim().to_string();
                                                            let final_n = if raw_n.is_empty() {
                                                                i18n::tr_zh_fmt_str("自定义网格 {{new_grid_rows}}x{{new_grid_cols}}", &[("new_grid_rows", &format!("{}", new_grid_rows)), ("new_grid_cols", &format!("{}", new_grid_cols))])
                                                            } else {
                                                                raw_n
                                                            };
                                                            let unix_ms = std::time::SystemTime::now()
                                                                .duration_since(std::time::UNIX_EPOCH)
                                                                .map(|d| d.as_millis())
                                                                .unwrap_or(0);
                                                            let new_id = format!("custom_grid_{unix_ms}");
                                                            let new_lay = build_grid_layout_json(
                                                                new_id.clone(),
                                                                final_n.clone(),
                                                                new_grid_rows,
                                                                new_grid_cols,
                                                            );
                                                            let mut next_lays = raw_lays_create.clone();
                                                            next_lays.push(new_lay);
                                                            this.selected_snap_layout_id = new_id.clone();
                                                            this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                            new_lay_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                            write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(new_id));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
                                                                i18n::tr_zh_fmt_str("已创建并启用网格布局「{{final_n}}」", &[("final_n", &format!("{}", final_n))]),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                            }),
                    )
                    // snapZones.excludedApps 应用排除名单卡片
                    .child(
                        elevated_card(pal)
                            .p(px(16.0))
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("SnapZones 排除应用名单 ({{count}})", &[("count", &format!("{}", snap_excluded_apps.len()))])),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("拖动名单中软件的窗口时绝不弹出磁吸分屏热区")),
                                            ),
                                    )
                                    .child(
                                        std_button("wm-snap-excl-pick", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_window_picker_modal(
                                                    "wm_snap_excl",
                                                    i18n::tr_zh_str("选择 SnapZones 排除应用"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .child(div().flex_1().min_w_0().child(Input::new(&wm_snap_excl_inp).cleanable(true)))
                                    .child(
                                        std_button("wm-snap-excl-add", i18n::tr_zh_str("添加排除"), BTN_H_STANDARD)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let norm = normalize_exe_name(&snap_excl_inp_save.read(cx).value());
                                                if norm.is_empty() {
                                                    this.toast_text = Some((i18n::tr_zh_str("请输入要排除的进程名（如 photoshop.exe）"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let mut next = snap_excl_add.clone();
                                                if !next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                                    next.push(norm);
                                                }
                                                snap_excl_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "settings.snapZones.excludedApps", json!(next));
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "snapZones": { "excludedApps": next } } }),
                                                    i18n::tr_zh_str("已更新 SnapZones 排除应用名单"),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!snap_excluded_apps.is_empty(), |card| {
                                card.child(flat_divider(pal)).child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .children(snap_excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                            let app_rm = app.clone();
                                            let list_now = snap_excl_all.clone();
                                            let rm_tip = SharedString::from(i18n::tr_zh_str("移除排除应用"));
                                            let rm_btn = entity_chip_remove_btn(
                                                SharedString::from(format!("wm-snap-excl-del-{i}")),
                                                pal,
                                            )
                                            .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = list_now.clone();
                                                next.retain(|x| !x.eq_ignore_ascii_case(&app_rm));
                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "settings.snapZones.excludedApps", json!(next));
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "snapZones": { "excludedApps": next } } }),
                                                    i18n::tr_zh_str("已从 SnapZones 排除名单移除该应用"),
                                                    "window_manager",
                                                    cx,
                                                );
                                            }));
                                            let icon_el = app_icon_badge(
                                                get_cached_process_icon(&app),
                                                "shield",
                                                16.0,
                                                pal.text_muted,
                                            );
                                            removable_entity_chip_custom_icon(
                                                icon_el, app, true, 220.0, pal, rm_btn,
                                            )
                                        })),
                                )
                            }),
                    )
            })
            // ── TAB 2/3/4: 委托至 settings_pages_wm_tabs.rs（WebView2 经验证架构） ──
            .when_some(custom_tab_el, |col, el| col.child(el))
    }

}
