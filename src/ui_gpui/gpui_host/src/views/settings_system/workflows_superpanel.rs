// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows_superpanel.rs — 动作流分组选择与超级面板内置项显隐控制
//
// 职责：
//   1. 动作流编辑器的「所属分组 / 菜单分类」快选芯片与自定义短分类名输入（绑定 `category`）；
//   2. 设置页「超级面板内置项显隐管理」紧凑区块（消费 `workflow.getAll -> superPanelBuiltins`，
//      切换后调用 `workflow.setSuperPanelBuiltins` 持久化 `hiddenBuiltinIds`）；
//   3. 保持 workflows.rs 轻量清晰（严守文件行数棘轮）。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::micro_tag;

/// 动作流预设分类快选芯片（首项 "" 对应「默认」归类）
pub(super) const WORKFLOW_CATEGORY_PRESETS: &[(&str, &str)] = &[
    ("", "默认"),
    ("开发类", "开发类"),
    ("办公类", "办公类"),
    ("媒体与识字", "媒体与识字"),
    ("系统工具", "系统工具"),
];

/// 解析 `workflow.getAll` 回包中的 `superPanelBuiltins` 与隐藏 ID 集合
pub(in crate::views::settings_view) fn parse_superpanel_builtins_state(
    payload: &Value,
) -> (Vec<Value>, HashSet<String>) {
    let mut hidden: HashSet<String> = payload
        .get("hiddenBuiltinIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let builtins: Vec<Value> = payload
        .get("superPanelBuiltins")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for item in &builtins {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let item_hidden = item
            .get("hidden")
            .and_then(Value::as_bool)
            .or_else(|| item.get("visible").and_then(Value::as_bool).map(|v| !v))
            .or_else(|| item.get("enabled").and_then(Value::as_bool).map(|v| !v));
        match item_hidden {
            Some(true) => {
                hidden.insert(id.to_string());
            }
            Some(false) if payload.get("hiddenBuiltinIds").is_none() => {
                hidden.remove(id);
            }
            _ => {}
        }
    }

    (builtins, hidden)
}

/// 离线预览兜底的超级面板内置项列表（联机时 100% 使用后端 `workflow.getAll -> superPanelBuiltins`）
fn fallback_superpanel_builtins() -> Vec<Value> {
    vec![
        json!({ "id": "sp.tool.screenshot", "title": "智能屏幕截图", "group": "tools", "icon": "camera", "triggerScene": "always", "triggerHintZh": "快捷工具", "triggerHintEn": "Always" }),
        json!({ "id": "sp.tool.search", "title": "全局极速秒搜", "group": "tools", "icon": "search", "triggerScene": "always", "triggerHintZh": "快捷工具", "triggerHintEn": "Always" }),
        json!({ "id": "sp.tool.clipboard", "title": "历史剪贴板", "group": "tools", "icon": "clipboard-list", "triggerScene": "always", "triggerHintZh": "快捷工具", "triggerHintEn": "Always" }),
        json!({ "id": "sp.ctx.quick_translate", "title": "划词翻译浮窗", "group": "context", "icon": "sparkles", "triggerScene": "selected_text", "triggerHintZh": "选中文本", "triggerHintEn": "Selected Text" }),
        json!({ "id": "sp.ctx.open_url", "title": "打开网页链接", "group": "context", "icon": "external-link", "triggerScene": "url_text", "triggerHintZh": "已识别网址", "triggerHintEn": "Selected URL" }),
        json!({ "id": "sp.ctx.quicklook", "title": "空格快速预览", "group": "context", "icon": "eye", "triggerScene": "selected_files", "triggerHintZh": "选中文件", "triggerHintEn": "Selected Files" }),
        json!({ "id": "sp.ctx.pin_image_file", "title": "悬浮贴图置顶", "group": "context", "icon": "pin", "triggerScene": "selected_image", "triggerHintZh": "图片", "triggerHintEn": "Selected Image" }),
        json!({ "id": "sp.ctx.paste_as_pin", "title": "剪贴板图片贴图", "group": "context", "icon": "pin", "triggerScene": "clipboard_image", "triggerHintZh": "剪贴板图片", "triggerHintEn": "Clipboard Image" }),
    ]
}

fn builtin_group_label(group: &str) -> String {
    match group.trim().to_ascii_lowercase().as_str() {
        "tools" | "tool" => i18n::tr_zh_str("内置工具"),
        "context" => i18n::tr_zh_str("上下文快捷"),
        "" => i18n::tr_zh_str("默认"),
        other => i18n::tr_zh_str(other),
    }
}

/// 解析超级面板内置项的触发场景微标签（返回 `(展示文案, 是否强调高亮)`）
pub(super) fn builtin_trigger_scene_badge(item: &Value) -> (String, bool) {
    let scene = item
        .get("triggerScene")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    match scene {
        "always" => return (i18n::t_or_str("", "通用工具", "Always"), true),
        "selected_text" => return (i18n::t_or_str("", "选中文本", "Selected Text"), false),
        "url_text" => return (i18n::t_or_str("", "选中网址", "Selected URL"), false),
        "selected_files" => return (i18n::t_or_str("", "选中文件", "Selected Files"), false),
        "selected_image" => return (i18n::t_or_str("", "选中图片", "Selected Image"), false),
        "clipboard_image" => return (i18n::t_or_str("", "剪贴板图片", "Clipboard Image"), false),
        _ => {}
    }

    let hint_zh = item
        .get("triggerHintZh")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let hint_en = item
        .get("triggerHintEn")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let group_raw = item
        .get("group")
        .or_else(|| item.get("category"))
        .and_then(Value::as_str)
        .unwrap_or("tools");
    let is_tools = group_raw.eq_ignore_ascii_case("tools");
    if !hint_zh.is_empty() || !hint_en.is_empty() {
        let lbl = i18n::t_or_str("", hint_zh, if hint_en.is_empty() { hint_zh } else { hint_en });
        return (lbl, is_tools);
    }
    (builtin_group_label(group_raw), is_tools)
}

/// 规范化动作流分类名（空串或「默认」归为 ""，避免重复分类标签）
pub(super) fn normalize_workflow_category(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "默认" || trimmed.eq_ignore_ascii_case("default") {
        String::new()
    } else {
        trimmed.chars().take(24).collect()
    }
}

impl SettingsAppView {
    /// 载入或重置动作流「所属分组 / 菜单分类」草稿
    pub(super) fn load_workflow_category_draft(
        &mut self,
        wf: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cat = wf
            .and_then(|v| v.get("category"))
            .and_then(Value::as_str)
            .map(normalize_workflow_category)
            .unwrap_or_default();
        self.ui_strings.insert("wf_draft_category".into(), cat.clone());
        let cat_inp = self.get_or_create_input(
            "wf-draft-category",
            &i18n::tr_zh_str("自定义短分类名（留空归入「默认」分组）"),
            window,
            cx,
        );
        cat_inp.update(cx, |s, cx| s.set_value(cat, window, cx));
    }

    /// 采集当前动作流草稿的 `category` 字段
    pub(super) fn collect_workflow_category_draft(&self, cx: &Context<Self>) -> String {
        let from_input = self
            .text_inputs
            .get("wf-draft-category")
            .map(|e| normalize_workflow_category(&e.read(cx).value()))
            .unwrap_or_default();
        if !from_input.is_empty() {
            return from_input;
        }
        self.ui_strings
            .get("wf_draft_category")
            .map(|s| normalize_workflow_category(s))
            .unwrap_or_default()
    }

    /// 渲染动作流编辑器中的「所属分组 / 菜单分类」快选芯片与自定义输入框
    pub(super) fn render_workflow_category_selector(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cat_inp = self.get_or_create_input(
            "wf-draft-category",
            &i18n::tr_zh_str("自定义短分类名（留空归入「默认」分组）"),
            window,
            cx,
        );
        let current_cat = normalize_workflow_category(&cat_inp.read(cx).value());
        let inp_for_chips = cat_inp.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(6.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("folder", 13.5).text_color(pal.text_muted))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("所属分组 / 菜单分类")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .flex_wrap()
                            .items_center()
                            .children(WORKFLOW_CATEGORY_PRESETS.iter().enumerate().map(|(pi, (val, label))| {
                                let target_val = (*val).to_string();
                                let active = current_cat == target_val;
                                let inp_c = inp_for_chips.clone();
                                selectable_chip(
                                    SharedString::from(format!("wf-cat-preset-{pi}")),
                                    i18n::tr_zh_str(label),
                                    active,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ui_strings
                                        .insert("wf_draft_category".into(), target_val.clone());
                                    inp_c.update(cx, |s, cx| s.set_value(target_val.clone(), window, cx));
                                    cx.notify();
                                }))
                            })),
                    ),
            )
            .child(div().w_full().min_w_0().child(t3k_input(&cat_inp, BTN_H_STANDARD).cleanable(true)))
    }

    /// 持久化超级面板内置项隐藏列表到后端 `workflow.setSuperPanelBuiltins`
    fn persist_superpanel_hidden_builtins(&mut self, cx: &mut Context<Self>) {
        let mut hidden_ids: Vec<String> = self
            .workflow_script_ui
            .super_panel_hidden_ids
            .iter()
            .cloned()
            .collect();
        hidden_ids.sort();
        let hidden_cnt = hidden_ids.len();
        let msg = if hidden_cnt == 0 {
            i18n::tr_zh_str("已恢复显示全部超级面板内置项")
        } else {
            let cnt = hidden_cnt.to_string();
            i18n::tr_zh_fmt_str(
                "已更新超级面板内置项显隐（当前隐藏 {{count}} 项）",
                &[("count", cnt.as_str())],
            )
        };
        if is_ipc_connected() {
            self.invoke_host_action_and_refresh(
                "workflow.setSuperPanelBuiltins",
                json!({ "hiddenBuiltinIds": hidden_ids }),
                msg,
                "workflows",
                cx,
            );
        } else {
            self.toast_text = Some((msg, false));
            cx.notify();
        }
    }

    /// 渲染「超级面板内置项显隐管理」紧凑区块（支持按内置工具 / 上下文分组一键开关显隐）
    pub(super) fn render_superpanel_builtins_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let builtins: Vec<Value> = if !self.workflow_script_ui.super_panel_builtins.is_empty() {
            self.workflow_script_ui.super_panel_builtins.clone()
        } else {
            fallback_superpanel_builtins()
        };
        let hidden_set = &self.workflow_script_ui.super_panel_hidden_ids;
        let hidden_count = builtins
            .iter()
            .filter_map(|it| it.get("id").and_then(Value::as_str))
            .filter(|id| hidden_set.contains(*id))
            .count();
        let total_count = builtins.len();
        let visible_count = total_count.saturating_sub(hidden_count);

        let mut rows: Vec<gpui_kit::AnyElement> = Vec::new();
        let cols = if is_narrow { 1 } else { 2 };
        for (row_idx, chunk) in builtins.chunks(cols).enumerate() {
            let mut row = h_dir().w_full().min_w_0().gap(px(8.0));
            for (col_idx, item) in chunk.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let raw_name = item
                    .get("label")
                    .or_else(|| item.get("name"))
                    .or_else(|| item.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&id);
                let name = i18n::tr_zh_str(raw_name);
                let (scene_lbl, is_always_scene) = builtin_trigger_scene_badge(item);
                let visible = !hidden_set.contains(&id);
                let id_toggle = id.clone();

                row = row.child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .px(px(11.0))
                        .py(px(8.5))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(if visible {
                            pal.border_hairline
                        } else {
                            pal.divider
                        })
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(7.0))
                                .overflow_hidden()
                                .child(
                                    truncated_text_with_tooltip(
                                        SharedString::from(format!("sp-builtin-lbl-{row_idx}-{col_idx}")),
                                        name,
                                        crate::typography::TYPE_CAPTION,
                                        FontWeight::SEMIBOLD,
                                        if visible {
                                            pal.text_primary
                                        } else {
                                            pal.text_muted
                                        },
                                    )
                                    .flex_1(),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(micro_tag(scene_lbl, is_always_scene, pal)),
                                ),
                        )
                        .child(
                            Switch::new(SharedString::from(format!("sp-builtin-sw-{row_idx}-{col_idx}")))
                                .checked(visible)
                                .on_change(cx.listener(move |this, next_visible, _, cx| {
                                    if *next_visible {
                                        this.workflow_script_ui
                                            .super_panel_hidden_ids
                                            .remove(&id_toggle);
                                    } else {
                                        this.workflow_script_ui
                                            .super_panel_hidden_ids
                                            .insert(id_toggle.clone());
                                    }
                                    this.persist_superpanel_hidden_builtins(cx);
                                })),
                        ),
                );
            }
            if cols == 2 && chunk.len() == 1 {
                row = row.child(div().flex_1().min_w_0());
            }
            rows.push(row.into_any_element());
        }

        let vis_s = visible_count.to_string();
        let tot_s = total_count.to_string();

        elevated_card(pal)
            .p(px(15.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(220.0))
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("eye", 14.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("超级面板内置项显隐管理")),
                                    )
                                    .child(micro_tag(
                                        i18n::tr_zh_fmt_str(
                                            "显示 {{visible}} / {{total}}",
                                            &[("visible", vis_s.as_str()), ("total", tot_s.as_str())],
                                        ),
                                        hidden_count == 0,
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh(
                                        "按需隐藏不常用的系统内置项，让超级面板仅保留你高频使用的快捷动作",
                                    )),
                            ),
                    )
                    .when(hidden_count > 0, |hdr| {
                        hdr.child(
                            std_button(
                                "sp-builtins-show-all",
                                i18n::tr_zh_str("全部显示"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.workflow_script_ui.super_panel_hidden_ids.clear();
                                this.persist_superpanel_hidden_builtins(cx);
                            })),
                        )
                    }),
            )
            .child(v_flex().w_full().min_w_0().gap(px(7.0)).children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_superpanel_builtins_respects_top_level_and_item_flags() {
        let payload = json!({
            "hiddenBuiltinIds": ["builtin.quicklook"],
            "superPanelBuiltins": [
                { "id": "builtin.screenshot", "label": "区域截图", "group": "tools", "visible": true },
                { "id": "builtin.quicklook", "label": "快速预览", "group": "context", "visible": false },
                { "id": "builtin.clipboard", "label": "历史剪贴板", "group": "tools", "hidden": true }
            ]
        });
        let (items, hidden) = parse_superpanel_builtins_state(&payload);
        assert_eq!(items.len(), 3);
        assert!(hidden.contains("builtin.quicklook"));
        assert!(hidden.contains("builtin.clipboard"));
        assert!(!hidden.contains("builtin.screenshot"));
    }

    #[test]
    fn normalize_workflow_category_handles_default_and_custom() {
        assert_eq!(normalize_workflow_category(""), "");
        assert_eq!(normalize_workflow_category("   "), "");
        assert_eq!(normalize_workflow_category("默认"), "");
        assert_eq!(normalize_workflow_category("default"), "");
        assert_eq!(normalize_workflow_category(" 开发类 "), "开发类");
    }

    #[test]
    fn builtin_trigger_scene_badge_maps_all_six_scenes() {
        let cases = [
            ("always", true),
            ("selected_text", false),
            ("url_text", false),
            ("selected_files", false),
            ("selected_image", false),
            ("clipboard_image", false),
        ];
        for (scene, expected_accent) in cases {
            let item = json!({
                "id": "sp.test",
                "group": "context",
                "triggerScene": scene
            });
            let (label, accent) = builtin_trigger_scene_badge(&item);
            assert!(!label.is_empty(), "scene {scene} should resolve a non-empty label");
            assert_eq!(accent, expected_accent, "scene {scene} accent mismatch");
        }
    }
}
