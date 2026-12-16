// ─────────────────────────────────────────────────────────────────────────────
// settings_control/spotlight.rs — 聚光灯与鼠标特效（水波纹 / 流光轨迹画廊）工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 窗口管理热键常量已迁移至高内聚子模块 `settings_pages_wm_tabs.rs`（14 项均衡 2 列网格 SSOT）。

/// 聚光灯 10 款点击水波纹样式视觉画廊元数据
pub(super) const SPOTLIGHT_RIPPLE_GALLERY: &[(&str, &str, &str, &str)] = &[
    ("sparkle_burst", "星芒迸发", "清脆星光粒子四散爆发", "sparkles"),
    ("ripple_ring", "清澈涟漪环", "双层扩散水纹波圈", "compass"),
    ("target_pulse", "战术脉冲靶心", "精准十字准星锁定聚焦", "scan-text"),
    ("soft_glow", "微晶柔光晕", "柔和径向光斑轻柔扩散", "sun"),
    ("supernova", "超新星爆发", "高亮脉冲能量环疾速扩散", "zap"),
    ("emp_discharge", "电磁电弧放电", "高频折线电脉冲微放电", "cpu"),
    ("ink_droplet", "宣纸墨滴晕染", "中式淡雅水墨渐散涟漪", "palette"),
    ("hexagon_lock", "六边形蜂巢锁定", "几何六边形科技框微缩锁定", "boxes"),
    ("bubble_pop", "微气泡轻破", "多枚轻盈微泡上浮轻破", "layers"),
    ("mac_zoom", "弹性柔光圈", "阻尼弹跳光圈流畅回弹", "eye"),
];

/// 聚光灯 9 款鼠标流光轨迹样式视觉画廊元数据
pub(super) const SPOTLIGHT_TRAIL_GALLERY: &[(&str, &str, &str, &str)] = &[
    ("sonar_pulses", "声纳脉冲光环", "等距呼吸脉冲光圈延展", "compass"),
    ("stardust_orbs", "星尘微光粒子", "细密微尘粒子随光标飘散", "sparkles"),
    ("quantum_lens", "量子折射透镜", "光学环折射渐变尾迹", "eye"),
    ("tesla_arc", "特斯拉电弧", "跃动高压电弧跟随轨迹", "zap"),
    ("zen_ink", "水墨丹青拖尾", "毛笔运笔粗细渐变墨痕", "pencil"),
    ("blueprint_grid", "工程蓝图网格", "精密制图坐标尾迹网格", "layout-grid"),
    ("morning_dew", "晨露轻泡", "清透水珠气泡自然消融", "sun"),
    ("aurora_ribbon", "极光流体丝带", "丝滑宽幅色彩丝带流淌", "layers"),
    ("classic_comet", "经典彗星流光", "锐利流畅彗星光束拖拽", "arrow-up-right"),
];


impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 9. 聚光灯与鼠标特效 (spotlight) — 3 形态 + 3 动效即时预览画廊 / 10 水波纹 + 9 流光卡片网格
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_spotlight_workbench(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let sdom = self.domains.get("spotlight");
        let cur_mode = sdom
            .and_then(|v| v.get("doubleCtrlMode"))
            .and_then(Value::as_str)
            .unwrap_or("spotlight")
            .to_string();
        let cur_anim = sdom
            .and_then(|v| v.get("spotlightAnimStyle"))
            .and_then(Value::as_str)
            .unwrap_or("inward_gravity")
            .to_string();
        let ripple_enabled = sdom
            .and_then(|v| v.get("clickRippleEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cur_ripple = sdom
            .and_then(|v| v.get("clickRippleStyle"))
            .and_then(Value::as_str)
            .unwrap_or("sparkle_burst")
            .to_string();
        let trail_enabled = sdom
            .and_then(|v| v.get("mouseTrailEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cur_trail = sdom
            .and_then(|v| v.get("mouseTrailStyle"))
            .and_then(Value::as_str)
            .unwrap_or("sonar_pulses")
            .to_string();

        let mode_cards: [(&'static str, String, String, &'static str); 3] = [
            (
                "spotlight",
                i18n::tr_zh_str("聚光灯暗角聚焦"),
                i18n::tr_zh_str("四周柔暗聚焦光标高亮圈，适合大屏汇报与教学指引"),
                "sun",
            ),
            (
                "cinema_zoom",
                i18n::tr_zh_str("电影级平滑放大"),
                i18n::tr_zh_str("无级硬件抗锯齿放大光标周边画面，支持滚轮微调倍率"),
                "eye",
            ),
            (
                "cinema_zoom_ring",
                i18n::tr_zh_str("放大镜 + 炫彩光环"),
                i18n::tr_zh_str("同步开启平滑画面放大与动态聚光光环，双重视觉突出"),
                "sparkles",
            ),
        ];

        let anim_cards: [(&'static str, String, String, &'static str); 3] = [
            (
                "inward_gravity",
                i18n::tr_zh_str("向心引力超聚焦"),
                i18n::tr_zh_str("外围光环疾速向光标中心坍缩锁定，聚焦感极强"),
                "compass",
            ),
            (
                "tactical_sonar",
                i18n::tr_zh_str("科技声纳探测"),
                i18n::tr_zh_str("多频脉冲声纳波纹精准扫描光标坐标位置"),
                "scan-text",
            ),
            (
                "aurora_ripple",
                i18n::tr_zh_str("极简极光涟漪"),
                i18n::tr_zh_str("柔和微晶渐变光环优雅呼吸扩散，演示无压迫感"),
                "layers",
            ),
        ];

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 1. 顶部实时控制栏（立即体验 / 关闭预览 / 恢复默认）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("聚光灯与鼠标演示特效即时预览台")),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "spot-hero-sub",
                                            i18n::tr_zh_str("局部最小包围盒渲染，彻底避让 Windows 专注助手免打扰；点击下方任意形态或动效卡立即在桌面预览"),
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
                                    .flex_wrap()
                                    .child(
                                        std_button("spot-trigger-now", i18n::tr_zh_str("立即体验"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "spotlight.trigger",
                                                    json!({}),
                                                    i18n::tr_zh_str("已立即在桌面唤起聚光灯效果"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("spot-dismiss-now", i18n::tr_zh_str("关闭预览"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("x"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "spotlight.dismiss",
                                                    json!({}),
                                                    i18n::tr_zh_str("已关闭聚光灯预览浮层"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("spot-reset-all", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "spotlight.resetDefaults",
                                                    json!({}),
                                                    i18n::tr_zh_str("已恢复聚光灯与鼠标特效默认配置"),
                                                    "spotlight",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // 2. 视觉精选画廊 A：3 呼出形态 + 3 聚焦动效（点击即保存并自动桌面预览）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("呼出视觉形态与聚焦动效画廊（点选即实时预览）")),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("点击下方卡片切换形态或聚焦动画后，将同步持久化配置并立即触发桌面真实效果")),
                            ),
                    )
                    // 3 张呼出形态卡
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(mode_cards.iter().map(|(mid, title, desc, icon)| {
                                let mid = *mid;
                                let active = cur_mode == mid;
                                let title_toast = title.clone();
                                div()
                                    .id(SharedString::from(format!("spot-mode-card-{mid}")))
                                    .flex_1()
                                    .min_w(px(210.0))
                                    .p(px(12.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active { pal.accent } else { pal.border_hairline })
                                    .hover(move |s| s.border_color(pal.accent_border))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("spotlight".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "doubleCtrlMode", json!(mid));
                                        this.invoke_host_action(
                                            "spotlight.updateSettings",
                                            json!({ "doubleCtrlMode": mid }),
                                            i18n::tr_zh_fmt_str("已切换为「{{name}}」并触发实时预览", &[("name", &title_toast)]),
                                            cx,
                                        );
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "spotlight.trigger",
                                                json!({}),
                                            );
                                        }
                                    }))
                                    .child(
                                        v_flex()
                                            .gap(px(5.0))
                                            .child(
                                                h_dir()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .child(
                                                                lucide_svg(icon, 15.0).text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(title.clone()),
                                                            ),
                                                    )
                                                    .when(active, |r| {
                                                        r.child(
                                                            lucide_svg("check", 13.5)
                                                                .text_color(pal.accent_text),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(desc.clone()),
                                            ),
                                    )
                            })),
                    )
                    .child(flat_divider(pal))
                    // 3 张聚焦动效卡
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .flex_wrap()
                            .children(anim_cards.iter().map(|(aid, title, desc, icon)| {
                                let aid = *aid;
                                let active = cur_anim == aid;
                                let title_toast = title.clone();
                                div()
                                    .id(SharedString::from(format!("spot-anim-card-{aid}")))
                                    .flex_1()
                                    .min_w(px(210.0))
                                    .p(px(11.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active { pal.accent } else { pal.border_hairline })
                                    .hover(move |s| s.border_color(pal.accent_border))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("spotlight".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "spotlightAnimStyle", json!(aid));
                                        this.invoke_host_action(
                                            "spotlight.updateSettings",
                                            json!({ "spotlightAnimStyle": aid }),
                                            i18n::tr_zh_fmt_str("已切换聚光灯动效为「{{name}}」并触发预览", &[("name", &title_toast)]),
                                            cx,
                                        );
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "spotlight.trigger",
                                                json!({}),
                                            );
                                        }
                                    }))
                                    .child(
                                        v_flex()
                                            .gap(px(4.0))
                                            .child(
                                                h_dir()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_dir()
                                                            .gap(px(6.0))
                                                            .items_center()
                                                            .child(
                                                                lucide_svg(icon, 14.0).text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(title.clone()),
                                                            ),
                                                    )
                                                    .when(active, |r| {
                                                        r.child(
                                                            lucide_svg("check", 13.0)
                                                                .text_color(pal.accent_text),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(desc.clone()),
                                            ),
                                    )
                            })),
                    ),
            )
            // 3. 10 款点击水波纹样式可视化卡片网格（开关关闭时默认折叠隐藏网格，开启瞬间展开）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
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
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("点击水波纹视觉样式库 (10 款 Direct2D 特效)")),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "spot-ripple-sub",
                                            if ripple_enabled {
                                                i18n::tr_zh_str("支持左右中三键独立着色，点击下方任意卡片即刻切换样式")
                                            } else {
                                                i18n::tr_zh_str("开启右侧开关后展开全部 10 款点击水波纹样式，支持左右中三键独立着色")
                                            },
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
                                    .child(status_pill(
                                        if ripple_enabled { pal.success } else { pal.text_muted },
                                        if ripple_enabled { i18n::tr_zh_str("水波纹已开启") } else { i18n::tr_zh_str("水波纹未开启") },
                                        pal,
                                    ))
                                    .child(
                                        Switch::new("spot-quick-ripple-sw")
                                            .checked(ripple_enabled)
                                            .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("spotlight".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "clickRippleEnabled", json!(*next));
                                                this.invoke_host_action_and_refresh(
                                                    "spotlight.updateSettings",
                                                    json!({ "clickRippleEnabled": *next }),
                                                    if *next {
                                                        i18n::tr_zh_str("已开启鼠标点击水波纹特效")
                                                    } else {
                                                        i18n::tr_zh_str("已关闭鼠标点击水波纹特效")
                                                    },
                                                    "spotlight",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when(ripple_enabled, |card| {
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(SPOTLIGHT_RIPPLE_GALLERY.iter().map(|(rid, title, desc, icon)| {
                                    let active = cur_ripple == *rid;
                                    let title_i = i18n::tr_zh_str(title);
                                    let title_toast = title_i.clone();
                                    let desc_i = i18n::tr_zh_str(desc);
                                    div()
                                        .id(SharedString::from(format!("spot-ripple-card-{rid}")))
                                        .flex_1()
                                        .min_w(px(156.0))
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active { pal.accent } else { pal.border_hairline })
                                        .hover(move |s| s.border_color(pal.accent_border))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("spotlight".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "clickRippleStyle", json!(rid));
                                            this.invoke_host_action(
                                                "spotlight.updateSettings",
                                                json!({ "clickRippleStyle": rid }),
                                                i18n::tr_zh_fmt_str("已切换点击水波纹样式：{{name}}", &[("name", &title_toast)]),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(4.0))
                                                        .child(
                                                            h_dir()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg(icon, 13.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_secondary
                                                                        }),
                                                                )
                                                                .child(
                                                                    truncated_text_with_tooltip(
                                                                        SharedString::from(format!("spot-ripple-ttl-{rid}")),
                                                                        title_i,
                                                                        12.4,
                                                                        FontWeight::SEMIBOLD,
                                                                        if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_primary
                                                                        },
                                                                    )
                                                                    .flex_1(),
                                                                ),
                                                        )
                                                        .when(active, |r| {
                                                            r.child(
                                                                lucide_svg("check", 12.5)
                                                                    .flex_shrink_0()
                                                                    .text_color(pal.accent_text),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(desc_i),
                                                ),
                                        )
                                })),
                        )
                    }),
            )
            // 4. 9 款鼠标流光轨迹样式可视化卡片网格（开关关闭时默认折叠隐藏网格，开启瞬间展开）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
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
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("鼠标流光轨迹视觉样式库 (9 款高帧率尾迹)")),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "spot-trail-sub",
                                            if trail_enabled {
                                                i18n::tr_zh_str("微视口局部追踪绘制，支持幻彩光谱或主题强调色自动适配")
                                            } else {
                                                i18n::tr_zh_str("开启右侧开关后展开全部 9 款高帧率流光轨迹样式，零全屏开销")
                                            },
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
                                    .child(status_pill(
                                        if trail_enabled { pal.success } else { pal.text_muted },
                                        if trail_enabled { i18n::tr_zh_str("流光轨迹已开启") } else { i18n::tr_zh_str("流光轨迹未开启") },
                                        pal,
                                    ))
                                    .child(
                                        Switch::new("spot-quick-trail-sw")
                                            .checked(trail_enabled)
                                            .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("spotlight".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "mouseTrailEnabled", json!(*next));
                                                this.invoke_host_action_and_refresh(
                                                    "spotlight.updateSettings",
                                                    json!({ "mouseTrailEnabled": *next }),
                                                    if *next {
                                                        i18n::tr_zh_str("已开启鼠标移动流光轨迹")
                                                    } else {
                                                        i18n::tr_zh_str("已关闭鼠标移动流光轨迹")
                                                    },
                                                    "spotlight",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when(trail_enabled, |card| {
                        card.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(SPOTLIGHT_TRAIL_GALLERY.iter().map(|(tid, title, desc, icon)| {
                                    let active = cur_trail == *tid;
                                    let title_i = i18n::tr_zh_str(title);
                                    let title_toast = title_i.clone();
                                    let desc_i = i18n::tr_zh_str(desc);
                                    div()
                                        .id(SharedString::from(format!("spot-trail-card-{tid}")))
                                        .flex_1()
                                        .min_w(px(156.0))
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active { pal.accent } else { pal.border_hairline })
                                        .hover(move |s| s.border_color(pal.accent_border))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("spotlight".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "mouseTrailStyle", json!(tid));
                                            this.invoke_host_action(
                                                "spotlight.updateSettings",
                                                json!({ "mouseTrailStyle": tid }),
                                                i18n::tr_zh_fmt_str("已切换鼠标流光轨迹样式：{{name}}", &[("name", &title_toast)]),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(4.0))
                                                        .child(
                                                            h_dir()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg(icon, 13.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_secondary
                                                                        }),
                                                                )
                                                                .child(
                                                                    truncated_text_with_tooltip(
                                                                        SharedString::from(format!("spot-trail-ttl-{tid}")),
                                                                        title_i,
                                                                        12.4,
                                                                        FontWeight::SEMIBOLD,
                                                                        if active {
                                                                            pal.accent_text
                                                                        } else {
                                                                            pal.text_primary
                                                                        },
                                                                    )
                                                                    .flex_1(),
                                                                ),
                                                        )
                                                        .when(active, |r| {
                                                            r.child(
                                                                lucide_svg("check", 12.5)
                                                                    .flex_shrink_0()
                                                                    .text_color(pal.accent_text),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(desc_i),
                                                ),
                                        )
                                })),
                        )
                    }),
            )
    }

}
