// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture.rs — 鼠标手势主工作台（页签路由 / 外观轨迹预览 / 防误触与避让）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 鼠标手势 Tab 3「防误触与兼容」专属补充卡片：VM/RDP 环境提示 + 内置 33 款 CAD/EDA/3D 右键避让名单
    fn render_gesture_algorithm_cards(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let gdom = self.domains.get("gesture");
        let detected_vm_or_rdp = gdom
            .and_then(|v| v.get("detectedVirtualOrRemoteEnv"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pro_preset_apps: Vec<Value> = gdom
            .and_then(|v| v.get("proRightClickPresetApps"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        if !detected_vm_or_rdp && pro_preset_apps.is_empty() {
            return div().into_any_element();
        }

        let expanded = self.gesture_pro_apps_expanded;
        let pro_cnt = pro_preset_apps.len();
        v_flex()
            .gap(px(12.0))
            .when(detected_vm_or_rdp, |col| {
                col.child(notice_banner(
                    "monitor",
                    pal.accent,
                    i18n::tr_zh_str("检测到虚拟机或远程桌面 (VM / RDP) 指针环境"),
                    i18n::tr_zh_str("已自动识别虚拟化或远程输入环境；若划动手势无响应，请在下方检查「虚拟机 / 远控鼠标事件策略」为自动或始终接受。"),
                    pal,
                ))
            })
            .when(!pro_preset_apps.is_empty(), |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(15.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .id("gst-pro-apps-toggle")
                                .cursor_pointer()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.gesture_pro_apps_expanded = !this.gesture_pro_apps_expanded;
                                    cx.notify();
                                }))
                                .child(
                                    v_flex()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_fmt_str("内置专业 CAD / EDA / 3D 右键避让名单 ({{pro_cnt}} 款)", &[("pro_cnt", &format!("{}", pro_cnt))])),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("开启下方「CAD / 3D 专业软件自动让位右键」后，以下软件的原生右键旋转与建模菜单将零延迟直通")),
                                        ),
                                )
                                .child(
                                    lucide_svg(
                                        if expanded { "chevron-down" } else { icon_chevron_forward() },
                                        15.0,
                                    )
                                    .text_color(pal.text_muted),
                                ),
                        )
                        .when(expanded, |card| {
                            card.child(flat_divider(pal)).child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(pro_preset_apps.into_iter().map(|app| {
                                        let disp = app.get("displayName").and_then(Value::as_str).unwrap_or("");
                                        let proc_n = app.get("processName").and_then(Value::as_str).unwrap_or("");
                                        let cat = app.get("category").and_then(Value::as_str).unwrap_or("");
                                        let cat_tag = match cat {
                                            "cad" => "CAD".to_string(),
                                            "eda" => "EDA".to_string(),
                                            "dcc3d" => "3D".to_string(),
                                            _ => i18n::tr_zh_str("专业"),
                                        };
                                        let label_str = if disp.is_empty() {
                                            format!("[{cat_tag}] {proc_n}")
                                        } else {
                                            format!("[{cat_tag}] {disp} ({proc_n})")
                                        };
                                        h_dir()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(5.0))
                                            .items_center()
                                            .child(app_icon_badge(
                                                get_cached_process_icon(proc_n),
                                                "app-window",
                                                14.0,
                                                pal.text_muted,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(label_str),
                                            )
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }


    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 鼠标手势工作台 (gesture)
    //    - Tab `rules`:      经典左右 Master-Detail 作用目标树 + 紧凑触发药丸条 + 列对齐手势表
    //    - Tab `appearance`: 实时手势轨迹视觉预览画布 + 9 方向交互式教学指南
    //    - Tab `algorithm`:  VM/RDP 环境提醒 + 内置 33 款 CAD/3D 避让名单（与防误触兼容表单紧贴）
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_gesture_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);
        self.drain_gesture_shapes_async(window, cx);

        // ── Tab `appearance`: 专属实时轨迹视觉预览画布 + 9 方向交互式教学指南 ──
        if self.active_sub_tab == "appearance" {
            let gdom = self.domains.get("gesture");
            let trail_vis = gdom
                .and_then(|v| v.get("trailVisible"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let color_mode = gdom
                .and_then(|v| v.get("trailColorMode"))
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let raw_color = gdom
                .and_then(|v| v.get("trailColor"))
                .and_then(Value::as_str)
                .unwrap_or("#3B82F6");
            let trail_w = gdom
                .and_then(|v| v.get("trailWidth"))
                .and_then(Value::as_f64)
                .unwrap_or(2.5)
                .clamp(1.0, 12.0) as f32;
            let outline_w = gdom
                .and_then(|v| v.get("trailOutlineWidth"))
                .and_then(Value::as_f64)
                .unwrap_or(1.5)
                .clamp(0.0, 4.0) as f32;
            let show_hint = gdom
                .and_then(|v| v.get("showActionHint"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let hud_pos = gdom
                .and_then(|v| v.get("hudPosition"))
                .and_then(Value::as_str)
                .unwrap_or("bottom")
                .to_string();
            let min_seg_dist = gdom
                .and_then(|v| v.get("minSegmentDistance"))
                .and_then(Value::as_f64)
                .unwrap_or(24.0)
                .clamp(12.0, 48.0) as f32;

            let accent_spec = find_accent_spec(&self.accent);
            let custom_follows_theme = raw_color.trim().eq_ignore_ascii_case("auto");
            let custom_stroke_hex = if custom_follows_theme {
                pal.accent_hex
            } else {
                parse_hex_color(raw_color).unwrap_or(pal.accent_hex)
            };
            let stroke_col = calibrated_rgb(custom_stroke_hex);
            let stroke_glow = hex_alpha(custom_stroke_hex, 0x38);
            let stroke_h = (trail_w * 1.35).clamp(2.0, 14.0);

            // 初始化/校准沙盒背景与目标规则集
            if !self.ui_flags.contains_key("gst_sandbox_bg_touched") {
                self.gesture_sandbox.dark_bg = pal.dark;
            }
            let sandbox_profiles: Vec<String> = {
                let mut names: Vec<String> = vec!["default".to_string()];
                for p in &self.gesture_profiles {
                    if let Some(n) = p.get("name").and_then(Value::as_str) {
                        if !n.is_empty() && !names.iter().any(|x| x == n) {
                            names.push(n.to_string());
                        }
                    }
                }
                names
            };
            if !sandbox_profiles.iter().any(|n| n == &self.gesture_sandbox.profile_name) {
                self.gesture_sandbox.profile_name = "default".to_string();
            }
            let sb_dark = self.gesture_sandbox.dark_bg;
            let sb_use_adaptive = color_mode == "auto" || custom_follows_theme;
            let sb_eff_hex = if sb_use_adaptive {
                if sb_dark {
                    accent_spec.dark_text_hex
                } else {
                    accent_spec.hex
                }
            } else {
                custom_stroke_hex
            };
            let sb_stroke_col = calibrated_rgb(sb_eff_hex);
            let sb_glow_col = hex_alpha(sb_eff_hex, 0x38);
            let sb_outline_col = gpui_kit::Hsla::from(rgb(if sb_dark { 0x0B0C0Fu32 } else { 0xFFFFFFu32 }));
            let sb_style = SandboxTrailStyle {
                show_trail: trail_vis,
                stroke_color: sb_stroke_col,
                outline_color: sb_outline_col,
                glow_color: sb_glow_col,
                stroke_width: (trail_w * 1.15).clamp(1.6, 12.0),
                outline_width: outline_w,
                dark_bg: sb_dark,
            };
            let sb_origin_for_paint = self.gesture_sandbox.canvas_origin.clone();
            let sb_origin_for_down_l = self.gesture_sandbox.canvas_origin.clone();
            let sb_origin_for_down_r = self.gesture_sandbox.canvas_origin.clone();
            let sb_origin_for_move = self.gesture_sandbox.canvas_origin.clone();
            let sb_points_snap = self.gesture_sandbox.points.clone();
            let sb_is_drawing = self.gesture_sandbox.drawing;
            let sb_live_code = self.gesture_sandbox.live_code.clone();
            let sb_result = self.gesture_sandbox.result.clone();
            let sb_profile_now = self.gesture_sandbox.profile_name.clone();
            let sb_last_pt = sb_points_snap.last().copied();
            let hud_pos_label = match hud_pos.as_str() {
                "center" => i18n::t_or_str("", "浮标：屏幕居中", "HUD: Center"),
                "cursor" => i18n::t_or_str("", "浮标：跟随光标", "HUD: Near Cursor"),
                _ => i18n::t_or_str("", "浮标：底部经典", "HUD: Bottom"),
            };

            let guide_items: [(&'static str, String, String); 9] = [
                ("U", i18n::tr_zh_str("向上"), i18n::tr_zh_str("最大化 / 还原当前窗口")),
                ("D", i18n::tr_zh_str("向下"), i18n::tr_zh_str("最小化当前窗口")),
                ("L", i18n::tr_zh_str("向左"), i18n::tr_zh_str("浏览器后退 / 上一页")),
                ("R", i18n::tr_zh_str("向右"), i18n::tr_zh_str("浏览器前进 / 下一页")),
                ("UL", i18n::tr_zh_str("左上"), i18n::tr_zh_str("切换到左侧标签页")),
                ("UR", i18n::tr_zh_str("右上"), i18n::tr_zh_str("新建标签页 / 打开搜索")),
                ("DL", i18n::tr_zh_str("左下"), i18n::tr_zh_str("恢复刚关闭的标签页")),
                ("DR", i18n::tr_zh_str("右下"), i18n::tr_zh_str("呼出区域截图或译图")),
                ("D-R", i18n::tr_zh_str("下折右"), i18n::tr_zh_str("经典关闭当前标签页")),
            ];

            return v_flex()
                .gap(px(14.0))
                // 1. 实时轨迹预览舞台
                .child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_str("实时手势轨迹视觉预览画布")),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("下方调整配色模式、线条粗细、外描边或动作提示开关时，预览舞台即时联动反馈")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .child(micro_tag(
                                            if color_mode == "auto" {
                                                i18n::tr_zh_str("自适应高对比")
                                            } else {
                                                i18n::tr_zh_fmt_str("自定义 {{raw_color}}", &[("raw_color", &format!("{}", raw_color))])
                                            },
                                            true,
                                            pal,
                                        ))
                                        .child(micro_tag(
                                            i18n::tr_zh_fmt_str("线宽 {{trail_w}}px · 描边 {{outline_w}}px", &[("trail_w", &format!("{:.1}", trail_w)), ("outline_w", &format!("{:.1}", outline_w))]),
                                            false,
                                            pal,
                                        ))
                                        .when(show_hint, |r| r.child(micro_tag(hud_pos_label.clone(), false, pal))),
                                ),
                        )
                        // 深浅双背景对比画布
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(10.0))
                                .children([
                                    (false, i18n::tr_zh_str("浅色窗口背景效果"), 0xF4F4F6u32, 0x18181Bu32, 0xFFFFFFu32),
                                    (true, i18n::tr_zh_str("深色窗口背景效果"), 0x16171Bu32, 0xF4F4F6u32, 0x0B0C0Fu32),
                                ].into_iter().map(|(is_dark_bg, caption, bg_hex, fg_hex, outline_hex)| {
                                    let use_theme_adaptive =
                                        color_mode == "auto" || custom_follows_theme;
                                    let eff_hex = if use_theme_adaptive {
                                        if is_dark_bg {
                                            accent_spec.dark_text_hex
                                        } else {
                                            accent_spec.hex
                                        }
                                    } else {
                                        custom_stroke_hex
                                    };
                                    let eff_stroke = if use_theme_adaptive {
                                        calibrated_rgb(eff_hex)
                                    } else {
                                        stroke_col
                                    };
                                    let eff_glow = if use_theme_adaptive {
                                        hex_alpha(eff_hex, 0x38)
                                    } else {
                                        stroke_glow
                                    };
                                    let ring_col = gpui_kit::Hsla::from(rgb(outline_hex));

                                    div()
                                        .relative()
                                        .flex_1()
                                        .h(px(164.0))
                                        .rounded(px(R_CARD))
                                        .bg(rgb(bg_hex))
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .overflow_hidden()
                                        .p(px(12.0))
                                        // 角落标签
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(hex_alpha(fg_hex, 0x99))
                                                .child(caption),
                                        )
                                        // 模拟 L 形手势折线轨迹 (↓ →)
                                        .when(trail_vis, |stage| {
                                            let bar_pad = (outline_w * 0.9).max(0.0);
                                            stage
                                                // 起点光晕与圆点
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(58.0 - 5.0))
                                                        .top(px(36.0 - 5.0))
                                                        .size(px(10.0 + stroke_h * 0.6))
                                                        .rounded(px(99.0))
                                                        .bg(eff_glow),
                                                )
                                                // 竖向段 (↓)
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(58.0 - bar_pad))
                                                        .top(px(40.0 - bar_pad))
                                                        .w(px(stroke_h + bar_pad * 2.0))
                                                        .h(px(74.0 + bar_pad * 2.0))
                                                        .rounded(px(99.0))
                                                        .when(outline_w > 0.1, |el| el.bg(ring_col))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            div()
                                                                .w(px(stroke_h))
                                                                .h(px(74.0))
                                                                .rounded(px(99.0))
                                                                .bg(eff_stroke),
                                                        ),
                                                )
                                                // 横向段 (→)
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(58.0 - bar_pad))
                                                        .top(px(114.0 - stroke_h - bar_pad))
                                                        .w(px(126.0 + bar_pad * 2.0))
                                                        .h(px(stroke_h + bar_pad * 2.0))
                                                        .rounded(px(99.0))
                                                        .when(outline_w > 0.1, |el| el.bg(ring_col))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            div()
                                                                .w(px(126.0))
                                                                .h(px(stroke_h))
                                                                .rounded(px(99.0))
                                                                .bg(eff_stroke),
                                                        ),
                                                )
                                                // 终点方向光点
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(178.0))
                                                        .top(px(114.0 - stroke_h - 4.0))
                                                        .size(px(stroke_h + 8.0))
                                                        .rounded(px(99.0))
                                                        .bg(eff_glow)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(
                                                            div()
                                                                .size(px((stroke_h * 0.85).max(5.0)))
                                                                .rounded(px(99.0))
                                                                .bg(eff_stroke),
                                                        ),
                                                )
                                        })
                                        .when(!trail_vis, |stage| {
                                            stage.child(
                                                div()
                                                    .absolute()
                                                    .left(px(16.0))
                                                    .bottom(px(14.0))
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(hex_alpha(fg_hex, 0x88))
                                                    .child(i18n::tr_zh_str("轨迹绘制已隐藏（静默隐形手势模式）")),
                                            )
                                        })
                                        // 动作提示 HUD 胶囊（随 hudPosition 实时预览停靠位置）
                                        .when(show_hint, |stage| {
                                            let hud_pill = h_dir()
                                                .px(px(10.0))
                                                .py(px(5.5))
                                                .rounded(px(R_CONTROL))
                                                .bg(if is_dark_bg { rgb(0x26282F) } else { rgb(0x1E2026) })
                                                .border_1()
                                                .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                                .shadow(floating_shadows(true))
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(eff_stroke)
                                                        .child(ltr_isolate("↓ →")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xF8FAFC))
                                                        .child(i18n::tr_zh_str("关闭当前标签页")),
                                                );
                                            match hud_pos.as_str() {
                                                "center" => stage.child(
                                                    div()
                                                        .absolute()
                                                        .inset_0()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(hud_pill),
                                                ),
                                                "cursor" => stage.child(
                                                    hud_pill.absolute().left(px(154.0)).top(px(68.0)),
                                                ),
                                                _ => stage.child(
                                                    div()
                                                        .absolute()
                                                        .left_0()
                                                        .right_0()
                                                        .bottom(px(12.0))
                                                        .flex()
                                                        .justify_center()
                                                        .child(hud_pill),
                                                ),
                                            }
                                        })
                                })),
                        ),
                )
                // 1.5 交互式「手势练习与命中试画沙盒」（按住左键或右键自由试画，即时调用 gesture.testRecognize 验真）
                .child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(11.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            h_dir()
                                                .gap(px(7.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("sparkles", 15.0)
                                                        .text_color(pal.accent_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::t_or_str(
                                                            "",
                                                            "手势练习与命中试画沙盒",
                                                            "Gesture Practice & Recognition Sandbox",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or_str(
                                                    "",
                                                    "在下方画布内按住左键或右键自由划出轨迹（支持 8 方向与多段拐点），松手即验真命中动作",
                                                    "Hold left or right mouse button below to draw freely (8 directions & multi-segment turns) and test matched actions",
                                                )),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            segmented_track(pal)
                                                .child(
                                                    segmented_item(
                                                        "gst-sb-bg-light",
                                                        i18n::t_or_str("", "浅底", "Light"),
                                                        !sb_dark,
                                                        22.0,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ui_flags.insert("gst_sandbox_bg_touched".into(), true);
                                                        this.gesture_sandbox.dark_bg = false;
                                                        cx.notify();
                                                    })),
                                                )
                                                .child(
                                                    segmented_item(
                                                        "gst-sb-bg-dark",
                                                        i18n::t_or_str("", "深底", "Dark"),
                                                        sb_dark,
                                                        22.0,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ui_flags.insert("gst_sandbox_bg_touched".into(), true);
                                                        this.gesture_sandbox.dark_bg = true;
                                                        cx.notify();
                                                    })),
                                                ),
                                        )
                                        .when(!sb_points_snap.is_empty() || sb_result.is_some(), |r| {
                                            r.child(
                                                std_button(
                                                    "gst-sb-clear",
                                                    i18n::t_or_str("", "清空画布", "Clear"),
                                                    BTN_H_COMPACT,
                                                )
                                                .ghost()
                                                .icon(t3k_btn_icon("rotate-ccw"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gesture_sandbox.drawing = false;
                                                    this.gesture_sandbox.points.clear();
                                                    this.gesture_sandbox.live_code.clear();
                                                    this.gesture_sandbox.result = None;
                                                    cx.notify();
                                                })),
                                            )
                                        }),
                                ),
                        )
                        // 试画测试的目标规则集切换条（当存在多个配置集时呈现）
                        .when(sandbox_profiles.len() > 1, |card| {
                            card.child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or_str("", "试画规则集：", "Test Profile:")),
                                    )
                                    .children(sandbox_profiles.iter().take(6).enumerate().map(|(pi, pname)| {
                                        let active = sb_profile_now == *pname;
                                        let next_p = pname.clone();
                                        selectable_chip(
                                            SharedString::from(format!("gst-sb-prof-{pi}")),
                                            gesture_profile_display_name(pname),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.gesture_sandbox.profile_name = next_p.clone();
                                            if let Some(prev) = this.gesture_sandbox.result.as_ref() {
                                                let code_re = prev.code.clone();
                                                let local_hit = lookup_local_gesture_match(
                                                    &this.gesture_profiles,
                                                    &this.domains,
                                                    &next_p,
                                                    &code_re,
                                                );
                                                this.gesture_sandbox.result = Some(local_hit);
                                                if is_ipc_connected() {
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "gesture.testRecognize",
                                                        json!({
                                                            "code": code_re,
                                                            "profileId": next_p,
                                                        }),
                                                        move |v| {
                                                            push_control_async("gst_sandbox_recognize", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                }
                                            }
                                            cx.notify();
                                        }))
                                    })),
                            )
                        })
                        // 交互式自由绘制画布（支持左键与右键直接划手势）
                        .child({
                            let finish_sandbox_stroke =
                                move |this: &mut SettingsAppView, cx: &mut Context<SettingsAppView>| {
                                    if !this.gesture_sandbox.drawing {
                                        return;
                                    }
                                    this.gesture_sandbox.drawing = false;
                                    let code = recognize_sandbox_stroke(
                                        &this.gesture_sandbox.points,
                                        min_seg_dist,
                                    );
                                    this.gesture_sandbox.live_code = code.clone();
                                    if code.is_empty() {
                                        this.gesture_sandbox.result = None;
                                        cx.notify();
                                        return;
                                    }
                                    let prof = this.gesture_sandbox.profile_name.clone();
                                    let local_hit = lookup_local_gesture_match(
                                        &this.gesture_profiles,
                                        &this.domains,
                                        &prof,
                                        &code,
                                    );
                                    this.gesture_sandbox.result = Some(local_hit);
                                    if is_ipc_connected() {
                                        let dirty = this.async_dirty.clone();
                                        call_rpc(
                                            "settings",
                                            "gesture.testRecognize",
                                            json!({
                                                "code": code,
                                                "profileId": prof,
                                            }),
                                            move |v| {
                                                push_control_async("gst_sandbox_recognize", v, &dirty);
                                            },
                                        );
                                        this.notify_async_dirty();
                                    }
                                    cx.notify();
                                };

                            let sb_canvas_bg = if sb_dark { rgb(0x14161B) } else { rgb(0xF6F7FA) };
                            let sb_muted_fg = if sb_dark {
                                hex_alpha(0xF8FAFC, 0x88)
                            } else {
                                hex_alpha(0x18181B, 0x7A)
                            };
                            let sb_hud_bg = if sb_dark { rgb(0x23262F) } else { rgb(0x1B1D24) };

                            div()
                                .id("gst-practice-sandbox-canvas")
                                .relative()
                                .w_full()
                                .h(px(216.0))
                                .rounded(px(R_CARD))
                                .bg(sb_canvas_bg)
                                .border_1()
                                .border_color(if sb_is_drawing {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .overflow_hidden()
                                .cursor_crosshair()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        let (ox, oy) = sb_origin_for_down_l.get();
                                        let rel = (f32::from(ev.position.x) - ox, f32::from(ev.position.y) - oy);
                                        this.gesture_sandbox.drawing = true;
                                        this.gesture_sandbox.points.clear();
                                        this.gesture_sandbox.points.push(rel);
                                        this.gesture_sandbox.live_code.clear();
                                        this.gesture_sandbox.result = None;
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        let (ox, oy) = sb_origin_for_down_r.get();
                                        let rel = (f32::from(ev.position.x) - ox, f32::from(ev.position.y) - oy);
                                        this.gesture_sandbox.drawing = true;
                                        this.gesture_sandbox.points.clear();
                                        this.gesture_sandbox.points.push(rel);
                                        this.gesture_sandbox.live_code.clear();
                                        this.gesture_sandbox.result = None;
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                                    if !this.gesture_sandbox.drawing {
                                        return;
                                    }
                                    let (ox, oy) = sb_origin_for_move.get();
                                    let rel = (f32::from(ev.position.x) - ox, f32::from(ev.position.y) - oy);
                                    if let Some(&last) = this.gesture_sandbox.points.last() {
                                        let dx = rel.0 - last.0;
                                        let dy = rel.1 - last.1;
                                        if dx * dx + dy * dy < 9.0 {
                                            return;
                                        }
                                    }
                                    if this.gesture_sandbox.points.len() < 420 {
                                        this.gesture_sandbox.points.push(rel);
                                    }
                                    this.gesture_sandbox.live_code = recognize_sandbox_stroke(
                                        &this.gesture_sandbox.points,
                                        min_seg_dist,
                                    );
                                    cx.notify();
                                }))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(move |this, _ev: &MouseUpEvent, _, cx| {
                                        finish_sandbox_stroke(this, cx);
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Right,
                                    cx.listener(move |this, _ev: &MouseUpEvent, _, cx| {
                                        finish_sandbox_stroke(this, cx);
                                    }),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(move |this, _ev: &MouseUpEvent, _, cx| {
                                        finish_sandbox_stroke(this, cx);
                                    }),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Right,
                                    cx.listener(move |this, _ev: &MouseUpEvent, _, cx| {
                                        finish_sandbox_stroke(this, cx);
                                    }),
                                )
                                // 底层 GPU 自由绘制画布
                                .child(paint_sandbox_trail_canvas(
                                    sb_points_snap.clone(),
                                    sb_style,
                                    sb_origin_for_paint,
                                    pal,
                                ))
                                // 初始空白温和引导提示
                                .when(!sb_is_drawing && sb_points_snap.is_empty() && sb_result.is_none(), |stage| {
                                    stage.child(
                                        v_flex()
                                            .absolute()
                                            .inset_0()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .child(
                                                lucide_svg("mouse", 20.0).text_color(sb_muted_fg),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(sb_muted_fg)
                                                    .child(i18n::t_or_str(
                                                        "",
                                                        "按住左键或右键在此区域自由划出手势",
                                                        "Hold left or right mouse button and draw a gesture here",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(sb_muted_fg)
                                                    .child(i18n::t_or_str(
                                                        "",
                                                        "松手即识别方向轨迹并测试当前规则集命中的动作",
                                                        "Release to recognize the stroke and test matched actions",
                                                    )),
                                            ),
                                    )
                                })
                                // 绘制中实时方向浮标（同步按 hudPosition 定位）
                                .when(sb_is_drawing && show_hint && !sb_live_code.is_empty(), |stage| {
                                    let (_, pretty_live) = format_gesture_code_pretty(&sb_live_code);
                                    let live_pill = h_dir()
                                        .px(px(11.0))
                                        .py(px(5.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(sb_hud_bg)
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                        .shadow(floating_shadows(true))
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(sb_stroke_col)
                                                .child(ltr_isolate(&pretty_live)),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(0xE2E8F0))
                                                .child(ltr_isolate(&sb_live_code)),
                                        );
                                    match hud_pos.as_str() {
                                        "center" => stage.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(live_pill),
                                        ),
                                        "cursor" => {
                                            let (lx, ly) = sb_last_pt.unwrap_or((120.0, 90.0));
                                            stage.child(
                                                live_pill
                                                    .absolute()
                                                    .left(px((lx + 16.0).clamp(12.0, 420.0)))
                                                    .top(px((ly - 34.0).clamp(10.0, 168.0))),
                                            )
                                        }
                                        _ => stage.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .bottom(px(12.0))
                                                .flex()
                                                .justify_center()
                                                .child(live_pill),
                                        ),
                                    }
                                })
                                // 松手后画布内精致命中结果卡片（未命中一键直达新建手势编辑器）
                                .when_some(sb_result.filter(|_| !sb_is_drawing), |stage, res| {
                                    let (_, pretty_arrows) = format_gesture_code_pretty(&res.code);
                                    let prof_disp = gesture_profile_display_name(&res.profile_name);
                                    let create_code = res.code.clone();
                                    let create_prof = sb_profile_now.clone();
                                    stage.child(
                                        div()
                                            .absolute()
                                            .left(px(12.0))
                                            .right(px(12.0))
                                            .bottom(px(12.0))
                                            .flex()
                                            .justify_center()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                            .child(
                                                h_dir()
                                                    .max_w_full()
                                                    .px(px(12.0))
                                                    .py(px(8.0))
                                                    .rounded(px(10.0))
                                                    .bg(pal.overlay_bg)
                                                    .border_1()
                                                    .border_color(if res.matched {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_subtle
                                                    })
                                                    .shadow(floating_shadows(pal.dark))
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
                                                                    .size(px(8.0))
                                                                    .rounded_full()
                                                                    .bg(if res.matched {
                                                                        pal.success
                                                                    } else {
                                                                        pal.text_muted
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px(px(7.0))
                                                                    .py(px(2.0))
                                                                    .rounded(px(6.0))
                                                                    .bg(pal.accent_soft)
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .text_color(pal.accent_text)
                                                                    .child(ltr_isolate(&pretty_arrows)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.text_primary)
                                                                    .child(if res.matched {
                                                                        res.action_name.clone()
                                                                    } else {
                                                                        i18n::t_or_str(
                                                                            "",
                                                                            "未绑定动作",
                                                                            "No action bound",
                                                                        )
                                                                    }),
                                                            )
                                                            .child(micro_tag(prof_disp, res.matched, pal)),
                                                    )
                                                    .when(!res.matched, |row| {
                                                        row.child(
                                                            std_button(
                                                                "gst-sb-create-gesture",
                                                                i18n::t_or_str(
                                                                    "",
                                                                    "为此轨迹新建手势",
                                                                    "Create Gesture for Stroke",
                                                                ),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .primary()
                                                            .icon(t3k_btn_icon("plus"))
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.open_new_gesture_editor_with_code(
                                                                    Some(create_prof.clone()),
                                                                    &create_code,
                                                                    window,
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    }),
                                            ),
                                    )
                                })
                        }),
                )
                // 2. 9 方向手势交互式教学指南卡片
                .child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("9 方向基础手势与组合折线速查指南")),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("按住触发键（默认右键）自然划出以下基础方向或折线组合，松开即毫秒触发；支持 8 方向与最多 8 段折线")),
                                ),
                        )
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(guide_items.iter().enumerate().map(|(gi, (code_tok, title, hint))| {
                                    let hover_key = format!("guide:{gi}");
                                    let is_hovered = self
                                        .ui_strings
                                        .get("_gst_hover_guide")
                                        .map(|s| s == &hover_key)
                                        .unwrap_or(false);
                                    let hk_enter = hover_key.clone();
                                    h_dir()
                                        .id(SharedString::from(format!("gst-guide-card-{gi}")))
                                        .min_w(px(214.0))
                                        .max_w(px(320.0))
                                        .flex_1()
                                        .p(px(10.0))
                                        .rounded(px(9.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(if is_hovered {
                                            pal.accent_border
                                        } else {
                                            pal.border_hairline
                                        })
                                        .gap(px(10.0))
                                        .items_center()
                                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                            if *hovered {
                                                this.ui_strings.insert("_gst_hover_guide".into(), hk_enter.clone());
                                                cx.notify();
                                            } else if this.ui_strings.get("_gst_hover_guide").map(String::as_str) == Some(hk_enter.as_str()) {
                                                this.ui_strings.remove("_gst_hover_guide");
                                                cx.notify();
                                            }
                                        }))
                                        .child(render_gesture_stroke_preview(
                                            SharedString::from(format!("gst-guide-anim-{gi}")),
                                            code_tok,
                                            GesturePreviewOptions {
                                                width: 70.0,
                                                height: 38.0,
                                                animate: is_hovered,
                                                dimmed: false,
                                                highlighted: is_hovered,
                                                show_studio_grid: false,
                                            },
                                            pal,
                                        ))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(hint.clone()),
                                                ),
                                        )
                                })),
                        ),
                )
                .into_any_element();
        }

        if self.active_sub_tab == "algorithm" {
            return self.render_gesture_algorithm_cards(pal, cx);
        }

        if self.active_sub_tab != "rules" && !self.active_sub_tab.is_empty() {
            return div().into_any_element();
        }

        self.render_gesture_rules_master_detail(pal, is_narrow, window, cx)
    }

    /// 导出指定手势配置集（.t3kgesture.json）
    pub(super) fn trigger_gesture_export_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以导出手势配置包",
                    "Standalone preview mode. Open via Tools3000.exe to export gesture packs.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "gesture.exportProfile",
            json!({ "profileId": profile_id }),
            move |v| {
                push_control_async("gst_export_profile", v, &dirty);
            },
        );
        self.notify_async_dirty();
    }

    /// 导入手势配置包（.t3kgesture.json，合并模式并自动刷新列表）
    pub(super) fn trigger_gesture_import_profile(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以导入手势配置包",
                    "Standalone preview mode. Open via Tools3000.exe to import gesture packs.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "gesture.importProfile",
            json!({ "mode": "merge" }),
            move |v| {
                push_control_async("gst_import_profile", v, &dirty);
            },
        );
        self.notify_async_dirty();
    }

    /// 按需启动轻量 1 秒倒计时刷新器（仅定时暂停态活跃，恢复或离页即停，零常驻空转）
    pub(super) fn ensure_gesture_pause_countdown_ticker(&mut self, cx: &mut Context<Self>) {
        if self.gesture_pause_ticker_seq > 0 {
            return;
        }
        self.gesture_pause_ticker_seq = 1;
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = weak
                .update(cx, |this, cx| {
                    if this.active_page != "gesture" {
                        this.gesture_pause_ticker_seq = 0;
                        return false;
                    }
                    let (_, rem_secs, _) = resolve_gesture_pause_status(
                        this.domains.get("gesture"),
                        this.gesture_state_synced_ms,
                        now_epoch_ms(),
                    );
                    cx.notify();
                    if rem_secs == 0 {
                        this.gesture_pause_ticker_seq = 0;
                        if is_ipc_connected() {
                            this.fetch_rpc_into("gesture", "gesture.getState", json!({}), cx);
                        }
                        return false;
                    }
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }
}
