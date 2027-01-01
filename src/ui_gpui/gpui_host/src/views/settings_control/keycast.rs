// ─────────────────────────────────────────────────────────────────────────────
// settings_control/keycast.rs — 按键回显 3×3 九宫格实时定位预览工作台 (keycast)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::collapsible_section_card;
use tools3000_settings_model::SettingsViewMode;

/// 按键回显微调偏移界限与步进常量（SSOT：对齐 C++ KeycastStyle::MinOffsetPx / MaxOffsetPx）
pub(super) const KEYCAST_OFFSET_MIN: i64 = -300;
pub(super) const KEYCAST_OFFSET_MAX: i64 = 300;
pub(super) const KEYCAST_OFFSET_STEP: i64 = 10;

/// 3x3 九宫格锚点矩阵（行：顶/中/底，列：物理左/中/右，每项为 (canonical_id, i18n_key)）
pub(super) const KEYCAST_NINE_GRID_ROWS: [[(&str, &str); 3]; 3] = [
    [
        ("top_left", "keycast.posTopLeftShort"),
        ("top_center", "keycast.posTopCenterShort"),
        ("top_right", "keycast.posTopRightShort"),
    ],
    [
        ("middle_left", "keycast.posMiddleLeft"),
        ("center", "keycast.posCenter"),
        ("middle_right", "keycast.posMiddleRight"),
    ],
    [
        ("bottom_left", "keycast.posBottomLeftShort"),
        ("bottom_center", "keycast.posBottomCenterShort"),
        ("bottom_right", "keycast.posBottomRightShort"),
    ],
];

