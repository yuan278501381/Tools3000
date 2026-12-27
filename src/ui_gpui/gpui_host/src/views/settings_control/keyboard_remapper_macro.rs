// ─────────────────────────────────────────────────────────────────────────────
// settings_control/keyboard_remapper_macro.rs — 键盘映射多步宏、多行模板与动作流选择器 UI
//
// 职责：
//   1. 为键盘映射规则表单提供「多步宏 (macro)」、「多行模板文本 (text)」与「触发动作流 (workflow)」
//      三种高阶目标动作的可视化编排器与表单校验逻辑。
//   2. 严格遵循 32 步 / 10000ms 总延迟安全护栏，全链路零 Emoji、全量 i18n::tr_zh_str。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) const MAX_MACRO_STEPS: usize = 32;
pub(super) const MAX_MACRO_STEP_DELAY_MS: u32 = 5000;
pub(super) const MAX_MACRO_TOTAL_DELAY_MS: u32 = 10000;

/// 键盘宏草稿单步状态
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemapperMacroDraftStep {
    /// "combo" | "key" | "text" | "delay"
    pub kind: String,
    pub value: String,
    pub delay_ms: u32,
}

/// 键盘映射高阶动作（宏 / 动作流）UI 草稿状态（由 SettingsAppView 持有）
#[derive(Clone, Debug)]
pub struct RemapperMacroUiState {
    pub steps: Vec<RemapperMacroDraftStep>,
    pub new_step_kind: String,
    pub selected_workflow_id: String,
}

impl Default for RemapperMacroUiState {
    fn default() -> Self {
        Self {
            steps: Vec::new(),
            new_step_kind: "combo".to_string(),
            selected_workflow_id: String::new(),
        }
    }
}

/// 内置 6 条动作流预设兜底表（与 C++ ActionPipelineEngine::getBuiltinPresets() 1:1 对齐）
fn remap_fallback_workflows() -> Vec<(&'static str, String)> {
    vec![
        ("preset.translate_replace", i18n::tr_zh_str("无弹窗原位翻译替换")),
        ("preset.zh_convert_replace", i18n::tr_zh_str("离线简繁互转替换")),
        ("preset.clean_copy", i18n::tr_zh_str("去除换行并净化复制")),
        ("preset.capture_ocr_copy", i18n::tr_zh_str("框选一步识字并复制")),
        ("preset.capture_translate", i18n::tr_zh_str("框选一步原位译图")),
        ("preset.send_to_todo", i18n::tr_zh_str("选中内容一键转待办")),
    ]
}

fn normalize_macro_step_kind(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "key" => "key".to_string(),
        "text" => "text".to_string(),
        "delay" => "delay".to_string(),
        _ => "combo".to_string(),
    }
}

fn macro_step_kind_label(kind: &str) -> String {
    match kind {
        "key" => i18n::tr_zh_str("单键"),
        "text" => i18n::tr_zh_str("文本"),
        "delay" => i18n::tr_zh_str("延迟"),
        _ => i18n::tr_zh_str("组合键"),
    }
}

/// 从已有规则 JSON 解析多步宏草稿列表
pub(super) fn parse_macro_steps_from_rule(rule: &Value) -> Vec<RemapperMacroDraftStep> {
    let Some(arr) = rule.get("macroSteps").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .take(MAX_MACRO_STEPS)
        .filter_map(|item| {
            let obj = item.as_object()?;
            let kind = normalize_macro_step_kind(obj.get("kind").and_then(Value::as_str).unwrap_or("combo"));
            let value = obj.get("value").and_then(Value::as_str).unwrap_or("").to_string();
            let delay_ms = obj
                .get("delayMs")
                .and_then(Value::as_u64)
                .unwrap_or(if kind == "delay" { 50 } else { 0 })
                .min(MAX_MACRO_STEP_DELAY_MS as u64) as u32;
            if kind != "delay" && value.is_empty() {
                return None;
            }
            let resolved_value = if kind == "delay" { delay_ms.to_string() } else { value };
            Some(RemapperMacroDraftStep {
                kind,
                value: resolved_value,
                delay_ms,
            })
        })
        .collect()
}

