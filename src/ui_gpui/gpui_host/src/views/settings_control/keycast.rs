// ─────────────────────────────────────────────────────────────────────────────
// settings_control/keycast.rs — 按键回显 6 方位实时微预览工作台 (keycast)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::collapsible_section_card;
use tools3000_settings_model::SettingsViewMode;

/// 按键回显精选外观预设（一键批量下发背景/文字/修饰键颜色与透明度）
struct KeycastStylePreset {
    id: &'static str,
    name: String,
    desc: String,
    bg: &'static str,
    text: &'static str,
    mod_bg: &'static str,
    mod_text: &'static str,
    opacity: i64,
    mod_opacity: i64,
}

fn keycast_style_presets() -> [KeycastStylePreset; 4] {
    [
        KeycastStylePreset {
            id: "dark_classic",
            name: i18n::t_or_str("", "深色经典", "Dark Classic"),
            desc: i18n::t_or_str("", "深邃半透炭黑胶囊，百搭全场景", "Sleek dark frosted capsule for any background"),
            bg: "#1c1c22",
            text: "#FFFFFF",
            mod_bg: "auto",
            mod_text: "auto",
            opacity: 80,
            mod_opacity: 50,
        },
        KeycastStylePreset {
            id: "light_frosted",
            name: i18n::t_or_str("", "浅色磨砂", "Light Frosted"),
            desc: i18n::t_or_str("", "清透浅白胶囊配深墨字，浅色界面清爽", "Crisp light capsule with ink text for bright desktops"),
            bg: "#F8FAFC",
            text: "#0F172A",
            mod_bg: "auto",
            mod_text: "auto",
            opacity: 92,
            mod_opacity: 85,
        },
        KeycastStylePreset {
            id: "theme_follow",
            name: i18n::t_or_str("", "主题跟随", "Theme Accent"),
            desc: i18n::t_or_str("", "文字与修饰键自动同步当前主题强调色", "Syncs keycap and modifier tint with your app accent"),
            bg: "#141824",
            text: "auto",
            mod_bg: "auto",
            mod_text: "auto",
            opacity: 84,
            mod_opacity: 60,
        },
        KeycastStylePreset {
            id: "high_contrast",
            name: i18n::t_or_str("", "高对比演示", "High-Contrast Stage"),
            desc: i18n::t_or_str("", "醒目琥珀黄黑撞色，大屏投屏远距清晰", "Bold amber-on-obsidian contrast for large-screen demos"),
            bg: "#0B0D12",
            text: "#FACC15",
            mod_bg: "#F59E0B",
            mod_text: "#0B0D12",
            opacity: 94,
            mod_opacity: 92,
        },
    ]
}

