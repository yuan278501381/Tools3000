// ─────────────────────────────────────────────────────────────────────────────
// settings_view/row_renderer.rs — 10 类通用控件引擎、导航侧栏与 Toast 消隐
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::json;
use tools3000_ipc_client::call_rpc;
use tools3000_settings_model::{
    action_label_en, default_value, evaluate_dependency, evaluate_dependency_hints,
    float_stepper_from_hundredths, float_stepper_to_hundredths, is_modified,
    is_page_visible_in_sidebar_for_mode, is_setting_locked, resolve_domain_value, ControlKind,
    DependencyEval, PageCategory, SettingDef, PAGES,
};

use crate::assets_icons::{lucide_svg, nav_icon_name};
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::GpuiPalette;
use crate::typography::{scale_dim, spx};
use crate::ui_primitives::{
    clear_search_capsule, flat_divider, hotkey_empty_prompt, hotkey_recorder_slot,
    hotkey_recording_prompt, kbd_combo, mono_nav_icon, pill_shadows, t3k_btn_icon, t3k_input,
    t3k_input_bare, TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL,
};

use super::primitives::{
    fmt_bilingual, icon_button, localized_color_swatch_name, resolve_setting_display_string,
    std_button,
};
use super::settings_choice_dropdown::CHOICE_DROPDOWN_THRESHOLD;
use super::state::COLOR_PICKER_SWATCHES;
use super::SettingsAppView;

