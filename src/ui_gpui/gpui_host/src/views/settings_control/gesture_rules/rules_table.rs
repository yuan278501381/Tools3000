// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_rules/rules_table.rs — 列对齐手势规则表卡片
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    #[allow(unused_variables)]
    pub(super) fn render_gesture_rules_table_card(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        ctx: &GestureRulesCtx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let GestureRulesCtx {
            gst_search_inp,
            gst_code_inp,
            gst_scope_proc_inp,
            gst_scope_cls_inp,
            gst_scope_title_inp,
            gst_scope_name_inp,
            selected_target,
            selected_rule_pair,
            target_title,
            target_subtitle,
            target_icon,
            is_disabled_target,
            active_profile,
            active_profile_name,
            active_trigger_states,
            mappings,
            total_mappings,
            total_enabled_triggers,
            enabled_edge_triggers,
            edge_triggers_open,
            global_mappings,
            inherit_filter,
            inherit_summary,
            filtered_mappings,
            inherited_filtered,
            running_procs,
            rules_all,
            disabled_rules,
            custom_app_rules,
            has_browser_profile,
            global_cnt,
            browser_cnt,
            desktop_cnt,
            taskbar_cnt,
            cat_specs,
            rocker_globally_enabled,
            has_any_enabled_rocker,
        } = ctx.clone();
        let prof_batch = active_profile_name.clone();
                let viewport_w_f32: f32 = window.viewport_size().width.into();
                let sidebar_collapsed = self
                    .sidebar_user_collapsed
                    .unwrap_or(viewport_w_f32 < 900.0);
                let table_mode = resolve_gesture_table_layout_mode(
                    viewport_w_f32,
                    sidebar_collapsed,
                    is_narrow,
                    crate::typography::current_ui_scale_factor(),
                );
                let use_wide_5col = table_mode == GestureTableLayoutMode::WideFiveCol;
                let use_medium_2row = table_mode == GestureTableLayoutMode::MediumStackedContent;
                let use_narrow_card = table_mode == GestureTableLayoutMode::NarrowCard;
                let col_track_w = crate::typography::spx(if use_wide_5col { 138.0 } else { 130.0 });
                let col_exec_w = crate::typography::spx(150.0);
                let col_sw_w = crate::typography::spx(48.0);
                let col_ops_w = crate::typography::spx(94.0);
                let col_right_combined_w = crate::typography::spx(142.0);

                let app_inherit_toolbar_el =
                    self.render_app_inheritance_toolbar(&active_profile_name, inherit_summary, pal, cx);
                let inherited_section_el = self.render_inherited_global_rules_section(
                    &active_profile_name,
                    &mappings,
                    &active_trigger_states,
                    &inherited_filtered,
                    &inherit_filter,
                    pal,
                    cx,
                );
                let has_inherited_rows = inherited_section_el.is_some();

                let gst_facet_ui = self.build_gesture_category_facet_bar(&mappings, &cat_specs, pal, cx);

                elevated_card(pal)
                    .min_w_0()
                    .overflow_hidden()
                    .p(px(15.0))
                    .gap(px(10.0))
                    // 应用专属规则的分层继承概览与来源筛选栏
                    .children(app_inherit_toolbar_el)
                    // 工具栏：搜索框 + 极简「筛选」Portal 下拉（9 分类自动裁剪 0 值）+ 导入/导出 + 录制按钮
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(160.0))
                                    .child(t3k_input(&gst_search_inp, BTN_H_COMPACT).cleanable(true)),
                            )
                            .when_some(gst_facet_ui.trigger, |bar, el| bar.child(el))
                            .child(
                                std_button(
                                    "gst-tbl-import",
                                    i18n::t_or_str("", "导入", "Import"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("download"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_gesture_import_profile(cx);
                                })),
                            )
                            .child({
                                let prof_exp = active_profile_name.clone();
                                std_button(
                                    "gst-tbl-export",
                                    i18n::t_or_str("", "导出", "Export"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("upload"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.trigger_gesture_export_profile(prof_exp.clone(), cx);
                                }))
                            })
                            .when(selected_rule_pair.is_some(), |r| {
                                r.child(
                                    std_button("gst-toggle-editor-app", i18n::tr_zh_str("录制新手势"), BTN_H_COMPACT)
                                        .primary()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_new_gesture_editor(window, cx);
                                        })),
                                )
                            }),
                    )
                    // 按需浮现当前激活的触发方式可关闭筛选 Chip（常态 0 行噪音）
                    .when_some(gst_facet_ui.signal_strip, |card, el| card.child(el))
                    // 仅在「摇杆」分类视图下展开：经典鼠标摇杆方案一键套用卡片区（其他分类零噪点）
                    .when(self.gesture_filter_cat == "rocker", |card| {
                        let prof_dis = active_profile_name.clone();
                        let maps_dis = mappings.clone();
                        let trigs_dis = active_trigger_states.clone();
                        let prof_for_presets = active_profile_name.clone();
                        let maps_for_presets = mappings.clone();
                        let trigs_for_presets = active_trigger_states.clone();
                        let cols = if is_narrow { 1usize } else { 2usize };

                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(10.0))
                                // 标题行：左图标 + 标题 + 简明说明；右柔和「停用全部摇杆」按钮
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
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(px(9.0))
                                                .child(
                                                    div()
                                                        .size(px(30.0))
                                                        .flex_shrink_0()
                                                        .rounded(px(8.0))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            lucide_svg("mouse-pointer-click", 15.0)
                                                                .text_color(pal.accent_text),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(1.5))
                                                        .child(
                                                            div()
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or(
                                                                    "gesture.rocker.presetsPanelTitle",
                                                                    "经典鼠标摇杆方案 · 一键套用至当前配置",
                                                                    "Classic Rocker Presets · One-Click Apply",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_start_dir()
                                                                .whitespace_normal()
                                                                .line_height(crate::typography::spx(17.0))
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::t_or(
                                                                    "gesture.rocker.presetsPanelSubtitle",
                                                                    "支持按住不松连续轻点；不同应用或浏览器可分别套用独立方案，不影响其他手势",
                                                                    "Supports repeated clicks while held; apply distinct presets per app without altering other gestures",
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            std_button(
                                                "gst-rocker-disable-all",
                                                i18n::t_or_str(
                                                    "gesture.rocker.disableAllBtn",
                                                    "停用全部摇杆",
                                                    "Disable All Rockers",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("ban"))
                                            .disabled(!has_any_enabled_rocker)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let (next_maps, changed) =
                                                    disable_all_rocker_mappings(&maps_dis);
                                                if changed == 0 {
                                                    return;
                                                }
                                                if let Some(prof) =
                                                    this.gesture_profiles.iter_mut().find(|p| {
                                                        p.get("name").and_then(Value::as_str)
                                                            == Some(prof_dis.as_str())
                                                    })
                                                    && let Some(obj) = prof.as_object_mut() {
                                                        obj.insert(
                                                            "mappings".into(),
                                                            Value::Array(next_maps.clone()),
                                                        );
                                                    }
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateProfile",
                                                    json!({
                                                        "name": prof_dis,
                                                        "mappings": next_maps,
                                                        "triggerStates": trigs_dis,
                                                    }),
                                                    i18n::t_or_str(
                                                        "gesture.rocker.disabledAllToast",
                                                        "已停用当前配置中的全部摇杆手势",
                                                        "Disabled all rocker gestures in the current profile",
                                                    ),
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                // 响应式 2 列（窄屏单列）经典摇杆方案卡片网格
                                .child(
                                    v_flex().w_full().min_w_0().gap(px(8.0)).children(
                                        ROCKER_SCENARIO_PRESETS.chunks(cols).map(|row| {
                                            let pad = cols.saturating_sub(row.len());
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .children(row.iter().map(|preset| {
                                                    let is_matched = rocker_globally_enabled
                                                        && matches_rocker_scenario_preset(
                                                            &maps_for_presets,
                                                            preset,
                                                        );
                                                    let title_txt = i18n::t_or_str(
                                                        preset.title_i18n_key,
                                                        preset.title_zh,
                                                        preset.title_en,
                                                    );
                                                    let summary_txt = i18n::t_or_str(
                                                        preset.summary_i18n_key,
                                                        preset.summary_zh,
                                                        preset.summary_en,
                                                    );
                                                    let title_for_toast = title_txt.clone();
                                                    let prof_p = prof_for_presets.clone();
                                                    let maps_p = maps_for_presets.clone();
                                                    let trigs_p = trigs_for_presets.clone();
                                                    let preset_ref = *preset;

                                                    v_flex()
                                                        .id(SharedString::from(format!(
                                                            "gst-rocker-preset-{}",
                                                            preset.id
                                                        )))
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(12.0))
                                                        .py(px(10.0))
                                                        .rounded(px(10.0))
                                                        .gap(px(6.0))
                                                        .cursor_pointer()
                                                        .border_1()
                                                        .when(is_matched, |el| {
                                                            el.bg(pal.accent_soft)
                                                                .border_color(pal.accent_border)
                                                        })
                                                        .when(!is_matched, |el| {
                                                            el.bg(pal.surface_elevated)
                                                                .border_color(pal.border_hairline)
                                                                .hover(move |s| {
                                                                    s.bg(pal.wash)
                                                                        .border_color(pal.border_subtle)
                                                                })
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let (next_maps, has_enabled_rule) =
                                                                apply_rocker_scenario_preset_to_mappings(
                                                                    &maps_p,
                                                                    &preset_ref,
                                                                );
                                                            let next_trigs =
                                                                ensure_right_trigger_not_disabled(
                                                                    &trigs_p,
                                                                );
                                                            let was_rocker_on = this
                                                                .domains
                                                                .get("gesture")
                                                                .and_then(|v| {
                                                                    v.get("enableRockerGestures")
                                                                })
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            if has_enabled_rule {
                                                                let dom = this
                                                                    .domains
                                                                    .entry("gesture".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "enableRockerGestures",
                                                                    json!(true),
                                                                );
                                                                if !was_rocker_on
                                                                    && is_ipc_connected()
                                                                {
                                                                    call_rpc_fire_and_forget(
                                                                        "settings",
                                                                        "gesture.updateSettings",
                                                                        json!({ "enableRockerGestures": true }),
                                                                    );
                                                                }
                                                            }
                                                            if let Some(prof) = this
                                                                .gesture_profiles
                                                                .iter_mut()
                                                                .find(|p| {
                                                                    p.get("name")
                                                                        .and_then(Value::as_str)
                                                                        == Some(prof_p.as_str())
                                                                })
                                                                && let Some(obj) =
                                                                    prof.as_object_mut()
                                                                {
                                                                    obj.insert(
                                                                        "mappings".into(),
                                                                        Value::Array(
                                                                            next_maps.clone(),
                                                                        ),
                                                                    );
                                                                    obj.insert(
                                                                        "triggerStates".into(),
                                                                        next_trigs.clone(),
                                                                    );
                                                                }
                                                            let toast_msg = i18n::tf_str(
                                                                "gesture.rocker.presetAppliedToast",
                                                                &[("name", title_for_toast.as_str())],
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "gesture.updateProfile",
                                                                json!({
                                                                    "name": prof_p,
                                                                    "mappings": next_maps,
                                                                    "triggerStates": next_trigs,
                                                                }),
                                                                toast_msg,
                                                                "gesture",
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            h_dir()
                                                                .w_full()
                                                                .min_w_0()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.0))
                                                                .child(
                                                                    h_dir()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .items_center()
                                                                        .gap(px(7.5))
                                                                        .child(
                                                                            div()
                                                                                .size(px(26.0))
                                                                                .flex_shrink_0()
                                                                                .rounded(px(7.0))
                                                                                .bg(if is_matched {
                                                                                    pal.accent
                                                                                } else {
                                                                                    pal.wash
                                                                                })
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(
                                                                                    lucide_svg(
                                                                                        preset.icon,
                                                                                        14.0,
                                                                                    )
                                                                                    .text_color(
                                                                                        if is_matched {
                                                                                            pal.on_accent
                                                                                        } else {
                                                                                            pal.text_secondary
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .whitespace_normal()
                                                                                .text_start_dir()
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                                .text_color(if is_matched {
                                                                                    pal.accent_text
                                                                                } else {
                                                                                    pal.text_primary
                                                                                })
                                                                                .child(title_txt),
                                                                        ),
                                                                )
                                                                .when(is_matched, |r| {
                                                                    r.child(calm_dot_badge(
                                                                        i18n::t_or_str(
                                                                            "gesture.rocker.presetActiveBadge",
                                                                            "当前生效",
                                                                            "Active",
                                                                        ),
                                                                        pal.accent,
                                                                        pal,
                                                                    ))
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .line_height(crate::typography::spx(17.5))
                                                                .text_start_dir()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if is_matched {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                })
                                                                .child(summary_txt),
                                                        )
                                                }))
                                                .children((0..pad).map(|_| div().flex_1().min_w_0()))
                                        }),
                                    ),
                                ),
                        )
                    })
                    // 容器自适应列头锚点：宽容器呈 5 列对齐表；中容器呈 3 列（轨迹 | 动作与执行内容 | 开关与操作）；窄容器切卡片无表头
                    .when(!use_narrow_card && !filtered_mappings.is_empty(), |card| {
                        let shown_str = filtered_mappings.len().to_string();
                        let total_str = total_mappings.to_string();
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(6.0))
                                .pt(px(2.0))
                                .pb(px(4.0))
                                .border_b_1()
                                .border_color(pal.divider)
                                .gap(px(10.0))
                                .items_center()
                                .child(
                                    div()
                                        .w(col_track_w)
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("手势轨迹")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_fmt_str(
                                            "动作名称（{{shown}}/{{total}}）",
                                            &[("shown", &shown_str), ("total", &total_str)],
                                        )),
                                )
                                .when(use_wide_5col, |hdr| {
                                    hdr.child(
                                        div()
                                            .w(col_exec_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("执行内容")),
                                    )
                                    .child(
                                        div()
                                            .w(col_sw_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("启用")),
                                    )
                                    .child(
                                        div()
                                            .w(col_ops_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .text_end_dir()
                                            .child(i18n::tr_zh_str("操作")),
                                    )
                                })
                                .when(use_medium_2row, |hdr| {
                                    hdr.child(
                                        div()
                                            .w(col_right_combined_w)
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .text_end_dir()
                                            .child(i18n::tr_zh_str("操作")),
                                    )
                                }),
                        )
                    })
                    // 手势映射列表行（含本应用覆写/禁用行 + 继承自全局分组）
                    .child(if filtered_mappings.is_empty() && !has_inherited_rows {
                        div()
                            .py(px(20.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_center()
                            .child(if total_mappings == 0 && active_profile_name == "default" {
                                i18n::tr_zh_str("当前目标暂无手势规则；点击「录制新手势」即可直接在屏幕上绘制添加")
                            } else {
                                i18n::tr_zh_str("当前筛选条件下没有匹配的手势规则")
                            })
                            .into_any_element()
                    } else {
                        v_flex()
                            .children(filtered_mappings.into_iter().enumerate().map(|(row_idx, (orig_idx, m))| {
                                let code = m.get("gestureCode").and_then(Value::as_str).unwrap_or("").to_string();
                                let enabled = m.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                                let instant = m.get("instantExecute").and_then(Value::as_bool).unwrap_or(false);
                                let silent = m.get("silentToast").and_then(Value::as_bool).unwrap_or(false);
                                let action_val = m.get("action").cloned().unwrap_or_else(|| json!({}));
                                let atype = action_val.get("type").and_then(Value::as_i64).unwrap_or(-1);
                                let (aname, abdg, adet) = format_gesture_action_summary(&action_val, &self.domains);
                                let adesc_raw = localize_gesture_preset_text(
                                    action_val
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .unwrap_or(""),
                                );
                                let adesc = condense_gesture_rule_desc(&adesc_raw, &aname);
                                let (pfx, pretty_track) = self.format_gesture_code_pretty_with_shapes(&code);
                                let track_badge = compact_gesture_badge(&pfx, &pretty_track);
                                let row_is_rocker = is_rocker_gesture_code(&code);
                                let inh_state = super::gesture_shapes::classify_app_mapping_inheritance(
                                    &active_profile_name,
                                    &m,
                                    &global_mappings,
                                );

                                let prof_sw = active_profile_name.clone();
                                let maps_sw = mappings.clone();
                                let trigs_sw = active_trigger_states.clone();
                                let code_sw = code.clone();
                                let prof_up = active_profile_name.clone();
                                let prof_dn = active_profile_name.clone();
                                let prof_del = active_profile_name.clone();
                                let maps_del = mappings.clone();
                                let trigs_del = active_trigger_states.clone();
                                let del_label = aname.clone();

                                let code_edit_btn = code.clone();
                                let action_edit_btn = action_val.clone();
                                let code_edit_dbl = code.clone();
                                let action_edit_dbl = action_val.clone();

                                let row_hover_key = format!("{active_profile_name}:{orig_idx}");
                                let is_row_hovered = self
                                    .ui_strings
                                    .get("_gst_hover_row")
                                    .map(|s| s == &row_hover_key)
                                    .unwrap_or(false);
                                let rhk_enter = row_hover_key.clone();

                                let show_detail_text = !adet.is_empty() && adet != aname;
                                let exec_content_el: AnyElement =
                                    if atype == 0 && !adet.is_empty() && adet != i18n::tr_zh_str("未配置按键") {
                                        kbd_combo(&adet, pal).into_any_element()
                                    } else {
                                        h_dir()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(calm_dot_badge(
                                                abdg,
                                                match atype {
                                                    0 => pal.accent,
                                                    2 => pal.success,
                                                    3 => pal.warning,
                                                    6 => pal.text_secondary,
                                                    _ => pal.text_muted,
                                                },
                                                pal,
                                            ))
                                            .when(show_detail_text, |r| {
                                                r.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!("gst-det-{orig_idx}")),
                                                        adet,
                                                        crate::typography::TYPE_CAPTION,
                                                        FontWeight::MEDIUM,
                                                        pal.text_secondary,
                                                    )
                                                    .flex_1(),
                                                )
                                            })
                                            .into_any_element()
                                    };

                                let switch_el = div()
                                    .when(use_wide_5col, |d| d.w(col_sw_w).flex_shrink_0())
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .child(
                                        Switch::new(SharedString::from(format!("gst-m-sw-{orig_idx}")))
                                            .small()
                                            .checked(enabled)
                                            .on_change(cx.listener(move |this, next_en, _, cx| {
                                                let mut next_maps = maps_sw.clone();
                                                if let Some(obj) = next_maps.get_mut(orig_idx).and_then(Value::as_object_mut) {
                                                    obj.insert("enabled".into(), json!(*next_en));
                                                }
                                                let next_trigs = if *next_en {
                                                    ensure_trigger_enabled_for_code(&trigs_sw, &code_sw)
                                                } else {
                                                    trigs_sw.clone()
                                                };
                                                let enabled_rocker = *next_en && is_rocker_gesture_code(&code_sw);
                                                if enabled_rocker {
                                                    let was_rocker_on = this
                                                        .domains
                                                        .get("gesture")
                                                        .and_then(|v| v.get("enableRockerGestures"))
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    let dom = this
                                                        .domains
                                                        .entry("gesture".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "enableRockerGestures", json!(true));
                                                    if !was_rocker_on && is_ipc_connected() {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "gesture.updateSettings",
                                                            json!({ "enableRockerGestures": true }),
                                                        );
                                                    }
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "gesture.updateProfile",
                                                    json!({
                                                        "name": prof_sw,
                                                        "mappings": next_maps,
                                                        "triggerStates": next_trigs,
                                                    }),
                                                    if enabled_rocker {
                                                        i18n::t_or_str(
                                                            "gesture.rocker.enabledAutoActivated",
                                                            "已启用双键摇杆手势并自动激活摇杆总开关",
                                                            "Enabled rocker gesture and automatically activated Rocker Gestures",
                                                        )
                                                    } else if *next_en {
                                                        i18n::tr_zh_str("已启用该手势规则")
                                                    } else {
                                                        i18n::tr_zh_str("已停用该手势规则")
                                                    },
                                                    "gesture",
                                                    cx,
                                                );
                                            })),
                                    );

                                let ops_el = h_dir()
                                    .when(use_wide_5col, |d| d.w(col_ops_w).flex_shrink_0())
                                    .flex_shrink_0()
                                    .justify_end()
                                    .gap(px(2.0))
                                    .items_center()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    // 悬停排序按钮在未悬停时以等宽透明占位盒保位，彻底杜绝 hover 挤动开关/文本列引发水平与垂直回流
                                    .child(if is_row_hovered && orig_idx > 0 {
                                        icon_button(
                                            SharedString::from(format!("gst-m-up-{orig_idx}")),
                                            "arrow-up",
                                            i18n::tr_zh_str("上移顺序"),
                                            24.0,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.reorderMappings",
                                                json!({
                                                    "profile": prof_up,
                                                    "fromIndex": orig_idx,
                                                    "toIndex": orig_idx - 1,
                                                }),
                                                i18n::tr_zh_str("已上移手势顺序"),
                                                "gesture",
                                                cx,
                                            );
                                        }))
                                        .into_any_element()
                                    } else {
                                        div().size(px(24.0)).flex_shrink_0().into_any_element()
                                    })
                                    .child(if is_row_hovered && orig_idx + 1 < total_mappings {
                                        icon_button(
                                            SharedString::from(format!("gst-m-dn-{orig_idx}")),
                                            "arrow-down",
                                            i18n::tr_zh_str("下移顺序"),
                                            24.0,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "gesture.reorderMappings",
                                                json!({
                                                    "profile": prof_dn,
                                                    "fromIndex": orig_idx,
                                                    "toIndex": orig_idx + 1,
                                                }),
                                                i18n::tr_zh_str("已下移手势顺序"),
                                                "gesture",
                                                cx,
                                            );
                                        }))
                                        .into_any_element()
                                    } else {
                                        div().size(px(24.0)).flex_shrink_0().into_any_element()
                                    })
                                    .children(self.render_rule_restore_inherit_button(
                                        orig_idx,
                                        inh_state,
                                        active_profile_name.clone(),
                                        mappings.clone(),
                                        active_trigger_states.clone(),
                                        cx,
                                    ))
                                    .child(
                                        icon_button(
                                            SharedString::from(format!("gst-m-ed-{orig_idx}")),
                                            "pencil",
                                            i18n::tr_zh_str("编辑手势（也可直接双击行）"),
                                            24.0,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_edit_gesture_editor(
                                                orig_idx,
                                                code_edit_btn.clone(),
                                                action_edit_btn.clone(),
                                                instant,
                                                silent,
                                                window,
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        ctrl_flat_trash_button(
                                            SharedString::from(format!("gst-m-del-{orig_idx}")),
                                            i18n::tr_zh_str("删除此手势规则"),
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next_maps = maps_del.clone();
                                            if orig_idx < next_maps.len() {
                                                next_maps.remove(orig_idx);
                                            }
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("确认删除手势规则"),
                                                i18n::tr_zh_fmt_str("确定要从当前配置中移除手势「{{del_label}}」吗？此操作无法撤销。", &[("del_label", &del_label.to_string())]),
                                                i18n::tr_zh_str("确认删除"),
                                                true,
                                                "gesture.updateProfile",
                                                json!({
                                                    "name": prof_del,
                                                    "mappings": next_maps,
                                                    "triggerStates": trigs_del,
                                                }),
                                                i18n::tr_zh_str("已删除该手势规则"),
                                                "gesture",
                                                cx,
                                            );
                                        })),
                                    );

                                let title_badges_row = h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if enabled { pal.text_primary } else { pal.text_muted })
                                            .child(aname),
                                    )
                                    .children(super::gesture_shapes::render_inheritance_state_badge(inh_state, pal))
                                    .when(instant, |r| r.child(calm_dot_badge(i18n::tr_zh_str("即时"), pal.warning, pal)))
                                    .when(silent, |r| r.child(micro_tag(i18n::tr_zh_str("静默"), false, pal)));

                                div()
                                    .id(SharedString::from(format!("gst-rule-row-{orig_idx}")))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .px(px(6.0))
                                    .py(px(7.5))
                                    .rounded(px(R_CONTROL))
                                    .when(row_idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered {
                                            this.ui_strings.insert("_gst_hover_row".into(), rhk_enter.clone());
                                            cx.notify();
                                        } else if this.ui_strings.get("_gst_hover_row").map(String::as_str) == Some(rhk_enter.as_str()) {
                                            this.ui_strings.remove("_gst_hover_row");
                                            cx.notify();
                                        }
                                    }))
                                    // 支持直接双击整行打开编辑弹窗（对齐 WebView2 高效手感）
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                                            if ev.click_count >= 2 {
                                                this.open_edit_gesture_editor(
                                                    orig_idx,
                                                    code_edit_dbl.clone(),
                                                    action_edit_dbl.clone(),
                                                    instant,
                                                    silent,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )
                                    .flex()
                                    .when(use_narrow_card, |d| d.flex_col())
                                    .when(!use_narrow_card, |d| d.flex_row_dir().items_center())
                                    .gap(px(10.0))
                                    // 列 1：动态手势预览 + 紧贴的触发方式/方向短标签
                                    .child(
                                        h_dir()
                                            .when(!use_narrow_card, |d| d.w(col_track_w).flex_shrink_0().overflow_hidden())
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(self.render_gesture_code_or_shape_preview(
                                                SharedString::from(format!(
                                                    "gst-row-anim-{active_profile_name}-{orig_idx}-{code}"
                                                )),
                                                &code,
                                                GesturePreviewOptions {
                                                    width: 70.0,
                                                    height: 36.0,
                                                    animate: is_row_hovered,
                                                    dimmed: !enabled,
                                                    highlighted: is_row_hovered,
                                                    show_studio_grid: false,
                                                },
                                                pal,
                                            ))
                                            .child(
                                                h_dir()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .when(row_is_rocker, |r| {
                                                        r.child(
                                                            lucide_svg("mouse-pointer-click", 12.0)
                                                                .text_color(if enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                        )
                                                    })
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "gst-track-bdg-{orig_idx}"
                                                            )),
                                                            track_badge,
                                                            crate::typography::TYPE_CAPTION,
                                                            FontWeight::MEDIUM,
                                                            if enabled {
                                                                pal.text_secondary
                                                            } else {
                                                                pal.text_muted
                                                            },
                                                        )
                                                        .flex_1(),
                                                    ),
                                            ),
                                    )
                                    // 列 2 + 右侧区域：中容器 (MediumStackedContent) 双行承载键帽与描述，宽容器独立 5 列
                                    .map(|row| {
                                        if use_medium_2row {
                                            row.child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .gap(px(2.0))
                                                    .child(title_badges_row)
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .py(px(3.5))
                                                            .gap(px(8.0))
                                                            .items_center()
                                                            .child(exec_content_el)
                                                    .when(!adesc.is_empty(), |r| {
                                                        r.child(truncated_text_with_tooltip(SharedString::from(format!("gst-desc-m-{orig_idx}")), adesc.clone(), crate::typography::TYPE_CAPTION, FontWeight::MEDIUM, pal.text_muted).flex_1())
                                                    }),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .w(col_right_combined_w)
                                                    .flex_shrink_0()
                                                    .justify_end()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(switch_el)
                                                    .child(ops_el),
                                            )
                                        } else {
                                            row.child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .gap(px(2.0))
                                                    .child(title_badges_row)
                                                    .when(!adesc.is_empty(), |col| {
                                                        col.child(truncated_text_with_tooltip(SharedString::from(format!("gst-desc-w-{orig_idx}")), adesc.clone(), crate::typography::TYPE_CAPTION, FontWeight::MEDIUM, pal.text_muted).w_full())
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .when(use_wide_5col, |d| d.w(col_exec_w).flex_shrink_0().overflow_hidden())
                                                    .min_w_0()
                                                    .py(px(3.5))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(exec_content_el),
                                            )
                                            .child(switch_el)
                                            .child(ops_el)
                                        }
                                    })
                            }))
                            .children(inherited_section_el)
                            .into_any_element()
                    })
    }
}
