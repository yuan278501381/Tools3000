// settings_pages_wm_tabs.rs — 窗口管理后 3 个子页签（Workspaces / Quick Switch / 窗口轻工具与热键）
// ─────────────────────────────────────────────────────────────────────────────
// 严格对照经用户验证的 WebView2 WindowManagerPage + WorkspaceWorkbench 信息架构重铸：
//   - Tab 2 (workspaces)   : 顶栏功能头卡（含总开关 + 打开快速中枢） -> 快捷中枢热键卡 -> 严格双视图切换：
//                            视图 A（清爽列表主页：工具栏 + 清场策略 + 快捷快照 + 紧凑卡片最多展示 8 枚芯片）
//                            视图 B（独立面包屑编辑页：真实比例微缩桌面舞台 + 元信息卡 + 默认折叠单行手风琴应用列表）
//   - Tab 3 (quick_switch) : 顶栏功能头卡（含总开关 + 立即体验） -> 双独立轨道卡（含同应用速切热键）
//                            -> 预览/范围/窗口几何标准行卡（记住尺寸行内置「重置位置」）-> 底部 9 枚实体键帽速查卡
//   - Tab 4 (utilities)    : 5 张边界清晰的独立轻工具卡片（置顶 / 透明度 / 任意拖拽含排除名单 / 焦点边框 / 多屏与托盘）
//                            每卡自带开关与联级折叠体 -> 底部 14 项均衡 2 列窗口管理快捷键网格（未启用功能柔灰提示）
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::Ordering;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_settings_model::{
    find_setting_by_id, resolve_domain_value, write_dotted_value,
};

use super::pages_control::{
    format_unix_timestamp, friendly_snap_layout_name, normalize_exe_name, push_control_async,
};
use super::{
    canonical_wm_action, flat_trash_button, icon_button, parse_hex_color,
    selectable_chip, std_button, SettingsAppView, SnapLayoutModel,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{calibrated_rgb, GpuiPalette};
use crate::ui_primitives::{
    aluminum_monitor_mockup, compute_monitor_mockup_size, elevated_card, flat_divider,
    format_monitor_aspect_badge, hotkey_empty_prompt, hotkey_recorder_slot,
    hotkey_recording_prompt, kbd_cap, kbd_combo, kbd_combo_compact, micro_tag, pill_shadows,
    section_heading, segmented_item, segmented_track, t3k_btn_icon, truncated_text_with_tooltip,
    BTN_H_COMPACT, BTN_H_STANDARD, R_CHIP, R_CONTROL,
};

/// 窗口管理 14 项全局快捷键元数据（严格 1:1 对齐 WebView2 `HOTKEY_FIELDS` 顺序与归属功能键，2 列排布恰好 7 行均衡）
/// 元组字段：`(hk_key, feature_key, label_zh, default_combo)`
const WM_HOTKEY_GRID_SPECS: &[(&str, &str, &str, &str)] = &[
    ("openLayoutEditor", "snapZones", "打开分屏布局编辑器", "Win+Shift+~"),
    ("openWorkspaceHub", "workspaces", "呼出工作区快捷中枢", "Ctrl+Win+`"),
    ("moveNextZone", "snapZones", "移至下一个分屏分区", "Win+Alt+Right"),
    ("movePrevZone", "snapZones", "移至上一个分屏分区", "Win+Alt+Left"),
    ("restoreFromZone", "snapZones", "脱离分区恢复原尺寸", "Win+Alt+Down"),
    ("openQuickSwitch", "quickSwitch", "呼出 Quick Switch 切窗", ""),
    ("toggleAlwaysOnTop", "alwaysOnTop", "切换当前窗口置顶", "Ctrl+Win+T"),
    ("opacityUp", "opacity", "增加窗口不透明度", "Ctrl+Win+Up"),
    ("opacityDown", "opacity", "降低窗口不透明度", "Ctrl+Win+PageDown"),
    ("opacityReset", "opacity", "重置窗口 100% 不透明", "Ctrl+Win+0"),
    ("moveNextMonitor", "multiMonitor", "跨屏移至下一显示器", "Ctrl+Win+Right"),
    ("rescueOffscreen", "multiMonitor", "救援屏外失踪窗口", "Ctrl+Win+G"),
    ("minimizeToTray", "multiMonitor", "收纳当前窗口到托盘", "Ctrl+Win+Down"),
    ("restoreAllTray", "multiMonitor", "还原全部托盘窗口", "Ctrl+Win+Shift+Down"),
];

/// 计算工作区单个应用在微缩桌面舞台中的归一化百分比包围盒 `(left, top, width, height)`，严格钳位在安全可视区 `[0.02, 0.96]`
fn normalize_workspace_app_stage_box(app: &Value, phys_w: u32, phys_h: u32) -> (f32, f32, f32, f32) {
    if let Some(rr) = app.get("relRect").and_then(Value::as_object) {
        let x = rr.get("x").and_then(Value::as_f64).unwrap_or(0.08) as f32;
        let y = rr.get("y").and_then(Value::as_f64).unwrap_or(0.08) as f32;
        let w = rr.get("w").and_then(Value::as_f64).unwrap_or(0.42) as f32;
        let h = rr.get("h").and_then(Value::as_f64).unwrap_or(0.48) as f32;
        let cw = w.clamp(0.14, 0.94);
        let ch = h.clamp(0.16, 0.92);
        let cx = x.clamp(0.02, (0.98 - cw).max(0.02));
        let cy = y.clamp(0.02, (0.98 - ch).max(0.02));
        return (cx, cy, cw, ch);
    }
    let mw = (phys_w.max(640)) as f32;
    let mh = (phys_h.max(400)) as f32;
    if let Some(r) = app.get("rect").and_then(Value::as_object) {
        let rx = r.get("x").and_then(Value::as_f64).unwrap_or(120.0) as f32;
        let ry = r.get("y").and_then(Value::as_f64).unwrap_or(80.0) as f32;
        let rw = r.get("w").and_then(Value::as_f64).unwrap_or((mw * 0.45) as f64) as f32;
        let rh = r.get("h").and_then(Value::as_f64).unwrap_or((mh * 0.52) as f64) as f32;
        let cw = (rw / mw).clamp(0.14, 0.94);
        let ch = (rh / mh).clamp(0.16, 0.92);
        let cx = (rx / mw).clamp(0.02, (0.98 - cw).max(0.02));
        let cy = (ry / mh).clamp(0.02, (0.98 - ch).max(0.02));
        return (cx, cy, cw, ch);
    }
    if app.get("maximized").and_then(Value::as_bool).unwrap_or(false) {
        return (0.03, 0.03, 0.94, 0.92);
    }
    (0.12, 0.12, 0.48, 0.54)
}

/// 提取路径末级目录/文件名，作为文件夹或项目工作区条目的友好短标题
fn extract_leaf_name(path: &str) -> String {
    path.trim()
        .trim_end_matches(|c| c == '\\' || c == '/')
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or("")
        .to_string()
}

/// 统一功能头卡片横幅（左图标 + 标题 + 说明，右可选快捷按钮 + 模块独立开关），1:1 对标 WebView2 `.wm-feature-head`
fn wm_feature_header_row(
    icon_name: &'static str,
    title: &'static str,
    desc: &'static str,
    right_controls: AnyElement,
    pal: GpuiPalette,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .py(px(14.0))
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(12.0))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(220.0))
                .gap(px(3.0))
                .child(
                    h_flex()
                        .gap(px(7.0))
                        .items_center()
                        .child(
                            lucide_svg(icon_name, 16.0)
                                .flex_shrink_0()
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(desc),
                ),
        )
        .child(right_controls)
        .into_any_element()
}