/// 将多步宏草稿序列化为持久化 JSON 数组
pub(super) fn serialize_macro_steps_to_json(steps: &[RemapperMacroDraftStep]) -> Value {
    let arr: Vec<Value> = steps
        .iter()
        .take(MAX_MACRO_STEPS)
        .map(|s| {
            json!({
                "kind": s.kind,
                "value": s.value,
                "delayMs": s.delay_ms,
            })
        })
        .collect();
    Value::Array(arr)
}

/// 生成人类可读的多步宏摘要（供规则列表展示）
pub(super) fn format_macro_steps_summary_from_steps(steps: &[RemapperMacroDraftStep]) -> String {
    if steps.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    for st in steps.iter().take(4) {
        let seg = if st.kind == "delay" {
            format!("{}ms", st.delay_ms)
        } else if st.kind == "text" {
            let clean = st.value.replace(['\r', '\n'], " ");
            let short: String = clean.chars().take(14).collect();
            format!("\"{short}\"")
        } else {
            st.value.clone()
        };
        parts.push(seg);
    }
    let mut summary = parts.join(" -> ");
    if steps.len() > 4 {
        summary.push_str(&format!(" +{}", steps.len() - 4));
    }
    summary
}

pub(super) fn format_macro_steps_summary(rule: &Value) -> String {
    let steps = parse_macro_steps_from_rule(rule);
    if !steps.is_empty() {
        let base = format_macro_steps_summary_from_steps(&steps);
        let cnt = steps.len().to_string();
        return i18n::tr_zh_fmt_str(
            "{{summary}} ({{count}} 步)",
            &[("summary", base.as_str()), ("count", cnt.as_str())],
        );
    }
    rule.get("targetValue")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// 解析动作流目标规则的可读名称（优先查实时目录，再查后端下发清单，最后回退内置预设表）
pub(super) fn format_workflow_target_summary(
    rule: &Value,
    workflows_catalog: &[Value],
    domains: &std::collections::HashMap<String, Value>,
) -> String {
    let wf_id = rule
        .get("workflowId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| rule.get("targetValue").and_then(Value::as_str))
        .unwrap_or("")
        .trim();
    if wf_id.is_empty() {
        return i18n::tr_zh_str("未选择动作流");
    }
    if let Some(found) = workflows_catalog
        .iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id))
    {
        if let Some(name) = found.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            return name.trim().to_string();
        }
    }
    if let Some(arr) = domains
        .get("keyboard_remapper")
        .and_then(|d| d.get("availableWorkflows"))
        .and_then(Value::as_array)
    {
        if let Some(found) = arr
            .iter()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id))
        {
            if let Some(name) = found.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                return name.trim().to_string();
            }
        }
    }
    if let Some((_, name)) = remap_fallback_workflows().into_iter().find(|(id, _)| *id == wf_id) {
        return name;
    }
    wf_id.to_string()
}

fn total_macro_delay_ms(steps: &[RemapperMacroDraftStep]) -> u32 {
    steps
        .iter()
        .filter(|s| s.kind == "delay")
        .map(|s| s.delay_ms)
        .fold(0u32, |acc, v| acc.saturating_add(v))
}

