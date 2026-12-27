// ─────────────────────────────────────────────────────────────────────────────
// settings_control/mouse_remapper_editor.rs — 鼠标映射交互式规则编辑器与
//                                             5 键+横倾滚轮实时捕获录制器
//
// 职责：
//   1. 提供鼠标映射规则草稿的重置、回填与表单校验落盘；
//   2. 提供 5 键（中键 / 侧键 X1 / 侧键 X2）+ 横向倾轮 + 修饰键实时捕获槽；
//   3. 提供单击/双击/长按、分应用范围、多鼠标设备筛选与 7 类目标动作选择器。
// ─────────────────────────────────────────────────────────────────────────────

use super::mouse_remapper::*;
use super::*;
use crate::ui_primitives::hotkey_recorder_slot;

impl SettingsAppView {
    /// 重置鼠标映射新增/编辑草稿表单
    pub(super) fn reset_mouse_rule_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui_flags.insert("mr_capturing".into(), false);
        self.ui_strings.remove("mr_editing_idx");
        self.ui_strings.remove("mr_editing_id");
        self.ui_strings.insert("mr_draft_button".into(), "middle".into());
        self.ui_strings.insert("mr_draft_mode".into(), "click".into());
        self.ui_strings.insert("mr_draft_mods".into(), String::new());
        self.ui_strings.insert("mr_draft_scope".into(), "all".into());
        self.ui_strings.insert("mr_draft_device_id".into(), String::new());
        self.ui_strings.insert("mr_draft_device_name".into(), String::new());
        self.ui_strings
            .insert("mr_draft_target_kind".into(), "superpanel".into());
        self.ui_strings.insert("mr_draft_wf_id".into(), String::new());

