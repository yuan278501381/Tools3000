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

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, AnyElement, Context, Div, ElementId, Entity, FontWeight, Hsla, Image,
    ImageSource, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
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
    canonical_wm_action, icon_button, parse_hex_color,
    selectable_chip, std_button, SettingsAppView, SnapLayoutModel,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, icon_arrow_back, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{calibrated_rgb, GpuiPalette};
use crate::ui_primitives::{
    aluminum_monitor_mockup, compute_monitor_mockup_size, elevated_card, flat_divider,
    format_monitor_aspect_badge, hotkey_recorder_slot, kbd_cap, kbd_combo, kbd_combo_compact,
    micro_tag, pill_shadows, section_heading, segmented_item, segmented_track, t3k_btn_icon,
    t3k_input, truncated_text_with_tooltip, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD,
    R_CONTROL,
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

/// 工作区捕获条目真实彩色 PNG 图标有界缓存（上限 128 项，避免逐帧重复 Base64 解码）
fn ws_app_icon_cache() -> &'static Mutex<HashMap<u64, Option<Arc<Image>>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Option<Arc<Image>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 离开窗口管理页、关闭设置窗或触发显式内存修剪时释放工作区图标解码缓存，防止静态位图滞留堆内存
pub(super) fn clear_ws_app_icon_cache() {
    if let Ok(mut guard) = ws_app_icon_cache().lock() {
        guard.clear();
    }
}

fn resolve_ws_app_icon(app: &Value) -> Option<Arc<Image>> {
    let uri = app.get("iconDataUrl").and_then(Value::as_str)?.trim();
    if uri.is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    uri.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(guard) = ws_app_icon_cache().lock() {
        if let Some(cached) = guard.get(&key) {
            return cached.clone();
        }
    }
    let decoded = crate::views::quicklook::types::decode_data_uri_to_gpui_image(uri);
    if let Ok(mut guard) = ws_app_icon_cache().lock() {
        if guard.len() >= 128 {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

/// 渲染工作区条目图标（优先使用捕获到的真实软件彩色图标 `iconDataUrl`，缺失时降级至 Lucide 矢量图标）
fn render_ws_app_icon(app: &Value, is_folder: bool, size_px: f32, fallback_color: Hsla) -> AnyElement {
    if let Some(icon_img) = resolve_ws_app_icon(app) {
        return img(ImageSource::Image(icon_img))
            .size(px(size_px))
            .flex_shrink_0()
            .object_fit(ObjectFit::Contain)
            .into_any_element();
    }
    lucide_svg(
        if is_folder { "folder-open" } else { "app-window" },
        size_px,
    )
    .flex_shrink_0()
    .text_color(fallback_color)
    .into_any_element()
}

/// 舞台微缩显示器描述符（对齐 WebView2 `MonitorDescriptor`）
#[derive(Clone, Debug)]
struct WsStageMonitor {
    id: String,
    width: u32,
    height: u32,
    work_x: f32,
    work_y: f32,
    work_w: f32,
    work_h: f32,
}

fn build_ws_stage_monitors(monitors: &[Value]) -> Vec<WsStageMonitor> {
    let mut out = Vec::new();
    for m in monitors {
        let id = m.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let w = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let h = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        if w == 0 || h == 0 {
            continue;
        }
        let wa = m.get("workArea").or_else(|| m.get("rect")).and_then(Value::as_object);
        let work_x = wa.and_then(|o| o.get("x")).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let work_y = wa.and_then(|o| o.get("y")).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let work_w = wa
            .and_then(|o| o.get("w"))
            .and_then(Value::as_f64)
            .filter(|&v| v > 0.0)
            .unwrap_or(w as f64) as f32;
        let work_h = wa
            .and_then(|o| o.get("h"))
            .and_then(Value::as_f64)
            .filter(|&v| v > 0.0)
            .unwrap_or(h as f64) as f32;
        out.push(WsStageMonitor {
            id,
            width: w,
            height: h,
            work_x,
            work_y,
            work_w,
            work_h,
        });
    }
    if out.is_empty() {
        let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
        out.push(WsStageMonitor {
            id: "primary".to_string(),
            width: pw,
            height: ph,
            work_x: 0.0,
            work_y: 0.0,
            work_w: pw as f32,
            work_h: ph as f32,
        });
    }
    out
}

fn resolve_app_monitor_bucket(app: &Value, stage_monitors: &[WsStageMonitor]) -> usize {
    if let Some(mi) = app.get("monitorIndex").and_then(Value::as_u64) {
        let idx = mi as usize;
        if idx < stage_monitors.len() {
            return idx;
        }
    }
    if let Some(mid) = app.get("monitorId").and_then(Value::as_str) {
        if let Some(idx) = stage_monitors
            .iter()
            .position(|m| m.id.eq_ignore_ascii_case(mid))
        {
            return idx;
        }
    }
    0
}

/// 计算工作区单个应用在指定微缩显示器中的归一化包围盒 `(left, top, width, height)`（1:1 对齐 WebView2 `getNormalizedStageBox`）
fn normalize_workspace_app_stage_box_for_monitor(
    app: &Value,
    mon: &WsStageMonitor,
) -> (f32, f32, f32, f32) {
    if app.get("maximized").and_then(Value::as_bool).unwrap_or(false) {
        return (0.02, 0.02, 0.96, 0.96);
    }
    if let Some(rr) = app.get("relRect").and_then(Value::as_object) {
        let x = rr.get("relX").or_else(|| rr.get("x")).and_then(Value::as_f64);
        let y = rr.get("relY").or_else(|| rr.get("y")).and_then(Value::as_f64);
        let w = rr.get("relW").or_else(|| rr.get("w")).and_then(Value::as_f64);
        let h = rr.get("relH").or_else(|| rr.get("h")).and_then(Value::as_f64);
        if let (Some(rx), Some(ry), Some(rw), Some(rh)) = (x, y, w, h) {
            if rw > 0.0 && rh > 0.0 {
                let cw = (rw as f32).clamp(0.14, 0.96);
                let ch = (rh as f32).clamp(0.16, 0.96);
                let cx = (rx as f32).clamp(0.01, (0.99 - cw).max(0.01));
                let cy = (ry as f32).clamp(0.01, (0.99 - ch).max(0.01));
                return (cx, cy, cw, ch);
            }
        }
    }
    let mw = mon.work_w.max(640.0);
    let mh = mon.work_h.max(400.0);
    if let Some(r) = app.get("rect").and_then(Value::as_object) {
        let rx = r.get("x").and_then(Value::as_f64).unwrap_or(mon.work_x as f64) as f32;
        let ry = r.get("y").and_then(Value::as_f64).unwrap_or(mon.work_y as f64) as f32;
        let rw = r.get("w").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let rh = r.get("h").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        if rw > 0.0 && rh > 0.0 {
            let cw = (rw / mw).clamp(0.14, 0.96);
            let ch = (rh / mh).clamp(0.16, 0.96);
            let cx = ((rx - mon.work_x) / mw).clamp(0.01, (0.99 - cw).max(0.01));
            let cy = ((ry - mon.work_y) / mh).clamp(0.01, (0.99 - ch).max(0.01));
            return (cx, cy, cw, ch);
        }
    }
    (0.12, 0.10, 0.76, 0.78)
}

/// 单屏兼容包装（供回归单元测试使用）
#[cfg(test)]
fn normalize_workspace_app_stage_box(app: &Value, phys_w: u32, phys_h: u32) -> (f32, f32, f32, f32) {
    let mon = WsStageMonitor {
        id: "primary".to_string(),
        width: phys_w,
        height: phys_h,
        work_x: 0.0,
        work_y: 0.0,
        work_w: phys_w as f32,
        work_h: phys_h as f32,
    };
    normalize_workspace_app_stage_box_for_monitor(app, &mon)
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

/// 支持动态多语言 Tooltip 的扁平删除按钮（不依赖 &'static str）
fn wm_flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

/// 支持多语言与 RTL 逻辑方向的录制态提示
fn wm_hotkey_recording_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    h_dir()
        .px(px(4.5))
        .gap(px(6.0))
        .items_center()
        .child(lucide_svg("keyboard", 13.5).flex_shrink_0().text_color(pal.accent_text))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .whitespace_nowrap()
                .child(text.into()),
        )
}

/// 支持多语言的未绑定提示
fn wm_hotkey_empty_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    div()
        .px(px(4.5))
        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .whitespace_nowrap()
        .child(text.into())
}

/// 统一功能头卡片横幅（左图标 + 标题 + 说明，右可选快捷按钮 + 模块独立开关），1:1 对标 WebView2 `.wm-feature-head`
fn wm_feature_header_row(
    icon_name: &'static str,
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    right_controls: AnyElement,
    pal: GpuiPalette,
) -> AnyElement {
    h_dir()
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
                .min_w(px(200.0))
                .items_start_dir()
                .gap(px(3.0))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(7.0))
                        .items_center()
                        .child(
                            lucide_svg(icon_name, 16.0)
                                .flex_shrink_0()
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title.into()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(desc.into()),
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
        monitors: &[Value],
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
        // 若当前处于聚焦式「视图 B：面包屑独立编辑页」，直接全视口呈现吸顶双层舞台 + 独立滚动分组应用列表，
        // 避免顶部功能头卡与热键卡挤占 220px 垂直空间导致微缩舞台滚出屏幕外
        let editing_ws_opt = if !editing_ws_id.is_empty() {
            saved_workspaces
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(editing_ws_id))
                .cloned()
        } else {
            None
        };
        if let Some(ws) = editing_ws_opt {
            return self.render_wm_workspace_editor_view(
                ws,
                saved_workspaces,
                monitors,
                layouts,
                active_layout,
                editing_ws_app_args_inputs,
                wm_ws_edit_name_inp,
                pal,
                is_narrow,
                window,
                cx,
            );
        }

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
            i18n::tr_zh("桌面工作区 (Workspaces)"),
            i18n::tr_zh("一键快照当前运行的桌面应用与窗口坐标，随时一键恢复整套编码、写作或日常办公环境"),
            h_dir()
                .flex_shrink_0()
                .flex_wrap()
                .gap(px(10.0))
                .items_center()
                .child(
                    std_button("open-ws-hub", i18n::tr_zh("打开快速中枢"), BTN_H_COMPACT)
                        .flex_shrink_0()
                        .outline()
                        .disabled(!exe_available)
                        .icon(t3k_btn_icon("play"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "windowManager.execAction",
                                json!({ "action": canonical_wm_action("open_workspace_hub") }),
                                i18n::tr_zh_str("已打开工作区快速中枢"),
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

        let workbench_body = self.render_wm_workspace_list_view(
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
        );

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
                            .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between().flex_wrap())
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.0))
                                    .child(t3k_input(wm_ws_search_inp, BTN_H_COMPACT).cleanable(true)),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(segmented_track(pal).flex_row_dir().flex_wrap().children(
                                        [
                                            ("recent", i18n::tr_zh_str("最近启动")),
                                            ("name", i18n::tr_zh_str("按名称")),
                                            ("apps", i18n::tr_zh_str("按应用数")),
                                        ]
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
                                        std_button("ws-new-blank", i18n::tr_zh("新建空白"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("folder-plus"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let unix_ms = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|d| d.as_millis())
                                                    .unwrap_or(0);
                                                let new_id = format!("ws_{unix_ms}");
                                                let new_name = i18n::tr_zh_fmt_str(
                                                    "工作区 #{{index}}",
                                                    &[("index", &ws_next_num.to_string())],
                                                );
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
                                                    i18n::tr_zh_fmt_str(
                                                        "已创建空白工作区「{{name}}」，可继续添加应用或文件夹",
                                                        &[("name", &new_name)],
                                                    ),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("ws-redframe-cap", i18n::tr_zh("捕获实时工作区"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("camera"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "windowManager.startWorkspaceCapture",
                                                    json!({}),
                                                    i18n::tr_zh_str("已进入实时工作区捕获模式，整理好窗口后点击桌面悬浮栏「捕获」即可"),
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
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(16.0))
                    .py(px(11.0))
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .child(t3k_input(self.lazy_input(super::LazyInputSlot::WorkspaceName), BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        std_button("ws-capture-btn", i18n::tr_zh("立即快照捕获"), BTN_H_STANDARD)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("camera"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("当前为独立预览模式，请从主程序启动以捕获工作区快照"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let name = this
                                    .lazy_input_value(super::LazyInputSlot::WorkspaceName, cx)
                                    .trim()
                                    .to_string();
                                let final_name = if name.is_empty() {
                                    i18n::tr_zh_fmt_str(
                                        "工作区 #{{index}}",
                                        &[("index", &ws_next_num.to_string())],
                                    )
                                } else {
                                    name
                                };
                                if let Some(inp) = this.try_lazy_input(super::LazyInputSlot::WorkspaceName).cloned() {
                                    inp.update(cx, |s, cx| s.set_value("", window, cx));
                                }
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
                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(if saved_workspaces.is_empty() {
                            i18n::tr_zh("暂无已保存的工作区")
                        } else {
                            i18n::tr_zh("未找到匹配的工作区")
                        }),
                )
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(if saved_workspaces.is_empty() {
                            i18n::tr_zh("点击上方「捕获实时工作区」或「新建空白」，即可一键编排并保存整套桌面布局")
                        } else {
                            i18n::tr_zh("请尝试更换搜索词或清空上方搜索框")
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
                        .map(str::to_string)
                        .unwrap_or_else(|| i18n::tr_zh_str("未命名工作区"));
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
                        i18n::tr_zh_str("尚未启动")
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
                            h_dir()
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
                                        .min_w(px(220.0))
                                        .items_start_dir()
                                        .gap(px(9.0))
                                        .child(
                                            h_dir()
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
                                            h_dir()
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
                                                            .unwrap_or_else(|| i18n::tr_zh_str("应用"));
                                                        let is_min = app
                                                            .get("minimized")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(false);
                                                        let wsid_item = wsid.clone();
                                                        let wsid_term = wsid.clone();
                                                        let albl_run = albl.clone();
                                                        let albl_term = albl.clone();

                                                        h_dir()
                                                            .h(px(26.0))
                                                            .pl(px(if is_rtl() && has_dir { 4.0 } else { 8.0 }))
                                                            .pr(px(if !is_rtl() && has_dir { 4.0 } else { 8.0 }))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(pal.surface_elevated)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .when(is_min, |c| c.opacity(0.75))
                                                            .gap(px(5.0))
                                                            .items_center()
                                                            .child(
                                                                h_dir()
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
                                                                            i18n::tr_zh_fmt_str(
                                                                                "已单项启动：{{name}}",
                                                                                &[("name", &albl_run)],
                                                                            ),
                                                                            cx,
                                                                        );
                                                                    }))
                                                                    .child(render_ws_app_icon(
                                                                        app,
                                                                        is_folder,
                                                                        14.5,
                                                                        pal.accent_text,
                                                                    ))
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
                                                                        i18n::tr_zh("在终端中打开此目录"),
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
                                                                            i18n::tr_zh_fmt_str(
                                                                                "已在终端打开目录：{{name}}",
                                                                                &[("name", &albl_term)],
                                                                            ),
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
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(if card_expanded {
                                                                i18n::tr_zh_str("收起")
                                                            } else {
                                                                i18n::tr_zh_fmt_str(
                                                                    "+{{count}} 更多",
                                                                    &[("count", &hidden_more.to_string())],
                                                                )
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
                                                        .px(px(2.0))
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_fmt(
                                                            "共 {{count}} 项",
                                                            &[("count", &apps.len().to_string())],
                                                        )),
                                                ),
                                        )
                                        // 底部时间元数据
                                        .child(
                                            h_dir()
                                                .gap(px(5.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("clock", 12.0)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_fmt(
                                                            "上次启动：{{time}}",
                                                            &[("time", &last_fmt)],
                                                        )),
                                                ),
                                        ),
                                )
                                // 右侧 4 枚清爽操作按钮（主按钮「启动」+ 3 枚轻图标按钮）
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(
                                            std_button(
                                                SharedString::from(format!("ws-launch-{i}")),
                                                i18n::tr_zh("启动"),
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
                                                    i18n::tr_zh_fmt_str(
                                                        "正在启动工作区「{{name}}」...",
                                                        &[("name", &name_run)],
                                                    ),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("ws-edit-{i}")),
                                                "pencil",
                                                i18n::tr_zh("编辑此工作区"),
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                // 进入独立编辑页前默认折叠所有应用手风琴行、清空悬停态并滚回页顶，确保面包屑与吸顶舞台完整露出
                                                let prefix = format!("ws_app_exp:{wsid_edit}:");
                                                this.ui_flags.retain(|k, _| !k.starts_with(&prefix));
                                                this.ws_hovered_app_idx = None;
                                                this.ui_strings
                                                    .insert("wm_ws_editing_id".into(), wsid_edit.clone());
                                                edit_name_inp.update(cx, |s, cx| {
                                                    s.set_value(name_edit.clone(), window, cx)
                                                });
                                                this.scroll_main_to_top();
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("ws-shortcut-{i}")),
                                                "external-link",
                                                i18n::tr_zh("创建桌面快捷方式"),
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !is_ipc_connected() {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("独立预览模式无法创建桌面快捷方式"),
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
                                            wm_flat_trash_button(
                                                SharedString::from(format!("ws-del-{i}")),
                                                i18n::tr_zh("删除此工作区"),
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next_items = all_ws_del.clone();
                                                next_items.retain(|w| {
                                                    w.get("id").and_then(Value::as_str)
                                                        != Some(wsid_del.as_str())
                                                });
                                                this.open_confirm_modal(
                                                    i18n::tr_zh_str("确认删除工作区"),
                                                    i18n::tr_zh_fmt_str(
                                                        "确定要删除工作区「{{name}}」吗？此操作无法撤销。",
                                                        &[("name", &name_del)],
                                                    ),
                                                    i18n::tr_zh_str("确认删除"),
                                                    true,
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "workspaces": { "items": next_items } } }),
                                                    i18n::tr_zh_fmt_str(
                                                        "已删除工作区「{{name}}」",
                                                        &[("name", &name_del)],
                                                    ),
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

    /// Workspaces 视图 B：吸顶双层交互式微缩桌面舞台 + 底部任务栏 + 独立滚动分组手风琴列表（1:1 复刻并超越 WebView2）
    #[allow(clippy::too_many_arguments)]
    fn render_wm_workspace_editor_view(
        &self,
        ws: Value,
        saved_workspaces: &[Value],
        monitors: &[Value],
        layouts: &[SnapLayoutModel],
        active_layout: Option<&SnapLayoutModel>,
        editing_ws_app_args_inputs: &[Entity<InputState>],
        wm_ws_edit_name_inp: &Entity<InputState>,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wsid = ws.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let ws_name = ws
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| i18n::tr_zh_str("未命名工作区"));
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

        let stage_monitors = build_ws_stage_monitors(monitors);
        let minimized_apps: Vec<(usize, &Value)> = apps
            .iter()
            .enumerate()
            .filter(|(_, a)| a.get("minimized").and_then(Value::as_bool).unwrap_or(false))
            .collect();
        let screen_groups: Vec<(usize, &WsStageMonitor, Vec<(usize, &Value)>)> = stage_monitors
            .iter()
            .enumerate()
            .map(|(sidx, mon)| {
                let entries: Vec<(usize, &Value)> = apps
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| {
                        !a.get("minimized").and_then(Value::as_bool).unwrap_or(false)
                            && resolve_app_monitor_bucket(a, &stage_monitors) == sidx
                    })
                    .collect();
                (sidx, mon, entries)
            })
            .collect();

        let hovered_idx = self.ws_hovered_app_idx.filter(|&idx| idx < apps.len());
        let hovered_is_minimized = hovered_idx
            .and_then(|idx| apps.get(idx))
            .and_then(|a| a.get("minimized").and_then(Value::as_bool))
            .unwrap_or(false);

        let wsid_save = wsid.clone();
        let all_ws_save = saved_workspaces.to_vec();
        let name_inp_save = wm_ws_edit_name_inp.clone();
        let args_inps_save = editing_ws_app_args_inputs.to_vec();
        let wsid_recap = wsid.clone();
        let wsid_bexe = wsid.clone();
        let wsid_bfol = wsid.clone();
        let wsid_sc = wsid.clone();
        let ws_name_sc = ws_name.clone();

        // 1. 面包屑顶栏：← 工作区 / 编辑工作区 | 重新捕获桌面 / 生成快捷方式 / 保存并返回
        let breadcrumb_bar = h_dir()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .flex_1()
                    .min_w(px(180.0))
                    .child(
                        std_button("ws-ed-back", i18n::tr_zh("工作区"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .icon(t3k_btn_icon(icon_arrow_back()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ws_hovered_app_idx = None;
                                this.ui_strings.remove("wm_ws_editing_id");
                                this.scroll_main_to_top();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child("/"),
                    )
                    .child(
                        truncated_text_with_tooltip(
                            "ws-ed-breadcrumb-title",
                            i18n::tr_zh_fmt_str("编辑工作区 · {{name}}", &[("name", &ws_name)]),
                            14.0,
                            FontWeight::SEMIBOLD,
                            pal.text_primary,
                        )
                        .flex_1()
                        .min_w_0(),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        std_button("ws-ed-recapture", i18n::tr_zh("重新捕获桌面"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("camera"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke_host_action(
                                    "windowManager.startWorkspaceCapture",
                                    json!({ "workspaceId": wsid_recap }),
                                    i18n::tr_zh_str("已进入实时工作区捕获模式，可重新编排后覆盖此工作区"),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("ws-ed-create-sc", i18n::tr_zh("桌面快捷方式"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("独立预览模式无法创建桌面快捷方式"),
                                        true,
                                    ));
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
                    )
                    .child(
                        std_button("ws-ed-save-done", i18n::tr_zh("保存并返回"), BTN_H_COMPACT)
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
                                this.ws_hovered_app_idx = None;
                                this.ui_strings.remove("wm_ws_editing_id");
                                this.scroll_main_to_top();
                                this.invoke_host_action_and_refresh(
                                    "windowManager.updateSettings",
                                    json!({ "settings": { "workspaces": { "items": next } } }),
                                    i18n::tr_zh_str("已保存工作区编排修改"),
                                    "window_manager",
                                    cx,
                                );
                            })),
                    ),
            );

        // 2. 顶部吸顶双层交互式多屏舞台（屏幕真实坐标窗口层 + 底部任务栏最小化图标条 + 实时悬停状态解说条）
        let multi_screen = screen_groups.len() > 1;
        let max_mon_w = if multi_screen { 236.0 } else { 288.0 };
        let max_mon_h = if multi_screen { 120.0 } else { 132.0 };
        // 微缩屏幕窗口采用 100% 不透明实色底，彻底杜绝云母/亚克力半透明模式下底层叠放窗口文字透穿重影
        let solid_win_bg = if pal.dark {
            Hsla { h: pal.surface_bg.h, s: pal.surface_bg.s, l: pal.surface_bg.l.max(0.16), a: 1.0 }
        } else {
            Hsla { h: 0.0, s: 0.0, l: 0.995, a: 1.0 }
        };
        let solid_hovered_win_bg = if pal.dark {
            Hsla {
                h: pal.accent.h,
                s: (pal.accent.s * 0.60).clamp(0.25, 0.72),
                l: 0.22,
                a: 1.0,
            }
        } else {
            Hsla {
                h: pal.accent.h,
                s: (pal.accent.s * 0.78).clamp(0.30, 0.88),
                l: 0.93,
                a: 1.0,
            }
        };

        let monitor_columns: Vec<AnyElement> = screen_groups
            .iter()
            .map(|(sidx, mon, entries)| {
                let (mon_w, mon_h) =
                    compute_monitor_mockup_size(mon.width, mon.height, max_mon_w, max_mon_h);
                let usable_h = (mon_h - 10.0).max(56.0);
                let aspect = format_monitor_aspect_badge(mon.width, mon.height);

                // 确保当前悬停的打开窗口最后绘制（最高 Z 层级），彻底免受其他叠放窗口遮挡！
                let mut ordered_entries: Vec<(usize, &Value)> = entries.clone();
                if let Some(hi) = hovered_idx {
                    if let Some(pos) = ordered_entries.iter().position(|(ai, _)| *ai == hi) {
                        let active_item = ordered_entries.remove(pos);
                        ordered_entries.push(active_item);
                    }
                }

                let stage_body: AnyElement = if ordered_entries.is_empty() {
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(3.0))
                        .child(lucide_svg("monitor", 16.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh("无打开窗口")),
                        )
                        .into_any_element()
                } else {
                    div()
                        .relative()
                        .w_full()
                        .h_full()
                        .children(ordered_entries.into_iter().map(|(ai, app)| {
                            let (nx, ny, nw, nh) =
                                normalize_workspace_app_stage_box_for_monitor(app, mon);
                            let exp_k = format!("ws_app_exp:{wsid}:{ai}");
                            let is_hovered = hovered_idx == Some(ai);
                            let is_dimmed = hovered_idx.is_some() && !is_hovered;
                            let is_folder =
                                app.get("entryKind").and_then(Value::as_str) == Some("folder");
                            let lbl = app
                                .get("appName")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .or_else(|| app.get("processName").and_then(Value::as_str))
                                .map(str::to_string)
                                .unwrap_or_else(|| i18n::tr_zh_str("窗口"));
                            let win_w = (nw * mon_w).max(40.0);
                            let win_h = (nh * usable_h).max(26.0);
                            let show_label = win_w >= 86.0 && (is_hovered || hovered_idx.is_none());

                            v_flex()
                                .id(SharedString::from(format!("ws-stage-win-{ai}")))
                                .absolute()
                                .left(px(nx * mon_w))
                                .top(px(ny * usable_h))
                                .w(px(win_w))
                                .h(px(win_h))
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .cursor_pointer()
                                .bg(if is_hovered {
                                    solid_hovered_win_bg
                                } else {
                                    solid_win_bg
                                })
                                .border_1()
                                .border_color(if is_hovered { pal.accent } else { pal.border_strong })
                                .when(is_dimmed, |d| d.opacity(0.26))
                                .shadow(pill_shadows(pal.dark))
                                .on_hover(cx.listener(move |this, entered, _, cx| {
                                    if *entered {
                                        if this.ws_hovered_app_idx != Some(ai) {
                                            this.ws_hovered_app_idx = Some(ai);
                                            cx.notify();
                                        }
                                    } else if this.ws_hovered_app_idx == Some(ai) {
                                        this.ws_hovered_app_idx = None;
                                        cx.notify();
                                    }
                                }))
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
                                        .bg(if is_hovered {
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
                                        .px(px(5.0))
                                        .gap(px(4.0))
                                        .items_center()
                                        .justify_center()
                                        .child(render_ws_app_icon(
                                            app,
                                            is_folder,
                                            18.0,
                                            if is_hovered {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            },
                                        ))
                                        .when(show_label, |row| {
                                            row.child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(if is_hovered {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_hovered {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(lbl),
                                            )
                                        }),
                                )
                        }))
                        .into_any_element()
                };

                v_flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(aluminum_monitor_mockup(
                        mon_w,
                        mon_h,
                        Some(i18n::tr_zh_fmt_str(
                            "屏幕 {{index}} · {{size}} ({{aspect}})",
                            &[
                                ("index", &(sidx + 1).to_string()),
                                ("size", &format!("{}×{}", mon.width, mon.height)),
                                ("aspect", &aspect),
                            ],
                        )),
                        stage_body,
                        pal,
                    ))
                    // 主屏下方紧跟「底部任务栏最小化图标条」（1:1 对齐 WebView2 ws-stage-taskbar，悬停实时联动发光！）
                    .when(*sidx == 0 && !minimized_apps.is_empty(), |col| {
                        let taskbar_active = hovered_is_minimized;
                        col.child(
                            h_dir()
                                .px(px(8.0))
                                .py(px(4.0))
                                .gap(px(5.0))
                                .items_center()
                                .flex_wrap()
                                .rounded(px(8.0))
                                .bg(if taskbar_active {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                })
                                .border_1()
                                .border_color(if taskbar_active {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .child(
                                    div()
                                        .px(px(3.0))
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if taskbar_active {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(i18n::tr_zh_fmt(
                                            "任务栏 ({{count}})",
                                            &[("count", &minimized_apps.len().to_string())],
                                        )),
                                )
                                .children(minimized_apps.iter().map(|(ai, app)| {
                                    let ai = *ai;
                                    let is_active = hovered_idx == Some(ai);
                                    let is_folder = app.get("entryKind").and_then(Value::as_str)
                                        == Some("folder");
                                    let tip = app
                                        .get("appName")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.is_empty())
                                        .or_else(|| app.get("processName").and_then(Value::as_str))
                                        .map(str::to_string)
                                        .unwrap_or_else(|| i18n::tr_zh_str("最小化应用"));
                                    let exp_k = format!("ws_app_exp:{wsid}:{ai}");
                                    div()
                                        .id(SharedString::from(format!("ws-stage-tb-{ai}")))
                                        .size(px(26.0))
                                        .rounded(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if is_active {
                                            pal.surface_bg
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border_1()
                                        .border_color(if is_active {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .when(is_active, |d| d.shadow(pill_shadows(pal.dark)))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(i18n::tr_zh_fmt(
                                                "已最小化至任务栏 · {{name}}",
                                                &[("name", &tip)],
                                            ))
                                            .build(w, cx)
                                        })
                                        .on_hover(cx.listener(move |this, entered, _, cx| {
                                            if *entered {
                                                if this.ws_hovered_app_idx != Some(ai) {
                                                    this.ws_hovered_app_idx = Some(ai);
                                                    cx.notify();
                                                }
                                            } else if this.ws_hovered_app_idx == Some(ai) {
                                                this.ws_hovered_app_idx = None;
                                                cx.notify();
                                            }
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cur = *this.ui_flags.get(&exp_k).unwrap_or(&false);
                                            this.ui_flags.insert(exp_k.clone(), !cur);
                                            cx.notify();
                                        }))
                                        .child(render_ws_app_icon(
                                            app,
                                            is_folder,
                                            16.0,
                                            if is_active {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            },
                                        ))
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        // 实时悬停定位解说条（定高 28px，悬停打开窗口 vs 任务栏最小化窗口瞬间切换反馈，零布局抖动）
        let live_caption_bar: AnyElement = if let Some(hi) = hovered_idx {
            let app = &apps[hi];
            let is_min = app.get("minimized").and_then(Value::as_bool).unwrap_or(false);
            let is_max = app.get("maximized").and_then(Value::as_bool).unwrap_or(false);
            let is_folder = app.get("entryKind").and_then(Value::as_str) == Some("folder");
            let name = app
                .get("appName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| app.get("processName").and_then(Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr_zh_str("应用"));
            let s_num = resolve_app_monitor_bucket(app, &stage_monitors) + 1;
            let zidx = app.get("zoneIndex").and_then(Value::as_i64);
            let detail_text = if is_min {
                i18n::tr_zh_str("启动后将最小化收纳在底部任务栏")
            } else if let Some(z) = zidx {
                i18n::tr_zh_fmt_str("分屏分区 #{{zone}}", &[("zone", &(z + 1).to_string())])
            } else if is_max {
                i18n::tr_zh_str("全屏最大化显示")
            } else if let Some(r) = app.get("rect").and_then(Value::as_object) {
                let rx = r.get("x").and_then(Value::as_i64).unwrap_or(0);
                let ry = r.get("y").and_then(Value::as_i64).unwrap_or(0);
                let rw = r.get("w").and_then(Value::as_i64).unwrap_or(0);
                let rh = r.get("h").and_then(Value::as_i64).unwrap_or(0);
                if rw > 0 && rh > 0 {
                    i18n::tr_zh_fmt_str(
                        "{{size}} · 位置 ({{x}}, {{y}})",
                        &[
                            ("size", &format!("{rw}×{rh}")),
                            ("x", &rx.to_string()),
                            ("y", &ry.to_string()),
                        ],
                    )
                } else {
                    i18n::tr_zh_str("常规窗口位置")
                }
            } else {
                i18n::tr_zh_str("常规窗口位置")
            };

            h_dir()
                .w_full()
                .min_w_0()
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(pal.accent_soft)
                .border_1()
                .border_color(pal.accent)
                .gap(px(7.0))
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div().flex_shrink_0().child(micro_tag(
                        if is_min {
                            i18n::tr_zh_str("底部任务栏 · 已最小化")
                        } else {
                            i18n::tr_zh_fmt_str("屏幕 {{index}} · 打开状态", &[("index", &s_num.to_string())])
                        },
                        true,
                        pal,
                    )),
                )
                .child(div().flex_shrink_0().child(render_ws_app_icon(app, is_folder, 14.0, pal.accent_text)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(format!("· {detail_text}")),
                )
                .into_any_element()
        } else {
            h_dir()
                .w_full()
                .min_w_0()
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh("将鼠标移至下方任意应用行，上方屏幕与底部任务栏将实时高亮显示其打开位置或最小化状态")),
                )
                .into_any_element()
        };

        let stage_card = elevated_card(pal)
            .py(px(8.0))
            .px(px(12.0))
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_center()
                    .items_end()
                    .flex_wrap()
                    .gap(px(14.0))
                    .children(monitor_columns),
            )
            .child(live_caption_bar);

        // 3. 紧凑双行元信息卡（工作区名称 + 无关窗口策略 + 复用已开窗口 + 关联中文化分屏布局）
        let wsid_move = wsid.clone();
        let all_ws_move = saved_workspaces.to_vec();
        let meta_card = elevated_card(pal)
            .p(px(10.0))
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir().items_center().flex_wrap())
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(180.0))
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("名称")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(t3k_input(wm_ws_edit_name_inp, BTN_H_STANDARD).cleanable(true)),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .flex_wrap()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("无关窗口")),
                            )
                            .child(segmented_track(pal).flex_row_dir().flex_wrap().children(
                                [
                                    ("", i18n::tr_zh_str("跟随全局")),
                                    ("keep", i18n::tr_zh_str("保留")),
                                    ("minimize", i18n::tr_zh_str("最小化")),
                                    ("minimize_to_tray", i18n::tr_zh_str("托盘")),
                                ]
                                .into_iter()
                                .map(|(uid, ulbl)| {
                                    let all_w = saved_workspaces.to_vec();
                                    let wid_c = wsid.clone();
                                    let next_u = uid.to_string();
                                    let ulbl_toast = ulbl.clone();
                                    segmented_item(
                                        SharedString::from(format!("ws-ed-unrel-{uid}")),
                                        ulbl,
                                        ws_unrel == uid,
                                        24.0,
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
                                            i18n::tr_zh_fmt_str(
                                                "已更新工作区无关窗口策略：{{strategy}}",
                                                &[("strategy", &ulbl_toast)],
                                            ),
                                            "window_manager",
                                            cx,
                                        );
                                    }))
                                }),
                            )),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("关联布局")),
                            )
                            .child({
                                let all_w = saved_workspaces.to_vec();
                                let wid_c = wsid.clone();
                                selectable_chip(
                                    "ws-ed-blay-none",
                                    i18n::tr_zh_str("不绑定"),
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
                                        i18n::tr_zh_str("已取消工作区绑定分屏布局"),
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
                                        i18n::tr_zh_fmt_str(
                                            "已为工作区绑定布局：{{layout}}",
                                            &[("layout", &lname_v)],
                                        ),
                                        "window_manager",
                                        cx,
                                    );
                                }))
                            })),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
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
                                            i18n::tr_zh_str("已更新「复用并移动已打开的同名窗口」选项"),
                                            "window_manager",
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("复用已开窗口")),
                            ),
                    ),
            );

        // 4. 分组应用列表操作栏
        let add_bar = h_dir()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("文件夹、项目与应用")),
                    )
                    .child(micro_tag(
                        i18n::tr_zh_fmt_str("{{count}} 项", &[("count", &apps.len().to_string())]),
                        false,
                        pal,
                    )),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        std_button("ws-ed-add-dir", i18n::tr_zh("添加文件夹"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("folder-plus"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请从主程序启动以浏览添加文件夹"),
                                        true,
                                    ));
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
                        std_button("ws-ed-add-app", i18n::tr_zh("添加应用"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .outline()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请从主程序启动以浏览添加应用程序"),
                                        true,
                                    ));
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

        // 5. 独立滚动分组手风琴列表（屏幕 1 / 屏幕 2 / 已最小化至任务栏），精确贴合一屏高度，滚动时面包屑与舞台 100% 锁定不动！
        let viewport_h = f32::from(window.viewport_size().height);
        let list_scroll_h = (viewport_h - 605.0).clamp(210.0, 480.0);

        let apps_list_el: AnyElement = if apps.is_empty() {
            elevated_card(pal)
                .p(px(22.0))
                .items_center()
                .gap(px(6.0))
                .child(lucide_svg("folder-open", 20.0).text_color(pal.text_muted))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(i18n::tr_zh("该工作区尚未添加应用或文件夹")),
                )
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh("点击上方「添加文件夹」「添加应用」手动编排，或点击「重新捕获桌面」一键抓取")),
                )
                .into_any_element()
        } else {
            let mut groups_el: Vec<AnyElement> = Vec::new();
            for (sidx, _mon, entries) in &screen_groups {
                if entries.is_empty() {
                    continue;
                }
                let group_len = entries.len();
                let rows: Vec<AnyElement> = entries
                    .iter()
                    .enumerate()
                    .map(|(local_i, (ai, app))| {
                        self.render_wm_editor_app_row(
                            &wsid,
                            *ai,
                            local_i == 0,
                            local_i + 1 == group_len,
                            app,
                            saved_workspaces,
                            bound_zone_count,
                            max_zone_idx,
                            editing_ws_app_args_inputs.get(*ai).cloned(),
                            hovered_idx == Some(*ai),
                            pal,
                            cx,
                        )
                    })
                    .collect();
                groups_el.push(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    lucide_svg("monitor", 13.5)
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh_fmt(
                                            "屏幕 {{index}}（打开窗口）",
                                            &[("index", &(sidx + 1).to_string())],
                                        )),
                                )
                                .child(micro_tag(
                                    i18n::tr_zh_fmt_str("{{count}} 项", &[("count", &entries.len().to_string())]),
                                    false,
                                    pal,
                                )),
                        )
                        .child(elevated_card(pal).overflow_hidden().children(rows))
                        .into_any_element(),
                );
            }

            if !minimized_apps.is_empty() {
                let min_len = minimized_apps.len();
                let rows: Vec<AnyElement> = minimized_apps
                    .iter()
                    .enumerate()
                    .map(|(local_i, (ai, app))| {
                        self.render_wm_editor_app_row(
                            &wsid,
                            *ai,
                            local_i == 0,
                            local_i + 1 == min_len,
                            app,
                            saved_workspaces,
                            bound_zone_count,
                            max_zone_idx,
                            editing_ws_app_args_inputs.get(*ai).cloned(),
                            hovered_idx == Some(*ai),
                            pal,
                            cx,
                        )
                    })
                    .collect();
                groups_el.push(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    lucide_svg("layers", 13.5)
                                        .flex_shrink_0()
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh("最小化应用（底部任务栏）")),
                                )
                                .child(micro_tag(
                                    i18n::tr_zh_fmt_str(
                                        "{{count}} 项",
                                        &[("count", &minimized_apps.len().to_string())],
                                    ),
                                    false,
                                    pal,
                                )),
                        )
                        .child(elevated_card(pal).overflow_hidden().children(rows))
                        .into_any_element(),
                );
            }

            // 严格定高外壳 + 内层 overflow_y_scrollbar，确保列表自由滚动时顶部舞台与任务栏 100% 锁定不动
            div()
                .w_full()
                .min_w_0()
                .h(px(list_scroll_h))
                .overflow_hidden()
                .child(
                    v_flex()
                        .size_full()
                        .pr(px(10.0))
                        .pb(px(12.0))
                        .gap(px(10.0))
                        .children(groups_el)
                        .overflow_y_scrollbar(),
                )
                .into_any_element()
        };

        v_flex()
            .id("ws-editor-root-hover-guard")
            .w_full()
            .min_w_0()
            .gap(px(9.0))
            .on_hover(cx.listener(|this, entered: &bool, _, cx| {
                if !*entered && this.ws_hovered_app_idx.is_some() {
                    this.ws_hovered_app_idx = None;
                    cx.notify();
                }
            }))
            .child(breadcrumb_bar)
            .child(stage_card)
            .child(meta_card)
            .child(add_bar)
            .child(apps_list_el)
            .into_any_element()
    }

    /// 渲染工作区独立编辑页中的单条可悬停联动手风琴应用行（真实彩色图标 + 60FPS 双向悬停高亮 + 展开微调抽屉含窗口坐标）
    #[allow(clippy::too_many_arguments)]
    fn render_wm_editor_app_row(
        &self,
        wsid: &str,
        ai: usize,
        is_first_in_group: bool,
        is_last_in_group: bool,
        app: &Value,
        saved_workspaces: &[Value],
        bound_zone_count: usize,
        max_zone_idx: i64,
        arg_inp_opt: Option<Entity<InputState>>,
        is_hovered: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            .unwrap_or_else(|| i18n::tr_zh_str("应用"));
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
        let rect_x = app.pointer("/rect/x").and_then(Value::as_i64).unwrap_or(0);
        let rect_y = app.pointer("/rect/y").and_then(Value::as_i64).unwrap_or(0);
        let rect_w = app.pointer("/rect/w").and_then(Value::as_i64).unwrap_or(1200);
        let rect_h = app.pointer("/rect/h").and_then(Value::as_i64).unwrap_or(800);

        let exp_key = format!("ws_app_exp:{wsid}:{ai}");
        let is_expanded = *self.ui_flags.get(&exp_key).unwrap_or(&false);
        let exp_k_row = exp_key.clone();
        let exp_k_chev = exp_key.clone();

        let wsid_open = wsid.to_string();
        let wsid_term = wsid.to_string();
        let title_open = display_title.clone();
        let title_term = display_title.clone();
        let all_w_del = saved_workspaces.to_vec();
        let wid_del = wsid.to_string();

        v_flex()
            .id(SharedString::from(format!("ws-ed-row-wrap-{ai}")))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .when(!is_first_in_group, |r| r.border_t_1().border_color(pal.divider))
            .when(is_first_in_group, |r| r.rounded_t(px(R_CARD - 1.0)))
            .when(is_last_in_group, |r| r.rounded_b(px(R_CARD - 1.0)))
            .when(is_hovered, |r| r.bg(pal.accent_soft))
            .on_hover(cx.listener(move |this, entered, _, cx| {
                if *entered {
                    if this.ws_hovered_app_idx != Some(ai) {
                        this.ws_hovered_app_idx = Some(ai);
                        cx.notify();
                    }
                } else if this.ws_hovered_app_idx == Some(ai) {
                    this.ws_hovered_app_idx = None;
                    cx.notify();
                }
            }))
            // 紧凑单行摘要行（默认折叠）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(12.0))
                    .py(px(8.5))
                    .gap(px(10.0))
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .id(SharedString::from(format!("ws-ed-row-sum-{ai}")))
                            .flex_1()
                            .min_w(px(200.0))
                            .gap(px(9.0))
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let cur = *this.ui_flags.get(&exp_k_row).unwrap_or(&false);
                                this.ui_flags.insert(exp_k_row.clone(), !cur);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(28.0))
                                    .flex_shrink_0()
                                    .rounded(px(7.0))
                                    .bg(if is_hovered {
                                        pal.surface_bg
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if is_hovered {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(render_ws_app_icon(
                                        app,
                                        is_folder,
                                        17.0,
                                        pal.accent_text,
                                    )),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("ws-ed-atitle-{ai}")),
                                                    display_title.clone(),
                                                    12.8,
                                                    FontWeight::SEMIBOLD,
                                                    if is_hovered {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    },
                                                )
                                                .max_w(px(300.0)),
                                            )
                                            .when(is_folder, |r| {
                                                r.child(micro_tag(i18n::tr_zh_str("文件夹"), false, pal))
                                            })
                                            .when(run_admin, |r| {
                                                r.child(micro_tag(i18n::tr_zh_str("管理员"), true, pal))
                                            })
                                            .when(zidx >= 0 && !is_min, |r| {
                                                r.child(micro_tag(
                                                    i18n::tr_zh_fmt_str(
                                                        "分区 #{{zone}}",
                                                        &[("zone", &(zidx + 1).to_string())],
                                                    ),
                                                    true,
                                                    pal,
                                                ))
                                            })
                                            .when(aot, |r| r.child(micro_tag(i18n::tr_zh_str("置顶"), true, pal)))
                                            .when(is_min, |r| {
                                                r.child(micro_tag(i18n::tr_zh_str("最小化"), false, pal))
                                            })
                                            .when(is_max && !is_min, |r| {
                                                r.child(micro_tag(i18n::tr_zh_str("最大化"), false, pal))
                                            })
                                            .when(opa_pct < 100, |r| {
                                                r.child(micro_tag(
                                                    ltr_isolate(&format!("{opa_pct}%")).to_string(),
                                                    false,
                                                    pal,
                                                ))
                                            }),
                                    )
                                    .when(!display_path.is_empty(), |c| {
                                        c.child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("ws-ed-apath-{ai}")),
                                                ltr_isolate(&display_path).to_string(),
                                                11.8,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .text_start_dir()
                                            .w_full(),
                                        )
                                    }),
                            ),
                    )
                    // 右侧动作组
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(4.0))
                            .items_center()
                            .child(
                                std_button(
                                    SharedString::from(format!("ws-ed-open-{ai}")),
                                    i18n::tr_zh("打开"),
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
                                        i18n::tr_zh_fmt_str(
                                            "已单项打开：{{name}}",
                                            &[("name", &title_open)],
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .when(has_dir, |r| {
                                r.child(
                                    icon_button(
                                        SharedString::from(format!("ws-ed-term-{ai}")),
                                        "terminal",
                                        i18n::tr_zh("在终端中打开"),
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
                                            i18n::tr_zh_fmt_str(
                                                "已在终端打开：{{name}}",
                                                &[("name", &title_term)],
                                            ),
                                            cx,
                                        );
                                    })),
                                )
                            })
                            .child(
                                wm_flat_trash_button(
                                    SharedString::from(format!("ws-ed-rm-{ai}")),
                                    i18n::tr_zh("从工作区移除此项"),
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
                                    if this.ws_hovered_app_idx == Some(ai) {
                                        this.ws_hovered_app_idx = None;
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
                                        i18n::tr_zh_str("已从工作区移除该条目"),
                                        "window_manager",
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                icon_button(
                                    SharedString::from(format!("ws-ed-chev-{ai}")),
                                    if is_expanded { "chevron-up" } else { "chevron-down" },
                                    if is_expanded {
                                        i18n::tr_zh("收起详情")
                                    } else {
                                        i18n::tr_zh("展开微调参数")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let cur = *this.ui_flags.get(&exp_k_chev).unwrap_or(&false);
                                    this.ui_flags.insert(exp_k_chev.clone(), !cur);
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            // 展开精细微调抽屉（含管理员/置顶/窗口状态/分区槽位/透明度/精确窗口坐标/启动参数）
            .when(is_expanded, |row_box| {
                let all_w_adm = saved_workspaces.to_vec();
                let all_w_aot = saved_workspaces.to_vec();
                let all_w_zdec = saved_workspaces.to_vec();
                let all_w_zinc = saved_workspaces.to_vec();
                let all_w_odec = saved_workspaces.to_vec();
                let all_w_oinc = saved_workspaces.to_vec();
                let all_w_arg = saved_workspaces.to_vec();
                let wid_1 = wsid.to_string();
                let wid_2 = wsid.to_string();
                let wid_3 = wsid.to_string();
                let wid_4 = wsid.to_string();
                let wid_5 = wsid.to_string();
                let wid_6 = wsid.to_string();
                let wid_7 = wsid.to_string();

                let build_coord_stepper = |coord_key: &'static str,
                                           coord_lbl: String,
                                           cur_v: i64,
                                           step: i64,
                                           min_v: i64,
                                           max_v: i64,
                                           cx: &mut Context<Self>|
                 -> AnyElement {
                    let all_dec = saved_workspaces.to_vec();
                    let all_inc = saved_workspaces.to_vec();
                    let wid_dec = wsid.to_string();
                    let wid_inc = wsid.to_string();
                    let coord_lbl_dec = coord_lbl.clone();
                    let coord_lbl_inc = coord_lbl.clone();
                    h_dir()
                        .gap(px(4.0))
                        .items_center()
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(coord_lbl),
                        )
                        .child(
                            std_button(
                                SharedString::from(format!("ws-ed-c-{ai}-{coord_key}-dec")),
                                "-",
                                24.0,
                            )
                            .flex_shrink_0()
                            .w(crate::typography::spx(24.0))
                            .px(px(0.0))
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let nv = (cur_v - step).clamp(min_v, max_v);
                                let mut next = all_dec.clone();
                                if let Some(aobj) = next
                                    .iter_mut()
                                    .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_dec.as_str()))
                                    .and_then(|w| w.get_mut("apps"))
                                    .and_then(Value::as_array_mut)
                                    .and_then(|arr| arr.get_mut(ai))
                                    .and_then(Value::as_object_mut)
                                {
                                    let mut rc = aobj
                                        .get("rect")
                                        .and_then(Value::as_object)
                                        .cloned()
                                        .unwrap_or_else(|| {
                                            let mut m = serde_json::Map::new();
                                            m.insert("x".into(), json!(rect_x));
                                            m.insert("y".into(), json!(rect_y));
                                            m.insert("w".into(), json!(rect_w));
                                            m.insert("h".into(), json!(rect_h));
                                            m
                                        });
                                    rc.insert(coord_key.into(), json!(nv));
                                    aobj.insert("rect".into(), Value::Object(rc));
                                    aobj.remove("relRect");
                                }
                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                this.invoke_host_action_and_refresh(
                                    "windowManager.updateSettings",
                                    json!({ "settings": { "workspaces": { "items": next } } }),
                                    i18n::tr_zh_fmt_str(
                                        "已微调窗口坐标 {{axis}}={{value}}",
                                        &[("axis", &coord_lbl_dec), ("value", &nv.to_string())],
                                    ),
                                    "window_manager",
                                    cx,
                                );
                            })),
                        )
                        .child(micro_tag(ltr_isolate(&format!("{cur_v}")).to_string(), false, pal))
                        .child(
                            std_button(
                                SharedString::from(format!("ws-ed-c-{ai}-{coord_key}-inc")),
                                "+",
                                24.0,
                            )
                            .flex_shrink_0()
                            .w(crate::typography::spx(24.0))
                            .px(px(0.0))
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let nv = (cur_v + step).clamp(min_v, max_v);
                                let mut next = all_inc.clone();
                                if let Some(aobj) = next
                                    .iter_mut()
                                    .find(|w| w.get("id").and_then(Value::as_str) == Some(wid_inc.as_str()))
                                    .and_then(|w| w.get_mut("apps"))
                                    .and_then(Value::as_array_mut)
                                    .and_then(|arr| arr.get_mut(ai))
                                    .and_then(Value::as_object_mut)
                                {
                                    let mut rc = aobj
                                        .get("rect")
                                        .and_then(Value::as_object)
                                        .cloned()
                                        .unwrap_or_else(|| {
                                            let mut m = serde_json::Map::new();
                                            m.insert("x".into(), json!(rect_x));
                                            m.insert("y".into(), json!(rect_y));
                                            m.insert("w".into(), json!(rect_w));
                                            m.insert("h".into(), json!(rect_h));
                                            m
                                        });
                                    rc.insert(coord_key.into(), json!(nv));
                                    aobj.insert("rect".into(), Value::Object(rc));
                                    aobj.remove("relRect");
                                }
                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                write_dotted_value(dom, "settings.workspaces.items", json!(next));
                                this.invoke_host_action_and_refresh(
                                    "windowManager.updateSettings",
                                    json!({ "settings": { "workspaces": { "items": next } } }),
                                    i18n::tr_zh_fmt_str(
                                        "已微调窗口坐标 {{axis}}={{value}}",
                                        &[("axis", &coord_lbl_inc), ("value", &nv.to_string())],
                                    ),
                                    "window_manager",
                                    cx,
                                );
                            })),
                        )
                        .into_any_element()
                };

                row_box.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px(px(14.0))
                        .py(px(10.0))
                        .bg(pal.surface_elevated)
                        .when(is_last_in_group, |el| el.rounded_b(px(R_CARD - 1.0)))
                        .border_t_1()
                        .border_color(pal.divider)
                        .gap(px(9.0))
                        // 行 1：管理员 + 置顶 + 窗口状态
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
                                        .gap(px(14.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    Switch::new(SharedString::from(format!("ws-ed-adm-{ai}")))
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
                                                                i18n::tr_zh_str("已更新管理员启动选项"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh("以管理员启动")),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    Switch::new(SharedString::from(format!("ws-ed-aot-{ai}")))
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
                                                                i18n::tr_zh_str("已更新启动后置顶选项"),
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh("启动后置顶")),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh("窗口状态")),
                                        )
                                        .child(segmented_track(pal).flex_row_dir().flex_wrap().children(
                                            [
                                                ("normal", i18n::tr_zh_str("正常")),
                                                ("maximized", i18n::tr_zh_str("最大化")),
                                                ("minimized", i18n::tr_zh_str("最小化")),
                                            ]
                                            .into_iter()
                                            .map(|(st_id, st_lbl)| {
                                                let all_w_st = saved_workspaces.to_vec();
                                                let wid_st = wsid.to_string();
                                                let st_lbl_toast = st_lbl.clone();
                                                segmented_item(
                                                    SharedString::from(format!("ws-ed-st-{ai}-{st_id}")),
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
                                                        i18n::tr_zh_fmt_str(
                                                            "已将窗口状态设为：{{state}}",
                                                            &[("state", &st_lbl_toast)],
                                                        ),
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
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(12.0))
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh("分屏分区槽位")),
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
                                                    i18n::tr_zh_str("已更新应用分屏分区槽位"),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(micro_tag(
                                            if zidx < 0 {
                                                i18n::tr_zh_str("精确坐标")
                                            } else {
                                                i18n::tr_zh_fmt_str(
                                                    "分区 #{{zone}}/{{total}}",
                                                    &[
                                                        ("zone", &(zidx + 1).to_string()),
                                                        ("total", &bound_zone_count.to_string()),
                                                    ],
                                                )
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
                                                    i18n::tr_zh_str("已更新应用分屏分区槽位"),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh("启动透明度")),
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
                                                    i18n::tr_zh_fmt_str(
                                                        "已将启动透明度设为 {{percent}}%",
                                                        &[("percent", &next_o.to_string())],
                                                    ),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(micro_tag(
                                            ltr_isolate(&format!("{opa_pct}%")).to_string(),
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
                                                    i18n::tr_zh_fmt_str(
                                                        "已将启动透明度设为 {{percent}}%",
                                                        &[("percent", &next_o.to_string())],
                                                    ),
                                                    "window_manager",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                        // 行 3：精确窗口坐标微调 (左 / 顶 / 宽 / 高)
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(10.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("窗口坐标")),
                                )
                                .child(build_coord_stepper("x", i18n::tr_zh_str("左"), rect_x, 20, -15360, 15360, cx))
                                .child(build_coord_stepper("y", i18n::tr_zh_str("顶"), rect_y, 20, -8640, 8640, cx))
                                .child(build_coord_stepper("w", i18n::tr_zh_str("宽"), rect_w, 40, 160, 15360, cx))
                                .child(build_coord_stepper("h", i18n::tr_zh_str("高"), rect_h, 40, 120, 8640, cx)),
                        )
                        // 行 4：启动命令行参数 + 保存
                        .when_some(arg_inp_opt, |box_col, inp| {
                            let inp_for_save = inp.clone();
                            box_col.child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh("启动参数")),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(160.0))
                                            .child(t3k_input(&inp, BTN_H_COMPACT).cleanable(true)),
                                    )
                                    .child(
                                        std_button(
                                            SharedString::from(format!("ws-ed-arg-save-{ai}")),
                                            i18n::tr_zh("保存"),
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
                                                i18n::tr_zh_str("已保存该应用启动参数"),
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                        }),
                )
            })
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
            i18n::tr_zh("Quick Switch 窗口速切中枢"),
            i18n::tr_zh("自由缩放的双栏 Alt+Tab 切窗器，支持 60FPS DWM 实景预览、中文拼音首字母筛选、1-9 直达与独立同应用 Alt+` 速切"),
            h_dir()
                .flex_shrink_0()
                .flex_wrap()
                .gap(px(10.0))
                .items_center()
                .child(
                    std_button("qs-try-now", i18n::tr_zh("立即体验"), BTN_H_COMPACT)
                        .flex_shrink_0()
                        .outline()
                        .disabled(!qs_enabled || !exe_available)
                        .icon(t3k_btn_icon("play"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action(
                                "windowManager.execAction",
                                json!({ "action": canonical_wm_action("open_quick_switch") }),
                                i18n::tr_zh_str("已呼出 Quick Switch 窗口速切面板"),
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
            .child(section_heading(i18n::tr_zh_str("切换模式（双独立轨道）"), pal).text_start_dir())
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .when_some(row_alttab, |c, r| c.child(r))
                    .when_some(row_same, |c, r| c.child(r))
                    // 同应用速切快捷键紧贴在同应用开关下方，清晰成组
                    .when(qs_enabled && same_app_enabled, |card| {
                        let rtl = is_rtl();
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .relative()
                                .pl(px(if rtl { 16.0 } else { 26.0 }))
                                .pr(px(if rtl { 26.0 } else { 16.0 }))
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
                                        .when(rtl, |d| d.right(px(14.0)))
                                        .when(!rtl, |d| d.left(px(14.0)))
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
                                        .items_start_dir()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh("同应用窗口速切快捷键")),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh("仅在当前软件的多个窗口之间极速轮换（默认 Alt+`），点击右侧键帽槽即可重录")),
                                        ),
                                )
                                .child(
                                    h_dir()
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
                                                Tooltip::new(i18n::tr_zh("点击录制或修改同应用窗口速切快捷键 (Esc 取消)"))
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
                                                wm_hotkey_recording_prompt(i18n::tr_zh("请按键... (Esc)"), pal)
                                                    .into_any_element()
                                            } else if same_app_combo.trim().is_empty() {
                                                wm_hotkey_empty_prompt(i18n::tr_zh("未绑定 · 点击录制"), pal)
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
                                                    i18n::tr_zh("清空同应用速切快捷键"),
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
        let remember_bounds_row = h_dir()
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
                    .items_start_dir()
                    .gap(px(2.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("记住切窗面板拖拽尺寸与位置")),
                            )
                            .when(!qs_enabled, |r| {
                                r.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(1.5))
                                        .rounded(px(999.0))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("需先启用 Quick Switch 窗口速切")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh("保留手动拖拽调整后的面板位置、宽高与左右预览分栏比例")),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .when(!qs_enabled, |r| r.opacity(0.45))
                    .child(
                        std_button("qs-reset-bounds", i18n::tr_zh("重置位置"), BTN_H_COMPACT)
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
                                    i18n::tr_zh_str("已重置 Quick Switch 面板位置、尺寸与默认分栏比例"),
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
            .child(section_heading(i18n::tr_zh_str("预览、范围与窗口几何"), pal).text_start_dir())
            .child(
                elevated_card(pal)
                    .overflow_hidden()
                    .children(appearance_rows)
                    .child(remember_bounds_row),
            );

        // 4. 底部切窗器内高频快捷键速查表（9 枚实体键帽）
        let qs_shortcuts = [
            ("F4", i18n::tr_zh("关闭")),
            ("F5", i18n::tr_zh("最小化")),
            ("F6", i18n::tr_zh("最大化")),
            ("F7", i18n::tr_zh("还原")),
            ("F8", i18n::tr_zh("结束进程")),
            ("F9", i18n::tr_zh("新建实例")),
            ("P", i18n::tr_zh("置顶")),
            ("Z", i18n::tr_zh("下一分区")),
            ("T", i18n::tr_zh("托盘收纳 / 弹出")),
        ];
        let cheatsheet_card = elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .child(lucide_svg("keyboard", 14.5).flex_shrink_0().text_color(pal.accent_text))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("切窗面板内快捷操作速查")),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(8.0))
                    .flex_wrap()
                    .children(qs_shortcuts.into_iter().map(|(k, desc)| {
                        h_dir()
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(6.0))
                            .items_center()
                            .child(kbd_cap(k, pal))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(desc),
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
                i18n::tr_zh("窗口置顶 (Always on Top)"),
                i18n::tr_zh("一键将任意窗口钉在最前方，支持彩色高亮识别边框清晰区分置顶态"),
                h_dir()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button("wm-qa-aot", i18n::tr_zh("切换置顶"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .disabled(!aot_en || !exe_available)
                            .icon(t3k_btn_icon("pin"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "windowManager.execAction",
                                    json!({ "action": "toggle_always_on_top" }),
                                    i18n::tr_zh_str("已执行窗口置顶切换"),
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
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .bg(pal.surface_elevated)
                        .rounded_b(px(R_CARD - 1.0))
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(7.0))
                                .items_center()
                                .flex_1()
                                .min_w(px(160.0))
                                .child(
                                    div()
                                        .size(px(12.0))
                                        .flex_shrink_0()
                                        .rounded(px(99.0))
                                        .bg(calibrated_rgb(aot_col_hex))
                                        .border_1()
                                        .border_color(pal.border_strong),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_fmt(
                                            "当前置顶边框样式：{{color}} · {{width}}px",
                                            &[
                                                ("color", &aot_col.to_uppercase()),
                                                ("width", &aot_w.to_string()),
                                            ],
                                        )),
                                ),
                        )
                        .child(
                            std_button("wm-prev-aot-border", i18n::tr_zh("实时预览置顶边框"), BTN_H_COMPACT)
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
                                        i18n::tr_zh_str("已在当前窗口实时演示置顶边框效果"),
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
                i18n::tr_zh("窗口透明度 (Window Opacity)"),
                i18n::tr_zh("通过热键或悬停窗口标题栏滚动滚轮，实时调节半透明对比参考"),
                h_dir()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button("wm-qa-opareset", i18n::tr_zh("重置透明度"), BTN_H_COMPACT)
                            .flex_shrink_0()
                            .ghost()
                            .disabled(!opa_en || !exe_available)
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "windowManager.execAction",
                                    json!({ "action": "opacity_reset" }),
                                    i18n::tr_zh_str("已重置前台窗口不透明度为 100%"),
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
                i18n::tr_zh("任意位置拖拽与缩放 (Alt-Drag)"),
                i18n::tr_zh("按住修饰键在窗口任意位置左键拖拽移动，右键从最近边角缩放窗口尺寸"),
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
                                        .min_w(px(180.0))
                                        .items_start_dir()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_fmt(
                                                    "排除应用名单 ({{count}})",
                                                    &[("count", &altdrag_excluded_apps.len().to_string())],
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh("在 Blender / CAD / Figma / 游戏等需要原生 Alt+拖拽 的软件中自动放行")),
                                        ),
                                )
                                .child(
                                    std_button(
                                        "wm-altdrag-excl-pick",
                                        i18n::tr_zh("从屏幕抓取 / 选择应用"),
                                        BTN_H_COMPACT,
                                    )
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_window_picker_modal(
                                            "wm_altdrag_excl",
                                            i18n::tr_zh_str("选择 Alt 拖拽排除应用"),
                                            cx,
                                        );
                                    })),
                                ),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .child(t3k_input(wm_altdrag_excl_inp, BTN_H_STANDARD).cleanable(true)),
                                )
                                .child(
                                    std_button("wm-altdrag-excl-add", i18n::tr_zh("添加排除"), BTN_H_STANDARD)
                                        .flex_shrink_0()
                                        .outline()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let norm = normalize_exe_name(
                                                &alt_excl_inp_save.read(cx).value(),
                                            );
                                            if norm.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("请输入要排除的进程名（如 blender.exe）"),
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
                                                i18n::tr_zh_str("已更新 Alt 拖拽排除应用名单"),
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .when(!altdrag_excluded_apps.is_empty(), |box_col| {
                            box_col.child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(altdrag_excluded_apps.iter().enumerate().map(
                                        |(i, app)| {
                                            let app_rm = app.clone();
                                            let list_now = alt_excl_all.clone();
                                            h_dir()
                                                .h(px(26.0))
                                                .pl(px(if is_rtl() { 4.0 } else { 8.0 }))
                                                .pr(px(if is_rtl() { 8.0 } else { 4.0 }))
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
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .child(ltr_isolate(app)),
                                                )
                                                .child(
                                                    icon_button(
                                                        SharedString::from(format!(
                                                            "wm-altdrag-excl-del-{i}"
                                                        )),
                                                        "x",
                                                        i18n::tr_zh("移除排除应用"),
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
                                                            i18n::tr_zh_str("已从 Alt 拖拽排除名单移除该应用"),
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
                i18n::tr_zh("活动窗口焦点高亮边框 (Focus Border)"),
                i18n::tr_zh("多屏密集办公时，为当前键盘焦点所在活动窗口绘制清晰克制的强调色外框"),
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
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .bg(pal.surface_elevated)
                        .rounded_b(px(R_CARD - 1.0))
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(7.0))
                                .items_center()
                                .flex_1()
                                .min_w(px(160.0))
                                .child(
                                    div()
                                        .size(px(12.0))
                                        .flex_shrink_0()
                                        .rounded(px(99.0))
                                        .bg(calibrated_rgb(focus_col_hex))
                                        .border_1()
                                        .border_color(pal.border_strong),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_fmt(
                                            "当前焦点边框：{{color}} · {{width}}px · 圆角 {{radius}}px",
                                            &[
                                                ("color", &focus_col.to_uppercase()),
                                                ("width", &focus_w.to_string()),
                                                ("radius", &focus_rad.to_string()),
                                            ],
                                        )),
                                ),
                        )
                        .child(
                            std_button("wm-prev-focus-border", i18n::tr_zh("实时预览焦点边框"), BTN_H_COMPACT)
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
                                        i18n::tr_zh_str("已在当前窗口实时演示焦点高亮边框效果"),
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
                i18n::tr_zh("多屏协同与托盘收纳 (Multi-Monitor & Tray)"),
                i18n::tr_zh("新窗口居中于鼠标所在屏、跨屏快速抛窗、任意窗口收纳至托盘以及屏外窗口一键救援"),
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
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(px(16.0))
                        .py(px(11.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .gap(px(8.0))
                        .flex_wrap()
                        .child(
                            std_button("wm-qa-nextmon", i18n::tr_zh("移至下一显示器"), BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("monitor"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "move_next_monitor" }),
                                        i18n::tr_zh_str("已将窗口移至下一台显示器"),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            std_button("wm-qa-nextzone", i18n::tr_zh("移至下一分屏分区"), BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("layout-grid"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "move_next_zone" }),
                                        i18n::tr_zh_str("已将窗口移至下一个分屏分区"),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            std_button("wm-qa-rescue", i18n::tr_zh("救援屏外失踪窗口"), BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "rescue_offscreen" }),
                                        i18n::tr_zh_str("已将全部屏外窗口拉回当前可见显示器"),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            std_button("wm-qa-restore-tray", i18n::tr_zh("还原全部托盘窗口"), BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("app-window"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "windowManager.execAction",
                                        json!({ "action": "restore_all_tray" }),
                                        i18n::tr_zh_str("已还原全部收纳到托盘的窗口"),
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

            h_dir()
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
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    truncated_text_with_tooltip(
                        SharedString::from(format!("wm-hk-lbl-{hi}")),
                        i18n::tr_zh_str(hk_label),
                        12.4,
                        FontWeight::MEDIUM,
                        pal.text_primary,
                    )
                    .text_start_dir()
                    .flex_1()
                    .min_w(px(110.0)),
                )
                .child(
                    h_dir()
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
                                Tooltip::new(i18n::tr_zh("点击录制或修改快捷键 (Esc 取消)")).build(w, cx)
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
                                wm_hotkey_recording_prompt(i18n::tr_zh("请按键... (Esc)"), pal)
                                    .into_any_element()
                            } else if cur_combo.trim().is_empty() {
                                wm_hotkey_empty_prompt(i18n::tr_zh("未绑定"), pal)
                                    .into_any_element()
                            } else {
                                kbd_combo(&cur_combo, pal).into_any_element()
                            }),
                        )
                        .when(!cur_combo.is_empty(), |r| {
                            r.child(
                                icon_button(
                                    SharedString::from(format!("wm-hk-clr-{hi}")),
                                    "x",
                                    i18n::tr_zh("清空快捷键"),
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
                let mut row_flex = h_dir().w_full().min_w_0().gap(px(10.0));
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
            .child(section_heading(i18n::tr_zh_str("窗口管理快捷键"), pal).text_start_dir())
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
        assert!(x >= 0.01 && y >= 0.01);
        assert!((w - 0.5).abs() < 1e-4);
        assert!(h <= 0.96);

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

    #[test]
    fn workspace_stage_box_handles_maximized_rel_xy_and_multi_monitor_work_area() {
        let mon2 = WsStageMonitor {
            id: "DISPLAY#MON2".to_string(),
            width: 2560,
            height: 1440,
            work_x: 3456.0,
            work_y: 0.0,
            work_w: 2560.0,
            work_h: 1392.0,
        };
        // 1. maximized 最高优先级，铺满微缩屏幕
        let max_app = json!({
            "maximized": true,
            "rect": { "x": 3500, "y": 40, "w": 600, "h": 400 }
        });
        let (mx, my, mw, mh) = normalize_workspace_app_stage_box_for_monitor(&max_app, &mon2);
        assert!((mx - 0.02).abs() < 1e-4);
        assert!((my - 0.02).abs() < 1e-4);
        assert!((mw - 0.96).abs() < 1e-4);
        assert!((mh - 0.96).abs() < 1e-4);

        // 2. 兼容 relX/relY/relW/relH 命名
        let rel_app = json!({
            "relRect": { "relX": 0.25, "relY": 0.1, "relW": 0.5, "relH": 0.8 }
        });
        let (rx, ry, rw, rh) = normalize_workspace_app_stage_box_for_monitor(&rel_app, &mon2);
        assert!((rx - 0.25).abs() < 1e-4);
        assert!((ry - 0.1).abs() < 1e-4);
        assert!((rw - 0.5).abs() < 1e-4);
        assert!((rh - 0.8).abs() < 1e-4);

        // 3. 扣除第二屏 workArea 偏移后归一回 [0, 1]
        let px_app = json!({
            "rect": { "x": 4736, "y": 0, "w": 1280, "h": 1392 }
        });
        let (px_x, _, px_w, _) = normalize_workspace_app_stage_box_for_monitor(&px_app, &mon2);
        assert!((px_x - 0.5).abs() < 0.02);
        assert!((px_w - 0.5).abs() < 0.02);
    }
}