impl SettingsAppView {
    fn trigger_schema_action(
        &mut self,
        def: &'static SettingDef,
        secondary: bool,
        cx: &mut Context<Self>,
    ) {
        match (def.id, secondary) {
            ("gen-act-config-io", false) => {
                self.invoke_host_action(
                    "config.export",
                    json!({}),
                    i18n::t_or_str("", "配置文件导出流程已就绪", "Configuration export ready"),
                    cx,
                );
            }
            ("gen-act-config-io", true) => {
                self.invoke_host_action_and_refresh(
                    "config.import",
                    json!({}),
                    i18n::t_or_str("", "已从本地配置文件导入设置", "Settings imported from local file"),
                    "general",
                    cx,
                );
            }
            ("gen-act-logs", false) => {
                self.invoke_host_action(
                    "app.exportLogs",
                    json!({}),
                    i18n::t_or_str("", "诊断日志包已导出完成", "Diagnostic log bundle exported"),
                    cx,
                );
            }
            ("gen-act-logs", true) => {
                self.invoke_host_action(
                    "app.openLogDir",
                    json!({}),
                    i18n::t_or_str("", "已打开诊断日志所在目录", "Opened diagnostic logs folder"),
                    cx,
                );
            }
            ("gen-act-reset", _) => {
                if !self.reset_confirm_pending {
                    self.reset_confirm_pending = true;
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "危险操作确认：请再次点击「确认重置」以还原全部出厂默认值",
                            "Confirm destructive action: click 'Confirm Reset' again to restore all factory defaults",
                        ),
                        true,
                    ));
                    cx.notify();
                } else {
                    self.reset_confirm_pending = false;
                    self.invoke_host_action_and_refresh(
                        "config.reset",
                        json!({}),
                        i18n::t_or_str(
                            "",
                            "已重置全部设置为出厂默认值",
                            "All settings reset to factory defaults",
                        ),
                        "general",
                        cx,
                    );
                }
            }
            ("cap-act-try", _) => {
                self.invoke_host_action(
                    "capture.triggerScreenshot",
                    json!({}),
                    i18n::t_or_str(
                        "",
                        "已拉起原生 Direct2D 截图选区",
                        "Launched native Direct2D screenshot overlay",
                    ),
                    cx,
                );
            }
            ("rec-act-start", false) => {
                self.invoke_host_action(
                    "capture.toggleRecording",
                    json!({}),
                    i18n::t_or_str(
                        "",
                        "已启动区域屏幕录制选区",
                        "Started region screen recording selection",
                    ),
                    cx,
                );
            }
            ("rec-act-start", true) => {
                self.invoke_host_action(
                    "capture.toggleQuickFullscreenRecording",
                    json!({}),
                    i18n::t_or_str(
                        "",
                        "已触发全屏极速录屏",
                        "Triggered quick fullscreen recording",
                    ),
                    cx,
                );
            }
            ("wm-act-rescue", false) => {
                self.invoke_host_action(
                    "windowManager.execAction",
                    json!({ "action": "rescue_offscreen" }),
                    i18n::t_or_str(
                        "",
                        "已将屏外失踪窗口救援回主屏幕",
                        "Rescued offscreen windows back to primary monitor",
                    ),
                    cx,
                );
            }
            ("wm-act-rescue", true) => {
                self.invoke_host_action(
                    "windowManager.execAction",
                    json!({ "action": "restore_all_tray" }),
                    i18n::t_or_str(
                        "",
                        "已还原全部收纳至托盘的窗口",
                        "Restored all tray-minimized windows",
                    ),
                    cx,
                );
            }
            _ => {
                if !def.rpc_method.is_empty() {
                    let lbl = i18n::t_or_str(def.label_key, def.fallback_zh, def.fallback_en);
                    self.invoke_host_action(
                        def.rpc_method,
                        json!({}),
                        fmt_bilingual("已执行：{{label}}", "Executed: {{label}}", &[("label", lbl.as_str())]),
                        cx,
                    );
                }
            }
        }
    }

    // ── 通用 10 类设置控件引擎 (0 截断、0 假只读、支持单行恢复默认与依赖横幅收敛) ──
    pub(super) fn render_setting_row_impl(
        &mut self,
        def: &'static SettingDef,
        pal: GpuiPalette,
        is_first: bool,
        is_last: bool,
        is_narrow: bool,
        suppress_child_indent: bool,
        suppress_dep_pill: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let row_title = i18n::t_or(def.label_key, def.fallback_zh, def.fallback_en);
        let row_desc = if def.desc_fallback_zh.is_empty() && def.desc_fallback_en.is_empty() {
            SharedString::default()
        } else {
            i18n::t_or(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en)
        };

        if def.kind == ControlKind::InfoBanner {
            return h_dir()
                .w_full()
                .min_w_0()
                .px(px(16.0))
                .py(px(12.0))
                .when(!is_first, |r| r.border_t_1().border_color(pal.divider))
                .when(is_first, |r| r.rounded_t(px(R_CARD - 1.0)))
                .when(is_last, |r| r.rounded_b(px(R_CARD - 1.0)))
                .gap(px(10.0))
                .items_start()
                .bg(pal.surface_elevated)
                .child(lucide_svg("info", 15.0).text_color(pal.accent_text))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start_dir()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(row_title),
                        )
                        .when(!row_desc.is_empty(), |c| {
                            c.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(row_desc),
                            )
                        }),
                )
                .into_any_element();
        }

        let val = resolve_domain_value(&self.domains, def);
        let modified = is_modified(&self.domains, def);
        let dep_eval = evaluate_dependency(&self.domains, def);
        let policy_locked = is_setting_locked(&self.domains, def);
        let dep_disabled_hint: Option<SharedString> = match evaluate_dependency_hints(&self.domains, def) {
            Some((h_zh, h_en)) if !h_zh.is_empty() || !h_en.is_empty() => {
                Some(i18n::t_or("", h_zh, h_en))
            }
            _ => match dep_eval {
                DependencyEval::Disabled(_) => {
                    Some(i18n::t_or("", "前置条件未开启", "Prerequisite disabled"))
                }
                _ => None,
            },
        };
        let is_row_disabled = policy_locked || dep_disabled_hint.is_some();
        let is_child_row = !suppress_child_indent && def.depends_on.is_some();
        let is_inline_hk = def.kind == ControlKind::TextInput
            && matches!(
                def.id,
                "cap-sc-pin"
                    | "cap-sc-ocr"
                    | "cap-sc-translate"
                    | "cap-sc-qrcode"
                    | "cap-sc-scroll"
                    | "srch-preview-sc"
                    | "dlg-hk-jump"
                    | "dlg-hk-inline"
                    | "rem-shortcut"
            );
        // 按当前活跃语种的实际译文长度智能裁决分段器 vs 单选卡片，彻底防止德/俄/法/阿长词挤爆单行分段条
        let choice_labels: Vec<SharedString> = if def.kind == ControlKind::Choice {
            def.choices
                .iter()
                .map(|o| i18n::t_or(o.label_key, o.fallback_zh, o.fallback_en))
                .collect()
        } else {
            Vec::new()
        };
        let max_choice_visual_units = choice_labels
            .iter()
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_ascii() { 1usize } else { 2usize })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0);
        let total_choice_visual_units: usize = choice_labels
            .iter()
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_ascii() { 1usize } else { 2usize })
                    .sum::<usize>()
            })
            .sum();
        // 统一单选控件美学：
        // - 2~4 项短/中选项：居右精致分段器；
        // - 5~6 项：紧凑中性微晶胶囊芯片组；
        // - >= 7 项：紧凑单行下拉触发按钮（对齐右栏）+ 点击就地展开滚轴列表，彻底消灭芯片墙。
        let choice_use_dropdown =
            def.kind == ControlKind::Choice && def.choices.len() >= CHOICE_DROPDOWN_THRESHOLD;
        let choice_dropdown_open = choice_use_dropdown
            && !is_row_disabled
            && self.open_choice_dropdown_id() == Some(def.id);
        let choice_use_inline_segmented = def.kind == ControlKind::Choice
            && def.choices.len() <= 4
            && max_choice_visual_units <= 20
            && total_choice_visual_units <= 54;
        let stacked_control = is_narrow
            || (def.kind == ControlKind::Choice
                && !choice_use_inline_segmented
                && !choice_use_dropdown)
            || matches!(def.kind, ControlKind::PathPicker | ControlKind::ColorPicker)
            || (def.kind == ControlKind::TextInput && !is_inline_hk);

        let control_el = match def.kind {
            ControlKind::Toggle => {
                let cur = val.as_bool().unwrap_or(false);
                Switch::new(SharedString::from(format!("sw-{}", def.id)))
                    .checked(cur)
                    .on_change(cx.listener(move |this, checked, _, cx| {
                        this.commit_setting(def, json!(*checked), cx);
                    }))
                    .into_any_element()
            }
            ControlKind::IntStepper => {
                let cur = val
                    .as_i64()
                    .or_else(|| val.as_f64().map(|f| f.round() as i64))
                    .unwrap_or(def.min_val as i64);
                let step = (def.step_val as i64).max(1);
                let min_v = def.min_val as i64;
                let max_v = def.max_val as i64;
                let unit = def.unit;
                let val_text = if unit.is_empty() {
                    cur.to_string()
                } else {
                    format!("{cur} {unit}")
                };
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        std_button(SharedString::from(format!("dec-{}", def.id)), "-", BTN_H_COMPACT)
                            .outline()
                            .w(spx(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = (cur - step).clamp(min_v, max_v);
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(52.0))
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .whitespace_nowrap()
                            .text_color(pal.text_primary)
                            .child(ltr_isolate(&val_text)),
                    )
                    .child(
                        std_button(SharedString::from(format!("inc-{}", def.id)), "+", BTN_H_COMPACT)
                            .outline()
                            .w(spx(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = (cur + step).clamp(min_v, max_v);
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::FloatStepper => {
                let raw_f = val
                    .as_f64()
                    .or_else(|| default_value(def).as_f64())
                    .unwrap_or_else(|| float_stepper_from_hundredths(def.min_val));
                let cur_h = float_stepper_to_hundredths(raw_f).clamp(def.min_val, def.max_val);
                let step_h = def.step_val.max(1);
                let display_f = float_stepper_from_hundredths(cur_h);
                let unit = def.unit;
                let formatted = if unit == "x" {
                    format!("{display_f:.2}x")
                } else if unit == "%" {
                    format!("{:.0}%", display_f * 100.0)
                } else if unit.is_empty() {
                    format!("{display_f:.2}")
                } else {
                    format!("{display_f:.2} {unit}")
                };
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        std_button(SharedString::from(format!("fdec-{}", def.id)), "-", BTN_H_COMPACT)
                            .outline()
                            .w(spx(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_h = (cur_h - step_h).clamp(def.min_val, def.max_val);
                                let next_f = float_stepper_from_hundredths(next_h);
                                this.commit_setting(def, json!(next_f), cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(60.0))
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .whitespace_nowrap()
                            .text_color(pal.text_primary)
                            .child(ltr_isolate(&formatted)),
                    )
                    .child(
                        std_button(SharedString::from(format!("finc-{}", def.id)), "+", BTN_H_COMPACT)
                            .outline()
                            .w(spx(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_h = (cur_h + step_h).clamp(def.min_val, def.max_val);
                                let next_f = float_stepper_from_hundredths(next_h);
                                this.commit_setting(def, json!(next_f), cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::Choice => self.render_choice_control(
                def, &val, &choice_labels, choice_use_dropdown, choice_dropdown_open,
                choice_use_inline_segmented, is_narrow, pal, cx,
            ),
            ControlKind::TextInput => {
                let cur_str = resolve_setting_display_string(&val);
                if is_inline_hk {
                    // 全站统一世界级实体录键槽体验：一键录制 + 一键清空
                    let allow_single = def.id.starts_with("cap-sc-");
                    let target_key = format!("setting:{}", def.id);
                    let is_rec_inline =
                        self.hotkey_ui.inline_hotkey_target.as_deref() == Some(target_key.as_str());
                    let cur_preview = cur_str.trim().to_string();
                    let tk = target_key.clone();
                    let inline_slot_tip = if allow_single {
                        i18n::t_or_str("", "点击后按键盘键、鼠标中键或侧键录制 (Esc 取消)", "Click and press key, middle click, or mouse X1/X2 (Esc to cancel)")
                    } else {
                        i18n::t_or_str("", "点击键帽槽直接按下快捷键录制 (Esc 取消)", "Click slot and press keys to record shortcut (Esc to cancel)")
                    };
                    h_dir()
                        .gap(px(6.0))
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            div()
                                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    hotkey_recorder_slot(
                                        SharedString::from(format!("irec-{}", def.id)),
                                        is_rec_inline,
                                        false,
                                        pal,
                                    )
                                    .tooltip(move |w, cx| Tooltip::new(inline_slot_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if is_rec_inline {
                                            this.cancel_hotkey_recording(cx);
                                        } else {
                                            this.begin_inline_hotkey_recording(
                                                tk.clone(),
                                                allow_single,
                                                window,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(if is_rec_inline {
                                        hotkey_recording_prompt(
                                            i18n::t_or("", "请按键... (Esc)", "Press keys... (Esc)"),
                                            pal,
                                        )
                                        .into_any_element()
                                    } else if cur_preview.is_empty() {
                                        hotkey_empty_prompt(
                                            i18n::t_or("", "未绑定 · 点击录制", "Unbound · Click to record"),
                                            pal,
                                        )
                                        .into_any_element()
                                    } else {
                                        kbd_combo(&cur_preview, pal).into_any_element()
                                    }),
                                ),
                        )
                        .when(!cur_preview.is_empty() && !is_rec_inline, |row| {
                            row.child(
                                icon_button(
                                    SharedString::from(format!("iclr-{}", def.id)),
                                    "x",
                                    i18n::t_or("", "清空此快捷键绑定", "Clear this shortcut"),
                                    BTN_H_COMPACT,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.commit_setting(def, json!(""), cx);
                                })),
                            )
                        })
                        .into_any_element()
                } else if Self::is_capture_filename_template_setting(def.id) {
                    self.render_capture_filename_template_editor(def, &cur_str, pal, window, cx)
                        .into_any_element()
                } else {
                    let inp_entity = self.ensure_setting_input(def, &cur_str, window, cx);
                    let lower_fp = def.field_path.to_ascii_lowercase();
                    let is_secret = lower_fp.contains("apikey")
                        || lower_fp.contains("secret")
                        || lower_fp.contains("password");
                    let inp_for_save = inp_entity.clone();
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.0))
                        .items_center()
                        .child(
                            div().flex_1().min_w_0().child(
                                t3k_input(&inp_entity, BTN_H_STANDARD)
                                    .cleanable(true)
                                    .when(is_secret, |i| i.mask_toggle()),
                            ),
                        )
                        .child(
                            std_button(
                                SharedString::from(format!("save-txt-{}", def.id)),
                                i18n::t_or("common.save", "保存", "Save"),
                                BTN_H_STANDARD,
                            )
                            .outline()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = inp_for_save.read(cx).value().to_string();
                                this.commit_setting(def, json!(next), cx);
                            })),
                        )
                        .into_any_element()
                }
            }
            ControlKind::PathPicker => {
                let cur_str = resolve_setting_display_string(&val);
                let inp_entity = self.ensure_setting_input(def, &cur_str, window, cx);
                let inp_for_save = inp_entity.clone();
                let cur_for_open = cur_str.clone();
                let domain_for_open = def.domain;
                let browse_rpc = match def.domain {
                    "capture" | "recording" => "capture.browseDirectory",
                    "search" => "search.browseExcludeDirectory",
                    "window_manager" => "windowManager.browseFolder",
                    _ => "backup.browseDirectory",
                };
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(t3k_input(&inp_entity, BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("browse-{}", def.id)),
                            i18n::t_or("common.browse", "浏览...", "Browse..."),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("folder-open"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !is_ipc_connected() {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "独立预览模式无法弹出系统文件夹选择框",
                                        "System folder picker is unavailable in standalone preview mode",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let q = this.pending_action_results.clone();
                            let dirty = this.async_dirty.clone();
                            let tag = format!("_path_pick:{}", def.id);
                            call_rpc("settings", browse_rpc, json!({}), move |val| {
                                if let Ok(mut g) = q.lock() {
                                    g.push((tag, val));
                                }
                                dirty.store(true, Ordering::Release);
                            });
                        })),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("save-path-{}", def.id)),
                            i18n::t_or("common.apply", "应用", "Apply"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next = inp_for_save.read(cx).value().trim().to_string();
                            this.commit_setting(def, json!(next), cx);
                        })),
                    )
                    .when(!def.secondary_action.is_empty(), |row| {
                        let sec_lbl = i18n::t_or(
                            "",
                            def.secondary_action,
                            action_label_en(def.secondary_action),
                        );
                        row.child(
                            std_button(
                                SharedString::from(format!("open-path-{}", def.id)),
                                sec_lbl,
                                BTN_H_STANDARD,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match domain_for_open {
                                    "recording" => this.invoke_host_action(
                                        "capture.openSaveDirectory",
                                        json!({ "path": cur_for_open, "kind": "recording" }),
                                        i18n::t_or_str(
                                            "",
                                            "已在文件管理器中打开录屏目录",
                                            "Opened recordings folder in File Explorer",
                                        ),
                                        cx,
                                    ),
                                    "capture" => this.invoke_host_action(
                                        "capture.openSaveDirectory",
                                        json!({ "path": cur_for_open, "kind": "capture" }),
                                        i18n::t_or_str(
                                            "",
                                            "已在文件管理器中打开截图目录",
                                            "Opened screenshots folder in File Explorer",
                                        ),
                                        cx,
                                    ),
                                    _ => this.invoke_host_action(
                                        "system.openFolder",
                                        json!({ "path": cur_for_open }),
                                        i18n::t_or_str(
                                            "",
                                            "已在文件管理器中打开目录",
                                            "Opened folder in File Explorer",
                                        ),
                                        cx,
                                    ),
                                }
                            })),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::ColorPicker => {
                let cur_col = val.as_str().unwrap_or("auto").to_string();
                let hex_inp = self.ensure_setting_input(def, &cur_col, window, cx);
                let hex_inp_apply = hex_inp.clone();
                let is_contrast_auto = def.id == "kc-mod-txt-col";
                let active_label = if is_contrast_auto && cur_col.eq_ignore_ascii_case("auto") {
                    i18n::t_or("", "智能高对比 (黑/白)", "Auto High-Contrast (B/W)")
                } else {
                    COLOR_PICKER_SWATCHES
                        .iter()
                        .find(|(hv, _, _)| cur_col.eq_ignore_ascii_case(hv))
                        .map(|(hv, zh, _)| localized_color_swatch_name(hv, zh))
                        .unwrap_or_else(|| i18n::t_or("", "自定义 HEX", "Custom HEX"))
                };
                h_dir()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .children(COLOR_PICKER_SWATCHES.iter().map(|(hex_val, name_zh, preview_hex)| {
                        let active = cur_col.eq_ignore_ascii_case(hex_val);
                        let is_auto = *hex_val == "auto";
                        let swatch_hex = if is_auto { pal.accent_hex } else { *preview_hex };
                        let next_val = *hex_val;
                        let tip_lbl = if is_auto && is_contrast_auto {
                            i18n::t_or(
                                "",
                                "自动高对比（依据底色亮度智能切换纯黑或纯白）",
                                "Auto high-contrast (automatically picks black or white for background luminance)",
                            )
                        } else {
                            localized_color_swatch_name(hex_val, name_zh)
                        };
                        let swatch_dot = if is_auto && is_contrast_auto {
                            h_flex()
                                .size(px(18.0))
                                .rounded(px(99.0))
                                .overflow_hidden()
                                .border_1()
                                .border_color(pal.border_strong)
                                .child(div().w(px(9.0)).h_full().bg(gpui_kit::rgb(0x111827)))
                                .child(div().w(px(9.0)).h_full().bg(gpui_kit::rgb(0xF8FAFC)))
                                .into_any_element()
                        } else {
                            div()
                                .size(px(18.0))
                                .rounded(px(99.0))
                                .bg(crate::theme_bridge::calibrated_rgb(swatch_hex))
                                .border_1()
                                .border_color(pal.border_subtle)
                                .into_any_element()
                        };
                        div()
                            .id(SharedString::from(format!("col-{}-{}", def.id, hex_val)))
                            .size(px(26.0))
                            .rounded(px(99.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(active, |el| el.border_2().border_color(pal.accent))
                            .when(!active, |el| {
                                el.border_1()
                                    .border_color(gpui_kit::transparent_black())
                                    .hover(move |s| s.border_color(pal.border_strong))
                            })
                            .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.commit_setting(def, json!(next_val), cx);
                            }))
                            .child(swatch_dot)
                    }))
                    .child(
                        h_dir()
                            .gap(px(4.0))
                            .items_center()
                            .child(div().w(px(108.0)).child(t3k_input(&hex_inp, BTN_H_COMPACT)))
                            .child(
                                std_button(
                                    SharedString::from(format!("col-apply-{}", def.id)),
                                    i18n::t_or("common.apply", "应用", "Apply"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = hex_inp_apply.read(cx).value().trim().to_string();
                                    if !next.is_empty() {
                                        this.commit_setting(def, json!(next), cx);
                                    }
                                })),
                            ),
                    )
                    .child(
                        div()
                            .px(px(2.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(active_label),
                    )
                    .into_any_element()
            }
            ControlKind::HotkeyRow => self.render_hotkey_row_control(def, &val, pal, cx),
            ControlKind::ActionRow => {
                let primary_label = if def.id == "gen-act-reset" && self.reset_confirm_pending {
                    i18n::t_or("", "确认重置全部设置", "Confirm Reset All Settings")
                } else if !def.hotkey_or_action.is_empty() {
                    i18n::t_or(
                        "",
                        def.hotkey_or_action,
                        action_label_en(def.hotkey_or_action),
                    )
                } else {
                    i18n::t_or("", "执行", "Run")
                };
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .flex_shrink_0()
                    .child(
                        std_button(
                            SharedString::from(format!("act1-{}", def.id)),
                            primary_label,
                            BTN_H_STANDARD,
                        )
                        .when(def.danger_action, |b| b.danger())
                        .when(!def.danger_action, |b| b.outline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_schema_action(def, false, cx);
                        })),
                    )
                    .when(!def.secondary_action.is_empty(), |row| {
                        let sec_lbl = i18n::t_or(
                            "",
                            def.secondary_action,
                            action_label_en(def.secondary_action),
                        );
                        row.child(
                            std_button(
                                SharedString::from(format!("act2-{}", def.id)),
                                sec_lbl,
                                BTN_H_STANDARD,
                            )
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_schema_action(def, true, cx);
                            })),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::InfoBanner => div().into_any_element(),
        };

        let label_block = v_flex()
            .flex_1()
            .min_w_0()
            .items_start_dir()
            .gap(px(2.5))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(row_title),
                    )
                    .when(modified && !policy_locked, |r| {
                        r.child(
                            div()
                                .px(px(7.5))
                                .py(px(1.5))
                                .flex_shrink_0()
                                .rounded(px(999.0))
                                .bg(pal.accent_soft)
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                // compat-nowrap-safe: 行内「已修改」短状态胶囊置于 flex_wrap 标题行内
                                .whitespace_nowrap()
                                .text_color(pal.accent_text)
                                .child(i18n::t_or("common.modified", "已修改", "Modified")),
                        )
                        .child(
                            icon_button(
                                SharedString::from(format!("rst-{}", def.id)),
                                "rotate-ccw",
                                i18n::t_or("common.resetDefault", "恢复默认设置", "Reset to default"),
                                24.0,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let dft = default_value(def);
                                if let Some(inp) = this.inputs.text_inputs.get(def.id).cloned() {
                                    let s = dft.as_str().unwrap_or("").to_string();
                                    this.inputs.text_input_last_backend
                                        .insert(def.id.to_string(), s.clone());
                                    inp.update(cx, |st, cx| st.set_value(s, window, cx));
                                }
                                this.commit_setting(def, dft, cx);
                            })),
                        )
                    })
                    .when(policy_locked, |r| {
                        r.child(
                            h_dir()
                                .px(px(8.0))
                                .py(px(1.5))
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .items_center()
                                .rounded(px(999.0))
                                .bg(pal.control_track)
                                .border_1()
                                .border_color(pal.warning)
                                .child(lucide_svg("lock", 11.5).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .text_color(pal.warning)
                                        .child(i18n::t_or(
                                            "",
                                            "企业策略强制锁定",
                                            "Locked by Enterprise Policy",
                                        )),
                                ),
                        )
                    })
                    .when(!policy_locked && !suppress_dep_pill, |r| {
                        r.when_some(dep_disabled_hint.clone(), |r2, hint| {
                            r2.child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .max_w_full()
                                    .child(lucide_svg("info", 11.5).flex_shrink_0().text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(hint),
                                    ),
                            )
                        })
                    }),
            )
            .when(!row_desc.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .line_height(crate::typography::spx(18.0))
                        .text_color(pal.text_muted)
                        .child(row_desc),
                )
            });

        // 2~4 项分段选择器在堆叠布局下必须贴合内容宽，严禁被 v_flex 默认 stretch 拉成右侧空心死灰槽
        let is_compact_segmented_choice =
            def.kind == ControlKind::Choice && def.choices.len() <= 4;

        // 当企业策略锁定或前置父开关关闭时，包裹交互屏蔽盾并柔和降透明（保留悬停因果 Tooltip）
        let shield_tip = dep_disabled_hint.clone();
        let wrapped_control = if is_row_disabled {
            let inner = div()
                .relative()
                .when(stacked_control && !is_compact_segmented_choice, |d| d.w_full())
                .when(stacked_control && is_compact_segmented_choice, |d| d.max_w_full().min_w_0())
                .when(!stacked_control, |d| d.flex_shrink_0())
                .opacity(0.42)
                .child(control_el)
                .child(
                    div()
                        .id(SharedString::from(format!("dis-shield-{}", def.id)))
                        .absolute()
                        .inset_0()
                        .occlude()
                        .when_some(shield_tip, |s, tip| {
                            s.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        })
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                );
            if stacked_control && is_compact_segmented_choice {
                h_dir().w_full().min_w_0().items_center().child(inner).into_any_element()
            } else {
                inner.into_any_element()
            }
        } else if stacked_control && is_compact_segmented_choice {
            h_dir().w_full().min_w_0().items_center().child(control_el).into_any_element()
        } else if stacked_control {
            div().w_full().min_w_0().child(control_el).into_any_element()
        } else {
            div().flex_shrink_0().child(control_el).into_any_element()
        };

        let start_pad = if is_child_row { 26.0 } else { 16.0 };
        let row_group = SharedString::from(format!("setting-row-{}", def.id));
        let hover_highlight = matches!(def.kind, ControlKind::HotkeyRow) && !is_row_disabled;

        let mut shell = v_flex()
            .group(row_group)
            .w_full()
            .min_w_0()
            .relative()
            .when(!rtl, |row| row.pl(px(start_pad)).pr(px(16.0)))
            .when(rtl, |row| row.pr(px(start_pad)).pl(px(16.0)))
            .py(px(12.0))
            .when(!is_first, |row| row.border_t_1().border_color(pal.divider))
            .when(is_row_disabled, |row| row.bg(pal.wash))
            .when(hover_highlight, |row| row.hover(move |s| s.bg(pal.wash)))
            .when(is_child_row, |row| {
                row.child(
                    div()
                        .absolute()
                        .when(!rtl, |d| d.left(px(14.0)))
                        .when(rtl, |d| d.right(px(14.0)))
                        .top(px(8.0))
                        .bottom(px(8.0))
                        .w(px(2.0))
                        .rounded(px(2.0))
                        .bg(pal.border_subtle),
                )
            });

        shell = if stacked_control {
            shell.gap(px(11.0)).child(label_block).child(wrapped_control)
        } else {
            shell.child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(label_block)
                    .child(wrapped_control),
            )
        };
        if def.id == "cap-keep-editable-layers" {
            shell = shell
                .gap(px(10.0))
                .child(self.render_capture_editable_layers_cache_strip(pal, cx));
        }
        shell.into_any_element()
    }

    // ── Linear × macOS × Arke 静谧精致导航侧栏（232px 展开态 / 52px 紧凑图标导轨，全面支持 RTL 镜像） ──
    pub(super) fn render_sidebar(
        &self,
        pal: GpuiPalette,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let visible_pages: Vec<_> = PAGES
            .iter()
            .filter(|p| is_page_visible_in_sidebar_for_mode(p, &self.active_plugins, self.view_mode))
            .collect();
        let groups: [(PageCategory, SharedString); 3] = [
            (PageCategory::System, i18n::t_or("", "系统", "System")),
            (PageCategory::CoreTools, i18n::t_or("", "效率工具", "Core Tools")),
            (PageCategory::Insights, i18n::t_or("", "洞察与关于", "Insights & About")),
        ];
        let fb_unread = self.feedback_history_unread_count();
        let feedback_tip = if fb_unread > 0 {
            fmt_bilingual(
                "问题反馈与诊断打包（{{count}} 条新回复或进展）",
                "Feedback & Diagnostic Logs ({{count}} unread updates)",
                &[("count", &fb_unread.to_string())],
            )
        } else {
            i18n::t_or_str("", "问题反馈与诊断打包", "Feedback & Diagnostic Logs")
        };
        let onboarding_tip = i18n::t_or_str("", "打开使用引导", "Open Getting Started Guide");

        if collapsed {
            let fb_tip = feedback_tip.clone();
            let ob_tip = onboarding_tip.clone();
            return v_flex()
                .w(px(52.0))
                .h_full()
                .flex_shrink_0()
                .bg(pal.sidebar_bg)
                .border_end_1()
                .border_color(pal.border_hairline)
                .pt(px(6.0))
                .pb(px(6.0))
                .px(px(6.0))
                .gap(px(6.0))
                .items_center()
                .child(
                    v_flex().flex_1().min_h_0().w_full().child(
                        v_flex().w_full().flex_shrink_0().items_center().gap(px(2.0)).children(visible_pages.into_iter().map(|page| {
                            let pid = page.id.to_string();
                            let active = self.active_page == page.id && self.search_query.trim().is_empty();
                            let tip_text = i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
                            div().id(SharedString::from(format!("rail-{}", page.id))).relative().size(px(32.0)).flex_shrink_0()
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .when(active, |el| {
                                    el.bg(pal.nav_active_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .shadow(pill_shadows(pal.dark))
                                })
                                .when(!active, |el| {
                                    el.bg(gpui_kit::transparent_black())
                                        .hover(move |s| s.bg(pal.wash))
                                })
                                .tooltip(move |w, cx| Tooltip::new(tip_text.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(&pid, None, cx);
                                }))
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .when(!rtl, |d| d.left(px(0.0)))
                                            .when(rtl, |d| d.right(px(0.0)))
                                            .top(px(9.0))
                                            .w(px(2.5))
                                            .h(px(14.0))
                                            .rounded(px(2.0))
                                            .bg(pal.accent),
                                    )
                                })
                                        .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 14.5))
                                })),
                        )
                        .overflow_y_scrollbar(),
                )
                .child(flat_divider(pal))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(3.0))
                        .items_center()
                        .child(
                            div()
                                .id("rail-feedback")
                                .relative()
                                .size(px(28.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash))
                                .tooltip(move |w, cx| Tooltip::new(fb_tip.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_feedback_modal(cx);
                                }))
                                .child(lucide_svg("message-square-plus", 14.0).text_color(pal.text_secondary))
                                .when(fb_unread > 0, |btn| {
                                    btn.child(
                                        div()
                                            .absolute()
                                            .top(px(3.0))
                                            .when(!rtl, |d| d.right(px(3.0)))
                                            .when(rtl, |d| d.left(px(3.0)))
                                            .size(px(7.5))
                                            .rounded(px(99.0))
                                            .bg(pal.danger)
                                            .border_1()
                                            .border_color(pal.sidebar_bg),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("rail-onboarding")
                                .size(px(28.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash))
                                .tooltip(move |w, cx| Tooltip::new(ob_tip.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_onboarding_modal(cx);
                                }))
                                .child(lucide_svg("compass", 14.0).text_color(pal.text_secondary)),
                        ),
                )
                .into_any_element();
        }

        let clear_search_tip = i18n::t_or_str("common.clear", "清空搜索", "Clear search");

        // 展开态 248px 静谧精密侧栏（RTL 自动镜像至右侧 + 逻辑末端 1px 细分隔线，随全局 UI 缩放同步）
        v_flex()
            .w(spx(248.0))
            .h_full()
            .flex_shrink_0()
            .bg(pal.sidebar_bg)
            .border_end_1()
            .border_color(pal.border_hairline)
            .pt(spx(8.0))
            .gap(spx(10.0))
            // 1. 对标 WebView2 侧栏顶部清透搜索框（内置 Ctrl+K 柔和提示徽章）
            .child(
                div().w_full().px(spx(12.0)).child(
                    h_dir()
                        .h(spx(34.0))
                        .w_full()
                        .items_center()
                        .gap(spx(6.5))
                        .px(spx(10.0))
                        .rounded(spx(8.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .child(lucide_svg("search", scale_dim(13.5)).text_color(pal.text_muted))
                        .child(
                            div().flex_1().min_w_0().h_full().child(
                                t3k_input_bare(&self.search_input),
                            ),
                        )
                        .when(!self.search_query.trim().is_empty(), |row| {
                            let tip = clear_search_tip.clone();
                            row.child(
                                clear_search_capsule("settings-clear-search", None, pal)
                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search_query.clear();
                                        this.sticky.clear();
                                        this.search_input.update(cx, |st, cx| {
                                            st.set_value(String::new(), window, cx);
                                            st.focus(window, cx);
                                        });
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(self.search_query.trim().is_empty(), |row| {
                            row.child(
                                div()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    // compat-nowrap-safe: 固定短快捷键提示微章 Ctrl+K，搜索输入区设 flex_1().min_w_0()
                                    .whitespace_nowrap()
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate("Ctrl+K")),
                            )
                        }),
                ),
            )
            // 2. 24 页世界级黄金排版导航列表（保持 3 大原生分组，12px 呼吸外留白 + 35px 舒展行高 + 胶囊内嵌微指示条）
            .child(
                v_flex().flex_1().min_h_0().child(
                    v_flex().w_full().flex_shrink_0().px(spx(12.0)).pb(spx(12.0)).children(groups.into_iter().enumerate().map(|(g_idx, (grp, title))| {
                        let items: Vec<_> = visible_pages.iter().copied().filter(|p| p.category == grp).collect();
                        v_flex().flex_shrink_0().gap(spx(2.5))
                            .when(g_idx > 0, |c| {
                                c.mt(spx(16.0))
                                    .child(
                                        div()
                                            .mx(spx(10.0))
                                            .mb(spx(8.0))
                                            .h(px(1.0))
                                            .bg(pal.divider),
                                    )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .px(spx(12.0))
                                    .pb(spx(5.0))
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(title),
                            )
                            .children(items.into_iter().map(|page| {
                                let pid = page.id.to_string();
                                let active = self.active_page == page.id && self.search_query.trim().is_empty();
                                let page_title =
                                    i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
                                let tip_title = page_title.clone();
                                h_dir()
                                    .id(SharedString::from(format!("nav-{}", page.id)))
                                    .relative()
                                    .h(spx(35.0))
                                    .flex_shrink_0()
                                    .px(spx(12.0))
                                    .rounded(spx(9.0))
                                    .items_center()
                                    .gap(spx(10.5))
                                    .cursor_pointer()
                                    .when(active, |el| {
                                        el.bg(pal.nav_active_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .shadow(pill_shadows(pal.dark))
                                    })
                                    .when(!active, |el| {
                                        el.bg(gpui_kit::transparent_black())
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_title.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(&pid, None, cx);
                                    }))
                                    .when(active, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .when(!rtl, |d| d.left(spx(3.5)))
                                                .when(rtl, |d| d.right(spx(3.5)))
                                                .top(spx(9.5))
                                                .w(px(2.5))
                                                .h(spx(16.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 15.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(page_title),
                                    )
                            }))
                            })),
                    )
                    .overflow_y_scrollbar(),
            )
            // 3. 贴合侧栏底部的单行极简透明工具条
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .h(spx(40.0))
                            .px(spx(12.0))
                            .gap(spx(6.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("open-feedback-modal")
                                    .flex_1()
                                    .min_w_0()
                                    .h(spx(28.0))
                                    .px(spx(6.0))
                                    .rounded(spx(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(spx(4.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(feedback_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_feedback_modal(cx);
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("message-square-plus", scale_dim(13.0))
                                                    .text_color(if fb_unread > 0 {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    }),
                                            )
                                            .when(fb_unread > 0, |wrap| {
                                                wrap.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-2.5))
                                                        .when(!rtl, |d| d.right(px(-3.0)))
                                                        .when(rtl, |d| d.left(px(-3.0)))
                                                        .size(px(7.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.danger)
                                                        .border_1()
                                                        .border_color(pal.sidebar_bg),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(i18n::t_or("nav.feedback", "反馈", "Feedback")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .id("open-onboarding-modal")
                                    .flex_1()
                                    .min_w_0()
                                    .h(spx(28.0))
                                    .px(spx(6.0))
                                    .rounded(spx(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(spx(4.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(onboarding_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_onboarding_modal(cx);
                                    }))
                                    .child(lucide_svg("compass", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(i18n::t_or("", "引导", "Guide")),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }


    /// 自动监控 Toast 变更并派发一次性消隐定时器（普通 3.2s、错误 5.5s），根绝过时通知常驻右下角
    pub(super) fn sync_toast_auto_dismiss(&mut self, cx: &mut Context<Self>) {
        if self.toast_text != self.toast_last_key {
            self.toast_last_key = self.toast_text.clone();
            if let Some((_, is_err)) = &self.toast_text {
                self.toast_seq = self.toast_seq.wrapping_add(1);
                let seq = self.toast_seq;
                let dur = Duration::from_millis(if *is_err { 5500 } else { 3200 });
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(dur).await;
                    let _ = weak.update(cx, |this, cx| {
                        if this.toast_seq == seq {
                            this.toast_text = None;
                            this.toast_last_key = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }
}