impl SettingsAppView {
    /// 渲染键盘映射安全熔断器告警恢复卡（供 rules 与 filters 双页签共享）
    pub(super) fn render_remapper_breaker_card(
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        elevated_card(pal).p(px(14.0)).child(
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
                        .child(lucide_svg("circle-alert", 16.0).flex_shrink_0().text_color(pal.danger))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.danger)
                                .child(i18n::tr_zh_str("键盘映射安全熔断器已触发（连续钩子异常），引擎已自动保护性暂停")),
                        ),
                )
                .child(
                    std_button("rm-breaker-recover", i18n::tr_zh_str("重置并恢复引擎"), BTN_H_COMPACT)
                        .flex_shrink_0()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.invoke_host_action_and_refresh(
                                "keyboardRemapper.updateSettings",
                                json!({ "enabled": true }),
                                i18n::tr_zh_str("已重置安全熔断器并恢复键盘映射引擎"),
                                "keyboard_remapper",
                                cx,
                            );
                        })),
                ),
        )
    }

    /// 重置键盘映射高阶动作草稿（多行文本模板 / 宏步骤 / 动作流选择）
    pub(super) fn reset_remapper_macro_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.control_pages.remapper_macro_ui.steps.clear();
        self.control_pages.remapper_macro_ui.new_step_kind = "combo".to_string();
        self.control_pages.remapper_macro_ui.selected_workflow_id.clear();

        if let Some(area) = self.inputs.textarea_inputs.get("rm-text-template").cloned() {
            area.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if let Some(inp) = self.inputs.text_inputs.get("rm-macro-step-val").cloned() {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if let Some(inp) = self.inputs.text_inputs.get("rm-wf-id-input").cloned() {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    /// 编辑既有键盘映射规则时，同步载入多行文本 / 宏步骤 / 动作流 ID 到编辑器
    pub(super) fn load_remapper_rule_extras(
        &mut self,
        rule: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_remapper_macro_draft(window, cx);
        let ttype = rule
            .get("targetType")
            .and_then(Value::as_str)
            .unwrap_or("key");
        match ttype {
            "text" => {
                let text_val = rule
                    .get("targetValue")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let area = self.get_or_create_textarea(
                    "rm-text-template",
                    &i18n::tr_zh_str("输入要发送的文本模板，支持多行换行及 {{date}} / {{time}} / {{datetime}} 变量"),
                    3,
                    8,
                    window,
                    cx,
                );
                area.update(cx, |s, cx| s.set_value(text_val, window, cx));
            }
            "macro" => {
                self.control_pages.remapper_macro_ui.steps = parse_macro_steps_from_rule(rule);
            }
            "workflow" => {
                let wf_id = rule
                    .get("workflowId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| rule.get("targetValue").and_then(Value::as_str))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                self.control_pages.remapper_macro_ui.selected_workflow_id = wf_id.clone();
                let wf_inp = self.get_or_create_input(
                    "rm-wf-id-input",
                    &i18n::tr_zh_str("或手动输入动作流 ID（如 preset.clean_copy / workflow.xxx）"),
                    window,
                    cx,
                );
                wf_inp.update(cx, |s, cx| s.set_value(wf_id, window, cx));
            }
            _ => {}
        }
    }

    /// 校验并构造 text / macro / workflow 三类高阶规则 JSON；失败时自动弹 Toast 并返回 None
    pub(super) fn build_remapper_extended_rule_json(
        &mut self,
        ttype: &str,
        trigger: &str,
        raw_label: &str,
        cx: &mut Context<Self>,
    ) -> Option<Value> {
        match ttype {
            "text" => {
                let multi = self
                    .inputs.textarea_inputs
                    .get("rm-text-template")
                    .map(|e| e.read(cx).value().to_string())
                    .unwrap_or_default();
                let fallback = self
                    .lazy_input(super::LazyInputSlot::RmToVal)
                    .read(cx)
                    .value()
                    .to_string();
                let val = if !multi.is_empty() { multi } else { fallback };
                if val.is_empty() {
                    self.toast_text = Some((i18n::tr_zh_str("请填写要发送的多行模板或固定文本内容"), true));
                    cx.notify();
                    return None;
                }
                let first_line: String = val
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(28)
                    .collect();
                let lbl = if raw_label.is_empty() {
                    if first_line.is_empty() {
                        i18n::tr_zh_str("多行模板文本")
                    } else {
                        first_line
                    }
                } else {
                    raw_label.to_string()
                };
                Some(json!({
                    "trigger": trigger,
                    "targetType": "text",
                    "targetValue": val,
                    "label": lbl,
                    "enabled": true,
                }))
            }
            "macro" => {
                if self.control_pages.remapper_macro_ui.steps.is_empty() {
                    self.toast_text = Some((i18n::tr_zh_str("请先至少添加 1 个键盘宏步骤后再保存"), true));
                    cx.notify();
                    return None;
                }
                let summary = format_macro_steps_summary_from_steps(&self.control_pages.remapper_macro_ui.steps);
                let steps_json = serialize_macro_steps_to_json(&self.control_pages.remapper_macro_ui.steps);
                let lbl = if raw_label.is_empty() {
                    summary.clone()
                } else {
                    raw_label.to_string()
                };
                Some(json!({
                    "trigger": trigger,
                    "targetType": "macro",
                    "targetValue": summary,
                    "macroSteps": steps_json,
                    "label": lbl,
                    "enabled": true,
                }))
            }
            "workflow" => {
                let manual_id = self
                    .inputs.text_inputs
                    .get("rm-wf-id-input")
                    .map(|e| e.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                let wf_id = if !manual_id.is_empty() {
                    manual_id
                } else {
                    self.control_pages.remapper_macro_ui.selected_workflow_id.trim().to_string()
                };
                if wf_id.is_empty() {
                    self.toast_text = Some((i18n::tr_zh_str("请先选择或填写要触发的动作流"), true));
                    cx.notify();
                    return None;
                }
                let temp_rule = json!({ "workflowId": wf_id });
                let wf_name = format_workflow_target_summary(
                    &temp_rule,
                    &self.workflows_catalog,
                    &self.domains,
                );
                let lbl = if raw_label.is_empty() {
                    wf_name
                } else {
                    raw_label.to_string()
                };
                Some(json!({
                    "trigger": trigger,
                    "targetType": "workflow",
                    "targetValue": wf_id,
                    "workflowId": wf_id,
                    "label": lbl,
                    "enabled": true,
                }))
            }
            _ => None,
        }
    }

    /// 渲染 text（多行模板） / macro（多步宏编排器） / workflow（动作流选择器）三类高阶编辑器
    pub(super) fn render_remapper_extended_target_editor(
        &mut self,
        cur_ttype: &str,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match cur_ttype {
            "text" => Some(self.render_remapper_text_template_editor(pal, window, cx)),
            "macro" => Some(self.render_remapper_macro_editor(pal, is_narrow, window, cx)),
            "workflow" => Some(self.render_remapper_workflow_picker(pal, window, cx)),
            _ => None,
        }
    }

    fn render_remapper_text_template_editor(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text_area = self.get_or_create_textarea(
            "rm-text-template",
            &i18n::tr_zh_str("输入要发送的文本模板，支持多行换行及 {{date}} / {{time}} / {{datetime}} 变量"),
            3,
            8,
            window,
            cx,
        );
        let vars: [(&'static str, String); 3] = [
            ("{{date}}", i18n::tr_zh_str("插入日期 {{date}}")),
            ("{{time}}", i18n::tr_zh_str("插入时间 {{time}}")),
            ("{{datetime}}", i18n::tr_zh_str("插入日期时间 {{datetime}}")),
        ];
        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(7.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("触发时自动输入的多行模板文本：")),
                    )
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .flex_wrap()
                            .items_center()
                            .children(vars.iter().enumerate().map(|(vi, (token, lbl))| {
                                let ent = text_area.clone();
                                let tok = *token;
                                std_button(
                                    SharedString::from(format!("rm-txt-var-{vi}")),
                                    lbl.clone(),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(if vi == 0 { "calendar" } else { "clock" }))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    let cur = ent.read(cx).value().to_string();
                                    let next = format!("{cur}{tok}");
                                    ent.update(cx, |s, cx| s.set_value(next, window, cx));
                                    cx.notify();
                                }))
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(cached_mono_font_family())
                    .child(t3k_textarea(&text_area)),
            )
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh_str(
                        "支持多行换行与动态时间变量；包含换行或超过 32 字符时自动通过无损剪贴板快照原子粘贴并还原原剪贴板。",
                    )),
            )
            .into_any_element()
    }

    fn render_remapper_macro_editor(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cur_kind = normalize_macro_step_kind(&self.control_pages.remapper_macro_ui.new_step_kind);
        let step_val_inp = self.get_or_create_input(
            "rm-macro-step-val",
            &i18n::tr_zh_str("输入按键/组合键/文本或延迟毫秒数（如 Ctrl+C / Tab / 50）"),
            window,
            cx,
        );
        let steps_snapshot = self.control_pages.remapper_macro_ui.steps.clone();
        let step_count = steps_snapshot.len();
        let delay_total = total_macro_delay_ms(&steps_snapshot);

        let kind_opts: [(&'static str, String); 4] = [
            ("combo", i18n::tr_zh_str("组合键")),
            ("key", i18n::tr_zh_str("单键")),
            ("text", i18n::tr_zh_str("文本")),
            ("delay", i18n::tr_zh_str("延迟 (ms)")),
        ];

        let quick_vals: &[&'static str] = match cur_kind.as_str() {
            "key" => &["Tab", "Enter", "Esc", "Backspace", "Delete", "Home", "End"],
            "delay" => &["30", "50", "100", "200", "300"],
            "text" => &["{{date}}", "{{datetime}}", " -> "],
            _ => &["Ctrl+C", "Ctrl+V", "Ctrl+A", "Ctrl+S", "Alt+Tab", "Ctrl+Shift+V"],
        };

        let val_inp_for_add = step_val_inp.clone();
        let val_inp_for_quick = step_val_inp.clone();
        let cur_kind_for_add = cur_kind.clone();
        let count_s = step_count.to_string();
        let delay_s = delay_total.to_string();

        v_flex()
            .w_full()
            .min_w_0()
            .p(px(11.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .gap(px(9.0))
            // 顶栏：标题 + 上限护栏统计 + 一键预设宏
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
                            .flex_wrap()
                            .child(lucide_svg("layers", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("多步键序宏编排器")),
                            )
                            .child(micro_tag(
                                i18n::tr_zh_fmt_str(
                                    "{{count}} / 32 步 · 延迟 {{ms}} / 10000ms",
                                    &[("count", count_s.as_str()), ("ms", delay_s.as_str())],
                                ),
                                step_count > 0,
                                pal,
                            )),
                    )
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                std_button(
                                    "rm-macro-tpl-copy-switch",
                                    i18n::tr_zh_str("预设：复制切窗粘贴"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("sparkles"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.control_pages.remapper_macro_ui.steps = vec![
                                        RemapperMacroDraftStep { kind: "combo".into(), value: "Ctrl+C".into(), delay_ms: 0 },
                                        RemapperMacroDraftStep { kind: "delay".into(), value: "60".into(), delay_ms: 60 },
                                        RemapperMacroDraftStep { kind: "combo".into(), value: "Alt+Tab".into(), delay_ms: 0 },
                                        RemapperMacroDraftStep { kind: "delay".into(), value: "120".into(), delay_ms: 120 },
                                        RemapperMacroDraftStep { kind: "combo".into(), value: "Ctrl+V".into(), delay_ms: 0 },
                                    ];
                                    cx.notify();
                                })),
                            )
                            .child(
                                std_button(
                                    "rm-macro-tpl-ts-enter",
                                    i18n::tr_zh_str("预设：时间戳并回车"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("clock"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.control_pages.remapper_macro_ui.steps = vec![
                                        RemapperMacroDraftStep { kind: "text".into(), value: "{{datetime}} ".into(), delay_ms: 0 },
                                        RemapperMacroDraftStep { kind: "delay".into(), value: "30".into(), delay_ms: 30 },
                                        RemapperMacroDraftStep { kind: "key".into(), value: "Enter".into(), delay_ms: 0 },
                                    ];
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            // 已编排步骤列表
            .child(if steps_snapshot.is_empty() {
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh_str("尚未添加宏步骤，请在下方选择步骤类型并点击「添加步骤」，或点右上角套用预设模板。"))
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .gap(px(5.0))
                    .children(steps_snapshot.iter().enumerate().map(|(si, st)| {
                        let can_up = si > 0;
                        let can_dn = si + 1 < step_count;
                        let display_val = if st.kind == "delay" {
                            format!("{} ms", st.delay_ms)
                        } else {
                            st.value.clone()
                        };
                        h_dir()
                            .w_full()
                            .px(px(9.0))
                            .py(px(5.5))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(20.0))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(pal.accent_soft)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .tabular_nums()
                                            .child(format!("{}", si + 1)),
                                    )
                                    .child(micro_tag(macro_step_kind_label(&st.kind), true, pal))
                                    .child(if st.kind == "combo" || st.kind == "key" {
                                        kbd_combo(&display_val, pal).into_any_element()
                                    } else {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(display_val)
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(3.0))
                                    .items_center()
                                    .when(can_up, |r| {
                                        r.child(
                                            icon_button(
                                                SharedString::from(format!("rm-ms-up-{si}")),
                                                "arrow-up",
                                                i18n::tr_zh_str("上移步骤"),
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if si > 0 && si < this.control_pages.remapper_macro_ui.steps.len() {
                                                    this.control_pages.remapper_macro_ui.steps.swap(si - 1, si);
                                                    cx.notify();
                                                }
                                            })),
                                        )
                                    })
                                    .when(can_dn, |r| {
                                        r.child(
                                            icon_button(
                                                SharedString::from(format!("rm-ms-dn-{si}")),
                                                "arrow-down",
                                                i18n::tr_zh_str("下移步骤"),
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if si + 1 < this.control_pages.remapper_macro_ui.steps.len() {
                                                    this.control_pages.remapper_macro_ui.steps.swap(si, si + 1);
                                                    cx.notify();
                                                }
                                            })),
                                        )
                                    })
                                    .child(
                                        ctrl_flat_trash_button(
                                            SharedString::from(format!("rm-ms-rm-{si}")),
                                            i18n::tr_zh_str("删除此步骤"),
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if si < this.control_pages.remapper_macro_ui.steps.len() {
                                                this.control_pages.remapper_macro_ui.steps.remove(si);
                                                cx.notify();
                                            }
                                        })),
                                    ),
                            )
                    }))
                    .into_any_element()
            })
            // 新增步骤栏
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center())
                            .gap(px(8.0))
                            .child(segmented_track(pal).children(kind_opts.iter().map(|(kid, klbl)| {
                                let next_k = (*kid).to_string();
                                segmented_item(
                                    SharedString::from(format!("rm-ms-kind-{kid}")),
                                    klbl.clone(),
                                    cur_kind == *kid,
                                    24.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.control_pages.remapper_macro_ui.new_step_kind = next_k.clone();
                                    cx.notify();
                                }))
                            })))
                            .child(div().flex_1().min_w_0().child(t3k_input(&step_val_inp, BTN_H_STANDARD).cleanable(true)))
                            .child(
                                std_button("rm-ms-add", i18n::tr_zh_str("添加步骤"), BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .outline()
                                    .disabled(step_count >= MAX_MACRO_STEPS)
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.control_pages.remapper_macro_ui.steps.len() >= MAX_MACRO_STEPS {
                                            this.toast_text = Some((i18n::tr_zh_str("单条宏最多支持 32 个步骤"), true));
                                            cx.notify();
                                            return;
                                        }
                                        let raw_val = val_inp_for_add.read(cx).value().to_string();
                                        let trimmed = raw_val.trim();
                                        if cur_kind_for_add == "delay" {
                                            let ms = trimmed.parse::<u32>().unwrap_or(50).clamp(1, MAX_MACRO_STEP_DELAY_MS);
                                            let used = total_macro_delay_ms(&this.control_pages.remapper_macro_ui.steps);
                                            if used.saturating_add(ms) > MAX_MACRO_TOTAL_DELAY_MS {
                                                this.toast_text = Some((i18n::tr_zh_str("单条宏累计延迟不得超过 10000 毫秒"), true));
                                                cx.notify();
                                                return;
                                            }
                                            this.control_pages.remapper_macro_ui.steps.push(RemapperMacroDraftStep {
                                                kind: "delay".into(),
                                                value: ms.to_string(),
                                                delay_ms: ms,
                                            });
                                        } else if cur_kind_for_add == "text" {
                                            if raw_val.is_empty() {
                                                this.toast_text = Some((i18n::tr_zh_str("请输入该宏步骤要发送的文本内容"), true));
                                                cx.notify();
                                                return;
                                            }
                                            this.control_pages.remapper_macro_ui.steps.push(RemapperMacroDraftStep {
                                                kind: "text".into(),
                                                value: raw_val,
                                                delay_ms: 0,
                                            });
                                        } else {
                                            if trimmed.is_empty() {
                                                this.toast_text = Some((i18n::tr_zh_str("请输入该宏步骤的按键或组合键名称"), true));
                                                cx.notify();
                                                return;
                                            }
                                            if is_protected_system_combo(trimmed) {
                                                this.toast_text = Some((i18n::tr_zh_str("宏步骤禁止包含系统安全保护组合键"), true));
                                                cx.notify();
                                                return;
                                            }
                                            this.control_pages.remapper_macro_ui.steps.push(RemapperMacroDraftStep {
                                                kind: cur_kind_for_add.clone(),
                                                value: trimmed.to_string(),
                                                delay_ms: 0,
                                            });
                                        }
                                        val_inp_for_add.update(cx, |s, cx| s.set_value("", window, cx));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .flex_wrap()
                            .items_center()
                            .children(quick_vals.iter().enumerate().map(|(qi, qv)| {
                                let inp = val_inp_for_quick.clone();
                                let v_str = (*qv).to_string();
                                let label = if cur_kind == "delay" {
                                    format!("{qv} ms")
                                } else {
                                    (*qv).to_string()
                                };
                                selectable_chip(
                                    SharedString::from(format!("rm-ms-q-{cur_kind}-{qi}")),
                                    label,
                                    false,
                                    pal,
                                )
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    inp.update(cx, |s, cx| s.set_value(v_str.clone(), window, cx));
                                    cx.notify();
                                }))
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_remapper_workflow_picker(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wf_inp = self.get_or_create_input(
            "rm-wf-id-input",
            &i18n::tr_zh_str("或手动输入动作流 ID（如 preset.clean_copy / workflow.xxx）"),
            window,
            cx,
        );

        let mut wf_choices: Vec<(String, String, bool)> = Vec::new();
        if !self.workflows_catalog.is_empty() {
            for wf in &self.workflows_catalog {
                let Some(id) = wf.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let name = wf
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id)
                    .to_string();
                let is_builtin = wf
                    .get("builtinPreset")
                    .and_then(Value::as_bool)
                    .unwrap_or(id.starts_with("preset."));
                wf_choices.push((id.to_string(), name, is_builtin));
            }
        } else if let Some(arr) = self
            .domains
            .get("keyboard_remapper")
            .and_then(|d| d.get("availableWorkflows"))
            .and_then(Value::as_array)
        {
            for wf in arr {
                let Some(id) = wf.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let name = wf
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id)
                    .to_string();
                let is_builtin = wf
                    .get("builtinPreset")
                    .and_then(Value::as_bool)
                    .unwrap_or(id.starts_with("preset."));
                wf_choices.push((id.to_string(), name, is_builtin));
            }
        } else {
            for (id, name) in remap_fallback_workflows() {
                wf_choices.push((id.to_string(), name, true));
            }
        }

        let live_id = wf_inp.read(cx).value().trim().to_string();
        let active_id = if !live_id.is_empty() {
            live_id
        } else {
            self.control_pages.remapper_macro_ui.selected_workflow_id.clone()
        };
        let wf_inp_pick = wf_inp.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .p(px(11.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .gap(px(8.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("zap", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("选择按下时直接执行的动作流")),
                            ),
                    )
                    .child(micro_tag(
                        i18n::tr_zh_str("长按防连发护栏 · 自动剥离源修饰键"),
                        false,
                        pal,
                    )),
            )
            .child(
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .flex_wrap()
                    .children(wf_choices.into_iter().enumerate().map(|(wi, (id, name, is_builtin))| {
                        let active = active_id == id;
                        let id_click = id.clone();
                        let tip_id = id.clone();
                        let inp = wf_inp_pick.clone();
                        h_dir()
                            .id(SharedString::from(format!("rm-wf-pick-{wi}")))
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(5.5))
                            .items_center()
                            .cursor_pointer()
                            .bg(if active { pal.accent_soft } else { pal.control_track })
                            .border_1()
                            .border_color(if active { pal.accent_border } else { pal.border_hairline })
                            .tooltip(move |w, cx| Tooltip::new(tip_id.clone()).build(w, cx))
                            .child(lucide_svg(if is_builtin { "sparkles" } else { "zap" }, 12.5).text_color(if active {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                    .child(name),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.control_pages.remapper_macro_ui.selected_workflow_id = id_click.clone();
                                inp.update(cx, |s, cx| s.set_value(id_click.clone(), window, cx));
                                cx.notify();
                            }))
                    })),
            )
            .child(div().w_full().min_w_0().child(t3k_input(&wf_inp, BTN_H_STANDARD).cleanable(true)))
            .into_any_element()
    }
}