        for key in [
            "mr-apps-input",
            "mr-target-combo",
            "mr-target-builtin-id",
            "mr-target-builtin-param",
            "mr-target-wf-id",
            "mr-target-prog",
            "mr-target-text",
            "mr-rule-label",
        ] {
            if let Some(inp) = self.inputs.text_inputs.get(key).cloned() {
                inp.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
    }

    /// 载入已有鼠标映射规则至表单进行编辑
    pub(super) fn load_mouse_rule_into_draft(
        &mut self,
        idx: usize,
        rule: &MouseRemapRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_mouse_rule_draft(window, cx);
        self.ui_flags.insert("mr_form_open".into(), true);
        self.ui_strings.insert("mr_editing_idx".into(), idx.to_string());
        if !rule.id.is_empty() {
            self.ui_strings.insert("mr_editing_id".into(), rule.id.clone());
        }
        let norm_btn = normalize_mouse_button(&rule.button);
        let norm_mode = normalize_mouse_trigger_mode(&rule.trigger_mode, norm_btn);
        let target_kind = rule_to_ui_target_kind(rule);

        self.ui_strings
            .insert("mr_draft_button".into(), norm_btn.to_string());
        self.ui_strings
            .insert("mr_draft_mode".into(), norm_mode.to_string());
        self.ui_strings
            .insert("mr_draft_mods".into(), encode_draft_modifiers(&rule.modifiers));
        self.ui_strings.insert(
            "mr_draft_scope".into(),
            normalize_mouse_scope_mode(&rule.scope_mode).to_string(),
        );
        self.ui_strings
            .insert("mr_draft_device_id".into(), rule.device_id.clone());
        self.ui_strings
            .insert("mr_draft_device_name".into(), rule.device_name.clone());
        self.ui_strings
            .insert("mr_draft_target_kind".into(), target_kind.to_string());

        let apps_str = rule.apps.join(", ");
        let apps_inp = self.get_or_create_input(
            "mr-apps-input",
            &i18n::t_or_str(
                "",
                "输入进程名，多个用逗号分隔（如 chrome.exe, code.exe）",
                "Process names separated by commas (e.g. chrome.exe, code.exe)",
            ),
            window,
            cx,
        );
        apps_inp.update(cx, |s, cx| s.set_value(apps_str, window, cx));

        let label_inp = self.get_or_create_input(
            "mr-rule-label",
            &i18n::t_or_str("", "规则备注说明（可选，留空自动命名）", "Optional rule note"),
            window,
            cx,
        );
        label_inp.update(cx, |s, cx| s.set_value(rule.label.clone(), window, cx));

        match target_kind {
            "builtin" => {
                let id_str = if is_superpanel_target(&rule.target_type, &rule.target_value) {
                    SUPERPANEL_BUILTIN_CMD_ID.to_string()
                } else {
                    rule.target_value.clone()
                };
                let bid_inp = self.get_or_create_input(
                    "mr-target-builtin-id",
                    &i18n::t_or_str("", "内置命令编号（从下方功能列表点选）", "Built-in command ID"),
                    window,
                    cx,
                );
                bid_inp.update(cx, |s, cx| s.set_value(id_str, window, cx));
                let bp_inp = self.get_or_create_input(
                    "mr-target-builtin-param",
                    &i18n::tr_zh_str("可选命令参数（切换分屏布局或启动工作区时自动填入）"),
                    window,
                    cx,
                );
                bp_inp.update(cx, |s, cx| s.set_value(rule.command_param.clone(), window, cx));
            }
            "workflow" => {
                self.ui_strings
                    .insert("mr_draft_wf_id".into(), rule.target_value.clone());
                let wf_inp = self.get_or_create_input(
                    "mr-target-wf-id",
                    &i18n::tr_zh_str("或手动输入动作流 ID（如 preset.clean_copy / workflow.xxx）"),
                    window,
                    cx,
                );
                wf_inp.update(cx, |s, cx| s.set_value(rule.target_value.clone(), window, cx));
            }
            "combo" => {
                let c_inp = self.get_or_create_input(
                    "mr-target-combo",
                    &i18n::t_or_str(
                        "",
                        "输入或录制快捷键组合（如 Ctrl+W / Alt+Left）",
                        "Shortcut combo (e.g. Ctrl+W / Alt+Left)",
                    ),
                    window,
                    cx,
                );
                c_inp.update(cx, |s, cx| s.set_value(rule.target_value.clone(), window, cx));
            }
            "program" => {
                let p_inp = self.get_or_create_input(
                    "mr-target-prog",
                    &i18n::tr_zh_str("可执行程序或脚本路径（如 C:\\Windows\\notepad.exe）"),
                    window,
                    cx,
                );
                p_inp.update(cx, |s, cx| s.set_value(rule.target_value.clone(), window, cx));
            }
            "text" => {
                let t_inp = self.get_or_create_input(
                    "mr-target-text",
                    &i18n::t_or_str("", "输入要发送的文本内容", "Text to type when triggered"),
                    window,
                    cx,
                );
                t_inp.update(cx, |s, cx| s.set_value(rule.target_value.clone(), window, cx));
            }
            _ => {}
        }
    }

    /// 渲染实时 5 键 + 横向倾轮微晶捕获录制槽
    fn render_mouse_capture_slot(
        &self,
        capturing: bool,
        draft_btn: &'static str,
        draft_mods: &[String],
        draft_mode: &'static str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let preview_summary = format_mouse_trigger_summary(draft_btn, draft_mods, draft_mode);
        let mut slot = hotkey_recorder_slot("mr-capture-slot", capturing, false, pal)
            .w_full()
            .h_auto()
            .min_h(crate::typography::spx(46.0))
            .px(px(12.0))
            .py(px(9.0))
            .justify_between()
            .gap(px(10.0));

        for btn in [
            MouseButton::Left,
            MouseButton::Right,
            MouseButton::Middle,
            MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
            MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
        ] {
            slot = slot.on_mouse_down(
                btn,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let was_capturing =
                        this.ui_flags.get("mr_capturing").copied().unwrap_or(false);
                    match capture_mouse_button_from_event(btn, ev.modifiers) {
                        Ok((captured_btn, captured_mods)) => {
                            this.ui_strings
                                .insert("mr_draft_button".into(), captured_btn.to_string());
                            this.ui_strings.insert(
                                "mr_draft_mods".into(),
                                encode_draft_modifiers(&captured_mods),
                            );
                            let cur_mode = this
                                .ui_strings
                                .get("mr_draft_mode")
                                .map(String::as_str)
                                .unwrap_or("click");
                            let norm_m = normalize_mouse_trigger_mode(cur_mode, captured_btn);
                            this.ui_strings
                                .insert("mr_draft_mode".into(), norm_m.to_string());
                            this.ui_flags.insert("mr_capturing".into(), false);
                            let disp =
                                format_mouse_trigger_summary(captured_btn, &captured_mods, norm_m);
                            this.toast_text = Some((
                                fmt_bilingual(
                                    "已捕获鼠标触发：{{trigger}}",
                                    "Captured mouse trigger: {{trigger}}",
                                    &[("trigger", disp.as_str())],
                                ),
                                false,
                            ));
                            cx.notify();
                        }
                        Err(_) => {
                            this.ui_flags.insert("mr_capturing".into(), true);
                            if btn != MouseButton::Left || was_capturing {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "为防止干扰日常点击，请按下鼠标中键、侧键 X1/X2 或横向倾轮进行录制",
                                        "Press Middle, Side X1/X2, or horizontal tilt wheel to record (Left/Right kept safe)",
                                    ),
                                    false,
                                ));
                            }
                            cx.notify();
                        }
                    }
                }),
            );
        }

        slot = slot.on_scroll(cx.listener(|this, ev: &gpui_kit::ScrollEvent, _, cx| {
            let (dx, dy) = match ev.delta {
                gpui_kit::ScrollDelta::Lines(pt) => (pt.x, pt.y),
                gpui_kit::ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
            };
            if let Some((captured_btn, captured_mods)) =
                capture_mouse_wheel_tilt(dx, dy, ev.modifiers)
            {
                cx.stop_propagation();
                this.ui_strings
                    .insert("mr_draft_button".into(), captured_btn.to_string());
                this.ui_strings.insert(
                    "mr_draft_mods".into(),
                    encode_draft_modifiers(&captured_mods),
                );
                this.ui_strings
                    .insert("mr_draft_mode".into(), "click".to_string());
                this.ui_flags.insert("mr_capturing".into(), false);
                let disp = format_mouse_trigger_summary(captured_btn, &captured_mods, "click");
                this.toast_text = Some((
                    fmt_bilingual(
                        "已捕获滚轮横倾：{{trigger}}",
                        "Captured wheel tilt: {{trigger}}",
                        &[("trigger", disp.as_str())],
                    ),
                    false,
                ));
                cx.notify();
            }
        }));

        slot.child(
            h_dir()
                .flex_1()
                .min_w_0()
                .gap(px(9.0))
                .items_center()
                .child(
                    lucide_svg("mouse-pointer-click", 15.0)
                        .flex_shrink_0()
                        .text_color(if capturing {
                            pal.accent_text
                        } else {
                            pal.text_secondary
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if capturing {
                            pal.accent_text
                        } else {
                            pal.text_primary
                        })
                        .child(if capturing {
                            i18n::t_or(
                                "",
                                "正在实时监听鼠标按键... 请按住可选 Ctrl/Alt/Shift 并点击中键 / 侧键 X1/X2 / 横倾滚轮",
                                "Listening... Hold optional Ctrl/Alt/Shift and click Middle, Side X1/X2, or Tilt Wheel",
                            )
                        } else {
                            i18n::t_or(
                                "",
                                "直接在此感应区点击中键、侧键 X1/X2 或横拨滚轮即可实时捕获（支持组合 Ctrl/Alt/Shift）",
                                "Click Middle, Side X1/X2, or tilt wheel here to capture live (supports Ctrl/Alt/Shift)",
                            )
                        }),
                ),
        )
        .child(micro_tag(preview_summary, true, pal))
    }

    /// 渲染鼠标按键映射交互式新增 / 编辑表单（完整 5 区块：录制、方式、应用/设备范围、目标动作、备注保存）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_mouse_rule_editor_form(
        &mut self,
        suppress_mid_scroll: bool,
        rules: &[MouseRemapRule],
        devices: &[MouseDeviceInfo],
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let capturing = self.ui_flags.get("mr_capturing").copied().unwrap_or(false);
        let is_edit = self.ui_strings.contains_key("mr_editing_idx");
        let running_procs = unique_running_processes(&self.open_windows);

        let draft_btn = normalize_mouse_button(
            self.ui_strings
                .get("mr_draft_button")
                .map(String::as_str)
                .unwrap_or("middle"),
        );
        let draft_mode = normalize_mouse_trigger_mode(
            self.ui_strings
                .get("mr_draft_mode")
                .map(String::as_str)
                .unwrap_or("click"),
            draft_btn,
        );
        let draft_mods = decode_draft_modifiers(
            self.ui_strings
                .get("mr_draft_mods")
                .map(String::as_str)
                .unwrap_or(""),
        );
        let draft_scope = normalize_mouse_scope_mode(
            self.ui_strings
                .get("mr_draft_scope")
                .map(String::as_str)
                .unwrap_or("all"),
        );
        let draft_device_id = self
            .ui_strings
            .get("mr_draft_device_id")
            .cloned()
            .unwrap_or_default();
        let target_kind_now = self
            .ui_strings
            .get("mr_draft_target_kind")
            .cloned()
            .unwrap_or_else(|| "superpanel".to_string());

        let apps_inp = self.get_or_create_input(
            "mr-apps-input",
            &i18n::t_or_str(
                "",
                "输入进程名，多个用逗号分隔（如 chrome.exe, code.exe）",
                "Process names separated by commas (e.g. chrome.exe, code.exe)",
            ),
            window,
            cx,
        );
        let combo_inp = self.get_or_create_input(
            "mr-target-combo",
            &i18n::t_or_str(
                "",
                "输入或录制快捷键组合（如 Ctrl+W / Alt+Left）",
                "Shortcut combo (e.g. Ctrl+W / Alt+Left)",
            ),
            window,
            cx,
        );
        let builtin_id_inp = self.get_or_create_input(
            "mr-target-builtin-id",
            &i18n::t_or_str("", "内置命令编号（从下方功能列表点选）", "Built-in command ID"),
            window,
            cx,
        );
        let builtin_param_inp = self.get_or_create_input(
            "mr-target-builtin-param",
            &i18n::tr_zh_str("可选命令参数（切换分屏布局或启动工作区时自动填入）"),
            window,
            cx,
        );
        let wf_id_inp = self.get_or_create_input(
            "mr-target-wf-id",
            &i18n::tr_zh_str("或手动输入动作流 ID（如 preset.clean_copy / workflow.xxx）"),
            window,
            cx,
        );
        let prog_inp = self.get_or_create_input(
            "mr-target-prog",
            &i18n::tr_zh_str("可执行程序或脚本路径（如 C:\\Windows\\notepad.exe）"),
            window,
            cx,
        );
        let text_inp = self.get_or_create_input(
            "mr-target-text",
            &i18n::t_or_str("", "输入要发送的文本内容", "Text to type when triggered"),
            window,
            cx,
        );
        let label_inp = self.get_or_create_input(
            "mr-rule-label",
            &i18n::t_or_str("", "规则备注说明（可选，留空自动命名）", "Optional rule note"),
            window,
            cx,
        );

        let live_builtin_id = builtin_id_inp
            .read(cx)
            .value()
            .trim()
            .parse::<i64>()
            .unwrap_or(-1);
        let builtin_picker_el = if target_kind_now == "builtin" {
            Some(self.render_builtin_command_picker(
                "mr",
                live_builtin_id,
                Some(&builtin_param_inp),
                Some(&builtin_id_inp),
                Some(&label_inp),
                None,
                None,
                pal,
                window,
                cx,
            ))
        } else {
            None
        };

        let wf_choices: Vec<(String, String, bool)> = if !self.workflows_catalog.is_empty() {
            self.workflows_catalog
                .iter()
                .filter_map(|wf| {
                    let id = wf.get("id").and_then(Value::as_str)?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    let name = wf
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id)
                        .to_string();
                    let is_preset = wf
                        .get("builtinPreset")
                        .and_then(Value::as_bool)
                        .unwrap_or(id.starts_with("preset."));
                    Some((id.to_string(), name, is_preset))
                })
                .collect()
        } else {
            super::builtin_commands::FALLBACK_WORKFLOW_PRESETS
                .iter()
                .map(|(id, zh, en)| ((*id).to_string(), i18n::t_or_str("", zh, en), true))
                .collect()
        };

        let capture_zone =
            self.render_mouse_capture_slot(capturing, draft_btn, &draft_mods, draft_mode, pal, cx);
        let is_wheel_btn = is_wheel_tilt_button(draft_btn);
        let rec_mr_combo = self.hotkey_ui.inline_hotkey_target.as_deref() == Some("mr-combo");
        let live_wf_id = {
            let typed = wf_id_inp.read(cx).value().trim().to_string();
            if !typed.is_empty() {
                typed
            } else {
                self.ui_strings
                    .get("mr_draft_wf_id")
                    .cloned()
                    .unwrap_or_default()
            }
        };

        let target_tabs: [(&'static str, String); 7] = [
            (
                "superpanel",
                i18n::t_or_str("", "呼出应用专属超级面板", "App Super Panel"),
            ),
            ("builtin", i18n::tr_zh_str("内置命令")),
            ("workflow", i18n::t_or_str("", "执行动作流", "Run Workflow")),
            ("combo", i18n::t_or_str("", "快捷键组合", "Shortcut Combo")),
            ("program", i18n::tr_zh_str("启动程序")),
            ("text", i18n::tr_zh_str("输入文本")),
            ("disabled", i18n::t_or_str("", "屏蔽原按键", "Block Button")),
        ];
        let scope_tabs: [(&'static str, String); 3] = [
            ("all", i18n::t_or_str("", "全部应用", "All Apps")),
            (
                "whitelist",
                i18n::t_or_str("", "仅在指定应用生效", "Only Specified Apps"),
            ),
            ("blacklist", i18n::t_or_str("", "排除指定应用", "Exclude Apps")),
        ];

        let apps_inp_pick = apps_inp.clone();
        let apps_inp_save = apps_inp.clone();
        let combo_inp_quick = combo_inp.clone();
        let combo_inp_save = combo_inp.clone();
        let builtin_id_save = builtin_id_inp.clone();
        let builtin_param_save = builtin_param_inp.clone();
        let wf_inp_pick = wf_id_inp.clone();
        let wf_inp_save = wf_id_inp.clone();
        let prog_inp_save = prog_inp.clone();
        let text_inp_save = text_inp.clone();
        let label_inp_save = label_inp.clone();
        let rules_for_save = rules.to_vec();
        let devices_for_chips = devices.to_vec();

        v_flex()
            .w_full()
            .min_w_0()
            .p(px(14.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.accent_border)
            .gap(px(12.0))
            // 标题与取消
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(if is_edit {
                                i18n::t_or("", "编辑鼠标映射规则", "Edit Mouse Mapping Rule")
                            } else {
                                i18n::t_or("", "新增鼠标映射规则", "New Mouse Mapping Rule")
                            }),
                    )
                    .child(
                        std_button("mr-form-cancel", i18n::tr_zh_str("取消"), BTN_H_COMPACT)
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.ui_flags.insert("mr_form_open".into(), false);
                                this.reset_mouse_rule_draft(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            // 1. 触发按键实时录制器 + 5 键快选 + 修饰键复选
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(7.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "1. 触发鼠标按键与可选修饰键",
                                "1. Trigger Mouse Button & Optional Modifiers",
                            )),
                    )
                    .child(capture_zone)
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .children(MOUSE_BUTTON_SPECS.iter().map(|(bid, zh, en)| {
                                let b_id = *bid;
                                selectable_chip(
                                    SharedString::from(format!("mr-btn-{b_id}")),
                                    i18n::t_or_str("", zh, en),
                                    draft_btn == b_id,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_strings
                                        .insert("mr_draft_button".into(), b_id.to_string());
                                    if is_wheel_tilt_button(b_id) {
                                        this.ui_strings
                                            .insert("mr_draft_mode".into(), "click".to_string());
                                    }
                                    this.ui_flags.insert("mr_capturing".into(), false);
                                    cx.notify();
                                }))
                            }))
                            .child(div().h(px(16.0)).w(px(1.0)).mx(px(2.0)).bg(pal.divider))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "修饰键：", "Modifiers:")),
                            )
                            .children(MOUSE_MODIFIER_ORDER.iter().map(|m| {
                                let m_name = *m;
                                let checked = draft_mods.iter().any(|x| x == m_name);
                                let cur_list = draft_mods.clone();
                                selectable_chip(
                                    SharedString::from(format!("mr-mod-{m_name}")),
                                    m_name,
                                    checked,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = cur_list.clone();
                                    if let Some(pos) = next.iter().position(|x| x == m_name) {
                                        next.remove(pos);
                                    } else {
                                        next.push(m_name.to_string());
                                    }
                                    this.ui_strings.insert(
                                        "mr_draft_mods".into(),
                                        encode_draft_modifiers(&next),
                                    );
                                    cx.notify();
                                }))
                            })),
                    ),
            )
            // 2. 触发方式分段选择（横倾滚轮自动锁定单击）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "2. 触发方式：", "2. Trigger:")),
                    )
                    .child(segmented_track(pal).children(MOUSE_TRIGGER_MODES.iter().map(
                        |(mid, zh, en)| {
                            let mode_id = *mid;
                            let locked_out = is_wheel_btn && mode_id != "click";
                            let item = segmented_item(
                                SharedString::from(format!("mr-mode-{mode_id}")),
                                i18n::t_or_str("", zh, en),
                                draft_mode == mode_id,
                                24.0,
                                pal,
                            );
                            if locked_out {
                                item.opacity(0.45)
                            } else {
                                item.on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_strings
                                        .insert("mr_draft_mode".into(), mode_id.to_string());
                                    cx.notify();
                                }))
                            }
                        },
                    )))
                    .when(is_wheel_btn, |row| {
                        row.child(micro_tag(
                            i18n::t_or_str("", "横倾滚轮自动锁定单击", "Tilt wheel locked to click"),
                            false,
                            pal,
                        ))
                    }),
            )
            // 3. 应用范围与多鼠标设备筛选
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or("", "3. 应用范围：", "3. App Scope:")),
                            )
                            .child(segmented_track(pal).children(scope_tabs.iter().map(
                                |(sid, slbl)| {
                                    let next_s = (*sid).to_string();
                                    segmented_item(
                                        SharedString::from(format!("mr-scope-{sid}")),
                                        slbl.clone(),
                                        draft_scope == *sid,
                                        24.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_strings
                                            .insert("mr_draft_scope".into(), next_s.clone());
                                        cx.notify();
                                    }))
                                },
                            ))),
                    )
                    .when(draft_scope != "all", |box_c| {
                        box_c
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .child(t3k_input(&apps_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                            .when(!running_procs.is_empty(), |rc| {
                                rc.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "运行中应用快选：",
                                                    "Running apps:",
                                                )),
                                        )
                                        .children(running_procs.iter().take(10).enumerate().map(
                                            |(pi, (proc_n, _))| {
                                                let p_add = proc_n.clone();
                                                let inp_c = apps_inp_pick.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("mr-runproc-{pi}")),
                                                    format!("+ {proc_n}"),
                                                    false,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    let cur = inp_c.read(cx).value().to_string();
                                                    let mut list = parse_multi_process_names(&cur);
                                                    if !list
                                                        .iter()
                                                        .any(|x| x.eq_ignore_ascii_case(&p_add))
                                                    {
                                                        list.push(p_add.clone());
                                                    }
                                                    let joined = list.join(", ");
                                                    inp_c.update(cx, |s, cx| {
                                                        s.set_value(joined, window, cx)
                                                    });
                                                    cx.notify();
                                                }))
                                            },
                                        )),
                                )
                            })
                    })
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or("", "指定鼠标设备：", "Mouse Device:")),
                            )
                            .child(
                                selectable_chip(
                                    "mr-dev-all",
                                    i18n::t_or_str("", "全部鼠标", "All Mice"),
                                    draft_device_id.is_empty(),
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings
                                        .insert("mr_draft_device_id".into(), String::new());
                                    this.ui_strings
                                        .insert("mr_draft_device_name".into(), String::new());
                                    cx.notify();
                                })),
                            )
                            .children(devices_for_chips.into_iter().enumerate().map(|(di, dev)| {
                                let active = draft_device_id == dev.id;
                                let did = dev.id.clone();
                                let dname = dev.name.clone();
                                let tip = SharedString::from(dev.id.clone());
                                let lbl = match (dev.detail.is_empty(), dev.is_active) {
                                    (true, true) => fmt_bilingual(
                                        "{{name}} · 当前活动",
                                        "{{name}} · Active",
                                        &[("name", dev.name.as_str())],
                                    ),
                                    (true, false) => dev.name.clone(),
                                    (false, true) => {
                                        let base = format!("{} ({})", dev.name, dev.detail);
                                        fmt_bilingual(
                                            "{{name}} · 当前活动",
                                            "{{name}} · Active",
                                            &[("name", base.as_str())],
                                        )
                                    }
                                    (false, false) => format!("{} ({})", dev.name, dev.detail),
                                };
                                selectable_chip(
                                    SharedString::from(format!("mr-dev-{di}")),
                                    lbl,
                                    active,
                                    pal,
                                )
                                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_strings
                                        .insert("mr_draft_device_id".into(), did.clone());
                                    this.ui_strings
                                        .insert("mr_draft_device_name".into(), dname.clone());
                                    cx.notify();
                                }))
                            }))
                            .child(
                                icon_button(
                                    "mr-dev-refresh",
                                    "refresh-cw",
                                    i18n::t_or_str(
                                        "",
                                        "刷新本机鼠标设备列表",
                                        "Refresh mouse device list",
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fetch_rpc_into(
                                        "_mouse_devices",
                                        "mouseRemapper.listDevices",
                                        json!({}),
                                        cx,
                                    );
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "正在刷新本机鼠标设备列表...",
                                            "Refreshing connected mouse devices...",
                                        ),
                                        false,
                                    ));
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            // 4. 目标动作选择器
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "4. 触发后执行的目标动作",
                                "4. Target Action to Execute",
                            )),
                    )
                    .child(
                        segmented_track(pal)
                            .flex_wrap()
                            .children(target_tabs.iter().map(|(tid, tlbl)| {
                                let next_t = (*tid).to_string();
                                segmented_item(
                                    SharedString::from(format!("mr-tgt-{tid}")),
                                    tlbl.clone(),
                                    target_kind_now == *tid,
                                    24.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_strings
                                        .insert("mr_draft_target_kind".into(), next_t.clone());
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(match target_kind_now.as_str() {
                        "superpanel" => h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                lucide_svg("sparkles", 15.0)
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or(
                                        "",
                                        "按下后立即在鼠标处弹出「超级面板」，自动置顶展示当前前台应用的专属快捷动作（Quicker 式按应用切换体验，#299）。",
                                        "Opens the context-aware Super Panel at the cursor with app-specific quick actions pinned on top (#299).",
                                    )),
                            )
                            .into_any_element(),
                        "builtin" => v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir())
                                    .gap(px(8.0))
                                    .child(div().flex_1().min_w_0().child(
                                        t3k_input(&builtin_id_inp, BTN_H_STANDARD).cleanable(true),
                                    ))
                                    .child(div().flex_1().min_w_0().child(
                                        t3k_input(&builtin_param_inp, BTN_H_STANDARD)
                                            .cleanable(true),
                                    )),
                            )
                            .when_some(builtin_picker_el, |c, el| c.child(el))
                            .into_any_element(),
                        "workflow" => v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(8.0))
                            .child(
                                h_dir().w_full().gap(px(6.0)).flex_wrap().children(
                                    wf_choices.into_iter().enumerate().map(
                                        |(wi, (wid, wname, is_preset))| {
                                            let active = live_wf_id == wid;
                                            let id_click = wid.clone();
                                            let inp_c = wf_inp_pick.clone();
                                            h_dir()
                                                .id(SharedString::from(format!("mr-wf-chip-{wi}")))
                                                .h(crate::typography::spx(BTN_H_COMPACT))
                                                .px(px(9.0))
                                                .rounded(px(R_CONTROL))
                                                .gap(px(5.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if active {
                                                    pal.accent_soft
                                                } else {
                                                    pal.control_track
                                                })
                                                .border_1()
                                                .border_color(if active {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .child(
                                                    lucide_svg(
                                                        if is_preset { "sparkles" } else { "zap" },
                                                        12.5,
                                                    )
                                                    .text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if active {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_secondary
                                                        })
                                                        .child(wname),
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.ui_strings.insert(
                                                            "mr_draft_wf_id".into(),
                                                            id_click.clone(),
                                                        );
                                                        inp_c.update(cx, |s, cx| {
                                                            s.set_value(
                                                                id_click.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        cx.notify();
                                                    },
                                                ))
                                        },
                                    ),
                                ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .child(t3k_input(&wf_id_inp, BTN_H_STANDARD).cleanable(true)),
                            )
                            .into_any_element(),
                        "combo" => v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(7.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(
                                        t3k_input(&combo_inp, BTN_H_STANDARD).cleanable(true),
                                    ))
                                    .child(
                                        div()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .child(
                                                std_button(
                                                    "mr-rec-combo",
                                                    if rec_mr_combo {
                                                        i18n::tr_zh_str("请按键... (Esc取消)")
                                                    } else {
                                                        i18n::tr_zh_str("录制快捷键")
                                                    },
                                                    BTN_H_STANDARD,
                                                )
                                                .flex_shrink_0()
                                                .when(rec_mr_combo, |b| b.primary())
                                                .when(!rec_mr_combo, |b| b.outline())
                                                .icon(t3k_btn_icon("keyboard"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if this.hotkey_ui.inline_hotkey_target.as_deref()
                                                        == Some("mr-combo")
                                                    {
                                                        this.cancel_hotkey_recording(cx);
                                                    } else {
                                                        this.begin_inline_hotkey_recording(
                                                            "mr-combo", true, window, cx,
                                                        );
                                                    }
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir().gap(px(6.0)).flex_wrap().children(
                                    MOUSE_QUICK_COMBOS.iter().enumerate().map(|(qi, combo)| {
                                        let c_str = *combo;
                                        let inp_c = combo_inp_quick.clone();
                                        clickable_kbd_preset_pill(
                                            SharedString::from(format!("mr-qcombo-{qi}")),
                                            c_str,
                                            false,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            inp_c.update(cx, |s, cx| s.set_value(c_str, window, cx));
                                            cx.notify();
                                        }))
                                    }),
                                ),
                            )
                            .into_any_element(),
                        "program" => div()
                            .w_full()
                            .min_w_0()
                            .child(t3k_input(&prog_inp, BTN_H_STANDARD).cleanable(true))
                            .into_any_element(),
                        "text" => div()
                            .w_full()
                            .min_w_0()
                            .child(t3k_input(&text_inp, BTN_H_STANDARD).cleanable(true))
                            .into_any_element(),
                        _ => div()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "屏蔽原按键：触发该鼠标按键时直接吞掉事件，防止误触前进/后退或中键自动滚动。",
                                "Block original button: swallows the mouse event so accidental back/forward or auto-scroll never triggers.",
                            ))
                            .into_any_element(),
                    }),
            )
            // 5. 备注与保存
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t3k_input(&label_inp, BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "mr-save-rule",
                            if is_edit {
                                i18n::tr_zh_str("保存修改")
                            } else {
                                i18n::tr_zh_str("添加规则")
                            },
                            BTN_H_STANDARD,
                        )
                        .flex_shrink_0()
                        .primary()
                        .icon(t3k_btn_icon("check"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let btn = normalize_mouse_button(
                                this.ui_strings
                                    .get("mr_draft_button")
                                    .map(String::as_str)
                                    .unwrap_or("middle"),
                            )
                            .to_string();
                            let mode = normalize_mouse_trigger_mode(
                                this.ui_strings
                                    .get("mr_draft_mode")
                                    .map(String::as_str)
                                    .unwrap_or("click"),
                                &btn,
                            )
                            .to_string();
                            let mods = decode_draft_modifiers(
                                this.ui_strings
                                    .get("mr_draft_mods")
                                    .map(String::as_str)
                                    .unwrap_or(""),
                            );
                            let scope = normalize_mouse_scope_mode(
                                this.ui_strings
                                    .get("mr_draft_scope")
                                    .map(String::as_str)
                                    .unwrap_or("all"),
                            )
                            .to_string();
                            let apps = if scope == "all" {
                                Vec::new()
                            } else {
                                parse_multi_process_names(&apps_inp_save.read(cx).value())
                            };
                            if scope != "all" && apps.is_empty() {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "请填写或点选至少一个目标应用进程名（如 chrome.exe）",
                                        "Please enter or select at least one process name (e.g. chrome.exe)",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }

                            let dev_id = this
                                .ui_strings
                                .get("mr_draft_device_id")
                                .cloned()
                                .unwrap_or_default();
                            let dev_name = this
                                .ui_strings
                                .get("mr_draft_device_name")
                                .cloned()
                                .unwrap_or_default();
                            let tkind = this
                                .ui_strings
                                .get("mr_draft_target_kind")
                                .cloned()
                                .unwrap_or_else(|| "superpanel".to_string());
                            let raw_label = label_inp_save.read(cx).value().trim().to_string();

                            let (target_type, target_value, command_param, auto_label) =
                                match tkind.as_str() {
                                    "superpanel" => (
                                        "builtin".to_string(),
                                        SUPERPANEL_BUILTIN_TARGET.to_string(),
                                        String::new(),
                                        i18n::t_or_str(
                                            "",
                                            "呼出应用专属超级面板",
                                            "Open App Super Panel",
                                        ),
                                    ),
                                    "builtin" => {
                                        let raw_id =
                                            builtin_id_save.read(cx).value().trim().to_string();
                                        let Ok(b_idx) = raw_id.parse::<i64>() else {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str(
                                                    "请从下方内置功能列表中选择一项有效命令",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        };
                                        if !(0..=MAX_BUILTIN_COMMAND_ID).contains(&b_idx) {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str(
                                                    "所选内置命令超出有效范围，请重新选择",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let cparam =
                                            builtin_param_save.read(cx).value().trim().to_string();
                                        let tv = if b_idx == SUPERPANEL_BUILTIN_CMD_ID {
                                            SUPERPANEL_BUILTIN_TARGET.to_string()
                                        } else {
                                            b_idx.to_string()
                                        };
                                        (
                                            "builtin".to_string(),
                                            tv,
                                            cparam,
                                            builtin_command_label(b_idx),
                                        )
                                    }
                                    "workflow" => {
                                        let wid = wf_inp_save.read(cx).value().trim().to_string();
                                        if wid.is_empty() {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "请选择或输入要执行的动作流 ID",
                                                    "Please select or enter a workflow ID",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        ("workflow".to_string(), wid.clone(), String::new(), wid)
                                    }
                                    "combo" => {
                                        let combo =
                                            combo_inp_save.read(cx).value().trim().to_string();
                                        if combo.is_empty() {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "请输入或录制要发送的快捷键组合",
                                                    "Please enter or record a target shortcut combo",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        if is_protected_system_combo(&combo) {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "系统安全保护组合键不可设为目标快捷键",
                                                    "System-protected combos cannot be used as target shortcuts",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        ("combo".to_string(), combo.clone(), String::new(), combo)
                                    }
                                    "program" => {
                                        let ppath =
                                            prog_inp_save.read(cx).value().trim().to_string();
                                        if ppath.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str(
                                                    "请填写或浏览选择要启动的程序路径",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        ("program".to_string(), ppath.clone(), String::new(), ppath)
                                    }
                                    "text" => {
                                        let txt = text_inp_save.read(cx).value().to_string();
                                        if txt.is_empty() {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "请输入触发后要发送的文本内容",
                                                    "Please enter text to type",
                                                ),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let short: String = txt.chars().take(24).collect();
                                        ("text".to_string(), txt, String::new(), short)
                                    }
                                    _ => (
                                        "disabled".to_string(),
                                        String::new(),
                                        String::new(),
                                        i18n::t_or_str("", "屏蔽原按键", "Block Original Button"),
                                    ),
                                };

                            let edit_idx = this
                                .ui_strings
                                .get("mr_editing_idx")
                                .and_then(|s| s.parse::<usize>().ok())
                                .filter(|i| *i < rules_for_save.len());
                            let unix_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0);
                            let rule_id = this
                                .ui_strings
                                .get("mr_editing_id")
                                .filter(|s| !s.is_empty())
                                .cloned()
                                .unwrap_or_else(|| format!("mr-{unix_ms}"));
                            let keep_en = edit_idx
                                .and_then(|i| rules_for_save.get(i))
                                .map(|r| r.enabled)
                                .unwrap_or(true);
                            let keep_long_ms = edit_idx
                                .and_then(|i| rules_for_save.get(i))
                                .map(|r| r.long_press_ms)
                                .unwrap_or(380);
                            let keep_dbl_ms = edit_idx
                                .and_then(|i| rules_for_save.get(i))
                                .map(|r| r.double_click_ms)
                                .unwrap_or(280);
                            let candidate = MouseRemapRule {
                                id: rule_id,
                                enabled: keep_en,
                                label: if raw_label.is_empty() {
                                    auto_label
                                } else {
                                    raw_label
                                },
                                button: btn,
                                trigger_mode: mode,
                                modifiers: mods,
                                long_press_ms: keep_long_ms,
                                double_click_ms: keep_dbl_ms,
                                scope_mode: scope,
                                apps,
                                device_id: dev_id,
                                device_name: dev_name,
                                target_type,
                                target_value,
                                command_param,
                            };

                            if find_duplicate_mouse_rule_index(
                                &rules_for_save,
                                &candidate,
                                edit_idx,
                            )
                            .is_some()
                            {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "相同触发按键、方式与作用域下已存在映射规则，请编辑已有规则",
                                        "A rule with the same button, trigger, device, and app scope already exists",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }

                            let mut next_rules = rules_for_save.clone();
                            if let Some(pos) = edit_idx {
                                next_rules[pos] = candidate;
                            } else {
                                next_rules.push(candidate);
                            }
                            let rules_json: Vec<Value> =
                                next_rules.iter().map(MouseRemapRule::to_json).collect();
                            let optimistic = json!({
                                "enabled": true,
                                "suppressMiddleAutoScroll": suppress_mid_scroll,
                                "rules": rules_json,
                            });
                            this.ui_flags.insert("mr_form_open".into(), false);
                            this.reset_mouse_rule_draft(window, cx);
                            this.commit_mouse_remapper_patch(
                                json!({
                                    "enabled": true,
                                    "rules": rules_json,
                                }),
                                optimistic,
                                i18n::t_or_str(
                                    "",
                                    "已保存鼠标按键映射规则",
                                    "Saved mouse mapping rule",
                                ),
                                cx,
                            );
                        })),
                    ),
            )
    }
}