impl SettingsAppView {
    /// 读取 `window_manager` 下指定子功能总开关（`settings.features.<key>`）
    fn wm_feature_enabled(wm_dom: &Value, feature_key: &str) -> bool {
        wm_dom
            .pointer(&format!("/settings/features/{feature_key}"))
            .or_else(|| wm_dom.pointer(&format!("/features/{feature_key}")))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// 切换指定 `window_manager` Schema 开关并走统一 `commit_setting` 管线
    fn toggle_wm_schema_switch(&mut self, setting_id: &'static str, checked: bool, cx: &mut Context<Self>) {
        if let Some(def) = find_setting_by_id(setting_id) {
            self.commit_setting(def, json!(checked), cx);
        }
    }

    // ═════════════════════════════════════════════════════════════════════════
    // TAB 2: Workspaces 工作区 — 严格双视图架构（列表主页视图 A vs 面包屑独立编辑视图 B）
    // ═════════════════════════════════════════════════════════════════════════
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_wm_workspaces_tab(
        &mut self,
        wm_dom_snap: &Value,
        saved_workspaces: &[Value],
        layouts: &[SnapLayoutModel],
        active_layout: Option<&SnapLayoutModel>,
        editing_ws_id: &str,
        editing_ws_app_args_inputs: &[Entity<InputState>],
        wm_ws_search_inp: &Entity<InputState>,
        wm_ws_edit_name_inp: &Entity<InputState>,
        ws_sort_mode: &str,
        ws_search_q: &str,
        exe_available: bool,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws_enabled = Self::wm_feature_enabled(wm_dom_snap, "workspaces");
        let hub_hotkey = find_setting_by_id("wm-hk-ws-hub")
            .and_then(|d| {
                resolve_domain_value(&self.domains, d)
                    .as_str()
                    .map(|s| s.trim().to_string())
            })
            .filter(|s| !s.is_empty())
            .or_else(|| {
                wm_dom_snap
                    .pointer("/settings/hotkeys/openWorkspaceHub")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default();

        // 预先借用渲染统一 Schema 行（避免后续链式闭包借用冲突）
        let ws_hub_hotkey_row =
            self.render_setting_row_by_id("wm-hk-ws-hub", pal, true, is_narrow, true, window, cx);
        let ws_unrel_row =
            self.render_setting_row_by_id("wm-ws-unrel", pal, true, is_narrow, true, window, cx);

        // 顶部功能头卡：桌面工作区 + 打开快速中枢 + 总开关
        let feature_head_card = elevated_card(pal).child(wm_feature_header_row(
            "layers",
            "桌面工作区 (Workspaces)",
            "一键快照当前运行的桌面应用与窗口坐标，随时一键恢复整套编码、写作或日常办公环境",
            h_flex()
                .flex_shrink_0()
                .gap(px(10.0))
                .items_center()
                .child(
                    std_button("open-ws-hub", "打开快速中枢", BTN_H_COMPACT)
                        .flex_shrink_0()
                        .outline()
                        .disabled(!exe_available)
                        .icon(t3k_btn_icon("play"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "windowManager.execAction",
                                json!({ "action": canonical_wm_action("open_workspace_hub") }),
                                "已打开工作区快速中枢".into(),
                                cx,
                            );
                        })),
                )
                .when(!hub_hotkey.is_empty(), |r| {
                    r.child(kbd_combo_compact(&hub_hotkey, pal))
                })
                .child(
                    Switch::new("wm-ws-master-toggle")
                        .checked(ws_enabled)
                        .disabled(!exe_available)
                        .on_change(cx.listener(|this, v, _, cx| {
                            this.toggle_wm_schema_switch("wm-ws-en", *v, cx);
                        })),
                )
                .into_any_element(),
            pal,
        ));

        // 视图判定：若当前存在有效的 `editing_ws_id`，切入「视图 B：面包屑独立编辑页」；否则显示「视图 A：清爽工作区列表主页」
        let editing_ws_opt = if !editing_ws_id.is_empty() {
            saved_workspaces
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(editing_ws_id))
                .cloned()
        } else {
            None
        };

        let workbench_body: AnyElement = if let Some(ws) = editing_ws_opt {
            self.render_wm_workspace_editor_view(
                ws,
                saved_workspaces,
                layouts,
                active_layout,
                editing_ws_app_args_inputs,
                wm_ws_edit_name_inp,
                pal,
                is_narrow,
                cx,
            )
        } else {
            self.render_wm_workspace_list_view(
                saved_workspaces,
                layouts,
                wm_ws_search_inp,
                wm_ws_edit_name_inp,
                ws_sort_mode,
                ws_search_q,
                ws_unrel_row,
                pal,
                is_narrow,
                cx,
            )
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            .child(feature_head_card)
            .when_some(ws_hub_hotkey_row, |col, row| {
                col.child(elevated_card(pal).overflow_hidden().child(row))
            })
            .child(workbench_body)
            .into_any_element()
    }

    /// Workspaces 视图 A：清爽列表主页（工具栏 + 全局清场策略 + 快捷一键快照 + 紧凑卡片最多 8 枚应用芯片，绝不内联展开长表单）
    #[allow(clippy::too_many_arguments)]
    fn render_wm_workspace_list_view(
        &self,
        saved_workspaces: &[Value],
        layouts: &[SnapLayoutModel],
        wm_ws_search_inp: &Entity<InputState>,
        wm_ws_edit_name_inp: &Entity<InputState>,
        ws_sort_mode: &str,
        ws_search_q: &str,
        ws_unrel_row: Option<AnyElement>,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut filtered_ws: Vec<Value> = saved_workspaces
            .iter()
            .filter(|ws| {
                if ws_search_q.is_empty() {
                    return true;
                }
                let wname = ws
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if wname.contains(ws_search_q) {
                    return true;
                }
                ws.get("apps")
                    .and_then(Value::as_array)
                    .map(|apps| {
                        apps.iter().any(|a| {
                            let an = a
                                .get("appName")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            let ep = a
                                .get("exePath")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            let pp = a
                                .get("projectPath")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_ascii_lowercase();
                            an.contains(ws_search_q)
                                || ep.contains(ws_search_q)
                                || pp.contains(ws_search_q)
                        })
                    })
                    .unwrap_or(false)
            })
            .cloned()
            .collect();

        match ws_sort_mode {
            "name" => filtered_ws.sort_by(|a, b| {
                let na = a
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let nb = b
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                na.cmp(&nb)
            }),
            "apps" => filtered_ws.sort_by(|a, b| {
                let ca = a.get("apps").and_then(Value::as_array).map(|x| x.len()).unwrap_or(0);
                let cb = b.get("apps").and_then(Value::as_array).map(|x| x.len()).unwrap_or(0);
                cb.cmp(&ca)
            }),
            _ => filtered_ws.sort_by(|a, b| {
                let ta = a.get("lastLaunchedAt").and_then(Value::as_i64).unwrap_or(0);
                let tb = b.get("lastLaunchedAt").and_then(Value::as_i64).unwrap_or(0);
                tb.cmp(&ta)
            }),
        }

        let ws_all_for_blank = saved_workspaces.to_vec();
        let ws_next_num = saved_workspaces.len() + 1;
        let ws_edit_name_open = wm_ws_edit_name_inp.clone();
        let ws_edit_name_card = wm_ws_edit_name_inp.clone();

        // 顶部工作区工具栏卡片（搜索 + 排序 + 新建空白 + 捕获实时工作区 + 无关窗口策略 + 快速快照捕获）
        let toolbar_card = elevated_card(pal)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(14.0))
                    .gap(px(10.0))
                    // Row 1: 搜索框 + 排序 + 新建空白 + 捕获实时工作区
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row().items_center().justify_between())
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.0))
                                    .child(Input::new(wm_ws_search_inp).cleanable(true)),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(segmented_track(pal).children(
                                        [("recent", "最近启动"), ("name", "按名称"), ("apps", "按应用数")]
                                            .into_iter()
                                            .map(|(sid, slbl)| {
                                                let next_s = sid.to_string();
                                                segmented_item(
                                                    SharedString::from(format!("wm-ws-sort-{sid}")),
                                                    slbl,
                                                    ws_sort_mode == sid,
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings
                                                        .insert("wm_ws_sort".into(), next_s.clone());
                                                    cx.notify();
                                                }))
                                            }),
                                    ))
                                    .child(
                                        std_button("ws-new-blank", "新建空白", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("folder-plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let unix_ms = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|d| d.as_millis())
                                                    .unwrap_or(0);
                                                let new_id = format!("ws_{unix_ms}");
                                                let new_name = format!("工作区 #{ws_next_num}");
                                                let mut next_items = ws_all_for_blank.clone();
                                                next_items.push(json!({
                                                    "id": new_id,
                                                    "name": new_name,
                                                    "boundLayoutId": "",
                                                    "moveExistingWindows": true,
                                                    "createDesktopShortcut": false,
                                                    "apps": [],
                                                }));
                                                this.ui_strings
                                                    .insert("wm_ws_editing_id".into(), new_id.clone());
                                                ws_edit_name_open.update(cx, |s, cx| {
                                                    s.set_value(new_name.clone(), window, cx)
                                                });
                                                let dom = this
                                                    .domains
                                                    .entry("window_manager".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "settings.workspaces.items",
                                                    json!(next_items),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "workspaces": { "items": next_items } } }),
                                                    format!("已创建空白工作区「{new_name}」，可继续添加应用或文件夹"),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("ws-redframe-cap", "捕获实时工作区", BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("camera"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "windowManager.startWorkspaceCapture",
                                                    json!({}),
                                                    "已进入实时工作区捕获模式，整理好窗口后点击桌面悬浮栏「捕获」即可".into(),
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // Row 2: 全局无关窗口处理策略（复用统一 Schema 行）
            .when_some(ws_unrel_row, |card, row| {
                card.child(flat_divider(pal)).child(row)
            })
            // Row 3: 快捷一键快照捕获条
            .child(flat_divider(pal))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px(px(16.0))
                    .py(px(11.0))
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.workspace_name_input).cleanable(true)),
                    )
                    .child(
                        std_button("ws-capture-btn", "立即快照捕获", BTN_H_STANDARD)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("camera"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        "当前为独立预览模式，请从主程序启动以捕获工作区快照".into(),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let name = this
                                    .workspace_name_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                let final_name = if name.is_empty() {
                                    format!("工作区 #{ws_next_num}")
                                } else {
                                    name
                                };
                                this.workspace_name_input
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                let q = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "windowManager.captureWorkspace",
                                    json!({ "name": final_name }),
                                    move |v| {
                                        if let Ok(mut g) = q.lock() {
                                            g.push(("ws_capture_save".to_string(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    ),
            );

        // 工作区卡片堆栈（每张卡片仅展示紧凑标题、最多 8 枚可点启芯片与 4 枚清爽动作钮）
        let list_section: AnyElement = if filtered_ws.is_empty() {
            elevated_card(pal)
                .p(px(26.0))
                .items_center()
                .gap(px(8.0))
                .child(lucide_svg("layers", 24.0).text_color(pal.text_muted))
                .child(
                    div()
                        .text_size(px(13.6))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(if saved_workspaces.is_empty() {
                            "暂无已保存的工作区"
                        } else {
                            "未找到匹配的工作区"
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(if saved_workspaces.is_empty() {
                            "点击上方「捕获实时工作区」或「新建空白」，即可一键编排并保存整套桌面布局"
                        } else {
                            "请尝试更换搜索词或清空上方搜索框"
                        }),
                )
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(10.0))
                .children(filtered_ws.into_iter().enumerate().map(|(i, ws)| {
                    let wsid = ws.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    let name = ws
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("未命名工作区")
                        .to_string();
                    let bound_lid = ws
                        .get("boundLayoutId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let bound_lname = layouts
                        .iter()
                        .find(|l| l.id == bound_lid)
                        .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                        .unwrap_or_default();
                    let desktop_name = ws
                        .get("desktopName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let last_ts = ws.get("lastLaunchedAt").and_then(Value::as_i64).unwrap_or(0);
                    let last_fmt = if last_ts > 0 {
                        format_unix_timestamp(last_ts)
                    } else {
                        "尚未启动".to_string()
                    };
                    let apps: Vec<Value> = ws
                        .get("apps")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let card_exp_key = format!("ws_card_exp:{wsid}");
                    let card_expanded = *self.ui_flags.get(&card_exp_key).unwrap_or(&false);
                    let visible_count = if card_expanded {
                        apps.len()
                    } else {
                        apps.len().min(8)
                    };
                    let hidden_more = apps.len().saturating_sub(8);

                    let wsid_run = wsid.clone();
                    let name_run = name.clone();
                    let wsid_edit = wsid.clone();
                    let name_edit = name.clone();
                    let edit_name_inp = ws_edit_name_card.clone();
                    let wsid_sc = wsid.clone();
                    let name_sc = name.clone();
                    let wsid_del = wsid.clone();
                    let name_del = name.clone();
                    let all_ws_del = saved_workspaces.to_vec();
                    let exp_key_toggle = card_exp_key.clone();

                    elevated_card(pal)
                        .p(px(14.0))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_start()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(12.0))
                                // 左侧主体：标题 + 关联徽标 + 最多 8 枚紧凑应用芯片 + 上次启动时间
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(240.0))
                                        .gap(px(9.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("ws-card-title-{i}")),
                                                        name.clone(),
                                                        14.0,
                                                        FontWeight::SEMIBOLD,
                                                        pal.text_primary,
                                                    )
                                                    .max_w(px(360.0)),
                                                )
                                                .when(!bound_lname.is_empty(), |r| {
                                                    r.child(micro_tag(bound_lname, true, pal))
                                                })
                                                .when(!desktop_name.is_empty(), |r| {
                                                    r.child(micro_tag(desktop_name, false, pal))
                                                }),
                                        )
                                        // 最多显示 8 枚清爽应用/目录芯片 +「+N 更多」切换 + 计数
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .items_center()
                                                .children(apps.iter().take(visible_count).enumerate().map(
                                                    |(ai, app)| {
                                                        let kind = app
                                                            .get("entryKind")
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("app");
                                                        let is_folder = kind == "folder";
                                                        let has_dir = app
                                                            .get("projectPath")
                                                            .and_then(Value::as_str)
                                                            .map(|s| !s.trim().is_empty())
                                                            .unwrap_or(false)
                                                            || is_folder;
                                                        let albl = app
                                                            .get("appName")
                                                            .and_then(Value::as_str)
                                                            .filter(|s| !s.trim().is_empty())
                                                            .map(String::from)
                                                            .or_else(|| {
                                                                app.get("projectPath")
                                                                    .and_then(Value::as_str)
                                                                    .map(extract_leaf_name)
                                                                    .filter(|s| !s.is_empty())
                                                            })
                                                            .or_else(|| {
                                                                app.get("processName")
                                                                    .and_then(Value::as_str)
                                                                    .map(String::from)
                                                            })
                                                            .unwrap_or_else(|| "应用".to_string());
                                                        let is_min = app
                                                            .get("minimized")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(false);
                                                        let wsid_item = wsid.clone();
                                                        let wsid_term = wsid.clone();
                                                        let albl_run = albl.clone();
                                                        let albl_term = albl.clone();

                                                        h_flex()
                                                            .h(px(26.0))
                                                            .pl(px(8.0))
                                                            .pr(px(if has_dir { 4.0 } else { 8.0 }))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(pal.surface_elevated)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .when(is_min, |c| c.opacity(0.75))
                                                            .gap(px(5.0))
                                                            .items_center()
                                                            .child(
                                                                h_flex()
                                                                    .id(SharedString::from(format!(
                                                                        "ws-chip-{i}-{ai}"
                                                                    )))
                                                                    .gap(px(5.0))
                                                                    .items_center()
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "windowManager.execAction",
                                                                            json!({
                                                                                "action": "launch_workspace_item",
                                                                                "workspaceId": wsid_item,
                                                                                "index": ai,
                                                                                "mode": "default",
                                                                            }),
                                                                            format!("已单项启动：{albl_run}"),
                                                                            cx,
                                                                        );
                                                                    }))
                                                                    .child(
                                                                        lucide_svg(
                                                                            if is_folder { "folder-open" } else { "app-window" },
                                                                            12.5,
                                                                        )
                                                                        .flex_shrink_0()
                                                                        .text_color(pal.accent_text),
                                                                    )
                                                                    .child(
                                                                        truncated_text_with_tooltip(
                                                                            SharedString::from(format!(
                                                                                "ws-chip-lbl-{i}-{ai}"
                                                                            )),
                                                                            albl,
                                                                            12.0,
                                                                            FontWeight::MEDIUM,
                                                                            pal.text_primary,
                                                                        )
                                                                        .max_w(px(190.0)),
                                                                    ),
                                                            )
                                                            .when(has_dir, |chip| {
                                                                chip.child(
                                                                    icon_button(
                                                                        SharedString::from(format!(
                                                                            "ws-chip-term-{i}-{ai}"
                                                                        )),
                                                                        "terminal",
                                                                        "在终端中打开此目录",
                                                                        20.0,
                                                                    )
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "windowManager.execAction",
                                                                            json!({
                                                                                "action": "launch_workspace_item",
                                                                                "workspaceId": wsid_term,
                                                                                "index": ai,
                                                                                "mode": "terminal",
                                                                            }),
                                                                            format!("已在终端打开目录：{albl_term}"),
                                                                            cx,
                                                                        );
                                                                    })),
                                                                )
                                                            })
                                                    },
                                                ))
                                                .when(hidden_more > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .id(SharedString::from(format!("ws-card-more-{i}")))
                                                            .h(px(26.0))
                                                            .px(px(8.5))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_subtle)
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .hover(move |s| {
                                                                s.bg(pal.accent_soft)
                                                                    .border_color(pal.accent)
                                                            })
                                                            .text_size(px(11.8))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(if card_expanded {
                                                                "收起".to_string()
                                                            } else {
                                                                format!("+{hidden_more} 更多")
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let cur = *this
                                                                    .ui_flags
                                                                    .get(&exp_key_toggle)
                                                                    .unwrap_or(&false);
                                                                this.ui_flags
                                                                    .insert(exp_key_toggle.clone(), !cur);
                                                                cx.notify();
                                                            })),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .pl(px(2.0))
                                                        .text_size(px(11.8))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(format!("共 {} 项", apps.len())),
                                                ),
                                        )
                                        // 底部时间元数据
                                        .child(
                                            h_flex()
                                                .gap(px(5.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("clock", 12.0)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.8))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(format!("上次启动：{last_fmt}")),
                                                ),
                                        ),
                                )
                                // 右侧 4 枚清爽操作按钮（主按钮「启动」+ 3 枚轻图标按钮）
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(
                                            std_button(
                                                SharedString::from(format!("ws-launch-{i}")),
                                                "启动",
                                                BTN_H_COMPACT,
                                            )
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "windowManager.execAction",
                                                    json!({
                                                        "action": "launch_workspace",
                                                        "workspaceId": wsid_run,
                                                    }),
                                                    format!("正在启动工作区「{name_run}」..."),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("ws-edit-{i}")),
                                                "pencil",
                                                "编辑此工作区",
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                // 进入独立编辑页前默认折叠所有应用手风琴行，保持视图清爽
                                                let prefix = format!("ws_app_exp:{wsid_edit}:");
                                                this.ui_flags.retain(|k, _| !k.starts_with(&prefix));
                                                this.ui_strings
                                                    .insert("wm_ws_editing_id".into(), wsid_edit.clone());
                                                edit_name_inp.update(cx, |s, cx| {
                                                    s.set_value(name_edit.clone(), window, cx)
                                                });
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("ws-shortcut-{i}")),
                                                "external-link",
                                                "创建桌面快捷方式",
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some((
                                                        "独立预览模式无法创建桌面快捷方式".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                                let dirty = this.async_dirty.clone();
                                                call_rpc(
                                                    "settings",
                                                    "windowManager.createWorkspaceShortcut",
                                                    json!({ "workspaceId": wsid_sc, "name": name_sc }),
                                                    move |v| {
                                                        push_control_async(
                                                            "wm_create_shortcut",
                                                            v,
                                                            &dirty,
                                                        );
                                                    },
                                                );
                                                this.notify_async_dirty();
                                            })),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("ws-del-{i}")),
                                                "删除此工作区",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next_items = all_ws_del.clone();
                                                next_items.retain(|w| {
                                                    w.get("id").and_then(Value::as_str)
                                                        != Some(wsid_del.as_str())
                                                });
                                                this.open_confirm_modal(
                                                    "确认删除工作区",
                                                    format!(
                                                        "确定要删除工作区「{name_del}」吗？此操作无法撤销。"
                                                    ),
                                                    "确认删除",
                                                    true,
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "workspaces": { "items": next_items } } }),
                                                    format!("已删除工作区「{name_del}」"),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                }))
                .into_any_element()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .child(toolbar_card)
            .child(list_section)
            .into_any_element()
    }

    /// Workspaces 视图 B：聚焦式独立面包屑编辑页（真实比例微缩桌面舞台 + 紧凑元信息卡 + 默认折叠单行手风琴应用列表）
    #[allow(clippy::too_many_arguments)]
    fn render_wm_workspace_editor_view(
        &self,
        ws: Value,
        saved_workspaces: &[Value],
        layouts: &[SnapLayoutModel],
        active_layout: Option<&SnapLayoutModel>,
        editing_ws_app_args_inputs: &[Entity<InputState>],
        wm_ws_edit_name_inp: &Entity<InputState>,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wsid = ws.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let ws_name = ws
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("未命名工作区")
            .to_string();
        let bound_lid = ws
            .get("boundLayoutId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ws_unrel = ws
            .get("unrelatedAction")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let move_existing = ws
            .get("moveExistingWindows")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let apps: Vec<Value> = ws
            .get("apps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let bound_zone_count = layouts
            .iter()
            .find(|l| l.id == bound_lid)
            .or(active_layout)
            .map(|l| l.zones.len())
            .filter(|&n| n > 0)
            .unwrap_or(16);
        let max_zone_idx = (bound_zone_count.saturating_sub(1)) as i64;

        let wsid_save = wsid.clone();
        let all_ws_save = saved_workspaces.to_vec();
        let name_inp_save = wm_ws_edit_name_inp.clone();
        let args_inps_save = editing_ws_app_args_inputs.to_vec();
        let wsid_recap = wsid.clone();
        let wsid_bexe = wsid.clone();
        let wsid_bfol = wsid.clone();
        let wsid_sc = wsid.clone();
        let ws_name_sc = ws_name.clone();

        // 1. 面包屑顶栏：← 工作区 / 编辑工作区 | 重新捕获桌面 / 完成并返回
        let breadcrumb_bar = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .min_w_0()
                    .child(
                        std_button("ws-ed-back", "工作区", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .icon(t3k_btn_icon("arrow-left"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings.remove("wm_ws_editing_id");
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child("/"),
                    )
                    .child(
                        truncated_text_with_tooltip(
                            "ws-ed-breadcrumb-title",
                            format!("编辑工作区 · {ws_name}"),
                            14.0,
                            FontWeight::SEMIBOLD,
                            pal.text_primary,
                        )
                        .max_w(px(360.0)),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        std_button("ws-ed-recapture", "重新捕获桌面", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("camera"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke_host_action(
                                    "windowManager.startWorkspaceCapture",
                                    json!({ "workspaceId": wsid_recap }),
                                    "已进入实时工作区捕获模式，可重新编排后覆盖此工作区".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("ws-ed-save-done", "保存并返回", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let new_n = name_inp_save.read(cx).value().trim().to_string();
                                let mut next = all_ws_save.clone();
                                if let Some(ws_obj) = next
                                    .iter_mut()
                                    .find(|w| w.get("id").and_then(Value::as_str) == Some(wsid_save.as_str()))
                                    .and_then(Value::as_object_mut)
                                {
                                    if !new_n.is_empty() {
                                        ws_obj.insert("name".into(), json!(new_n));
                                    }
                                    if let Some(arr) = ws_obj.get_mut("apps").and_then(Value::as_array_mut) {
                                        for (idx, a_inp) in args_inps_save.iter().enumerate() {
                                            if let Some(aobj) = arr.get_mut(idx).and_then(Value::as_object_mut) {
                                                let av = a_inp.read(cx).value().trim().to_string();
                                                aobj.insert("args".into(), json!(av));
                                            }
                                        }
                                    }
                                }
                                let dom = this
                                    .domains
                                    .entry("window_manager".into())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                this.ui_strings.remove("wm_ws_editing_id");
                                this.invoke_host_action_and_refresh(
                                    "windowManager.updateSettings",
                                    json!({ "settings": { "workspaces": { "items": next } } }),
                                    "已保存工作区编排修改",
                                    "window_manager",
                                    cx,
                                );
                            })),
                    ),
            );

        // 2. 微缩桌面布局舞台（按主显示器真实比例展示已捕获窗口相对位置，点选微缩窗口直接展开下方对应条目）
        let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
        let (mon_w, mon_h) = compute_monitor_mockup_size(pw, ph, 420.0, 210.0);
        let usable_h = (mon_h - 10.0).max(60.0);
        let aspect = format_monitor_aspect_badge(pw, ph);
        let visible_stage_apps: Vec<(usize, &Value)> = apps
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.get("minimized").and_then(Value::as_bool).unwrap_or(false))
            .collect();
        let minimized_count = apps.len().saturating_sub(visible_stage_apps.len());
        let stage_body = if visible_stage_apps.is_empty() {
            div()
                .w_full()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .child(lucide_svg("monitor", 18.0).text_color(pal.text_muted))
                .child(
                    div()
                        .text_size(px(11.8))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child("暂无桌面平铺窗口预览"),
                )
                .into_any_element()
        } else {
            div()
                .relative()
                .w_full()
                .h_full()
                .children(visible_stage_apps.iter().map(|(ai, app)| {
                    let (nx, ny, nw, nh) = normalize_workspace_app_stage_box(app, pw, ph);
                    let exp_k = format!("ws_app_exp:{wsid}:{ai}");
                    let is_exp = *self.ui_flags.get(&exp_k).unwrap_or(&false);
                    let lbl = app
                        .get("appName")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| app.get("processName").and_then(Value::as_str))
                        .unwrap_or("窗口")
                        .to_string();
                    let is_folder =
                        app.get("entryKind").and_then(Value::as_str) == Some("folder");
                    // 不透明微晶窗口卡片 + 顶部极细标题条 + 轻盈层叠投影，彻底杜绝叠放窗口文字穿透重影
                    v_flex()
                        .id(SharedString::from(format!("ws-stage-win-{ai}")))
                        .absolute()
                        .left(px(nx * mon_w))
                        .top(px(ny * usable_h))
                        .w(px((nw * mon_w).max(52.0)))
                        .h(px((nh * usable_h).max(32.0)))
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .cursor_pointer()
                        .bg(if is_exp {
                            pal.nav_active_bg
                        } else {
                            pal.surface_bg
                        })
                        .border_1()
                        .border_color(if is_exp {
                            pal.accent
                        } else {
                            pal.border_strong
                        })
                        .shadow(pill_shadows(pal.dark))
                        .hover(move |s| s.border_color(pal.accent))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let cur = *this.ui_flags.get(&exp_k).unwrap_or(&false);
                            this.ui_flags.insert(exp_k.clone(), !cur);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .flex_shrink_0()
                                .bg(if is_exp {
                                    pal.accent
                                } else {
                                    pal.control_track
                                }),
                        )
                        .child(
                            h_flex()
                                .flex_1()
                                .w_full()
                                .min_w_0()
                                .px(px(6.0))
                                .gap(px(4.0))
                                .items_center()
                                .justify_center()
                                .child(
                                    lucide_svg(
                                        if is_folder { "folder" } else { "app-window" },
                                        11.5,
                                    )
                                    .flex_shrink_0()
                                    .text_color(if is_exp {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    }),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.8))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(lbl),
                                ),
                        )
                }))
                .into_any_element()
        };

        let stage_card = elevated_card(pal)
            .p(px(14.0))
            .gap(px(8.0))
            .child(aluminum_monitor_mockup(
                mon_w,
                mon_h,
                Some(format!(
                    "桌面布局预览 · {pw}×{ph} ({aspect}) · {} 个平铺窗口{}",
                    visible_stage_apps.len(),
                    if minimized_count > 0 {
                        format!(" · {minimized_count} 个最小化")
                    } else {
                        String::new()
                    }
                )),
                stage_body,
                pal,
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .text_size(px(11.8))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("点击上方微缩窗口或下方任意应用行，即可展开微调该条目的分区、参数与窗口状态"),
            );

        // 3. 紧凑元信息卡片（工作区名称 + 绑定 SnapZones 布局 + 无关窗口策略 + 移动现有窗口开关 + 创建桌面快捷方式）
        let wsid_move = wsid.clone();
        let all_ws_move = saved_workspaces.to_vec();
        let meta_card = elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row().items_center())
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(200.0))
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child("工作区名称"),
                            )
                            .child(Input::new(wm_ws_edit_name_inp).cleanable(true)),
                    )
                    .child(
                        v_flex()
                            .flex_shrink_0()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child("启动时处理无关窗口"),
                            )
                            .child(segmented_track(pal).children(
                                [
                                    ("", "跟随全局"),
                                    ("keep", "保留原状"),
                                    ("minimize", "最小化"),
                                    ("minimize_to_tray", "收纳托盘"),
                                ]
                                .into_iter()
                                .map(|(uid, ulbl)| {
                                    let all_w = saved_workspaces.to_vec();
                                    let wid_c = wsid.clone();
                                    let next_u = uid.to_string();
                                    segmented_item(
                                        SharedString::from(format!("ws-ed-unrel-{uid}")),
                                        ulbl,
                                        ws_unrel == uid,
                                        26.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = all_w.clone();
                                        if let Some(obj) = next
                                            .iter_mut()
                                            .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_c.as_str()))
                                            .and_then(Value::as_object_mut)
                                        {
                                            if next_u.is_empty() {
                                                obj.remove("unrelatedAction");
                                            } else {
                                                obj.insert("unrelatedAction".into(), json!(next_u));
                                            }
                                        }
                                        let dom = this
                                            .domains
                                            .entry("window_manager".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(
                                            dom,
                                            "settings.workspaces.items",
                                            json!(next),
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "windowManager.updateSettings",
                                            json!({ "settings": { "workspaces": { "items": next } } }),
                                            format!("已更新工作区无关窗口策略：{ulbl}"),
                                            "window_manager",
                                            cx,
                                        );
                                    }))
                                }),
                            )),
                    ),
            )
            // 绑定 SnapZones 布局
            .child(
                v_flex()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child("关联 SnapZones 分屏布局"),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child({
                                let all_w = saved_workspaces.to_vec();
                                let wid_c = wsid.clone();
                                selectable_chip(
                                    "ws-ed-blay-none",
                                    "不绑定（保持当前）",
                                    bound_lid.is_empty(),
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = all_w.clone();
                                    if let Some(obj) = next
                                        .iter_mut()
                                        .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_c.as_str()))
                                        .and_then(Value::as_object_mut)
                                    {
                                        obj.insert("boundLayoutId".into(), json!(""));
                                    }
                                    let dom = this
                                        .domains
                                        .entry("window_manager".into())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(
                                        dom,
                                        "settings.workspaces.items",
                                        json!(next),
                                    );
                                    this.invoke_host_action_and_refresh(
                                        "windowManager.updateSettings",
                                        json!({ "settings": { "workspaces": { "items": next } } }),
                                        "已取消工作区绑定分屏布局",
                                        "window_manager",
                                        cx,
                                    );
                                }))
                            })
                            .children(layouts.iter().enumerate().map(|(li, lay)| {
                                let all_w = saved_workspaces.to_vec();
                                let wid_c = wsid.clone();
                                let lid_v = lay.id.clone();
                                let lname_v = friendly_snap_layout_name(&lay.name, lay.zones.len());
                                selectable_chip(
                                    SharedString::from(format!("ws-ed-blay-{li}")),
                                    lname_v.clone(),
                                    bound_lid == lay.id,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = all_w.clone();
                                    if let Some(obj) = next
                                        .iter_mut()
                                        .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_c.as_str()))
                                        .and_then(Value::as_object_mut)
                                    {
                                        obj.insert("boundLayoutId".into(), json!(lid_v));
                                    }
                                    let dom = this
                                        .domains
                                        .entry("window_manager".into())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(
                                        dom,
                                        "settings.workspaces.items",
                                        json!(next),
                                    );
                                    this.invoke_host_action_and_refresh(
                                        "windowManager.updateSettings",
                                        json!({ "settings": { "workspaces": { "items": next } } }),
                                        format!("已为工作区绑定布局：{lname_v}"),
                                        "window_manager",
                                        cx,
                                    );
                                }))
                            })),
                    ),
            )
            .child(flat_divider(pal))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                Switch::new("ws-ed-move-existing")
                                    .checked(move_existing)
                                    .on_change(cx.listener(move |this, v, _, cx| {
                                        let mut next = all_ws_move.clone();
                                        if let Some(obj) = next
                                            .iter_mut()
                                            .find(|w| w.get("id").and_then(Value::as_str) == Some(wsid_move.as_str()))
                                            .and_then(Value::as_object_mut)
                                        {
                                            obj.insert("moveExistingWindows".into(), json!(*v));
                                        }
                                        let dom = this
                                            .domains
                                            .entry("window_manager".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(
                                            dom,
                                            "settings.workspaces.items",
                                            json!(next),
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "windowManager.updateSettings",
                                            json!({ "settings": { "workspaces": { "items": next } } }),
                                            "已更新「复移已打开同名窗口」选项",
                                            "window_manager",
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(12.4))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child("复用并移动已打开的同名窗口"),
                            ),
                    )
                    .child(
                        std_button("ws-ed-create-sc", "生成桌面快捷方式", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text =
                                        Some(("独立预览模式无法创建桌面快捷方式".into(), true));
                                    cx.notify();
                                    return;
                                }
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "windowManager.createWorkspaceShortcut",
                                    json!({ "workspaceId": wsid_sc, "name": ws_name_sc }),
                                    move |v| {
                                        push_control_async("wm_create_shortcut", v, &dirty);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    ),
            );

        // 4. 应用与文件夹手风琴列表标题栏（添加目录 / 添加应用）
        let add_bar = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(13.2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child("文件夹、项目与应用"),
                    )
                    .child(micro_tag(format!("{} 项", apps.len()), false, pal)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        std_button("ws-ed-add-dir", "添加文件夹", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("folder-plus"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text =
                                        Some(("请从主程序启动以浏览添加文件夹".into(), true));
                                    cx.notify();
                                    return;
                                }
                                let dirty = this.async_dirty.clone();
                                let tag = format!("wm_browse_folder:{wsid_bfol}");
                                call_rpc(
                                    "settings",
                                    "windowManager.browseFolder",
                                    json!({}),
                                    move |v| {
                                        push_control_async(tag, v, &dirty);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    )
                    .child(
                        std_button("ws-ed-add-app", "添加应用", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text =
                                        Some(("请从主程序启动以浏览添加应用程序".into(), true));
                                    cx.notify();
                                    return;
                                }
                                let dirty = this.async_dirty.clone();
                                let tag = format!("wm_browse_exe:{wsid_bexe}");
                                call_rpc(
                                    "settings",
                                    "windowManager.browseExecutable",
                                    json!({}),
                                    move |v| {
                                        push_control_async(tag, v, &dirty);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    ),
            );

        // 5. 默认折叠的单行手风琴应用列表（点击单行才展开详情与参数，彻底消除 12 条大表单刷屏！）
        let apps_list_el: AnyElement = if apps.is_empty() {
            elevated_card(pal)
                .p(px(22.0))
                .items_center()
                .gap(px(6.0))
                .child(lucide_svg("folder-open", 20.0).text_color(pal.text_muted))
                .child(
                    div()
                        .text_size(px(12.8))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child("该工作区尚未添加应用或文件夹"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child("点击上方「添加文件夹」「添加应用」手动编排，或点击「重新捕获桌面」一键抓取"),
                )
                .into_any_element()
        } else {
            elevated_card(pal)
                .overflow_hidden()
                .children(apps.iter().enumerate().map(|(ai, app)| {
                    let kind = app.get("entryKind").and_then(Value::as_str).unwrap_or("app");
                    let is_folder = kind == "folder";
                    let proj_path = app
                        .get("projectPath")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let exe_path = app
                        .get("exePath")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let has_dir = is_folder || !proj_path.is_empty();
                    let proc_name = app
                        .get("processName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let display_title = app
                        .get("appName")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(String::from)
                        .or_else(|| {
                            if !proj_path.is_empty() {
                                let leaf = extract_leaf_name(&proj_path);
                                if !leaf.is_empty() { Some(leaf) } else { None }
                            } else {
                                None
                            }
                        })
                        .or_else(|| if !proc_name.is_empty() { Some(proc_name.clone()) } else { None })
                        .unwrap_or_else(|| "应用".to_string());
                    let display_path = if !proj_path.is_empty() {
                        proj_path.clone()
                    } else {
                        exe_path.clone()
                    };
                    let run_admin = app.get("runAsAdmin").and_then(Value::as_bool).unwrap_or(false);
                    let aot = app.get("alwaysOnTop").and_then(Value::as_bool).unwrap_or(false);
                    let is_max = app.get("maximized").and_then(Value::as_bool).unwrap_or(false);
                    let is_min = app.get("minimized").and_then(Value::as_bool).unwrap_or(false);
                    let win_state = if is_min {
                        "minimized"
                    } else if is_max {
                        "maximized"
                    } else {
                        "normal"
                    };
                    let zidx = app.get("zoneIndex").and_then(Value::as_i64).unwrap_or(-1);
                    let opa_pct = app
                        .get("opacityPercent")
                        .and_then(Value::as_i64)
                        .unwrap_or(100)
                        .clamp(25, 100);

                    let exp_key = format!("ws_app_exp:{wsid}:{ai}");
                    let is_expanded = *self.ui_flags.get(&exp_key).unwrap_or(&false);
                    let exp_k_row = exp_key.clone();
                    let exp_k_chev = exp_key.clone();

                    let wsid_open = wsid.clone();
                    let wsid_term = wsid.clone();
                    let title_open = display_title.clone();
                    let title_term = display_title.clone();
                    let all_w_del = saved_workspaces.to_vec();
                    let wid_del = wsid.clone();

                    v_flex()
                        .w_full()
                        .min_w_0()
                        .when(ai > 0, |r| r.border_t_1().border_color(pal.divider))
                        // 紧凑单行摘要行（默认折叠态，仅 ~48px 高）
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(14.0))
                                .py(px(10.0))
                                .gap(px(10.0))
                                .items_center()
                                .justify_between()
                                .hover(move |s| s.bg(pal.wash))
                                .child(
                                    h_flex()
                                        .id(SharedString::from(format!("ws-ed-row-sum-{ai}")))
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(10.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cur = *this.ui_flags.get(&exp_k_row).unwrap_or(&false);
                                            this.ui_flags.insert(exp_k_row.clone(), !cur);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .size(px(30.0))
                                                .flex_shrink_0()
                                                .rounded(px(7.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    lucide_svg(
                                                        if is_folder { "folder-open" } else { "app-window" },
                                                        15.0,
                                                    )
                                                    .text_color(pal.accent_text),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.5))
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!("ws-ed-atitle-{ai}")),
                                                                display_title.clone(),
                                                                13.0,
                                                                FontWeight::SEMIBOLD,
                                                                pal.text_primary,
                                                            )
                                                            .max_w(px(300.0)),
                                                        )
                                                        .when(is_folder, |r| {
                                                            r.child(micro_tag("文件夹", false, pal))
                                                        })
                                                        .when(run_admin, |r| {
                                                            r.child(micro_tag("管理员", true, pal))
                                                        })
                                                        .when(zidx >= 0 && !is_min, |r| {
                                                            r.child(micro_tag(
                                                                format!("分区 #{}", zidx + 1),
                                                                true,
                                                                pal,
                                                            ))
                                                        })
                                                        .when(aot, |r| {
                                                            r.child(micro_tag("置顶", true, pal))
                                                        })
                                                        .when(is_min, |r| {
                                                            r.child(micro_tag("最小化", false, pal))
                                                        })
                                                        .when(is_max && !is_min, |r| {
                                                            r.child(micro_tag("最大化", false, pal))
                                                        })
                                                        .when(opa_pct < 100, |r| {
                                                            r.child(micro_tag(
                                                                format!("{opa_pct}%"),
                                                                false,
                                                                pal,
                                                            ))
                                                        }),
                                                )
                                                .when(!display_path.is_empty(), |c| {
                                                    c.child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("ws-ed-apath-{ai}")),
                                                            display_path.clone(),
                                                            11.8,
                                                            FontWeight::MEDIUM,
                                                            pal.text_muted,
                                                        )
                                                        .w_full(),
                                                    )
                                                }),
                                        ),
                                )
                                // 右侧动作组：打开 / 终端 / 移除 / 展开箭头
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap(px(4.0))
                                        .items_center()
                                        .child(
                                            std_button(
                                                SharedString::from(format!("ws-ed-open-{ai}")),
                                                "打开",
                                                BTN_H_COMPACT,
                                            )
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "windowManager.execAction",
                                                    json!({
                                                        "action": "launch_workspace_item",
                                                        "workspaceId": wsid_open,
                                                        "index": ai,
                                                        "mode": "default",
                                                    }),
                                                    format!("已单项打开：{title_open}"),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .when(has_dir, |r| {
                                            r.child(
                                                icon_button(
                                                    SharedString::from(format!("ws-ed-term-{ai}")),
                                                    "terminal",
                                                    "在终端中打开",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "windowManager.execAction",
                                                        json!({
                                                            "action": "launch_workspace_item",
                                                            "workspaceId": wsid_term,
                                                            "index": ai,
                                                            "mode": "terminal",
                                                        }),
                                                        format!("已在终端打开：{title_term}"),
                                                        cx,
                                                    );
                                                })),
                                            )
                                        })
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("ws-ed-rm-{ai}")),
                                                "从工作区移除此项",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next = all_w_del.clone();
                                                if let Some(arr) = next
                                                    .iter_mut()
                                                    .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_del.as_str()))
                                                    .and_then(|w| w.get_mut("apps"))
                                                    .and_then(Value::as_array_mut)
                                                {
                                                    if ai < arr.len() {
                                                        arr.remove(ai);
                                                    }
                                                }
                                                let dom = this
                                                    .domains
                                                    .entry("window_manager".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "settings.workspaces.items",
                                                    json!(next),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "workspaces": { "items": next } } }),
                                                    "已从工作区移除该条目",
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("ws-ed-chev-{ai}")),
                                                if is_expanded { "chevron-up" } else { "chevron-down" },
                                                if is_expanded { "收起详情" } else { "展开微调参数" },
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let cur =
                                                    *this.ui_flags.get(&exp_k_chev).unwrap_or(&false);
                                                this.ui_flags.insert(exp_k_chev.clone(), !cur);
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        // 仅当用户主动点击展开此行时，才呈现精细微调抽屉
                        .when(is_expanded, |row_box| {
                            let all_w_adm = saved_workspaces.to_vec();
                            let all_w_aot = saved_workspaces.to_vec();
                            let all_w_zdec = saved_workspaces.to_vec();
                            let all_w_zinc = saved_workspaces.to_vec();
                            let all_w_odec = saved_workspaces.to_vec();
                            let all_w_oinc = saved_workspaces.to_vec();
                            let all_w_arg = saved_workspaces.to_vec();
                            let wid_1 = wsid.clone();
                            let wid_2 = wsid.clone();
                            let wid_3 = wsid.clone();
                            let wid_4 = wsid.clone();
                            let wid_5 = wsid.clone();
                            let wid_6 = wsid.clone();
                            let wid_7 = wsid.clone();
                            let arg_inp_opt = editing_ws_app_args_inputs.get(ai).cloned();

                            row_box.child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(12.0))
                                    .bg(pal.surface_elevated)
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(10.0))
                                    // 行 1：管理员 + 置顶 + 窗口状态（正常/最大化/最小化）
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(14.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        h_flex()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(
                                                                Switch::new(SharedString::from(format!(
                                                                    "ws-ed-adm-{ai}"
                                                                )))
                                                                .checked(run_admin)
                                                                .on_change(cx.listener(move |this, v, _, cx| {
                                                                    let mut next = all_w_adm.clone();
                                                                    if let Some(aobj) = next
                                                                        .iter_mut()
                                                                        .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_1.as_str()))
                                                                        .and_then(|w| w.get_mut("apps"))
                                                                        .and_then(Value::as_array_mut)
                                                                        .and_then(|arr| arr.get_mut(ai))
                                                                        .and_then(Value::as_object_mut)
                                                                    {
                                                                        aobj.insert("runAsAdmin".into(), json!(*v));
                                                                    }
                                                                    let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "windowManager.updateSettings",
                                                                        json!({ "settings": { "workspaces": { "items": next } } }),
                                                                        "已更新管理员启动选项",
                                                                        "window_manager",
                                                                        cx,
                                                                    );
                                                                })),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.2))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_primary)
                                                                    .child("以管理员启动"),
                                                            ),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(
                                                                Switch::new(SharedString::from(format!(
                                                                    "ws-ed-aot-{ai}"
                                                                )))
                                                                .checked(aot)
                                                                .on_change(cx.listener(move |this, v, _, cx| {
                                                                    let mut next = all_w_aot.clone();
                                                                    if let Some(aobj) = next
                                                                        .iter_mut()
                                                                        .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_2.as_str()))
                                                                        .and_then(|w| w.get_mut("apps"))
                                                                        .and_then(Value::as_array_mut)
                                                                        .and_then(|arr| arr.get_mut(ai))
                                                                        .and_then(Value::as_object_mut)
                                                                    {
                                                                        aobj.insert("alwaysOnTop".into(), json!(*v));
                                                                    }
                                                                    let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                                    write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                                    this.invoke_host_action_and_refresh(
                                                                        "windowManager.updateSettings",
                                                                        json!({ "settings": { "workspaces": { "items": next } } }),
                                                                        "已更新启动后置顶选项",
                                                                        "window_manager",
                                                                        cx,
                                                                    );
                                                                })),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.2))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_primary)
                                                                    .child("启动后置顶"),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child("窗口状态"),
                                                    )
                                                    .child(segmented_track(pal).children(
                                                        [
                                                            ("normal", "正常"),
                                                            ("maximized", "最大化"),
                                                            ("minimized", "最小化"),
                                                        ]
                                                        .into_iter()
                                                        .map(|(st_id, st_lbl)| {
                                                            let all_w_st = saved_workspaces.to_vec();
                                                            let wid_st = wsid.clone();
                                                            segmented_item(
                                                                SharedString::from(format!(
                                                                    "ws-ed-st-{ai}-{st_id}"
                                                                )),
                                                                st_lbl,
                                                                win_state == st_id,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let mut next = all_w_st.clone();
                                                                if let Some(aobj) = next
                                                                    .iter_mut()
                                                                    .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_st.as_str()))
                                                                    .and_then(|w| w.get_mut("apps"))
                                                                    .and_then(Value::as_array_mut)
                                                                    .and_then(|arr| arr.get_mut(ai))
                                                                    .and_then(Value::as_object_mut)
                                                                {
                                                                    aobj.insert("maximized".into(), json!(st_id == "maximized"));
                                                                    aobj.insert("minimized".into(), json!(st_id == "minimized"));
                                                                }
                                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                                write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                                this.invoke_host_action_and_refresh(
                                                                    "windowManager.updateSettings",
                                                                    json!({ "settings": { "workspaces": { "items": next } } }),
                                                                    format!("已将窗口状态设为：{st_lbl}"),
                                                                    "window_manager",
                                                                    cx,
                                                                );
                                                            }))
                                                        }),
                                                    )),
                                            ),
                                    )
                                    // 行 2：分屏分区槽位 + 启动透明度
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(12.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child("分屏分区槽位"),
                                                    )
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!("ws-ed-zdec-{ai}")),
                                                            "-",
                                                            24.0,
                                                        )
                                                        .flex_shrink_0()
                                                        .outline()
                                                        .disabled(zidx < 0)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut next = all_w_zdec.clone();
                                                            if let Some(aobj) = next
                                                                .iter_mut()
                                                                .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_3.as_str()))
                                                                .and_then(|w| w.get_mut("apps"))
                                                                .and_then(Value::as_array_mut)
                                                                .and_then(|arr| arr.get_mut(ai))
                                                                .and_then(Value::as_object_mut)
                                                            {
                                                                if zidx <= 0 {
                                                                    aobj.remove("zoneIndex");
                                                                } else {
                                                                    aobj.insert("zoneIndex".into(), json!(zidx - 1));
                                                                }
                                                            }
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "workspaces": { "items": next } } }),
                                                                "已更新应用分屏分区槽位",
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                    .child(micro_tag(
                                                        if zidx < 0 {
                                                            "精确坐标".to_string()
                                                        } else {
                                                            format!("分区 #{}/{}", zidx + 1, bound_zone_count)
                                                        },
                                                        zidx >= 0,
                                                        pal,
                                                    ))
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!("ws-ed-zinc-{ai}")),
                                                            "+",
                                                            24.0,
                                                        )
                                                        .flex_shrink_0()
                                                        .outline()
                                                        .disabled(zidx >= max_zone_idx)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut next = all_w_zinc.clone();
                                                            if let Some(aobj) = next
                                                                .iter_mut()
                                                                .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_4.as_str()))
                                                                .and_then(|w| w.get_mut("apps"))
                                                                .and_then(Value::as_array_mut)
                                                                .and_then(|arr| arr.get_mut(ai))
                                                                .and_then(Value::as_object_mut)
                                                            {
                                                                let next_z = if zidx < 0 { 0 } else { (zidx + 1).min(max_zone_idx) };
                                                                aobj.insert("zoneIndex".into(), json!(next_z));
                                                            }
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "workspaces": { "items": next } } }),
                                                                "已更新应用分屏分区槽位",
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child("启动透明度"),
                                                    )
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!("ws-ed-odec-{ai}")),
                                                            "-",
                                                            24.0,
                                                        )
                                                        .flex_shrink_0()
                                                        .outline()
                                                        .disabled(opa_pct <= 25)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let next_o = (opa_pct - 5).clamp(25, 100);
                                                            let mut next = all_w_odec.clone();
                                                            if let Some(aobj) = next
                                                                .iter_mut()
                                                                .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_5.as_str()))
                                                                .and_then(|w| w.get_mut("apps"))
                                                                .and_then(Value::as_array_mut)
                                                                .and_then(|arr| arr.get_mut(ai))
                                                                .and_then(Value::as_object_mut)
                                                            {
                                                                aobj.insert("opacityPercent".into(), json!(next_o));
                                                            }
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "workspaces": { "items": next } } }),
                                                                format!("已将启动透明度设为 {next_o}%"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                    .child(micro_tag(
                                                        format!("{opa_pct}%"),
                                                        opa_pct < 100,
                                                        pal,
                                                    ))
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!("ws-ed-oinc-{ai}")),
                                                            "+",
                                                            24.0,
                                                        )
                                                        .flex_shrink_0()
                                                        .outline()
                                                        .disabled(opa_pct >= 100)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let next_o = (opa_pct + 5).clamp(25, 100);
                                                            let mut next = all_w_oinc.clone();
                                                            if let Some(aobj) = next
                                                                .iter_mut()
                                                                .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_6.as_str()))
                                                                .and_then(|w| w.get_mut("apps"))
                                                                .and_then(Value::as_array_mut)
                                                                .and_then(|arr| arr.get_mut(ai))
                                                                .and_then(Value::as_object_mut)
                                                            {
                                                                aobj.insert("opacityPercent".into(), json!(next_o));
                                                            }
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "workspaces": { "items": next } } }),
                                                                format!("已将启动透明度设为 {next_o}%"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    // 行 3：启动命令行参数 + 单行保存
                                    .when_some(arg_inp_opt, |box_col, inp| {
                                        let inp_for_save = inp.clone();
                                        box_col.child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child("启动参数"),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(Input::new(&inp).cleanable(true)),
                                                )
                                                .child(
                                                    std_button(
                                                        SharedString::from(format!("ws-ed-arg-save-{ai}")),
                                                        "保存",
                                                        BTN_H_COMPACT,
                                                    )
                                                    .flex_shrink_0()
                                                    .outline()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let av = inp_for_save.read(cx).value().trim().to_string();
                                                        let mut next = all_w_arg.clone();
                                                        if let Some(aobj) = next
                                                            .iter_mut()
                                                            .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_7.as_str()))
                                                            .and_then(|w| w.get_mut("apps"))
                                                            .and_then(Value::as_array_mut)
                                                            .and_then(|arr| arr.get_mut(ai))
                                                            .and_then(Value::as_object_mut)
                                                        {
                                                            aobj.insert("args".into(), json!(av));
                                                        }
                                                        let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.updateSettings",
                                                            json!({ "settings": { "workspaces": { "items": next } } }),
                                                            "已保存该应用启动参数",
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        )
                                    }),
                            )
                        })
                }))
                .into_any_element()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .child(breadcrumb_bar)
            .child(stage_card)
            .child(meta_card)
            .child(add_bar)
            .child(apps_list_el)
            .into_any_element()
    }

    // ═════════════════════════════════════════════════════════════════════════
    // TAB 3: Quick Switch 切窗 — 1:1 对标 WebView2 四段式清晰架构
    //   1. 功能头卡（标题 + 描述 + 立即体验 + 主开关）
    //   2. 切换模式（双独立轨道：接管 Alt+Tab / 同应用速切 + 同应用快捷键录键槽）
    //   3. 预览、范围与窗口几何（标准统一 SettingRow + 记住尺寸行内置「重置位置」）
    //   4. 切窗面板内快捷键速查（9 枚物理键帽）
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn render_wm_quick_switch_tab(
        &mut self,
        wm_dom_snap: &Value,
        exe_available: bool,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let qs_enabled = Self::wm_feature_enabled(wm_dom_snap, "quickSwitch");
        let same_app_enabled = wm_dom_snap
            .pointer("/settings/quickSwitch/sameAppEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let remember_bounds = wm_dom_snap
            .pointer("/settings/quickSwitch/rememberBounds")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let same_app_combo = wm_dom_snap
            .pointer("/settings/quickSwitch/sameAppHotkey")
            .and_then(Value::as_str)
            .unwrap_or("Alt+`")
            .to_string();
        let same_app_rec = self.inline_hotkey_target.as_deref() == Some("wm-hk:sameAppHotkey");
        let qs_obj_reset = wm_dom_snap
            .pointer("/settings/quickSwitch")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        // 预先构建统一 Schema 行
        let row_alttab =
            self.render_setting_row_by_id("wm-qs-alttab", pal, true, is_narrow, true, window, cx);
        let row_same =
            self.render_setting_row_by_id("wm-qs-same", pal, false, is_narrow, true, window, cx);

        let appearance_specs: &[(&str, bool)] = &[
            ("wm-qs-prev", true),
            ("wm-qs-prev-desk", false), // 保持子级缩进，直隶属于「显示实时窗口预览」
            ("wm-qs-curd", true),
            ("wm-qs-curmon", true),
            ("wm-qs-nums", true),
            ("wm-qs-appnames", true),
            ("wm-qs-lgicons", true),
            ("wm-qs-borders", true),
            ("wm-qs-dens", true),
            ("wm-qs-pinyin", true),
        ];
        let mut appearance_rows: Vec<AnyElement> = Vec::with_capacity(appearance_specs.len() + 1);
        for (sid, flat_indent) in appearance_specs {
            let is_first = appearance_rows.is_empty();
            if let Some(el) =
                self.render_setting_row_by_id(sid, pal, is_first, is_narrow, *flat_indent, window, cx)
            {
                appearance_rows.push(el);
            }
        }

        // 1. 功能头卡
        let head_card = elevated_card(pal).child(wm_feature_header_row(
            "sparkles",
            "Quick Switch 窗口速切中枢",
            "自由缩放的双栏 Alt+Tab 切窗器，支持 60FPS DWM 实景预览、中文拼音首字母筛选、1-9 直达与独立同应用 Alt+` 速切",
            h_flex()
                .flex_shrink_0()
                .gap(px(10.0))
                .items_center()
                .child(
                    std_button("qs-try-now", "立即体验", BTN_H_COMPACT)
                        .flex_shrink_0()
                        .outline()
                        .disabled(!qs_enabled || !exe_available)
                        .icon(t3k_btn_icon("play"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "windowManager.execAction",
                                json!({ "action": canonical_wm_action("open_quick_switch") }),
                                "已呼出 Quick Switch 窗口速切面板".into(),
                                cx,
                            );
                        })),
                )
                .child(
                    Switch::new("wm-qs-master-toggle")
                        .checked(qs_enabled)
                        .disabled(!exe_available)
                        .on_change(cx.listener(|this, v, _, cx| {
                            this.toggle_wm_schema_switch("wm-qs-en", *v, cx);
                        })),
                )
                .into_any_element(),
            pal,
        ));

        // 2. 切换模式（双独立轨道）
        let tracks_section = v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            .child(section_heading("切换模式（双独立轨道）", pal))
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .when_some(row_alttab, |c, r| c.child(r))
                    .when_some(row_same, |c, r| c.child(r))
                    // 同应用速切快捷键紧贴在同应用开关下方，清晰成组
                    .when(qs_enabled && same_app_enabled, |card| {
                        card.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .relative()
                                .pl(px(26.0))
                                .pr(px(16.0))
                                .py(px(11.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(14.0))
                                        .top(px(8.0))
                                        .bottom(px(8.0))
                                        .w(px(2.0))
                                        .rounded(px(2.0))
                                        .bg(pal.border_subtle),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child("同应用窗口速切快捷键"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child("仅在当前软件的多个窗口之间极速轮换（默认 Alt+`），点击右侧键帽槽即可重录"),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            hotkey_recorder_slot(
                                                "wm-qs-sameapp-hk-rec",
                                                same_app_rec,
                                                false,
                                                pal,
                                            )
                                            .tooltip(|w, cx| {
                                                Tooltip::new("点击录制或修改同应用窗口速切快捷键 (Esc 取消)")
                                                    .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.inline_hotkey_target.as_deref()
                                                    == Some("wm-hk:sameAppHotkey")
                                                {
                                                    this.cancel_hotkey_recording(cx);
                                                } else {
                                                    this.begin_inline_hotkey_recording(
                                                        "wm-hk:sameAppHotkey",
                                                        false,
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(if same_app_rec {
                                                hotkey_recording_prompt("请按键... (Esc)", pal)
                                                    .into_any_element()
                                            } else if same_app_combo.trim().is_empty() {
                                                hotkey_empty_prompt("未绑定 · 点击录制", pal)
                                                    .into_any_element()
                                            } else {
                                                kbd_combo(&same_app_combo, pal).into_any_element()
                                            }),
                                        )
                                        .when(!same_app_combo.is_empty(), |r| {
                                            r.child(
                                                icon_button(
                                                    "wm-qs-sameapp-hk-clr",
                                                    "x",
                                                    "清空同应用速切快捷键",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_wm_hotkey_field("sameAppHotkey", "", cx);
                                                })),
                                            )
                                        }),
                                ),
                        )
                    }),
            );

        // 3. 预览、范围与窗口几何（含内联「重置位置」的记住尺寸行）
        let remember_bounds_row = h_flex()
            .w_full()
            .min_w_0()
            .px(px(16.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(pal.divider)
            .when(!qs_enabled, |r| r.bg(pal.wash))
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(12.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(180.0))
                    .gap(px(2.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("记住切窗面板拖拽尺寸与位置"),
                            )
                            .when(!qs_enabled, |r| {
                                r.child(
                                    div()
                                        .px(px(6.5))
                                        .py(px(1.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(px(11.8))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child("需先启用 Quick Switch 窗口速切"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child("保留手动拖拽调整后的面板位置、宽高与左右预览分栏比例"),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .when(!qs_enabled, |r| r.opacity(0.45))
                    .child(
                        std_button("qs-reset-bounds", "重置位置", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .disabled(!qs_enabled)
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next_qs = qs_obj_reset.clone();
                                next_qs.remove("customWidthDip");
                                next_qs.remove("customHeightDip");
                                next_qs.remove("customRelRect");
                                next_qs.insert("customMonitorId".into(), json!(""));
                                next_qs.insert("listWidthRatio".into(), json!(0.34));
                                let dom = this
                                    .domains
                                    .entry("window_manager".into())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(
                                    dom,
                                    "settings.quickSwitch",
                                    Value::Object(next_qs.clone()),
                                );
                                this.invoke_host_action_and_refresh(
                                    "windowManager.updateSettings",
                                    json!({ "settings": { "quickSwitch": next_qs } }),
                                    "已重置 Quick Switch 面板位置、尺寸与默认分栏比例",
                                    "window_manager",
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Switch::new("sw-wm-qs-rembounds-inline")
                            .checked(remember_bounds)
                            .disabled(!qs_enabled)
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.toggle_wm_schema_switch("wm-qs-rembounds", *v, cx);
                            })),
                    ),
            );

        let appearance_section = v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            .child(section_heading("预览、范围与窗口几何", pal))
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(appearance_rows)
                    .child(remember_bounds_row),
            );

        // 4. 底部切窗器内高频快捷键速查表（9 枚实体键帽）
        let qs_shortcuts: &[(&str, &str)] = &[
            ("F4", "关闭"),
            ("F5", "最小化"),
            ("F6", "最大化"),
            ("F7", "还原"),
            ("F8", "结束进程"),
            ("F9", "新建实例"),
            ("P", "置顶"),
            ("Z", "下一分区"),
            ("T", "托盘收纳 / 弹出"),
        ];
        let cheatsheet_card = elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .child(lucide_svg("keyboard", 14.5).text_color(pal.accent_text))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child("切窗面板内快捷操作速查"),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .children(qs_shortcuts.iter().map(|(k, desc)| {
                        h_flex()
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(kbd_cap(*k, pal))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(*desc),
                            )
                    })),
            );

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            .child(head_card)
            .child(tracks_section)
            .child(appearance_section)
            .child(cheatsheet_card)
            .into_any_element()
    }

    // ═════════════════════════════════════════════════════════════════════════
    // TAB 4: 窗口轻工具与热键 — 1:1 对标 WebView2 5 张独立轻工具卡 + 底部 2 列快捷键卡
    //   1. 窗口置顶 (Always on Top)
    //   2. 窗口透明度 (Window Opacity)
    //   3. 任意位置拖拽与缩放 (Alt-Drag + 排除应用名单)
    //   4. 活动窗口焦点高亮边框 (Focus Border)
    //   5. 多屏协同与托盘收纳 (Multi-Monitor & Tray + 4 枚快捷救援钮)
    //   6. 窗口管理全局快捷键（14 项 2 列均衡网格）
    // ═════════════════════════════════════════════════════════════════════════
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_wm_utilities_tab(
        &mut self,
        wm_dom_snap: &Value,
        altdrag_excluded_apps: &[String],
        wm_altdrag_excl_inp: &Entity<InputState>,
        exe_available: bool,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let aot_en = Self::wm_feature_enabled(wm_dom_snap, "alwaysOnTop");
        let aot_show_border = wm_dom_snap
            .pointer("/settings/alwaysOnTop/showBorder")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let aot_col = wm_dom_snap
            .pointer("/settings/alwaysOnTop/borderColor")
            .and_then(Value::as_str)
            .unwrap_or("#0ea5e9")
            .to_string();
        let aot_w = wm_dom_snap
            .pointer("/settings/alwaysOnTop/borderThickness")
            .and_then(Value::as_u64)
            .unwrap_or(2);

        let opa_en = Self::wm_feature_enabled(wm_dom_snap, "opacity");
        let altdrag_en = Self::wm_feature_enabled(wm_dom_snap, "altDrag");
        let focus_en = Self::wm_feature_enabled(wm_dom_snap, "focusBorder");
        let focus_col = wm_dom_snap
            .pointer("/settings/focusBorder/color")
            .and_then(Value::as_str)
            .unwrap_or("#8b5cf6")
            .to_string();
        let focus_w = wm_dom_snap
            .pointer("/settings/focusBorder/thickness")
            .and_then(Value::as_u64)
            .unwrap_or(2);
        let focus_rad = wm_dom_snap
            .pointer("/settings/focusBorder/cornerRadius")
            .and_then(Value::as_u64)
            .unwrap_or(10);
        let mm_en = Self::wm_feature_enabled(wm_dom_snap, "multiMonitor");

        // 按需预先渲染各卡片内部的标准 Schema 行（每项关闭时自动隐藏子配置，页面零冗余）
        let aot_rows: Vec<AnyElement> = if aot_en {
            [
                ("wm-aot-brd", true),
                ("wm-aot-thick", false),
                ("wm-aot-col", false),
            ]
            .into_iter()
            .filter_map(|(sid, flat)| {
                self.render_setting_row_by_id(sid, pal, false, is_narrow, flat, window, cx)
            })
            .collect()
        } else {
            Vec::new()
        };

        let opa_rows: Vec<AnyElement> = if opa_en {
            ["wm-opa-step", "wm-opa-min", "wm-opa-whl"]
                .into_iter()
                .filter_map(|sid| {
                    self.render_setting_row_by_id(sid, pal, false, is_narrow, true, window, cx)
                })
                .collect()
        } else {
            Vec::new()
        };

        let altdrag_rows: Vec<AnyElement> = if altdrag_en {
            ["wm-altdrag-mod", "wm-altdrag-snap"]
                .into_iter()
                .filter_map(|sid| {
                    self.render_setting_row_by_id(sid, pal, false, is_narrow, true, window, cx)
                })
                .collect()
        } else {
            Vec::new()
        };

        let focus_rows: Vec<AnyElement> = if focus_en {
            ["wm-focus-thick", "wm-focus-col", "wm-focus-rad"]
                .into_iter()
                .filter_map(|sid| {
                    self.render_setting_row_by_id(sid, pal, false, is_narrow, true, window, cx)
                })
                .collect()
        } else {
            Vec::new()
        };

        let mm_rows: Vec<AnyElement> = if mm_en {
            ["wm-mm-center", "wm-mm-tray"]
                .into_iter()
                .filter_map(|sid| {
                    self.render_setting_row_by_id(sid, pal, false, is_narrow, true, window, cx)
                })
                .collect()
        } else {
            Vec::new()
        };

        // 4.1 窗口置顶 Always on Top
        let aot_col_prev = aot_col.clone();
        let aot_col_hex = parse_hex_color(&aot_col).unwrap_or(0x0EA5E9);
        let card_aot = elevated_card(pal)
            .overflow_hidden()
            .child(wm_feature_header_row(
                "pin",
                "窗口置顶 (Always on Top)",
                "一键将任意窗口钉在最前方，支持彩色高亮识别边框清晰区分置顶态",
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button("wm-qa-aot", "切换置顶", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .disabled(!aot_en || !exe_available)
                            .icon(t3k_btn_icon("pin"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "windowManager.execAction",
                                    json!({ "action": "toggle_always_on_top" }),
                                    "已执行窗口置顶切换".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Switch::new("wm-util-sw-aot")
                            .checked(aot_en)
                            .disabled(!exe_available)
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.toggle_wm_schema_switch("wm-aot-en", *v, cx);
                            })),
                    )
                    .into_any_element(),
                pal,
            ))
            .children(aot_rows)
            .when(aot_en && aot_show_border, |card| {
                card.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .bg(pal.surface_elevated)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(7.0))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(12.0))
                                        .rounded(px(99.0))
                                        .bg(calibrated_rgb(aot_col_hex))
                                        .border_1()
                                        .border_color(pal.border_strong),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(format!(
                                            "当前置顶边框样式：{} · {}px",
                                            aot_col.to_uppercase(),
                                            aot_w
                                        )),
                                ),
                        )
                        .child(
                            std_button("wm-prev-aot-border", "实时预览置顶边框", BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("eye"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.previewBorderStyle",
                                        json!({
                                            "kind": "alwaysOnTop",
                                            "borderColor": aot_col_prev,
                                            "borderWidth": aot_w,
                                        }),
                                        "已在当前窗口实时演示置顶边框效果".into(),
                                        cx,
                                    );
                                })),
                        ),
                )
            });

        // 4.2 窗口透明度 Window Opacity
        let card_opacity = elevated_card(pal)
            .overflow_hidden()
            .child(wm_feature_header_row(
                "eye",
                "窗口透明度 (Window Opacity)",
                "通过热键或悬停窗口标题栏滚动滚轮，实时调节半透明对比参考",
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button("wm-qa-opareset", "重置透明度", BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .disabled(!opa_en || !exe_available)
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "windowManager.execAction",
                                    json!({ "action": "opacity_reset" }),
                                    "已重置前台窗口不透明度为 100%".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Switch::new("wm-util-sw-opa")
                            .checked(opa_en)
                            .disabled(!exe_available)
                            .on_change(cx.listener(|this, v, _, cx| {
                                this.toggle_wm_schema_switch("wm-opa-en", *v, cx);
                            })),
                    )
                    .into_any_element(),
                pal,
            ))
            .children(opa_rows);

        // 4.3 任意位置拖拽与缩放 Alt-Drag（内嵌排除应用名单）
        let alt_excl_add = altdrag_excluded_apps.to_vec();
        let alt_excl_all = altdrag_excluded_apps.to_vec();
        let alt_excl_inp_save = wm_altdrag_excl_inp.clone();
        let card_altdrag = elevated_card(pal)
            .overflow_hidden()
            .child(wm_feature_header_row(
                "mouse-pointer-click",
                "任意位置拖拽与缩放 (Alt-Drag)",
                "按住修饰键在窗口任意位置左键拖拽移动，右键从最近边角缩放窗口尺寸",
                Switch::new("wm-util-sw-altdrag")
                    .checked(altdrag_en)
                    .disabled(!exe_available)
                    .on_change(cx.listener(|this, v, _, cx| {
                        this.toggle_wm_schema_switch("wm-altdrag-en", *v, cx);
                    }))
                    .into_any_element(),
                pal,
            ))
            .children(altdrag_rows)
            .when(altdrag_en, |card| {
                card.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .gap(px(10.0))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(format!(
                                                    "排除应用名单 ({})",
                                                    altdrag_excluded_apps.len()
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child("在 Blender / CAD / Figma / 游戏等需要原生 Alt+拖拽 的软件中自动放行"),
                                        ),
                                )
                                .child(
                                    std_button(
                                        "wm-altdrag-excl-pick",
                                        "从屏幕抓取 / 选择应用",
                                        BTN_H_COMPACT,
                                    )
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "wm_altdrag_excl",
                                            "选择 Alt 拖拽排除应用",
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(wm_altdrag_excl_inp).cleanable(true)),
                                )
                                .child(
                                    std_button("wm-altdrag-excl-add", "添加排除", BTN_H_STANDARD)
                                        .flex_shrink_0()
                                        .outline()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let norm = normalize_exe_name(
                                                &alt_excl_inp_save.read(cx).value(),
                                            );
                                            if norm.is_empty() {
                                                this.toast_text = Some((
                                                    "请输入要排除的进程名（如 blender.exe）".into(),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let mut next = alt_excl_add.clone();
                                            if !next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                                next.push(norm);
                                            }
                                            alt_excl_inp_save
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            let dom = this
                                                .domains
                                                .entry("window_manager".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(
                                                dom,
                                                "settings.altDrag.excludedApps",
                                                json!(next),
                                            );
                                            this.invoke_host_action_and_refresh(
                                                "windowManager.updateSettings",
                                                json!({ "settings": { "altDrag": { "excludedApps": next } } }),
                                                "已更新 Alt 拖拽排除应用名单",
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .when(!altdrag_excluded_apps.is_empty(), |box_col| {
                            box_col.child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(altdrag_excluded_apps.iter().enumerate().map(
                                        |(i, app)| {
                                            let app_rm = app.clone();
                                            let list_now = alt_excl_all.clone();
                                            h_flex()
                                                .h(px(26.0))
                                                .pl(px(8.0))
                                                .pr(px(4.0))
                                                .gap(px(5.0))
                                                .items_center()
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .child(
                                                    lucide_svg("shield", 12.0)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .child(app.clone()),
                                                )
                                                .child(
                                                    icon_button(
                                                        SharedString::from(format!(
                                                            "wm-altdrag-excl-del-{i}"
                                                        )),
                                                        "x",
                                                        "移除排除应用",
                                                        20.0,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = list_now.clone();
                                                        next.retain(|x| {
                                                            !x.eq_ignore_ascii_case(&app_rm)
                                                        });
                                                        let dom = this
                                                            .domains
                                                            .entry("window_manager".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(
                                                            dom,
                                                            "settings.altDrag.excludedApps",
                                                            json!(next),
                                                        );
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.updateSettings",
                                                            json!({ "settings": { "altDrag": { "excludedApps": next } } }),
                                                            "已从 Alt 拖拽排除名单移除该应用",
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                        },
                                    )),
                            )
                        }),
                )
            });

        // 4.4 活动窗口焦点高亮边框 Focus Border
        let focus_col_prev = focus_col.clone();
        let focus_col_hex = parse_hex_color(&focus_col).unwrap_or(0x8B5CF6);
        let card_focus = elevated_card(pal)
            .overflow_hidden()
            .child(wm_feature_header_row(
                "crosshair",
                "活动窗口焦点高亮边框 (Focus Border)",
                "多屏密集办公时，为当前键盘焦点所在活动窗口绘制清晰克制的强调色外框",
                Switch::new("wm-util-sw-focus")
                    .checked(focus_en)
                    .disabled(!exe_available)
                    .on_change(cx.listener(|this, v, _, cx| {
                        this.toggle_wm_schema_switch("wm-focus-en", *v, cx);
                    }))
                    .into_any_element(),
                pal,
            ))
            .children(focus_rows)
            .when(focus_en, |card| {
                card.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .bg(pal.surface_elevated)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(7.0))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(12.0))
                                        .rounded(px(99.0))
                                        .bg(calibrated_rgb(focus_col_hex))
                                        .border_1()
                                        .border_color(pal.border_strong),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(format!(
                                            "当前焦点边框：{} · {}px · 圆角 {}px",
                                            focus_col.to_uppercase(),
                                            focus_w,
                                            focus_rad
                                        )),
                                ),
                        )
                        .child(
                            std_button("wm-prev-focus-border", "实时预览焦点边框", BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("sparkles"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.previewBorderStyle",
                                        json!({
                                            "kind": "focus",
                                            "borderColor": focus_col_prev,
                                            "borderWidth": focus_w,
                                            "cornerRadius": focus_rad,
                                        }),
                                        "已在当前窗口实时演示焦点高亮边框效果".into(),
                                        cx,
                                    );
                                })),
                        ),
                )
            });

        // 4.5 多屏协同与托盘收纳 Multi-Monitor & Tray
        let card_mm = elevated_card(pal)
            .overflow_hidden()
            .child(wm_feature_header_row(
                "monitor",
                "多屏协同与托盘收纳 (Multi-Monitor & Tray)",
                "新窗口居中于鼠标所在屏、跨屏快速抛窗、任意窗口收纳至托盘以及屏外窗口一键救援",
                Switch::new("wm-util-sw-mm")
                    .checked(mm_en)
                    .disabled(!exe_available)
                    .on_change(cx.listener(|this, v, _, cx| {
                        this.toggle_wm_schema_switch("wm-mm-en", *v, cx);
                    }))
                    .into_any_element(),
                pal,
            ))
            .children(mm_rows)
            .when(mm_en, |card| {
                card.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(11.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .gap(px(8.0))
                        .flex_wrap()
                        .child(
                            std_button("wm-qa-nextmon", "移至下一显示器", BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("monitor"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "move_next_monitor" }),
                                        "已将窗口移至下一台显示器".into(),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            std_button("wm-qa-nextzone", "移至下一分屏分区", BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("layout-grid"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "move_next_zone" }),
                                        "已将窗口移至下一个分屏分区".into(),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            std_button("wm-qa-rescue", "救援屏外失踪窗口", BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "rescue_offscreen" }),
                                        "已将全部屏外窗口拉回当前可见显示器".into(),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            std_button("wm-qa-restore-tray", "还原全部托盘窗口", BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("app-window"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "restore_all_tray" }),
                                        "已还原全部收纳到托盘的窗口".into(),
                                        cx,
                                    );
                                })),
                        ),
                )
            });

        // 4.6 底部窗口管理全局快捷键（14 项 2 列均衡网格，未启用功能柔灰显示）
        let cur_rec_target = self.inline_hotkey_target.clone().unwrap_or_default();
        let ws_hub_resolved = find_setting_by_id("wm-hk-ws-hub")
            .and_then(|d| resolve_domain_value(&self.domains, d).as_str().map(String::from));

        let build_hk_cell = |hi: usize,
                             hk_key: &'static str,
                             feat_key: &'static str,
                             hk_label: &'static str,
                             hk_dft: &'static str,
                             cx: &mut Context<Self>|
         -> AnyElement {
            let feat_active = Self::wm_feature_enabled(wm_dom_snap, feat_key);
            let cur_combo = if hk_key == "openWorkspaceHub" {
                wm_dom_snap
                    .pointer("/settings/hotkeys/openWorkspaceHub")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| ws_hub_resolved.clone())
                    .unwrap_or_else(|| hk_dft.to_string())
            } else {
                wm_dom_snap
                    .pointer(&format!("/settings/hotkeys/{hk_key}"))
                    .and_then(Value::as_str)
                    .unwrap_or(hk_dft)
                    .to_string()
            };
            let target_id = format!("wm-hk:{hk_key}");
            let is_rec = cur_rec_target == target_id;

            h_flex()
                .flex_1()
                .min_w_0()
                .min_h(px(42.0))
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(if is_rec { pal.accent } else { pal.border_hairline })
                .when(!feat_active && !is_rec, |el| el.opacity(0.62))
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    truncated_text_with_tooltip(
                        SharedString::from(format!("wm-hk-lbl-{hi}")),
                        hk_label,
                        12.4,
                        FontWeight::MEDIUM,
                        pal.text_primary,
                    )
                    .flex_1(),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .items_center()
                        .child(
                            hotkey_recorder_slot(
                                SharedString::from(format!("wm-hk-rec-{hi}")),
                                is_rec,
                                false,
                                pal,
                            )
                            .tooltip(|w, cx| {
                                Tooltip::new("点击录制或修改快捷键 (Esc 取消)").build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let tid = format!("wm-hk:{hk_key}");
                                if this.inline_hotkey_target.as_deref() == Some(tid.as_str()) {
                                    this.cancel_hotkey_recording(cx);
                                } else {
                                    this.begin_inline_hotkey_recording(tid, false, cx);
                                }
                            }))
                            .child(if is_rec {
                                hotkey_recording_prompt("请按键... (Esc)", pal).into_any_element()
                            } else if cur_combo.trim().is_empty() {
                                hotkey_empty_prompt("未绑定", pal).into_any_element()
                            } else {
                                kbd_combo(&cur_combo, pal).into_any_element()
                            }),
                        )
                        .when(!cur_combo.is_empty(), |r| {
                            r.child(
                                icon_button(
                                    SharedString::from(format!("wm-hk-clr-{hi}")),
                                    "x",
                                    "清空快捷键",
                                    24.0,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.save_wm_hotkey_field(hk_key, "", cx);
                                })),
                            )
                        }),
                )
                .into_any_element()
        };

        let mut hk_grid_rows: Vec<AnyElement> = Vec::new();
        if is_narrow {
            for (hi, &(hk_key, feat_key, hk_label, hk_dft)) in WM_HOTKEY_GRID_SPECS.iter().enumerate()
            {
                hk_grid_rows.push(build_hk_cell(hi, hk_key, feat_key, hk_label, hk_dft, cx));
            }
        } else {
            for (row_idx, chunk) in WM_HOTKEY_GRID_SPECS.chunks(2).enumerate() {
                let mut row_flex = h_flex().w_full().min_w_0().gap(px(10.0));
                for (offset, &(hk_key, feat_key, hk_label, hk_dft)) in chunk.iter().enumerate() {
                    let hi = row_idx * 2 + offset;
                    row_flex = row_flex.child(build_hk_cell(
                        hi, hk_key, feat_key, hk_label, hk_dft, cx,
                    ));
                }
                if chunk.len() == 1 {
                    row_flex = row_flex.child(div().flex_1().min_w_0());
                }
                hk_grid_rows.push(row_flex.into_any_element());
            }
        }

        let hotkeys_section = v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            .child(section_heading("窗口管理快捷键", pal))
            .child(
                elevated_card(pal)
                    .p(px(14.0))
                    .gap(px(8.0))
                    .children(hk_grid_rows),
            );

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            .child(card_aot)
            .child(card_opacity)
            .child(card_altdrag)
            .child(card_focus)
            .child(card_mm)
            .child(hotkeys_section)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wm_hotkey_grid_specs_has_14_balanced_items() {
        assert_eq!(WM_HOTKEY_GRID_SPECS.len(), 14);
        assert_eq!(WM_HOTKEY_GRID_SPECS.len() % 2, 0);
        assert!(WM_HOTKEY_GRID_SPECS.iter().any(|(k, _, _, _)| *k == "openWorkspaceHub"));
        assert!(WM_HOTKEY_GRID_SPECS.iter().any(|(k, _, _, _)| *k == "toggleAlwaysOnTop"));
    }

    #[test]
    fn normalize_workspace_app_stage_box_clamps_rel_and_pixel_rects() {
        let rel = json!({ "relRect": { "x": 0.0, "y": 0.0, "w": 0.5, "h": 1.0 } });
        let (x, y, w, h) = normalize_workspace_app_stage_box(&rel, 3456, 2160);
        assert!(x >= 0.02 && y >= 0.02);
        assert!((w - 0.5).abs() < 1e-4);
        assert!(h <= 0.92);

        let px_rect = json!({ "rect": { "x": 1728, "y": 0, "w": 1728, "h": 2160 } });
        let (px_x, _, px_w, _) = normalize_workspace_app_stage_box(&px_rect, 3456, 2160);
        assert!((px_x - 0.5).abs() < 0.03);
        assert!((px_w - 0.5).abs() < 1e-4);
    }

    #[test]
    fn extract_leaf_name_handles_windows_paths() {
        assert_eq!(extract_leaf_name(r"C:\repo\Tools3000\"), "Tools3000");
        assert_eq!(extract_leaf_name(r"C:/Users/yuan2/Documents"), "Documents");
    }
}
