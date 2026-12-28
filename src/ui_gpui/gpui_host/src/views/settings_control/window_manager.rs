// ─────────────────────────────────────────────────────────────────────────────
// settings_control/window_manager.rs — 窗口管理工作台（分屏布局 / 工作区 / 快捷键）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::collapsible_section_card;
use crate::views::settings_view::SnapZoneRect;
use super::wm_layout_preview::{
    add_free_preview_zone, delete_preview_zone, largest_preview_zone_index,
    render_preview_zone_edge_handle, render_zone_pct_stepper, split_preview_zone,
    WM_CREATE_PREVIEW_ID,
};
use super::wm_layout_support::*;

impl SettingsAppView {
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
            &i18n::tr_zh_str("新布局名称（如：双屏代码 2×2 / 自由画布）"),
            window,
            cx,
        );
        let wm_rename_lay_inp = self.get_or_create_input(
            "wm-rename-layout-name",
            &i18n::tr_zh_str("输入新的布局名称..."),
            window,
            cx,
        );
        if !self.ui_flags.contains_key("wm_rename_lay_enter_sub") {
            let sub = cx.subscribe_in(
                &wm_rename_lay_inp,
                window,
                |this, state, ev: &gpui_kit::component::input::InputEvent, _, cx| {
                    if matches!(ev, gpui_kit::component::input::InputEvent::PressEnter { .. }) {
                        let target = this
                            .ui_strings
                            .get("wm_rename_lay_target")
                            .cloned()
                            .unwrap_or_default();
                        let value = state.read(cx).value().trim().to_string();
                        this.apply_wm_layout_rename(&target, &value, cx);
                    }
                },
            );
            self._subscriptions.push(sub);
            self.ui_flags.insert("wm_rename_lay_enter_sub".into(), true);
        }
        // 区块 X/Y/宽/高 百分比手动编辑输入框（回车或失焦提交）
        let wm_zone_w_inp = self.get_or_create_input("wm-zone-w-input", "0%", window, cx);
        let wm_zone_h_inp = self.get_or_create_input("wm-zone-h-input", "0%", window, cx);
        let wm_zone_x_inp = self.get_or_create_input("wm-zone-x-input", "0%", window, cx);
        let wm_zone_y_inp = self.get_or_create_input("wm-zone-y-input", "0%", window, cx);
        if !self.ui_flags.contains_key("wm_zone_pct_inputs_sub") {
            for (field, inp) in [
                ("w", &wm_zone_w_inp),
                ("h", &wm_zone_h_inp),
                ("x", &wm_zone_x_inp),
                ("y", &wm_zone_y_inp),
            ] {
                let sub = cx.subscribe_in(
                    inp,
                    window,
                    move |this,
                          state,
                          ev: &gpui_kit::component::input::InputEvent,
                          window,
                          cx| {
                        if matches!(
                            ev,
                            gpui_kit::component::input::InputEvent::PressEnter { .. }
                                | gpui_kit::component::input::InputEvent::Blur
                        ) {
                            let raw = state.read(cx).value().to_string();
                            this.commit_wm_zone_pct_input(field, &raw, window, cx);
                        }
                    },
                );
                self._subscriptions.push(sub);
            }
            self.ui_flags
                .insert("wm_zone_pct_inputs_sub".into(), true);
        }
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
        let global_zone_gap_px = resolve_snap_zone_gap_px(wm_dom);
        let exe_available = wm_dom
            .and_then(|d| d.get("exeAvailable"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let raw_layouts_opt = wm_dom.and_then(extract_snap_layouts_array);
        let layouts_array_loaded = raw_layouts_opt.is_some();
        let raw_layouts: Vec<Value> = raw_layouts_opt.cloned().unwrap_or_default();
        // 仅在 domain 尚未加载时展示演示模板；已加载的 layouts 数组（含空数组）为权威状态，
        // 用户删除全部布局后不再回退演示数据制造“删不掉”的假象。
        let layouts: Vec<SnapLayoutModel> = if layouts_array_loaded {
            raw_layouts
                .iter()
                .map(|l| SnapLayoutModel {
                    id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    name: l.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| i18n::tr_zh_str("未命名布局")),
                    zones: resolve_snap_layout_zones(l),
                })
                .filter(|l| !l.zones.is_empty())
                .collect()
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

        let domain_active_layout_id = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/activeLayoutId")
                    .or_else(|| d.pointer("/snapZones/activeLayoutId"))
            })
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let selected_layout_exists = layouts
            .iter()
            .any(|l| l.id == self.selected_snap_layout_id);
        let effective_active_id = if !bound_layout_id.is_empty() {
            bound_layout_id.clone()
        } else if selected_layout_exists {
            self.selected_snap_layout_id.clone()
        } else if !domain_active_layout_id.is_empty()
            && layouts.iter().any(|l| l.id == domain_active_layout_id)
        {
            // 删除当前布局后宿主已回退 activeLayoutId（前一个布局）；UI 选中态失效时据此恢复高亮
            domain_active_layout_id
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
            .unwrap_or(1)
            .clamp(1, 6);
        let new_grid_cols = self
            .ui_strings
            .get("wm_new_grid_cols")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 6);
        let new_layout_is_free = self
            .ui_strings
            .get("wm_new_layout_kind")
            .map(|s| s == "free")
            .unwrap_or(false);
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
                                                        .child(
                                                            i18n::tr_zh_str("未检测到 WindowKit 引擎组件 (Tools3000_WindowKit.exe)")
                                                                .replace("Tools3000_WindowKit.exe", "Tools3000_Overlay.exe"),
                                                        ),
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
                    if is_narrow { 400.0 } else { 600.0 },
                    350.0,
                );
                let mon_for_edit = sel_mon_id.clone();
                let vd_for_edit = sel_vd_id.clone();
                let lay_for_edit = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let bkey_reset = binding_key.clone();
                let bindings_reset = monitor_bindings.clone();
                let raw_lays_create = raw_layouts.clone();
                let raw_lays_del = raw_layouts.clone();
                let bindings_del = monitor_bindings.clone();
                let new_lay_inp_save = wm_new_lay_name_inp.clone();
                let active_lay_id_ops = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let active_lay_name_ops = active_layout.as_ref().map(|l| l.name.clone()).unwrap_or_default();
                // 新建布局模式下，预览显示器实时展示待创建布局（可被右侧「布局操作」列直接编辑，未创建前不落盘）
                let create_preview_layout_json: Option<Value> = if new_grid_open {
                    Some(
                        self.ui_values
                            .get("wm_new_preview_layout")
                            .cloned()
                            .unwrap_or_else(|| {
                                build_wm_new_preview_layout(
                                    new_grid_rows,
                                    new_grid_cols,
                                    new_layout_is_free,
                                    global_zone_gap_px,
                                )
                            }),
                    )
                } else {
                    None
                };
                let preview_zones_all: Vec<SnapZoneRect> = if new_grid_open {
                    create_preview_layout_json
                        .as_ref()
                        .map(resolve_snap_layout_zones)
                        .unwrap_or_default()
                } else {
                    active_layout
                        .as_ref()
                        .map(|l| l.zones.clone())
                        .unwrap_or_default()
                };
                // 切换任意布局后默认选中第一个区块，避免沿用上一个布局的选中下标
                let sel_owner = if new_grid_open { WM_CREATE_PREVIEW_ID.to_string() } else { active_lay_id_ops.clone() };
                let sel_owner_changed = self.ui_strings.get("wm_preview_sel_owner").map(String::as_str) != Some(sel_owner.as_str());
                if sel_owner_changed {
                    self.ui_strings.insert("wm_preview_sel_owner".into(), sel_owner);
                    self.ui_values.remove("wm_preview_sel");
                    self.ui_values.remove("wm_preview_drag");
                }
                let selected_preview_zone = if sel_owner_changed {
                    (!preview_zones_all.is_empty()).then_some(0)
                } else {
                    self.ui_values.get("wm_preview_sel").and_then(Value::as_u64).map(|v| v as usize).filter(|i| *i < preview_zones_all.len()).or_else(|| (!preview_zones_all.is_empty()).then_some(0))
                };
                let preview_free_mode = *self.ui_flags.get("wm_preview_free_mode").unwrap_or(&false);
                let active_raw_layout_opt = raw_layouts
                    .iter()
                    .find(|l| l.get("id").and_then(Value::as_str) == Some(active_lay_id_ops.as_str()))
                    .cloned()
                    .or_else(|| {
                        active_layout.as_ref().map(|l| {
                            let zones: Vec<Value> = l
                                .zones
                                .iter()
                                .enumerate()
                                .map(|(i, z)| {
                                    json!({
                                        "id": i,
                                        "x": z.x_pct,
                                        "y": z.y_pct,
                                        "w": z.w_pct,
                                        "h": z.h_pct,
                                    })
                                })
                                .collect();
                            json!({
                                "id": l.id,
                                "name": l.name,
                                "type": "canvas",
                                "builtin": l.id.starts_with("template_"),
                                "zoneCount": l.zones.len(),
                                "zones": zones,
                            })
                        })
                    });
                let preview_template_opt: Option<Value> = if new_grid_open {
                    create_preview_layout_json.clone()
                } else {
                    active_raw_layout_opt.clone()
                };
                let preview_layout_id = if new_grid_open {
                    WM_CREATE_PREVIEW_ID.to_string()
                } else {
                    active_lay_id_ops.clone()
                };
                let preview_free_mode_effective = if new_grid_open {
                    new_layout_is_free
                } else {
                    preview_free_mode
                };
                let preview_layout: Option<SnapLayoutModel> = if new_grid_open {
                    Some(SnapLayoutModel {
                        id: WM_CREATE_PREVIEW_ID.into(),
                        name: String::new(),
                        zones: preview_zones_all.clone(),
                    })
                } else {
                    active_layout.clone()
                };
                let active_lay_friendly = active_layout
                    .as_ref()
                    .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                    .unwrap_or_else(|| {
                        if layouts.is_empty() {
                            i18n::tr_zh_str("无布局")
                        } else {
                            i18n::tr_zh_str("主次三栏")
                        }
                    });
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
                    "edge" | "top_edge" => i18n::tr_zh_str("拖动窗口贴近屏幕边缘即可自动吸附热区，点击下方缩略卡片实时切换"),
                    "always" => i18n::t_or_str(
                        "windowManager.snapTriggerAlwaysHint",
                        "直接拖动任意窗口即可自动展开吸附热区，点击下方缩略卡片实时切换",
                        "Drag any window directly to show snap zones automatically; click thumbnails below to switch layouts",
                    ),
                    _ => i18n::tr_zh_str("拖动窗口按住 Shift 即可吸附热区，点击下方缩略卡片实时切换"),
                };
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
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_fmt_str("共 {{count}} 套分屏模板", &[("count", &format!("{}", layouts.len()))])),
                                                    ),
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
                                                                    i18n::tr_zh_fmt_str("{{vname}} (当前)", &[("vname", &vname.to_string())])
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
                                                                    i18n::tr_zh_fmt_str("当前生效：{{scope_summary}} · 跟随全局默认布局", &[("scope_summary", &scope_summary.to_string())])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("当前生效：{{scope_summary}} · 已独立绑定「{{bound_lay_friendly}}」", &[("scope_summary", &scope_summary.to_string()), ("bound_lay_friendly", &bound_lay_friendly.to_string())])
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
                            // 可视化迷你缩略图布局画廊（置于显示器上方，含末尾「新建布局」卡片）
                            .child({
                                let bkey_clk_base = binding_key.clone();
                                let binds_clk_base = monitor_bindings.clone();
                                let has_mon_or_vd = !monitors.is_empty() || per_vd_enabled;
                                let rename_lay_target = self
                                    .ui_strings
                                    .get("wm_rename_lay_target")
                                    .cloned()
                                    .unwrap_or_default();
                                let hovered_lay_target = self
                                    .ui_strings
                                    .get("wm_hover_lay_id")
                                    .cloned()
                                    .unwrap_or_default();
                                h_dir()
                                    .w_full()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(layouts.clone().into_iter().map(|lay| {
                                        let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                        // 新建布局面板展开时只高亮「新建布局」卡片，避免当前布局与新建入口同时点亮造成误判
                                        let active_visual = active && !new_grid_open;
                                        let lid = lay.id.clone();
                                        let lid_for_rename = lay.id.clone();
                                        let lid_for_dup = lay.id.clone();
                                        let lid_for_hover = lay.id.clone();
                                        let card_is_builtin = raw_layouts
                                            .iter()
                                            .find(|r| r.get("id").and_then(Value::as_str) == Some(lay.id.as_str()))
                                            .and_then(|r| r.get("builtin").or_else(|| r.get("builtIn")).and_then(Value::as_bool))
                                            .unwrap_or_else(|| lay.id.starts_with("template_"));
                                        let show_card_actions = active_visual || hovered_lay_target == lay.id;
                                        let raw_name_for_rename = lay.name.clone();
                                        let raw_name_for_dup = lay.name.clone();
                                        let friendly = friendly_snap_layout_name(&lay.name, lay.zones.len());
                                        let friendly_click = friendly.clone();
                                        let zone_cnt = lay.zones.len();
                                        let bkey_c = bkey_clk_base.clone();
                                        let binds_c = binds_clk_base.clone();
                                        let raw_lay_for_thumb = raw_layouts
                                            .iter()
                                            .find(|r| r.get("id").and_then(Value::as_str) == Some(lay.id.as_str()));
                                        let lay_gap_px = effective_snap_layout_gap_px(raw_lay_for_thumb, global_zone_gap_px);
                                        let thumb = render_mini_snap_thumbnail(&lay, active_visual, pal, lay_gap_px);
                                        let is_renaming = !card_is_builtin
                                            && rename_lay_open
                                            && !new_grid_open
                                            && rename_lay_target == lay.id;
                                        let (card_info, card_actions): (Div, Option<Div>) = if is_renaming {
                                            let rename_inp_card = wm_rename_lay_inp.clone();
                                            let rename_inp_save_card = wm_rename_lay_inp.clone();
                                            let ok_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-rename-ok-{}", lay.id)),
                                                "check",
                                                SharedString::from(i18n::tr_zh_str("保存名称")),
                                                true,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let target = this
                                                    .ui_strings
                                                    .get("wm_rename_lay_target")
                                                    .cloned()
                                                    .unwrap_or_default();
                                                let value = rename_inp_save_card.read(cx).value().trim().to_string();
                                                this.apply_wm_layout_rename(&target, &value, cx);
                                            }));
                                            let cancel_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-rename-cancel-{}", lay.id)),
                                                "x",
                                                SharedString::from(i18n::tr_zh_str("取消")),
                                                false,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                this.ui_strings.remove("wm_rename_lay_target");
                                                cx.notify();
                                            }));
                                            (
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div().w_full().min_w_0().child(
                                                            t3k_input(&rename_inp_card, BTN_H_COMPACT)
                                                                .cleanable(false),
                                                        ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .child(ok_btn)
                                                            .child(cancel_btn),
                                                    ),
                                                None,
                                            )
                                        } else {
                                            let rename_inp_open_card = wm_rename_lay_inp.clone();
                                            let rename_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-rename-{}", lay.id)),
                                                "pencil",
                                                SharedString::from(i18n::tr_zh_str("重命名")),
                                                active_visual,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_strings
                                                    .insert("wm_rename_lay_target".into(), lid_for_rename.clone());
                                                this.ui_flags.insert("wm_rename_lay_open".into(), true);
                                                this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                rename_inp_open_card.update(cx, |s, cx| {
                                                    s.set_value(raw_name_for_rename.clone(), window, cx);
                                                    s.focus(window, cx);
                                                });
                                                cx.notify();
                                            }));
                                            let dup_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-dup-{}", lay.id)),
                                                "copy",
                                                SharedString::from(i18n::tr_zh_str("复制副本")),
                                                active_visual,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.duplicate_wm_layout(&lid_for_dup, &raw_name_for_dup, cx);
                                            }));
                                            let actions_overlay = v_flex()
                                                .absolute()
                                                .right(px(4.0))
                                                .top(px(4.0))
                                                .items_center()
                                                .gap(px(2.0))
                                                .when(!card_is_builtin, |r| r.child(rename_btn))
                                                .child(dup_btn);
                                            (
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
                                                            if active_visual { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM },
                                                            if active_visual { pal.accent_text } else { pal.text_primary },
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
                                                if show_card_actions { Some(actions_overlay) } else { None },
                                            )
                                        };
                                        let mut card = v_flex()
                                            .relative()
                                            .id(SharedString::from(format!("snap-lay-{}", lay.id)))
                                            .min_w(px(118.0))
                                            .max_w(px(156.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if active_visual { pal.accent_soft } else { pal.surface_elevated })
                                            .border_1()
                                            .border_color(if active_visual { pal.accent } else { pal.border_hairline })
                                            .when(!active_visual, |el| el.hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent)))
                                            .on_hover(cx.listener(move |this, entered: &bool, _, cx| {
                                                let key = "wm_hover_lay_id";
                                                let cur = this.ui_strings.get(key).cloned().unwrap_or_default();
                                                if *entered {
                                                    if cur != lid_for_hover {
                                                        this.ui_strings.insert(key.into(), lid_for_hover.clone());
                                                        cx.notify();
                                                    }
                                                } else if cur == lid_for_hover {
                                                    this.ui_strings.remove(key);
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_snap_layout_id = lid.clone();
                                                this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                this.ui_strings.remove("wm_rename_lay_target");
                                                this.ui_values.remove("wm_preview_sel");
                                                this.ui_values.remove("wm_preview_drag");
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
                                                    i18n::tr_zh_fmt_str("已切换分屏布局：{{friendly_click}}", &[("friendly_click", &friendly_click.to_string())]),
                                                    "window_manager",
                                                    cx,
                                                );
                                                cx.notify();
                                            }))
                                            .child(thumb)
                                            .child(card_info);
                                        if let Some(actions) = card_actions {
                                            card = card.child(actions);
                                        }
                                        card
                                    }))
                                    // 画廊末尾：新建布局卡片（支持网格与自由画布）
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
                                            .hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = !new_grid_open;
                                                if next {
                                                    // 进入新建模式默认展示空白区块（1×1 网格），并重置为网格类型
                                                    this.ui_strings.insert("wm_new_grid_rows".into(), "1".into());
                                                    this.ui_strings.insert("wm_new_grid_cols".into(), "1".into());
                                                    this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                    this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                    this.reset_wm_new_preview_layout(1, 1, false, global_zone_gap_px, cx);
                                                }
                                                this.ui_flags.insert("wm_new_grid_open".into(), next);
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
                                                            .child(if new_grid_open { i18n::tr_zh_str("收起创建") } else { i18n::tr_zh_str("新建布局") }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("网格 / 自由画布")),
                                                    ),
                                            ),
                                    )
                            })
                            // 显示器预览舞台 + 外侧布局操作列（位于「磁吸分屏布局」卡片内部，所见即所得）
                            .child({
                        let usable_h = (stage_h - 10.0).max(60.0);
                        // 将布局真实间距像素按当前显示器物理分辨率等比映射到预览舞台，实时反映全局/布局间距设置
                        let active_gap_px = if new_grid_open {
                            global_zone_gap_px
                        } else {
                            effective_snap_layout_gap_px(active_raw_layout_opt.as_ref(), global_zone_gap_px)
                        };
                        let stage_gap_px = scale_gap_to_preview_px(active_gap_px, stage_w, sel_mon_phys_w as f32);
                        // 内置布局只读展示；新建布局预览可直接编辑临时布局
                        let preview_readonly = !new_grid_open && active_is_builtin;
                        let zones_canvas = div()
                            .relative()
                            .w(px(stage_w))
                            .h(px(usable_h))
                            .when(preview_layout.is_none(), |stage| {
                                stage.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("暂无数据")),
                                )
                            })
                            .when_some(preview_layout.clone(), |stage, lay| {
                                let snapshot_base = lay.zones.clone();
                                let lid_base = preview_layout_id.clone();
                                let tpl_base = preview_template_opt.clone();
                                let selected_base = selected_preview_zone;
                                stage.children(lay.zones.into_iter().enumerate().map(|(zi, z)| {
                                    let (x, y, w, h) = preview_zone_rect_px(&z, stage_w, usable_h, stage_gap_px, 12.0);
                                    let pct_w = (z.w_pct * 100.0).round() as u32;
                                    let pct_h = (z.h_pct * 100.0).round() as u32;
                                    let show_dim = w >= 82.0 && h >= 58.0;
                                    // 内置布局与新建预览只读展示，不显示选中高亮与可编辑光标
                                    let selected = !preview_readonly && selected_base == Some(zi);
                                    let zone_bg = if selected {
                                        if pal.dark {
                                            hex_alpha(pal.accent_hex, 0x3A)
                                        } else {
                                            hex_alpha(pal.accent_hex, 0x18)
                                        }
                                    } else if pal.dark {
                                        hex_alpha(pal.accent_hex, 0x22)
                                    } else {
                                        hex_alpha(0xFFFFFF, 0xDE)
                                    };
                                    let lid_start = lid_base.clone();
                                    let tpl_start = tpl_base.clone();
                                    let snap_start = snapshot_base.clone();
                                    let mut zone_el = div()
                                        .absolute()
                                        .left(px(x))
                                        .top(px(y))
                                        .w(px(w))
                                        .h(px(h))
                                        .rounded(px(7.0))
                                        .bg(zone_bg)
                                        .border_1()
                                        .border_color(if selected { pal.accent } else { pal.accent_border })
                                        .when(!preview_readonly, |d| d.cursor_move())
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                if preview_readonly {
                                                    return;
                                                }
                                                this.ui_values.insert("wm_preview_sel".into(), json!(zi));
                                                // 编辑模式下直接拖动区块即可改变 X/Y 位置（网格/自由布局均支持）
                                                if let Some(tpl) = tpl_start.as_ref() {
                                                    let orig: Vec<Value> = snap_start
                                                        .iter()
                                                        .map(|zz| json!([zz.x_pct, zz.y_pct, zz.w_pct, zz.h_pct]))
                                                        .collect();
                                                    let start_x: f32 = ev.position.x.into();
                                                    let start_y: f32 = ev.position.y.into();
                                                    this.ui_values.insert(
                                                        "wm_preview_drag".into(),
                                                        json!({
                                                            "layoutId": lid_start,
                                                            "edge": "move",
                                                            "freeMode": preview_free_mode_effective,
                                                            "zoneIdx": zi,
                                                            "startX": start_x,
                                                            "startY": start_y,
                                                            "stageW": stage_w,
                                                            "stageH": usable_h,
                                                            "origZones": orig,
                                                            "template": tpl,
                                                        }),
                                                    );
                                                }
                                                cx.notify();
                                            }),
                                        )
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
                                        });
                                    if !preview_readonly
                                        && let Some(tpl) = tpl_base.as_ref() {
                                            for edge in ["left", "right", "top", "bottom"] {
                                                zone_el = zone_el.child(render_preview_zone_edge_handle(
                                                    edge,
                                                    zi,
                                                    lid_base.clone(),
                                                    tpl.clone(),
                                                    snapshot_base.clone(),
                                                    stage_w,
                                                    usable_h,
                                                    selected,
                                                    preview_free_mode_effective,
                                                    pal,
                                                    cx,
                                                ));
                                            }
                                        }
                                    zone_el
                                }))
                            });
                        let monitor_el = div()
                            .w(px(stage_w + 10.0))
                            .flex_shrink_0()
                            .child(aluminum_monitor_mockup(
                                stage_w,
                                stage_h,
                                Some(i18n::tr_zh_fmt_str("{{sel_mon_name}} 实际比例 · {{sel_mon_phys_w}}×{{sel_mon_phys_h}} ({{sel_mon_aspect}})", &[("sel_mon_name", &sel_mon_name.to_string()), ("sel_mon_phys_w", &format!("{}", sel_mon_phys_w)), ("sel_mon_phys_h", &format!("{}", sel_mon_phys_h)), ("sel_mon_aspect", &sel_mon_aspect.to_string())])),
                                zones_canvas,
                                pal,
                            ));

                        let selected_zone_rect = selected_preview_zone
                            .and_then(|i| preview_zones_all.get(i).cloned());
                        // 同步选中区块的百分比到可手动编辑输入框，并记录本次提交上下文
                        if let Some(zone) = selected_zone_rect.as_ref() {
                            let pw = format!("{}%", (zone.w_pct * 100.0).round() as i32);
                            let ph = format!("{}%", (zone.h_pct * 100.0).round() as i32);
                            let px_val = format!("{}%", (zone.x_pct * 100.0).round() as i32);
                            let py_val = format!("{}%", (zone.y_pct * 100.0).round() as i32);
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-w-input",
                                &pw,
                                &wm_zone_w_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-h-input",
                                &ph,
                                &wm_zone_h_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-x-input",
                                &px_val,
                                &wm_zone_x_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-y-input",
                                &py_val,
                                &wm_zone_y_inp,
                                window,
                                cx,
                            );
                            if let Some(zi) = selected_preview_zone {
                                let zones_ctx: Vec<Value> = preview_zones_all
                                    .iter()
                                    .map(|z| {
                                        json!([z.x_pct, z.y_pct, z.w_pct, z.h_pct])
                                    })
                                    .collect();
                                self.ui_values.insert(
                                    "wm_zone_pct_ctx".into(),
                                    json!({
                                        "layoutId": preview_layout_id,
                                        "zoneIdx": zi,
                                        "template": preview_template_opt.clone().unwrap_or(Value::Null),
                                        "zones": zones_ctx,
                                    }),
                                );
                            }
                        } else {
                            self.ui_values.remove("wm_zone_pct_ctx");
                        }
                        let zone_count = preview_zones_all.len();
                        let can_edit_layout = preview_template_opt.is_some();
                        let can_delete_zone = selected_preview_zone.is_some()
                            && zone_count > 1
                            && can_edit_layout;

                        let add_zones = preview_zones_all.clone();
                        let add_raw = raw_layouts.clone();
                        let add_lid = preview_layout_id.clone();
                        let add_tpl = preview_template_opt.clone();
                        let lr_zones = preview_zones_all.clone();
                        let lr_raw = raw_layouts.clone();
                        let lr_lid = preview_layout_id.clone();
                        let lr_tpl = preview_template_opt.clone();
                        let lr_sel = selected_preview_zone;
                        let tb_zones = preview_zones_all.clone();
                        let tb_raw = raw_layouts.clone();
                        let tb_lid = preview_layout_id.clone();
                        let tb_tpl = preview_template_opt.clone();
                        let tb_sel = selected_preview_zone;
                        let del_zones = preview_zones_all.clone();
                        let del_raw = raw_layouts.clone();
                        let del_lid = preview_layout_id.clone();
                        let del_tpl = preview_template_opt.clone();
                        let del_sel = selected_preview_zone;
                        let layout_del_lays = raw_lays_del.clone();
                        let layout_del_bindings = bindings_del.clone();
                        let layout_del_id = active_lay_id_ops.clone();
                        let layout_del_name = active_lay_name_ops.clone();
                        let pct_zones = preview_zones_all.clone();
                        let pct_raw = raw_layouts.clone();
                        let pct_lid = preview_layout_id.clone();
                        let pct_tpl = preview_template_opt.clone();

                        let panel_col = v_flex()
                            .when(is_narrow, |d| d.w_full())
                            .when(!is_narrow, |d| d.w(px(236.0)).flex_shrink_0())
                            .p(px(12.0))
                            .gap(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("布局操作")),
                                    )
                                    .when(new_grid_open || !active_is_builtin, |row| {
                                        row.when_some(selected_preview_zone, |r, zi| {
                                            r.child(micro_tag(format!("#{}", zi + 1), true, pal))
                                        })
                                    }),
                            )
                            // 内置布局只读：仅显示下方布局级操作（重命名 / 复制副本 / 删除），隐藏区块编辑控件
                            .when(new_grid_open || !active_is_builtin, |col_edit| {
                                col_edit
                            .child(
                                segmented_track(pal)
                                    .w_full()
                                    .child(
                                        segmented_item(
                                            "wm-preview-mode-grid",
                                            i18n::tr_zh_str("网格布局"),
                                            !preview_free_mode_effective,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if new_grid_open {
                                                this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                            } else {
                                                this.ui_flags.insert("wm_preview_free_mode".into(), false);
                                                this.ui_values.remove("wm_preview_drag");
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "wm-preview-mode-free",
                                            i18n::tr_zh_str("自由布局"),
                                            preview_free_mode_effective,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if new_grid_open {
                                                this.ui_strings.insert("wm_new_layout_kind".into(), "free".into());
                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, true, global_zone_gap_px, cx);
                                            } else {
                                                this.ui_flags.insert("wm_preview_free_mode".into(), true);
                                                cx.notify();
                                            }
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .whitespace_normal()
                                    .child(if preview_free_mode_effective {
                                        i18n::tr_zh_str("拖动区块可移动位置，拖四边或百分比按钮调整大小")
                                    } else {
                                        i18n::tr_zh_str("点击区块选中，拖动边缘联动调整大小，或用百分比按钮微调")
                                    }),
                            )
                            .child(
                                std_button(
                                    "wm-preview-add-zone",
                                    i18n::tr_zh_str("添加区块"),
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .w_full()
                                .icon(t3k_btn_icon("plus"))
                                .disabled(!can_edit_layout)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(tpl) = add_tpl.as_ref() else { return; };
                                    let mut next = add_zones.clone();
                                    let new_sel = add_free_preview_zone(&mut next);
                                    this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                    // 保持当前布局模式（网格布局下添加区块不自动切到自由布局）
                                    this.apply_wm_preview_zones(&add_raw, &add_lid, tpl, &next, cx);
                                })),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "wm-zone-split-lr",
                                            i18n::tr_zh_str("左右拆分"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_1()
                                        .icon(t3k_btn_icon("plus"))
                                        .disabled(!can_edit_layout)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let (Some(tpl), true) = (lr_tpl.as_ref(), !lr_zones.is_empty()) else { return; };
                                            let idx = lr_sel.unwrap_or_else(|| largest_preview_zone_index(&lr_zones));
                                            let mut next = lr_zones.clone();
                                            if let Some(new_sel) = split_preview_zone(&mut next, idx, true) {
                                                this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                                this.apply_wm_preview_zones(&lr_raw, &lr_lid, tpl, &next, cx);
                                            }
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "wm-zone-split-tb",
                                            i18n::tr_zh_str("上下拆分"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_1()
                                        .icon(t3k_btn_icon("plus"))
                                        .disabled(!can_edit_layout)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let (Some(tpl), true) = (tb_tpl.as_ref(), !tb_zones.is_empty()) else { return; };
                                            let idx = tb_sel.unwrap_or_else(|| largest_preview_zone_index(&tb_zones));
                                            let mut next = tb_zones.clone();
                                            if let Some(new_sel) = split_preview_zone(&mut next, idx, false) {
                                                this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                                this.apply_wm_preview_zones(&tb_raw, &tb_lid, tpl, &next, cx);
                                            }
                                        })),
                                    ),
                            )
                            .child(flat_divider(pal))
                            .when_some(selected_zone_rect, |col_el, zone| {
                                let zi = selected_preview_zone.unwrap_or(0);
                                let pct_w = (zone.w_pct * 100.0).round() as i32;
                                let pct_h = (zone.h_pct * 100.0).round() as i32;
                                let pct_x = (zone.x_pct * 100.0).round() as i32;
                                let pct_y = (zone.y_pct * 100.0).round() as i32;
                                col_el.child(
                                    v_flex()
                                        .w_full()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(format!(
                                                            "{} #{}",
                                                            i18n::tr_zh_str("选中区块"),
                                                            zi + 1
                                                        )),
                                                ),
                                        )
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-w",
                                            "w",
                                            &i18n::tr_zh_str("宽"),
                                            pct_w,
                                            wm_zone_w_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-h",
                                            "h",
                                            &i18n::tr_zh_str("高"),
                                            pct_h,
                                            wm_zone_h_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-x",
                                            "x",
                                            "X",
                                            pct_x,
                                            wm_zone_x_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-y",
                                            "y",
                                            "Y",
                                            pct_y,
                                            wm_zone_y_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        )),
                                )
                            })
                            .child(
                                std_button(
                                    "wm-zone-del-btn",
                                    i18n::tr_zh_str("删除区块"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .w_full()
                                .icon(t3k_btn_icon("trash-2"))
                                .disabled(!can_delete_zone)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let (Some(tpl), Some(idx)) = (del_tpl.as_ref(), del_sel) else { return; };
                                    let mut next = del_zones.clone();
                                    if delete_preview_zone(&mut next, idx) {
                                        let new_sel = idx.min(next.len().saturating_sub(1));
                                        this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                        this.apply_wm_preview_zones(&del_raw, &del_lid, tpl, &next, cx);
                                    }
                                })),
                            )
                            })
                            .when(!active_lay_id_ops.is_empty() && !new_grid_open, |col_del| {
                                col_del
                                    .child(flat_divider(pal))
                                    .child(
                                        std_button(
                                            "wm-lay-del-btn",
                                            i18n::tr_zh_str("删除布局"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .w_full()
                                        .icon(t3k_btn_icon("trash-2"))
                                        .disabled(active_is_builtin)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if active_is_builtin {
                                                return;
                                            }
                                            let (next_lays, next_bindings, fallback_id) =
                                                remove_snap_layout_state(
                                                    &layout_del_lays,
                                                    &layout_del_bindings,
                                                    &layout_del_id,
                                                );
                                            // 仅在确认弹窗点击「确定」后才通过宿主提交删除；取消时保持当前布局列表与选中态不变
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("删除布局"),
                                                i18n::tr_zh_fmt_str(
                                                    "确定要删除分屏布局「{{aname}}」吗？删除后绑定此布局的屏幕将回退默认布局。",
                                                    &[("aname", &layout_del_name.to_string())],
                                                ),
                                                i18n::tr_zh_str("确认删除"),
                                                true,
                                                "windowManager.updateSettings",
                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "monitorBindings": Value::Object(next_bindings), "activeLayoutId": fallback_id } } }),
                                                i18n::tr_zh_fmt_str(
                                                    "已删除分屏布局「{{aname}}」",
                                                    &[("aname", &layout_del_name.to_string())],
                                                ),
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                    )
                                    .when(active_is_builtin, |c| {
                                        c.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .whitespace_normal()
                                                .child(i18n::tr_zh_str("内置布局不可删除，可复制副本后删除")),
                                        )
                                    })
                            });

                        // 内置布局只读不显示右侧区块编辑面板；新建布局预览与自定义布局显示「布局操作」
                        let show_ops_panel = preview_layout.is_some() && (new_grid_open || !active_is_builtin);
                        if is_narrow {
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(px(12.0))
                                .child(monitor_el)
                                .when(show_ops_panel, |col_el| col_el.child(panel_col))
                        } else {
                            // 左右等宽弹性占位：显示器始终在整行水平居中 + 垂直居中，布局操作列固定贴最右侧
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(px(18.0))
                                .child(div().flex_1().min_w_0())
                                .child(monitor_el)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .justify_end()
                                        .when(show_ops_panel, |slot| slot.child(panel_col)),
                                )
                        }
                    })
                            // 新建布局面板：支持网格快捷模板（行列 1..6）与自由画布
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
                                            div().w_full().min_w_0().child(
                                                t3k_input(&wm_new_lay_name_inp, BTN_H_STANDARD)
                                                    .cleanable(true),
                                            ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(8.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("布局类型：")),
                                                )
                                                .child(
                                                    segmented_track(pal)
                                                        .child(
                                                            segmented_item(
                                                                "wm-new-kind-grid",
                                                                i18n::tr_zh_str("网格布局"),
                                                                !new_layout_is_free,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                                            })),
                                                        )
                                                        .child(
                                                            segmented_item(
                                                                "wm-new-kind-free",
                                                                i18n::tr_zh_str("自由布局"),
                                                                new_layout_is_free,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_strings.insert("wm_new_layout_kind".into(), "free".into());
                                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, true, global_zone_gap_px, cx);
                                                            })),
                                                        ),
                                                ),
                                        )
                                        .when(new_layout_is_free, |panel| {
                                            panel.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .px(px(10.0))
                                                    .py(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .whitespace_normal()
                                                    .child(i18n::tr_zh_str("空白画布：创建后可在预览中直接添加区块、拖动位置并调整每块百分比")),
                                            )
                                        })
                                        .when(!new_layout_is_free, |panel| {
                                            panel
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
                                                                this.reset_wm_new_preview_layout(r_v, c_v, false, global_zone_gap_px, cx);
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
                                                                            let next_rows = new_grid_rows.saturating_sub(1).max(1);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_rows".into(),
                                                                                next_rows.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(next_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                )
                                                                .child(micro_tag(i18n::tr_zh_fmt_str("{{count}} 行", &[("count", &format!("{}", new_grid_rows))]), true, pal))
                                                                .child(
                                                                    std_button("wm-ng-r-inc", "+", BTN_H_COMPACT)
                                                                        .outline()
                                                                        .disabled(new_grid_rows >= 6)
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let next_rows = (new_grid_rows + 1).min(6);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_rows".into(),
                                                                                next_rows.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(next_rows, new_grid_cols, false, global_zone_gap_px, cx);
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
                                                                            let next_cols = new_grid_cols.saturating_sub(1).max(1);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_cols".into(),
                                                                                next_cols.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(new_grid_rows, next_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                )
                                                                .child(micro_tag(i18n::tr_zh_fmt_str("{{new_grid_cols}} 列", &[("new_grid_cols", &format!("{}", new_grid_cols))]), true, pal))
                                                                .child(
                                                                    std_button("wm-ng-c-inc", "+", BTN_H_COMPACT)
                                                                        .outline()
                                                                        .disabled(new_grid_cols >= 6)
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let next_cols = (new_grid_cols + 1).min(6);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_cols".into(),
                                                                                next_cols.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(new_grid_rows, next_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                ),
                                                        )
                                                        .child(micro_tag(i18n::tr_zh_fmt_str("共 {{v1}} 区", &[("v1", &format!("{}", new_grid_rows * new_grid_cols))]), false, pal)),
                                                )
                                        })
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .justify_end()
                                                .child(
                                                    std_button("wm-ng-save", i18n::tr_zh_str("创建并启用布局"), BTN_H_STANDARD)
                                                        .flex_shrink_0()
                                                        .primary()
                                                        .icon(t3k_btn_icon("check"))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let raw_n = new_lay_inp_save.read(cx).value().trim().to_string();
                                                            let final_n = if raw_n.is_empty() {
                                                                if new_layout_is_free {
                                                                    i18n::tr_zh_str("自定义画布")
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("自定义网格 {{new_grid_rows}}x{{new_grid_cols}}", &[("new_grid_rows", &format!("{}", new_grid_rows)), ("new_grid_cols", &format!("{}", new_grid_cols))])
                                                                }
                                                            } else {
                                                                raw_n
                                                            };
                                                            let unix_ms = std::time::SystemTime::now()
                                                                .duration_since(std::time::UNIX_EPOCH)
                                                                .map(|d| d.as_millis())
                                                                .unwrap_or(0);
                                                            let new_id = if new_layout_is_free {
                                                                format!("custom_free_{unix_ms}")
                                                            } else {
                                                                format!("custom_grid_{unix_ms}")
                                                            };
                                                            // 以新建预览区的当前几何为准保存（保留创建期在右侧操作列中做的添加/拆分/百分比调整）
                                                            let mut new_lay = this
                                                                .ui_values
                                                                .get("wm_new_preview_layout")
                                                                .cloned()
                                                                .unwrap_or_else(|| {
                                                                    build_wm_new_preview_layout(
                                                                        new_grid_rows,
                                                                        new_grid_cols,
                                                                        new_layout_is_free,
                                                                        global_zone_gap_px,
                                                                    )
                                                                });
                                                            if let Some(obj) = new_lay.as_object_mut() {
                                                                obj.insert("id".into(), json!(new_id));
                                                                obj.insert("name".into(), json!(final_n));
                                                                obj.insert("builtin".into(), json!(false));
                                                                obj.insert("wheelSwitchEnabled".into(), json!(true));
                                                                obj.insert("gap".into(), json!(global_zone_gap_px.clamp(0, 48)));
                                                                obj.insert("showSpacing".into(), json!(global_zone_gap_px > 0));
                                                            }
                                                            let mut next_lays = raw_lays_create.clone();
                                                            next_lays.push(new_lay);
                                                            this.selected_snap_layout_id = new_id.clone();
                                                            this.ui_values.remove("wm_preview_sel");
                                                            this.ui_values.remove("wm_preview_drag");
                                                            this.ui_values.remove("wm_new_preview_layout");
                                                            this.ui_flags.insert("wm_preview_free_mode".into(), new_layout_is_free);
                                                            this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                            new_lay_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                            write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(new_id));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
                                                                if new_layout_is_free {
                                                                    i18n::tr_zh_fmt_str("已创建并启用自由布局「{{final_n}}」", &[("final_n", &final_n.to_string())])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("已创建并启用网格布局「{{final_n}}」", &[("final_n", &final_n.to_string())])
                                                                },
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                            })
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        this.handle_wm_preview_drag_move(ev, cx);
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_wm_preview_drag(cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_wm_preview_drag(cx);
                        }),
                    )
            })
            // ── TAB 2/3/4: 委托至 settings_pages_wm_tabs.rs（WebView2 经验证架构） ──
            .when_some(custom_tab_el, |col, el| col.child(el))
    }

    /// SnapZones 排除应用名单卡片（独立尾部卡片，固定渲染于 SnapZones 页签全部设置项之后）
    pub(in crate::views::settings_view) fn render_wm_snap_excluded_tail(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.active_page != "window_manager"
            || !(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty())
        {
            return None;
        }
        let snap_excluded_apps: Vec<String> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/snapZones/excludedApps")
                    .or_else(|| d.pointer("/snapZones/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let wm_snap_excl_inp = self.get_or_create_input(
            "wm-snap-excl-input",
            &i18n::tr_zh_str("输入 SnapZones 排除进程名（如 photoshop.exe）"),
            window,
            cx,
        );
        let snap_excl_add = snap_excluded_apps.clone();
        let snap_excl_all = snap_excluded_apps.clone();
        let snap_excl_inp_save = wm_snap_excl_inp.clone();
        let snap_cnt = snap_excluded_apps.len();
        let snap_exp = *self.ui_flags.get("wm_snap_excl_exp").unwrap_or(&false);

        let body: Option<AnyElement> = if snap_exp {
            Some(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(div().flex_1().min_w(px(180.0)).child(t3k_input(&wm_snap_excl_inp, BTN_H_STANDARD).cleanable(true)))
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
                            )
                            .child(
                                std_button("wm-snap-excl-pick", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_STANDARD)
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
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        Some(
            collapsible_section_card(
                "wm-snap-excl-toggle",
                "shield",
                i18n::tr_zh_fmt_str("SnapZones 排除应用名单 ({{count}})", &[("count", &snap_cnt.to_string())]),
                Some(SharedString::from(i18n::tr_zh_str("拖动名单中软件的窗口时绝不弹出磁吸分屏热区"))),
                Some(SharedString::from(fmt_bilingual(
                    "{{count}} 项",
                    "{{count}} items",
                    &[("count", &snap_cnt.to_string())],
                ))),
                snap_exp,
                pal,
                cx.listener(move |this, _, _, cx| {
                    this.ui_flags.insert("wm_snap_excl_exp".into(), !snap_exp);
                    cx.notify();
                }),
                body,
            )
            .into_any_element(),
        )
    }

}
