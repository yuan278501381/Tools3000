// ─────────────────────────────────────────────────────────────────────────────
// settings_control/keycast.rs — 按键回显 6 方位实时微预览工作台 (keycast)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 8. 按键回显 (keycast) — 6 方位实时样式联动微预览舞台
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_keycast_stage(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let kdom = self.domains.get("keycast");
        let cur_pos = kdom
            .and_then(|v| v.get("position"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(if self.keycast_position.is_empty() {
                "bottom_center"
            } else {
                self.keycast_position.as_str()
            })
            .to_string();
        let font_size = kdom
            .and_then(|v| v.get("fontSize"))
            .and_then(Value::as_i64)
            .unwrap_or(36)
            .clamp(12, 64);
        let opacity = kdom
            .and_then(|v| v.get("opacity"))
            .and_then(Value::as_i64)
            .unwrap_or(80)
            .clamp(20, 100);
        let mod_opacity = kdom
            .and_then(|v| v.get("modifierKeycapOpacity"))
            .and_then(Value::as_i64)
            .unwrap_or(50)
            .clamp(0, 100);
        let bg_str = kdom
            .and_then(|v| v.get("backgroundColor"))
            .and_then(Value::as_str)
            .unwrap_or("#1c1c22");
        let txt_str = kdom
            .and_then(|v| v.get("textColor"))
            .and_then(Value::as_str)
            .unwrap_or("#FFFFFF");
        let mod_bg_str = kdom
            .and_then(|v| v.get("modifierKeycapColor"))
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let mod_txt_str = kdom
            .and_then(|v| v.get("modifierTextColor"))
            .and_then(Value::as_str)
            .unwrap_or("auto");

        // 实时颜色与对比度计算（1:1 对齐真实 Keycast 渲染逻辑，全部经 Per-Monitor ICC 校色）
        let accent_hex = pal.accent_hex;
        let bg_hex = parse_hex_color(bg_str).unwrap_or(0x1C1C22);
        let bg_alpha = ((opacity * 255) / 100).clamp(51, 255) as u8;
        let capsule_bg = hex_alpha(bg_hex, bg_alpha);

        let txt_hex = if txt_str.trim().eq_ignore_ascii_case("auto") {
            accent_hex
        } else {
            parse_hex_color(txt_str).unwrap_or(0xFFFFFF)
        };
        let key_fg = calibrated_rgb(txt_hex);

        let mod_bg_hex = if mod_bg_str.trim().eq_ignore_ascii_case("auto") {
            accent_hex
        } else {
            parse_hex_color(mod_bg_str).unwrap_or(accent_hex)
        };
        let mod_bg_alpha = ((mod_opacity * 255) / 100).clamp(18, 255) as u8;
        let mod_cap_bg = hex_alpha(mod_bg_hex, mod_bg_alpha);

        let mod_txt_auto = mod_txt_str.trim().eq_ignore_ascii_case("auto");
        let mod_txt_hex = if mod_txt_auto {
            // 当修饰键底色半透明较低时与胶囊底色混合估算亮度，确保反色可读性
            let blend_r = (((mod_bg_hex >> 16) & 0xFF) as f32 * (mod_opacity as f32 / 100.0)
                + ((bg_hex >> 16) & 0xFF) as f32 * (1.0 - mod_opacity as f32 / 100.0))
                as u32;
            let blend_g = (((mod_bg_hex >> 8) & 0xFF) as f32 * (mod_opacity as f32 / 100.0)
                + ((bg_hex >> 8) & 0xFF) as f32 * (1.0 - mod_opacity as f32 / 100.0))
                as u32;
            let blend_b = ((mod_bg_hex & 0xFF) as f32 * (mod_opacity as f32 / 100.0)
                + (bg_hex & 0xFF) as f32 * (1.0 - mod_opacity as f32 / 100.0))
                as u32;
            let blended_hex = ((blend_r.min(255)) << 16)
                | ((blend_g.min(255)) << 8)
                | (blend_b.min(255));
            contrast_text_hex_for_bg(blended_hex)
        } else {
            parse_hex_color(mod_txt_str).unwrap_or(0xFFFFFF)
        };
        let mod_cap_fg = calibrated_rgb(mod_txt_hex);

        // 字号在微预览画布内按比例平滑映射（严守 >= 11.8px 排版红线且确保 6 方位角贴合不拥挤）
        let preview_font = (11.8 + ((font_size as f32 - 12.0) / 52.0) * 6.8).clamp(11.8, 18.6);
        let cap_pad_x = (6.0 + ((font_size as f32 - 12.0) / 52.0) * 4.0).clamp(6.0, 10.0);
        let cap_pad_y = (3.0 + ((font_size as f32 - 12.0) / 52.0) * 2.5).clamp(3.0, 5.5);

        let top_slots: [(&'static str, String); 3] = [
            ("top_left", i18n::tr_zh_str("左上角")),
            ("top_center", i18n::tr_zh_str("顶部居中")),
            ("top_right", i18n::tr_zh_str("右上角")),
        ];
        let bottom_slots: [(&'static str, String); 3] = [
            ("bottom_left", i18n::tr_zh_str("左下角")),
            ("bottom_center", i18n::tr_zh_str("底部居中")),
            ("bottom_right", i18n::tr_zh_str("右下角")),
        ];
        let all_positions: [(&'static str, String); 6] = [
            ("top_left", i18n::tr_zh_str("左上角")),
            ("top_center", i18n::tr_zh_str("顶部居中")),
            ("top_right", i18n::tr_zh_str("右上角")),
            ("bottom_left", i18n::tr_zh_str("左下角")),
            ("bottom_center", i18n::tr_zh_str("底部居中")),
            ("bottom_right", i18n::tr_zh_str("右下角")),
        ];

        let cur_pos_label = all_positions
            .iter()
            .find(|(k, _)| *k == cur_pos.as_str())
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| i18n::tr_zh_str("底部居中"));

        let build_live_capsule = || {
            h_flex()
                .flex_shrink_0()
                .px(px(9.0))
                .py(px(5.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(9.0))
                .bg(capsule_bg)
                .border_1()
                .border_color(hex_alpha(0xFFFFFF, 0x28))
                .shadow(floating_shadows(true))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .px(px(cap_pad_x))
                        .py(px(cap_pad_y))
                        .rounded(px(5.5))
                        .bg(mod_cap_bg)
                        .border_1()
                        .border_color(hex_alpha(mod_bg_hex, 0x88))
                        .child(
                            lucide_svg("key-win", (preview_font * 0.92).clamp(12.5, 17.5))
                                .text_color(mod_cap_fg),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px((preview_font * 0.80).max(11.8)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_alpha(txt_hex, 0xA8))
                        .child("+"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(cap_pad_x))
                        .py(px(cap_pad_y))
                        .rounded(px(5.5))
                        .bg(hex_alpha(0xFFFFFF, 0x16))
                        .border_1()
                        .border_color(hex_alpha(0xFFFFFF, 0x26))
                        .text_size(px(preview_font))
                        .font_weight(FontWeight::BOLD)
                        .text_color(key_fg)
                        .child("E"),
                )
        };

        // 参照原 WebView2 KeycastPage 悬浮锚点美学：绝不把屏幕切分成 6 个大灰方格，
        // 而是保持桌面画布大片通透留白，6 方位仅在屏幕边缘呈现轻盈悬浮锚点，选中位直接展示实时按键胶囊
        let render_anchor = |slot_id: &'static str, slot_label: String, cur: &str, cx: &mut Context<Self>| {
            let active = cur == slot_id;
            let slot_label_clk = slot_label.clone();
            let align_h = if slot_id.ends_with("left") {
                "left"
            } else if slot_id.ends_with("right") {
                "right"
            } else {
                "center"
            };
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .when(align_h == "left", |d| d.justify_start())
                .when(align_h == "center", |d| d.justify_center())
                .when(align_h == "right", |d| d.justify_end())
                .items_center()
                .child(
                    div()
                        .id(SharedString::from(format!("kc-stage-slot-{slot_id}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.keycast_position = slot_id.to_string();
                            let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, "position", json!(slot_id));
                            this.invoke_host_action_and_refresh(
                                "keycast.updateSettings",
                                json!({ "position": slot_id }),
                                i18n::tr_zh_fmt_str("已将按键回显位置切换至「{{position}}」", &[("position", &slot_label_clk)]),
                                "keycast",
                                cx,
                            );
                        }))
                        .child(if active {
                            div()
                                .p(px(2.5))
                                .rounded(px(11.5))
                                .bg(hex_alpha(accent_hex, if pal.dark { 0x26 } else { 0x16 }))
                                .border_1()
                                .border_color(pal.accent)
                                .child(build_live_capsule())
                                .into_any_element()
                        } else {
                            h_dir()
                                .px(px(9.0))
                                .py(px(4.0))
                                .gap(px(5.0))
                                .items_center()
                                .rounded(px(7.0))
                                .bg(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.06)
                                } else {
                                    hex_alpha(0xFFFFFF, 0xCC)
                                })
                                .border_1()
                                .border_color(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.16)
                                } else {
                                    hex_alpha(0x64748B, 0x42)
                                })
                                .hover(move |s| {
                                    s.bg(pal.accent_soft)
                                        .border_color(pal.accent)
                                })
                                .child(
                                    div()
                                        .size(px(5.0))
                                        .rounded(px(99.0))
                                        .bg(if pal.dark {
                                            hsla(0.0, 0.0, 1.0, 0.35)
                                        } else {
                                            hex_alpha(0x64748B, 0x66)
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if pal.dark {
                                            hsla(0.0, 0.0, 1.0, 0.72)
                                        } else {
                                            pal.text_secondary
                                        })
                                        .whitespace_nowrap()
                                        .child(slot_label),
                                )
                                .into_any_element()
                        }),
                )
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            // 顶栏标题 + 桌面测试 + 恢复默认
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
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("按键回显 6 方位实时联动预览舞台")),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "kc-stage-subtitle",
                                    i18n::tr_zh_str("点击下方虚拟屏幕边缘 6 处悬浮锚点即刻切换定位；微预览胶囊实时同步字号、透明度、底色与智能对比度反色"),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                std_button("kc-live-trigger", i18n::tr_zh_str("立即桌面测试"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("play"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "keycast.trigger",
                                            json!({}),
                                            i18n::tr_zh_str("已在桌面触发按键回显实时测试"),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("kc-reset-defaults", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "keycast.resetDefaults",
                                            json!({}),
                                            i18n::tr_zh_str("已恢复按键回显默认外观与位置"),
                                            "keycast",
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            // 真实物理比例阳极氧化铝合金显示器：通透干净桌面画布 + 6 处轻盈悬浮定位锚点
            .child({
                let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
                let (mon_w, mon_h) = compute_monitor_mockup_size(pw, ph, 480.0, 276.0);
                let aspect = format_monitor_aspect_badge(pw, ph);
                let caption = Some(i18n::tr_zh_fmt_str("主显示器比例 · {{pw}}×{{ph}} ({{aspect}})", &[("pw", &format!("{}", pw)), ("ph", &format!("{}", ph)), ("aspect", &format!("{}", aspect))]));
                let screen_body = v_flex()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p(px(12.0))
                    .justify_between()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_start()
                            .gap(px(8.0))
                            .children(top_slots.iter().map(|(sid, slbl)| {
                                render_anchor(sid, slbl.clone(), &cur_pos, cx)
                            })),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_end()
                            .gap(px(8.0))
                            .children(bottom_slots.iter().map(|(sid, slbl)| {
                                render_anchor(sid, slbl.clone(), &cur_pos, cx)
                            })),
                    );
                aluminum_monitor_mockup(mon_w, mon_h, caption, screen_body, pal)
            })
            // 实时视觉参数摘要（已移除冗余 6 方位重复芯片栏，直接点选上方虚拟显示器方位点切换）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .flex_wrap()
                    .items_center()
                    .child(micro_tag(i18n::tr_zh_fmt_str("位置：{{cur_pos_label}}", &[("cur_pos_label", &format!("{}", cur_pos_label))]), true, pal))
                    .child(micro_tag(i18n::tr_zh_fmt_str("字号：{{font_size}}px", &[("font_size", &format!("{}", font_size))]), false, pal))
                    .child(micro_tag(i18n::tr_zh_fmt_str("透明度：{{opacity}}%", &[("opacity", &format!("{}", opacity))]), false, pal))
                    .child(micro_tag(
                        if mod_txt_auto {
                            i18n::tr_zh_str("修饰键文字：智能高对比")
                        } else {
                            i18n::tr_zh_str("修饰键文字：自定义")
                        },
                        false,
                        pal,
                    )),
            )
    }

}