const KEYCAST_QUICK_COLORS: &[&str] = &[
    "auto", "#1c1c22", "#F8FAFC", "#0F172A", "#FFFFFF", "#3B82F6", "#10B981", "#F59E0B", "#F43F5E",
];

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

        let first_anim = kdom
            .and_then(|v| v.get("firstKeyAnim"))
            .and_then(Value::as_str)
            .unwrap_or("slide")
            .to_string();
        let row_cascade = kdom
            .and_then(|v| v.get("rowCascadeAnim"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let exit_drift = kdom
            .and_then(|v| v.get("exitDriftAnim"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let stage_card = elevated_card(pal)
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
            // 实时视觉参数摘要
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
            );

        // 外观风格预设一键选择卡（4 套高颜值配色与透明度直达，彻底取代冗长色板墙）
        let presets_card = elevated_card(pal)
            .p(px(16.0))
            .gap(px(10.0))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start_dir()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::t_or("", "外观风格预设", "Appearance Presets")),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .whitespace_normal()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "一键套用精选配色与透明度，无需逐项微调色板",
                                "Apply curated color and opacity themes in one click",
                            )),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .flex_wrap()
                    .children(keycast_style_presets().into_iter().map(|pre| {
                        let matched = bg_str.eq_ignore_ascii_case(pre.bg)
                            && txt_str.eq_ignore_ascii_case(pre.text)
                            && mod_bg_str.eq_ignore_ascii_case(pre.mod_bg)
                            && mod_txt_str.eq_ignore_ascii_case(pre.mod_text);
                        let p_bg_hex = parse_hex_color(pre.bg).unwrap_or(0x1C1C22);
                        let p_txt_hex = if pre.text.eq_ignore_ascii_case("auto") {
                            accent_hex
                        } else {
                            parse_hex_color(pre.text).unwrap_or(0xFFFFFF)
                        };
                        let p_mod_hex = if pre.mod_bg.eq_ignore_ascii_case("auto") {
                            accent_hex
                        } else {
                            parse_hex_color(pre.mod_bg).unwrap_or(accent_hex)
                        };
                        let p_name = pre.name;
                        let p_desc = pre.desc;
                        let toast_name = p_name.clone();
                        let bg_v = pre.bg;
                        let txt_v = pre.text;
                        let mbg_v = pre.mod_bg;
                        let mtxt_v = pre.mod_text;
                        let opa_v = pre.opacity;
                        let mopa_v = pre.mod_opacity;

                        v_flex()
                            .id(SharedString::from(format!("kc-preset-{}", pre.id)))
                            .flex_1()
                            .min_w(px(164.0))
                            .p(px(10.0))
                            .gap(px(6.0))
                            .rounded(px(R_CONTROL))
                            .cursor_pointer()
                            .bg(if matched { pal.accent_soft } else { pal.surface_elevated })
                            .border(px(if matched { 1.5 } else { 1.0 }))
                            .border_color(if matched { pal.accent } else { pal.border_hairline })
                            .hover(move |s| s.border_color(pal.accent_border))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                                write_dotted_value(dom, "backgroundColor", json!(bg_v));
                                write_dotted_value(dom, "textColor", json!(txt_v));
                                write_dotted_value(dom, "modifierKeycapColor", json!(mbg_v));
                                write_dotted_value(dom, "modifierTextColor", json!(mtxt_v));
                                write_dotted_value(dom, "opacity", json!(opa_v));
                                write_dotted_value(dom, "modifierKeycapOpacity", json!(mopa_v));
                                this.invoke_host_action_and_refresh(
                                    "keycast.updateSettings",
                                    json!({
                                        "backgroundColor": bg_v,
                                        "textColor": txt_v,
                                        "modifierKeycapColor": mbg_v,
                                        "modifierTextColor": mtxt_v,
                                        "opacity": opa_v,
                                        "modifierKeycapOpacity": mopa_v,
                                    }),
                                    fmt_bilingual(
                                        "已套用按键回显预设「{{name}}」",
                                        "Applied keycast preset \"{{name}}\"",
                                        &[("name", &toast_name)],
                                    ),
                                    "keycast",
                                    cx,
                                );
                            }))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        h_flex()
                                            .px(px(6.0))
                                            .py(px(3.0))
                                            .gap(px(4.0))
                                            .items_center()
                                            .rounded(px(5.0))
                                            .bg(calibrated_rgb(p_bg_hex))
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .child(
                                                div()
                                                    .size(px(10.0))
                                                    .rounded(px(3.0))
                                                    .bg(calibrated_rgb(p_mod_hex)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(calibrated_rgb(p_txt_hex))
                                                    .child("K"),
                                            ),
                                    )
                                    .when(matched, |row| {
                                        row.child(lucide_svg("check", 13.0).text_color(pal.accent_text))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if matched { pal.accent_text } else { pal.text_primary })
                                    .child(p_name),
                            )
                            .child(
                                div()
                                    .whitespace_normal()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(p_desc),
                            )
                    })),
            );

        // 可折叠自定义配色与入场动效（Simple/Standard 默认收折，Advanced 可展开）
        let custom_exp = self
            .ui_flags
            .get("kc_custom_style_exp")
            .copied()
            .unwrap_or(matches!(self.view_mode, SettingsViewMode::Advanced));
        let custom_body: Option<AnyElement> = if custom_exp {
            let color_rows: [(&'static str, String, &str); 4] = [
                ("backgroundColor", i18n::t_or_str("", "浮层背景色", "Capsule Background"), bg_str),
                ("textColor", i18n::t_or_str("", "键帽文字色", "Keycap Text"), txt_str),
                ("modifierKeycapColor", i18n::t_or_str("", "修饰键底色", "Modifier Fill"), mod_bg_str),
                ("modifierTextColor", i18n::t_or_str("", "修饰键文字", "Modifier Text"), mod_txt_str),
            ];
            let anim_choices: [(&'static str, String); 4] = [
                ("slide", i18n::t_or_str("", "滑动", "Slide")),
                ("scale", i18n::t_or_str("", "缩放", "Scale")),
                ("fade", i18n::t_or_str("", "淡入", "Fade")),
                ("bounce", i18n::t_or_str("", "弹跳", "Bounce")),
            ];
            Some(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(14.0))
                    .gap(px(10.0))
                    .children(color_rows.into_iter().map(|(field, label, cur_val)| {
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(label),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .items_center()
                                    .children(KEYCAST_QUICK_COLORS.iter().enumerate().map(|(ci, hex)| {
                                        let is_auto = *hex == "auto";
                                        let active = cur_val.eq_ignore_ascii_case(hex);
                                        let dot_hex = if is_auto {
                                            accent_hex
                                        } else {
                                            parse_hex_color(hex).unwrap_or(accent_hex)
                                        };
                                        let hex_val = *hex;
                                        div()
                                            .id(SharedString::from(format!("kc-qcol-{field}-{ci}")))
                                            .size(px(22.0))
                                            .rounded(px(99.0))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(calibrated_rgb(dot_hex))
                                            .border(px(if active { 2.0 } else { 1.0 }))
                                            .border_color(if active { pal.accent } else { pal.border_strong })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, field, json!(hex_val));
                                                this.invoke_host_action_and_refresh(
                                                    "keycast.updateSettings",
                                                    json!({ field: hex_val }),
                                                    i18n::t_or_str("", "已更新按键回显样式", "Updated keycast style"),
                                                    "keycast",
                                                    cx,
                                                );
                                            }))
                                            .when(is_auto, |d| {
                                                d.child(lucide_svg("sparkles", 11.0).text_color(pal.on_accent))
                                            })
                                    })),
                            )
                    }))
                    .child(flat_divider(pal))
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
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "首行入场动效", "First-Row Motion")),
                                    )
                                    .child(segmented_track(pal).children(anim_choices.into_iter().map(
                                        |(aid, albl)| {
                                            segmented_item(
                                                SharedString::from(format!("kc-qanim-{aid}")),
                                                albl,
                                                first_anim == aid,
                                                24.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "firstKeyAnim", json!(aid));
                                                this.invoke_host_action_and_refresh(
                                                    "keycast.updateSettings",
                                                    json!({ "firstKeyAnim": aid }),
                                                    i18n::t_or_str("", "已更新按键回显样式", "Updated keycast style"),
                                                    "keycast",
                                                    cx,
                                                );
                                            }))
                                        },
                                    ))),
                            )
                            .child(
                                h_dir()
                                    .gap(px(12.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "换行级联上推", "Row Cascade")),
                                            )
                                            .child(
                                                Switch::new("kc-qsw-cascade")
                                                    .checked(row_cascade)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "rowCascadeAnim", json!(*checked));
                                                        this.invoke_host_action_and_refresh(
                                                            "keycast.updateSettings",
                                                            json!({ "rowCascadeAnim": *checked }),
                                                            i18n::t_or_str("", "已更新按键回显样式", "Updated keycast style"),
                                                            "keycast",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "飘升淡出", "Exit Drift")),
                                            )
                                            .child(
                                                Switch::new("kc-qsw-exit")
                                                    .checked(exit_drift)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        let dom = this.domains.entry("keycast".into()).or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "exitDriftAnim", json!(*checked));
                                                        this.invoke_host_action_and_refresh(
                                                            "keycast.updateSettings",
                                                            json!({ "exitDriftAnim": *checked }),
                                                            i18n::t_or_str("", "已更新按键回显样式", "Updated keycast style"),
                                                            "keycast",
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            .child(stage_card)
            .child(presets_card)
            .child(collapsible_section_card(
                "kc-custom-style-toggle",
                "palette",
                i18n::t_or("", "自定义配色与入场动效", "Custom Colors & Entrance Motion"),
                Some(i18n::t_or(
                    "",
                    "按需微调背景色、键帽文字、修饰键色板及入场动画风格",
                    "Fine-tune capsule colors, modifier tints, and entrance animations",
                )),
                None,
                custom_exp,
                pal,
                cx.listener(move |this, _, _, cx| {
                    this.ui_flags.insert("kc_custom_style_exp".into(), !custom_exp);
                    cx.notify();
                }),
                custom_body,
            ))
    }

}