/// 归一化九宫格位置值（全面兼容历史 6 方位、连字符写法与 middle_center 别名）
pub(super) fn normalize_keycast_position(raw: Option<&str>) -> &'static str {
    let Some(val) = raw else {
        return "top_left";
    };
    let normalized: String = val
        .trim()
        .chars()
        .map(|c| {
            if c == '-' || c == ' ' {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    match normalized.as_str() {
        "top_left" => "top_left",
        "top_center" => "top_center",
        "top_right" => "top_right",
        "middle_left" => "middle_left",
        "center" | "middle_center" => "center",
        "middle_right" => "middle_right",
        "bottom_left" => "bottom_left",
        "bottom_center" => "bottom_center",
        "bottom_right" => "bottom_right",
        _ => "top_left",
    }
}

/// 夹紧逻辑像素微调偏移至安全界限 [-300, 300]
pub(super) fn clamp_keycast_offset(raw: i64) -> i64 {
    raw.clamp(KEYCAST_OFFSET_MIN, KEYCAST_OFFSET_MAX)
}

/// 格式化带正负号的像素偏移显示字符串
pub(super) fn format_signed_offset_px(offset: i64) -> String {
    if offset > 0 {
        format!("+{offset} px")
    } else {
        format!("{offset} px")
    }
}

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
    // 8. 按键回显 (keycast) — 3x3 九宫格实时定位与样式联动预览工作台
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_keycast_stage(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        card_container_w: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let kdom = self.domains.get("keycast");
        let raw_pos = kdom
            .and_then(|v| v.get("position"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if self.keycast_position.trim().is_empty() {
                    None
                } else {
                    Some(self.keycast_position.as_str())
                }
            });
        let cur_pos = normalize_keycast_position(raw_pos).to_string();
        let offset_x = clamp_keycast_offset(
            kdom.and_then(|v| v.get("offsetX"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
        );
        let offset_y = clamp_keycast_offset(
            kdom.and_then(|v| v.get("offsetY"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
        );
        let has_custom_pos = kdom
            .and_then(|v| v.get("hasCustomPosition"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let custom_x = kdom
            .and_then(|v| v.get("customX"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let custom_y = kdom
            .and_then(|v| v.get("customY"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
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
        let show_keyboard = kdom
            .and_then(|v| v.get("showKeyboard"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let show_mouse = kdom
            .and_then(|v| v.get("showMouse"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let both_channels_muted = !show_keyboard && !show_mouse;

        // 实时颜色与对比度计算（1:1 对齐真实 Keycast 渲染逻辑，全部经 Per-Monitor ICC 校色）
        let accent_hex = pal.accent_hex;
        let bg_hex = parse_hex_color(bg_str).unwrap_or(0x1C1C22);
        let bg_alpha = ((opacity * 255) / 100).clamp(51, 255) as u8;
        let capsule_bg = hex_alpha(bg_hex, bg_alpha);

        // 与 t3k-keycast/style.rs & main:KeycastOverlay.cpp 1:1 对齐：textColor=="auto" 按胶囊明暗自适应高对比纯白/深墨
        let txt_hex = if txt_str.trim().eq_ignore_ascii_case("auto") {
            contrast_text_hex_for_bg(bg_hex)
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

        // 字号在九宫格微预览画布内按比例平滑映射（严守 >= 12px 排版红线且确保 9 格宽裕不溢出）
        let preview_font = (12.0 + ((font_size as f32 - 12.0) / 52.0) * 3.2).clamp(12.0, 15.2);
        let cap_pad_x = (5.0 + ((font_size as f32 - 12.0) / 52.0) * 2.5).clamp(5.0, 7.5);
        let cap_pad_y = (2.5 + ((font_size as f32 - 12.0) / 52.0) * 1.5).clamp(2.5, 4.0);

        let cur_pos_label = KEYCAST_NINE_GRID_ROWS
            .iter()
            .flatten()
            .find(|(k, _)| *k == cur_pos.as_str())
            .map(|(_, i18n_key)| i18n::t_str(i18n_key))
            .unwrap_or_else(|| i18n::t_str("keycast.posTopLeftShort"));

        let build_mini_mouse_capsule = || {
            let body_border = hex_alpha(txt_hex, 0x99);
            let left_fill = calibrated_rgb(mod_bg_hex);
            let right_fill = hex_alpha(0xF59E0B, 0x88);
            h_flex()
                .flex_shrink_0()
                .px(crate::typography::spx(6.0))
                .py(crate::typography::spx(4.0))
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .bg(capsule_bg)
                .border_1()
                .border_color(hex_alpha(0xFFFFFF, 0x2A))
                .shadow(floating_shadows(true))
                .child(
                    // 纯 GPUI 矢量迷你人体工学拟物鼠身（左键主题强调色 + 右键暖琥珀微光 + 滚轮滑块）
                    v_flex()
                        .w(px(15.0))
                        .h(px(21.0))
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(body_border)
                        .overflow_hidden()
                        .bg(hex_alpha(0xFFFFFF, 0x10))
                        .child(
                            h_flex()
                                .w_full()
                                .h(px(9.0))
                                .border_b_1()
                                .border_color(hex_alpha(txt_hex, 0x44))
                                .child(div().flex_1().h_full().bg(left_fill))
                                .child(
                                    div()
                                        .w(px(3.0))
                                        .h(px(6.0))
                                        .mt(px(1.5))
                                        .rounded(px(1.5))
                                        .bg(calibrated_rgb(0x38BDF8)),
                                )
                                .child(div().flex_1().h_full().bg(right_fill)),
                        ),
                )
        };

        let build_live_capsule = || {
            if both_channels_muted {
                return h_flex()
                    .flex_shrink_0()
                    .px(crate::typography::spx(7.0))
                    .py(crate::typography::spx(4.0))
                    .gap(crate::typography::spx(4.0))
                    .items_center()
                    .rounded(px(8.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(lucide_svg("eye-off", 12.0).text_color(pal.text_muted))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t("keycast.bothMutedShort")),
                    );
            }

            let kb_capsule = h_flex()
                .flex_shrink_0()
                .px(crate::typography::spx(7.0))
                .py(crate::typography::spx(4.0))
                .gap(crate::typography::spx(4.0))
                .items_center()
                .rounded(px(8.0))
                .bg(capsule_bg)
                .border_1()
                .border_color(hex_alpha(0xFFFFFF, 0x2A))
                .shadow(floating_shadows(true))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .px(crate::typography::spx(cap_pad_x))
                        .py(crate::typography::spx(cap_pad_y))
                        .rounded(px(5.0))
                        .bg(mod_cap_bg)
                        .border_1()
                        .border_color(hex_alpha(mod_bg_hex, 0x88))
                        .child(
                            lucide_svg("key-win", (preview_font * 0.92).clamp(12.0, 15.0))
                                .text_color(mod_cap_fg),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex_alpha(txt_hex, 0xA8))
                        .child("+"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(crate::typography::spx(cap_pad_x * 0.6))
                        .py(crate::typography::spx(cap_pad_y))
                        .text_size(crate::typography::fpx(preview_font))
                        .font_weight(FontWeight::BOLD)
                        .text_color(key_fg)
                        .child("K"),
                );

            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(crate::typography::spx(5.0))
                .when(show_keyboard, |row| row.child(kb_capsule))
                .when(show_mouse, |row| row.child(build_mini_mouse_capsule()))
        };

        // Quiet Precision 3x3 九宫格锚点单元格渲染：
        // - 物理显示器画布内严格遵循真实物理左/中/右、上/中/下方位，绝不随 RTL 颠倒物理屏幕位置；
        // - 选中格呈现 pal.accent 聚焦框 + 实时同步外观参数的迷你键帽胶囊剪影；
        // - 点击任意格即时下发 keycast.updateSettings + preview=true，驱动桌面真实浮层毫秒级重定位预览。
        let render_grid_cell = |row_idx: usize,
                                col_idx: usize,
                                slot_id: &'static str,
                                label_key: &'static str,
                                cur: &str,
                                cx: &mut Context<Self>| {
            let active = cur == slot_id;
            let slot_label = i18n::t_str(label_key);
            let slot_label_clk = slot_label.clone();

            let cell_bg = if active {
                hex_alpha(accent_hex, if pal.dark { 0x22 } else { 0x14 })
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.035)
            } else {
                hex_alpha(0xFFFFFF, 0x9E)
            };
            let cell_border = if active {
                pal.accent
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.11)
            } else {
                hex_alpha(0x64748B, 0x2E)
            };

            div()
                .id(SharedString::from(format!("kc-stage-slot-{slot_id}")))
                .flex_1()
                .min_w_0()
                .h_full()
                .p(crate::typography::spx(6.0))
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .flex()
                .flex_col()
                .when(row_idx == 0, |d| d.justify_start())
                .when(row_idx == 1, |d| d.justify_center())
                .when(row_idx == 2, |d| d.justify_end())
                .when(col_idx == 0, |d| d.items_start())
                .when(col_idx == 1, |d| d.items_center())
                .when(col_idx == 2, |d| d.items_end())
                .bg(cell_bg)
                .border(px(if active { 1.5 } else { 1.0 }))
                .border_color(cell_border)
                .hover(move |s| {
                    s.bg(if active {
                        hex_alpha(accent_hex, if pal.dark { 0x2E } else { 0x1C })
                    } else {
                        pal.accent_soft
                    })
                    .border_color(pal.accent)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.keycast_position = slot_id.to_string();
                    let dom = this
                        .domains
                        .entry("keycast".into())
                        .or_insert_with(|| json!({}));
                    write_dotted_value(dom, "position", json!(slot_id));
                    write_dotted_value(dom, "hasCustomPosition", json!(false));
                    this.invoke_host_action_and_refresh(
                        "keycast.updateSettings",
                        json!({
                            "position": slot_id,
                            "hasCustomPosition": false,
                            "preview": true
                        }),
                        i18n::tf_str(
                            "keycast.positionSwitchedLive",
                            &[("position", &slot_label_clk)],
                        ),
                        "keycast",
                        cx,
                    );
                }))
                .child(if active {
                    v_flex()
                        .max_w_full()
                        .gap(crate::typography::spx(3.0))
                        .when(col_idx == 0, |d| d.items_start())
                        .when(col_idx == 1, |d| d.items_center())
                        .when(col_idx == 2, |d| d.items_end())
                        .child(build_live_capsule())
                        .child(
                            div()
                                .max_w_full()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .child(slot_label),
                        )
                        .into_any_element()
                } else {
                    h_flex()
                        .max_w_full()
                        .px(crate::typography::spx(6.0))
                        .py(crate::typography::spx(3.0))
                        .gap(crate::typography::spx(5.0))
                        .items_center()
                        .rounded(px(6.0))
                        .child(
                            div()
                                .size(px(5.5))
                                .flex_shrink_0()
                                .rounded(px(99.0))
                                .bg(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.34)
                                } else {
                                    hex_alpha(0x64748B, 0x66)
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.74)
                                } else {
                                    pal.text_secondary
                                })
                                .child(slot_label),
                        )
                        .into_any_element()
                })
        };

        let build_offset_stepper = |id_prefix: &'static str,
                                    field: &'static str,
                                    label_key: &'static str,
                                    cur_val: i64,
                                    other_val: i64,
                                    is_x: bool,
                                    cx: &mut Context<Self>| {
            let dec_val = clamp_keycast_offset(cur_val - KEYCAST_OFFSET_STEP);
            let inc_val = clamp_keycast_offset(cur_val + KEYCAST_OFFSET_STEP);
            let can_dec = cur_val > KEYCAST_OFFSET_MIN;
            let can_inc = cur_val < KEYCAST_OFFSET_MAX;
            let val_text = format_signed_offset_px(cur_val);

            h_dir()
                .items_center()
                .gap(crate::typography::spx(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_secondary)
                        .whitespace_nowrap()
                        .child(i18n::t(label_key)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(crate::typography::spx(4.0))
                        .flex_shrink_0()
                        .child(
                            std_button(
                                SharedString::from(format!("{id_prefix}-dec")),
                                "-",
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .disabled(!can_dec)
                            .w(crate::typography::spx(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let (nx, ny) = if is_x {
                                    (dec_val, other_val)
                                } else {
                                    (other_val, dec_val)
                                };
                                let dom = this
                                    .domains
                                    .entry("keycast".into())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, field, json!(dec_val));
                                write_dotted_value(dom, "hasCustomPosition", json!(false));
                                this.invoke_host_action_and_refresh(
                                    "keycast.updateSettings",
                                    json!({
                                        field: dec_val,
                                        "hasCustomPosition": false,
                                        "preview": true
                                    }),
                                    i18n::tf_str(
                                        "keycast.offsetUpdatedLive",
                                        &[("x", &nx.to_string()), ("y", &ny.to_string())],
                                    ),
                                    "keycast",
                                    cx,
                                );
                            })),
                        )
                        .child(
                            div()
                                .min_w(crate::typography::spx(66.0))
                                .h(crate::typography::spx(BTN_H_COMPACT))
                                .px(crate::typography::spx(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.input_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .whitespace_nowrap()
                                .text_color(pal.text_primary)
                                .child(ltr_isolate(&val_text)),
                        )
                        .child(
                            std_button(
                                SharedString::from(format!("{id_prefix}-inc")),
                                "+",
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .disabled(!can_inc)
                            .w(crate::typography::spx(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let (nx, ny) = if is_x {
                                    (inc_val, other_val)
                                } else {
                                    (other_val, inc_val)
                                };
                                let dom = this
                                    .domains
                                    .entry("keycast".into())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, field, json!(inc_val));
                                write_dotted_value(dom, "hasCustomPosition", json!(false));
                                this.invoke_host_action_and_refresh(
                                    "keycast.updateSettings",
                                    json!({
                                        field: inc_val,
                                        "hasCustomPosition": false,
                                        "preview": true
                                    }),
                                    i18n::tf_str(
                                        "keycast.offsetUpdatedLive",
                                        &[("x", &nx.to_string()), ("y", &ny.to_string())],
                                    ),
                                    "keycast",
                                    cx,
                                );
                            })),
                        ),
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

        let cur_pos_for_snap = cur_pos.clone();
        let cur_pos_label_for_snap = cur_pos_label.clone();

        let stage_card = elevated_card(pal)
            .p(crate::typography::spx(16.0))
            .gap(crate::typography::spx(12.0))
            // 顶栏标题 + 桌面测试 + 恢复默认
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(crate::typography::spx(8.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(crate::typography::spx(2.0))
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t("keycast.stageTitle9Grid")),
                            )
                            .child(
                                truncated_text_with_tooltip(
                                    "kc-stage-subtitle",
                                    i18n::t_str("keycast.stageSubtitle9Grid"),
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
                            .gap(crate::typography::spx(8.0))
                            .items_center()
                            .child(
                                std_button("kc-live-trigger", i18n::tr_zh_str("立即桌面测试"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("play"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if both_channels_muted {
                                            this.toast_text = Some((
                                                i18n::t_str("keycast.testBothMutedToast"),
                                                false,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.invoke_host_action(
                                            "keycast.trigger",
                                            json!({
                                                "showKeyboard": show_keyboard,
                                                "showMouse": show_mouse,
                                            }),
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
            // 当「键盘回显」与「鼠标回显」两个子开关均关闭时，展示清晰非阻塞轻提示（不关闭功能模块总开关）
            .when(both_channels_muted, |card| {
                card.child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .px(crate::typography::spx(12.0))
                        .py(crate::typography::spx(9.0))
                        .gap(crate::typography::spx(8.0))
                        .items_center()
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_strong)
                        .child(
                            lucide_svg("info", 14.0)
                                .flex_shrink_0()
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .whitespace_normal()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::t("keycast.bothChannelsMutedTip")),
                        ),
                )
            })
            // 真实物理比例阳极氧化铝合金显示器：3x3 九宫格交互式锚点定位沙盘
            .child({
                let (pw, ph) = crate::window_shell::primary_monitor_physical_resolution();
                let stage_layout = crate::responsive_primitives::solve_monitor_stage_layout(
                    card_container_w,
                    pw,
                    ph,
                    520.0,
                    200.0,
                    296.0,
                    10.0,
                    0.0,
                    0.0,
                    0.0,
                );
                let (mon_w, mon_h) = (
                    stage_layout.stage_inner_width.round().max(160.0),
                    stage_layout.stage_inner_height.round().max(100.0),
                );
                let aspect = format_monitor_aspect_badge(pw, ph);
                let caption = Some(i18n::tr_zh_fmt_str(
                    "主显示器比例 · {{pw}}×{{ph}} ({{aspect}})",
                    &[
                        ("pw", &format!("{}", pw)),
                        ("ph", &format!("{}", ph)),
                        ("aspect", &aspect.to_string()),
                    ],
                ));
                let mut grid_rows = Vec::with_capacity(KEYCAST_NINE_GRID_ROWS.len());
                for (r_idx, row) in KEYCAST_NINE_GRID_ROWS.iter().enumerate() {
                    let mut cells = Vec::with_capacity(row.len());
                    for (c_idx, &(sid, lbl_key)) in row.iter().enumerate() {
                        cells.push(render_grid_cell(r_idx, c_idx, sid, lbl_key, &cur_pos, cx));
                    }
                    grid_rows.push(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .min_w_0()
                            .gap(crate::typography::spx(6.0))
                            .children(cells),
                    );
                }
                let screen_body = v_flex()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p(crate::typography::spx(10.0))
                    .gap(crate::typography::spx(6.0))
                    .children(grid_rows);
                aluminum_monitor_mockup(mon_w, mon_h, caption, screen_body, pal)
            })
            // 边缘精细 X/Y 像素偏移微调栏（实时联动桌面位置预览）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(crate::typography::spx(12.0))
                    .py(crate::typography::spx(9.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(crate::typography::spx(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .flex_wrap()
                            .gap(crate::typography::spx(14.0))
                            .child(build_offset_stepper(
                                "kc-offset-x",
                                "offsetX",
                                "keycast.offsetXLabel",
                                offset_x,
                                offset_y,
                                true,
                                cx,
                            ))
                            .child(build_offset_stepper(
                                "kc-offset-y",
                                "offsetY",
                                "keycast.offsetYLabel",
                                offset_y,
                                offset_x,
                                false,
                                cx,
                            )),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .flex_wrap()
                            .gap(crate::typography::spx(6.0))
                            .when(has_custom_pos, |row| {
                                let snap_pos = cur_pos_for_snap.clone();
                                let snap_lbl = cur_pos_label_for_snap.clone();
                                row.child(
                                    std_button(
                                        "kc-snap-back-grid",
                                        i18n::t_str("keycast.snapBackToGrid"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("keycast".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "hasCustomPosition", json!(false));
                                        this.invoke_host_action_and_refresh(
                                            "keycast.updateSettings",
                                            json!({
                                                "position": snap_pos,
                                                "hasCustomPosition": false,
                                                "preview": true
                                            }),
                                            i18n::tf_str(
                                                "keycast.positionSwitchedLive",
                                                &[("position", &snap_lbl)],
                                            ),
                                            "keycast",
                                            cx,
                                        );
                                    })),
                                )
                            })
                            .child(
                                std_button(
                                    "kc-reset-offset",
                                    i18n::t_str("keycast.resetOffset"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .disabled(offset_x == 0 && offset_y == 0)
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let dom = this
                                        .domains
                                        .entry("keycast".into())
                                        .or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "offsetX", json!(0));
                                    write_dotted_value(dom, "offsetY", json!(0));
                                    write_dotted_value(dom, "hasCustomPosition", json!(false));
                                    this.invoke_host_action_and_refresh(
                                        "keycast.updateSettings",
                                        json!({
                                            "offsetX": 0,
                                            "offsetY": 0,
                                            "hasCustomPosition": false,
                                            "preview": true
                                        }),
                                        i18n::t_str("keycast.offsetResetLive"),
                                        "keycast",
                                        cx,
                                    );
                                })),
                            ),
                    ),
            )
            // 实时视觉参数摘要 + Alt+拖拽自由定位提示
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(crate::typography::spx(6.0))
                    .flex_wrap()
                    .items_center()
                    .child(micro_tag(
                        if show_keyboard && show_mouse {
                            i18n::t_str("keycast.channelSummaryBoth")
                        } else if show_keyboard {
                            i18n::t_str("keycast.channelSummaryKeyboardOnly")
                        } else if show_mouse {
                            i18n::t_str("keycast.channelSummaryMouseOnly")
                        } else {
                            i18n::t_str("keycast.bothMutedShort")
                        },
                        !both_channels_muted,
                        pal,
                    ))
                    .child(micro_tag(
                        i18n::tr_zh_fmt_str(
                            "位置：{{cur_pos_label}}",
                            &[("cur_pos_label", &cur_pos_label.to_string())],
                        ),
                        true,
                        pal,
                    ))
                    .when(offset_x != 0 || offset_y != 0, |row| {
                        row.child(micro_tag(
                            i18n::tf_str(
                                "keycast.offsetBadge",
                                &[("x", &offset_x.to_string()), ("y", &offset_y.to_string())],
                            ),
                            true,
                            pal,
                        ))
                    })
                    .when(has_custom_pos, |row| {
                        row.child(micro_tag(
                            i18n::tf_str(
                                "keycast.customDragBadge",
                                &[("x", &custom_x.to_string()), ("y", &custom_y.to_string())],
                            ),
                            true,
                            pal,
                        ))
                    })
                    .child(micro_tag(
                        i18n::tr_zh_fmt_str(
                            "字号：{{font_size}}px",
                            &[("font_size", &format!("{}", font_size))],
                        ),
                        false,
                        pal,
                    ))
                    .child(micro_tag(
                        i18n::tr_zh_fmt_str(
                            "透明度：{{opacity}}%",
                            &[("opacity", &format!("{}", opacity))],
                        ),
                        false,
                        pal,
                    ))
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
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(crate::typography::spx(6.0))
                    .child(lucide_svg("crosshair", 13.0).text_color(pal.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .whitespace_normal()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t("keycast.dragTip")),
                    ),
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
                            contrast_text_hex_for_bg(p_bg_hex)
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
                ("slide", i18n::t_str("keycast.animOptSlide")),
                ("pop", i18n::t_str("keycast.animOptPop")),
                ("fade", i18n::t_str("keycast.animOptFade")),
                ("none", i18n::t_str("keycast.animOptNone")),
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

#[cfg(test)]
mod keycast_nine_grid_tests {
    use super::{
        clamp_keycast_offset, format_signed_offset_px, normalize_keycast_position,
        KEYCAST_NINE_GRID_ROWS, KEYCAST_OFFSET_MAX, KEYCAST_OFFSET_MIN,
    };

    #[test]
    fn nine_grid_contains_all_nine_unique_canonical_anchors() {
        let ids: Vec<&str> = KEYCAST_NINE_GRID_ROWS
            .iter()
            .flatten()
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(
            ids,
            vec![
                "top_left",
                "top_center",
                "top_right",
                "middle_left",
                "center",
                "middle_right",
                "bottom_left",
                "bottom_center",
                "bottom_right",
            ]
        );
    }

    #[test]
    fn position_normalization_handles_legacy_hyphens_aliases_and_invalid() {
        assert_eq!(normalize_keycast_position(None), "top_left");
        assert_eq!(normalize_keycast_position(Some("")), "top_left");
        assert_eq!(normalize_keycast_position(Some("invalid")), "top_left");
        assert_eq!(normalize_keycast_position(Some("top-left")), "top_left");
        assert_eq!(normalize_keycast_position(Some("top-center")), "top_center");
        assert_eq!(normalize_keycast_position(Some("top-right")), "top_right");
        assert_eq!(normalize_keycast_position(Some("middle-left")), "middle_left");
        assert_eq!(normalize_keycast_position(Some("middle-center")), "center");
        assert_eq!(normalize_keycast_position(Some("middle_center")), "center");
        assert_eq!(normalize_keycast_position(Some(" CENTER ")), "center");
        assert_eq!(normalize_keycast_position(Some("middle-right")), "middle_right");
        assert_eq!(normalize_keycast_position(Some("bottom-left")), "bottom_left");
        assert_eq!(normalize_keycast_position(Some("bottom-center")), "bottom_center");
        assert_eq!(normalize_keycast_position(Some("bottom-right")), "bottom_right");
    }

    #[test]
    fn offset_clamping_and_formatting_are_bounded() {
        assert_eq!(clamp_keycast_offset(-999), KEYCAST_OFFSET_MIN);
        assert_eq!(clamp_keycast_offset(999), KEYCAST_OFFSET_MAX);
        assert_eq!(clamp_keycast_offset(40), 40);
        assert_eq!(format_signed_offset_px(0), "0 px");
        assert_eq!(format_signed_offset_px(20), "+20 px");
        assert_eq!(format_signed_offset_px(-30), "-30 px");
    }
}
