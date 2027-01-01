// ─────────────────────────────────────────────────────────────────────────────
// settings_control/spotlight.rs — 聚光灯与鼠标特效（水波纹 / 流光轨迹画廊）工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

// 窗口管理热键常量已迁移至高内聚子模块 `settings_pages_wm_tabs.rs`（14 项均衡 2 列网格 SSOT）。

/// 聚光灯 10 款点击水波纹样式视觉画廊元数据
pub(super) const SPOTLIGHT_RIPPLE_GALLERY: &[(&str, &str, &str, &str)] = &[
    ("sparkle_burst", "星芒迸发", "清脆星光粒子四散爆发", "sparkles"),
    ("ripple_ring", "清澈涟漪环", "双层扩散水纹波圈", "compass"),
    ("target_pulse", "战术脉冲靶心", "精准十字准星锁定聚焦", "scan-text"),
    ("soft_glow", "微晶柔光晕", "柔和径向光斑轻柔扩散", "sun"),
    ("supernova", "超新星爆发", "高亮脉冲能量环疾速扩散", "zap"),
    ("emp_discharge", "电磁电弧放电", "高频折线电脉冲微放电", "cpu"),
    ("ink_droplet", "宣纸墨滴晕染", "中式淡雅水墨渐散涟漪", "palette"),
    ("hexagon_lock", "六边形蜂巢锁定", "几何六边形微缩锁定", "boxes"),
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

/// 屏幕实时画图默认工具元数据（与 C++ ScreenAnnotatorTypes.h 严格同源）
const ANNOTATOR_DEFAULT_TOOLS: &[(&str, &str, &str)] = &[
    ("pen", "自由画笔", "pencil"),
    ("highlighter", "荧光笔", "sparkles"),
    ("line", "直线", "crosshair"),
    ("arrow", "矢量箭头", "arrow-up-right"),
    ("rect", "矩形", "layers"),
    ("ellipse", "椭圆", "circle"),
    ("text", "文本备注", "type"),
];

/// 屏幕实时画图 6 款高对比演示色预设（快捷键 R/B/Y/G/O/W）
const ANNOTATOR_COLOR_PRESETS: &[(&str, &str, &str)] = &[
    ("#EF4444", "醒目红", "R"),
    ("#3B82F6", "电光蓝", "B"),
    ("#FACC15", "荧光黄", "Y"),
    ("#10B981", "翡翠绿", "G"),
    ("#F97316", "亮橙", "O"),
    ("#FFFFFF", "纯白", "W"),
];

/// 屏幕实时画图常用默认线宽档位 (px)
const ANNOTATOR_STROKE_WIDTHS: &[f64] = &[2.0, 4.0, 6.0, 10.0, 16.0];

/// 屏幕实时画图常用默认文本字号档位 (px)
const ANNOTATOR_FONT_SIZES: &[f64] = &[18.0, 26.0, 34.0, 44.0];

/// 控制 screenAnnotator.getSettings 的页面级单次惰性拉取，避免重复发包
static SCREEN_ANNOTATOR_INITIAL_FETCHED: OnceLock<std::sync::atomic::AtomicBool> = OnceLock::new();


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

        if !self.domains.contains_key("screenAnnotator") && is_ipc_connected() {
            let fetched = SCREEN_ANNOTATOR_INITIAL_FETCHED
                .get_or_init(|| std::sync::atomic::AtomicBool::new(false));
            if !fetched.swap(true, Ordering::AcqRel) {
                self.fetch_rpc_into(
                    "screenAnnotator",
                    "screenAnnotator.getSettings",
                    json!({}),
                    cx,
                );
            }
        }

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
                i18n::t_or_str("", "四周柔暗聚焦光标，适合汇报演示", "Dims surroundings to highlight cursor for presentations"),
                "sun",
            ),
            (
                "cinema_zoom",
                i18n::tr_zh_str("电影级平滑放大"),
                i18n::t_or_str("", "硬件抗锯齿无级放大，支持滚轮调倍", "Smooth hardware zoom with scroll wheel adjustment"),
                "eye",
            ),
            (
                "cinema_zoom_ring",
                i18n::tr_zh_str("放大镜 + 炫彩光环"),
                i18n::t_or_str("", "画面放大叠加动态光环，双重聚焦", "Combines smooth zoom with an animated focus ring"),
                "sparkles",
            ),
        ];

        let anim_cards: [(&'static str, String, String, &'static str); 3] = [
            (
                "inward_gravity",
                i18n::tr_zh_str("向心引力超聚焦"),
                i18n::t_or_str("", "外围光环向光标坍缩，聚焦感强", "Outer ring collapses inward to lock onto cursor"),
                "compass",
            ),
            (
                "tactical_sonar",
                i18n::tr_zh_str("科技声纳探测"),
                i18n::t_or_str("", "多频脉冲声纳波纹精准扫描定位", "Multi-pulse sonar rings sweep and locate cursor"),
                "scan-text",
            ),
            (
                "aurora_ripple",
                i18n::tr_zh_str("极简极光涟漪"),
                i18n::t_or_str("", "微晶渐变光环柔和呼吸扩散", "Soft gradient halo gently breathes outward"),
                "layers",
            ),
        ];

        // 按 Wave 1 注册的 3 个清爽子页签路由分发（focus / annotator / mouse_fx）
        match self.active_sub_tab.as_str() {
            "annotator" => {
                return v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.0))
                    .child(self.render_screen_annotator_card(pal, cx));
            }
            "mouse_fx" => {
                return v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(14.0))
                    // 10 款点击水波纹样式可视化卡片网格（配色 Schema 紧跟其后）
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("点击水波纹视觉样式库 (10 款 Direct2D 特效)")),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .whitespace_normal()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(if ripple_enabled {
                                                        i18n::tr_zh_str("支持左右中三键独立着色，点击下方任意卡片即刻切换样式")
                                                    } else {
                                                        i18n::tr_zh_str("开启右侧开关后展开全部 10 款点击水波纹样式，支持左右中三键独立着色")
                                                    }),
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
                                            let desc_i = if *rid == "hexagon_lock" {
                                                i18n::t_or_str("", "几何六边形微缩锁定", "Geometric hexagon micro-lock")
                                            } else {
                                                i18n::tr_zh_str(desc)
                                            };
                                            div()
                                                .id(SharedString::from(format!("spot-ripple-card-{rid}")))
                                                .flex_1()
                                                .min_w(px(164.0))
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
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(desc_i),
                                                        ),
                                                )
                                        })),
                                )
                            }),
                    )
                    // 9 款鼠标流光轨迹样式可视化卡片网格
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("鼠标流光轨迹视觉样式库 (9 款高帧率尾迹)")),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .whitespace_normal()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(if trail_enabled {
                                                        i18n::tr_zh_str("微视口局部追踪绘制，支持幻彩光谱或主题强调色自动适配")
                                                    } else {
                                                        i18n::tr_zh_str("开启右侧开关后展开全部 9 款高帧率流光轨迹样式，零全屏开销")
                                                    }),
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
                                                .min_w(px(164.0))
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
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(desc_i),
                                                        ),
                                                )
                                        })),
                                )
                            }),
                    );
            }
            _ => {}
        }

        // Tab 1 (`focus`): 紧凑即时预览条 + 视觉形态与聚焦动效画廊（下方衔接聚光灯与电影放大参数）
        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 1. 顶部紧凑实时控制栏（立即体验 / 关闭预览 / 恢复默认）
            .child(
                elevated_card(pal)
                    .px(px(16.0))
                    .py(px(12.0))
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
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::t_or(
                                                "",
                                                "聚光灯与电影放大即时预览",
                                                "Spotlight & CinemaZoom Live Preview",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "点击下方任意形态或动效卡立即在桌面预览，自动避让系统专注助手",
                                                "Click any mode or animation below to preview on desktop while avoiding Focus Assist",
                                            )),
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
            // 2. 视觉精选画廊：3 呼出形态 + 3 聚焦动效（点击即保存并自动桌面预览）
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
                                    .child(i18n::tr_zh_str("呼出视觉形态与聚焦动效画廊（点选即实时预览）")),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                        let toast = i18n::tr_zh_fmt_str(
                                            "已切换为「{{name}}」并触发实时预览",
                                            &[("name", &title_toast)],
                                        );
                                        if is_ipc_connected() {
                                            let q = this.pending_action_results.clone();
                                            let dirty = this.async_dirty.clone();
                                            call_rpc(
                                                "settings",
                                                "spotlight.updateSettings",
                                                json!({ "doubleCtrlMode": mid }),
                                                move |resp| {
                                                    let (ok, payload) = build_spotlight_action_toast_payload(&resp, &toast);
                                                    if ok {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "spotlight.trigger",
                                                            json!({}),
                                                        );
                                                    }
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_action_toast".into(), payload));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                },
                                            );
                                        } else {
                                            this.toast_text = Some((toast, false));
                                            cx.notify();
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
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                        let toast = i18n::tr_zh_fmt_str(
                                            "已切换聚光灯动效为「{{name}}」并触发预览",
                                            &[("name", &title_toast)],
                                        );
                                        if is_ipc_connected() {
                                            let q = this.pending_action_results.clone();
                                            let dirty = this.async_dirty.clone();
                                            call_rpc(
                                                "settings",
                                                "spotlight.updateSettings",
                                                json!({ "spotlightAnimStyle": aid }),
                                                move |resp| {
                                                    let (ok, payload) = build_spotlight_action_toast_payload(&resp, &toast);
                                                    if ok {
                                                        call_rpc_fire_and_forget(
                                                            "settings",
                                                            "spotlight.trigger",
                                                            json!({}),
                                                        );
                                                    }
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_action_toast".into(), payload));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                },
                                            );
                                        } else {
                                            this.toast_text = Some((toast, false));
                                            cx.notify();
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
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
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
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(desc.clone()),
                                            ),
                                    )
                            })),
                    ),
            )
    }

    /// 屏幕画图与实时标注高定卡片（支持画笔/荧光笔/箭头/几何/数位板压感与鼠标穿透演示）
    fn render_screen_annotator_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let adom = self.domains.get("screenAnnotator");
        let enabled = adom
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let cur_tool = adom
            .and_then(|v| v.get("defaultTool"))
            .and_then(Value::as_str)
            .unwrap_or("pen")
            .to_string();
        let cur_color = adom
            .and_then(|v| v.get("defaultColor"))
            .and_then(Value::as_str)
            .unwrap_or("#EF4444")
            .to_uppercase();
        let cur_width = adom
            .and_then(|v| v.get("defaultStrokeWidth"))
            .and_then(Value::as_f64)
            .unwrap_or(4.0);
        let cur_font_size = adom
            .and_then(|v| v.get("defaultFontSize"))
            .and_then(Value::as_f64)
            .unwrap_or(26.0);
        let cur_exit = adom
            .and_then(|v| v.get("exitBehavior"))
            .and_then(Value::as_str)
            .unwrap_or("clear")
            .to_string();
        let pen_pressure = adom
            .and_then(|v| v.get("enablePenPressure"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let show_toolbar = adom
            .and_then(|v| v.get("showToolbar"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        // 单一事实源：实时从全局热键列表读取 Toggle Screen Annotator 当前绑定，杜绝硬编码写死 Ctrl+Alt+D
        let annotator_shortcut: String = self
            .hotkeys_list
            .iter()
            .find(|item| item.get("name").and_then(Value::as_str) == Some("Toggle Screen Annotator"))
            .and_then(|item| item.get("shortcut").and_then(Value::as_str))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "Ctrl+Alt+D".to_string());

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
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(34.0))
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("presentation", 17.0).text_color(pal.accent_text)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(8.0))
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("屏幕画图与实时标注")),
                                            )
                                            .child(status_pill(
                                                if enabled { pal.success } else { pal.text_muted },
                                                if enabled {
                                                    i18n::tr_zh_str("画板已就绪")
                                                } else {
                                                    i18n::tr_zh_str("画板已停用")
                                                },
                                                pal,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "硬件抗锯齿屏幕画板，支持压感笔锋、荧光笔与 Tab 一键穿透演示",
                                                "Hardware-antialiased screen annotator with pen pressure, highlighter, and Tab click-through",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(8.0))
                            .flex_wrap()
                            .child(
                                std_button("annotator-toggle-now", i18n::tr_zh_str("立即开始画图"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .primary()
                                    .disabled(!enabled)
                                    .icon(t3k_btn_icon("pencil"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "screenAnnotator.toggle",
                                            json!({}),
                                            i18n::tr_zh_str("已呼出屏幕实时画图画板"),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("annotator-clear-now", i18n::tr_zh_str("清空屏幕笔迹"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .disabled(!enabled)
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "screenAnnotator.clear",
                                            json!({}),
                                            i18n::tr_zh_str("已清空屏幕标注笔迹"),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Switch::new("annotator-enabled-sw")
                                    .checked(enabled)
                                    .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                        let dom = this
                                            .domains
                                            .entry("screenAnnotator".into())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "enabled", json!(*next));
                                        this.invoke_host_action(
                                            "screenAnnotator.updateSettings",
                                            json!({ "enabled": *next }),
                                            if *next {
                                                i18n::tr_zh_str("已启用屏幕实时画图与标注")
                                            } else {
                                                i18n::tr_zh_str("已停用屏幕实时画图与标注")
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .when(enabled, |card| {
                card.child(flat_divider(pal))
                    // 1. 默认画笔工具选择行
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_str("默认起手绘图工具")),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(ANNOTATOR_DEFAULT_TOOLS.iter().map(|(tid, label, icon)| {
                                        let tid = *tid;
                                        let active = cur_tool == tid;
                                        let label_i = i18n::tr_zh_str(label);
                                        let label_toast = label_i.clone();
                                        div()
                                            .id(SharedString::from(format!("annotator-tool-{tid}")))
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .cursor_pointer()
                                            .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                            .border(px(if active { 1.5 } else { 1.0 }))
                                            .border_color(if active { pal.accent } else { pal.border_hairline })
                                            .hover(move |s| s.border_color(pal.accent_border))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("screenAnnotator".into())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "defaultTool", json!(tid));
                                                this.invoke_host_action(
                                                    "screenAnnotator.updateSettings",
                                                    json!({ "defaultTool": tid }),
                                                    i18n::tr_zh_fmt_str(
                                                        "已设置屏幕画图默认工具为「{{name}}」",
                                                        &[("name", &label_toast)],
                                                    ),
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                h_dir()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(lucide_svg(icon, 13.5).text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child(label_i),
                                                    ),
                                            )
                                    })),
                            ),
                    )
                    // 2. 6 款高对比演示色 + 默认线宽档位
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("默认演示配色 (画板内按 R/B/Y/G/O/W 秒切)")),
                                    )
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(8.0))
                                            .flex_wrap()
                                            .children(ANNOTATOR_COLOR_PRESETS.iter().map(|(hex, cname, key)| {
                                                let hex = *hex;
                                                let active = cur_color == hex;
                                                let cname_i = i18n::tr_zh_str(cname);
                                                let cname_toast = cname_i.clone();
                                                let rgb_val = parse_hex_color(hex).unwrap_or(0xEF4444);
                                                div()
                                                    .id(SharedString::from(format!("annotator-color-{key}")))
                                                    .px(px(8.0))
                                                    .py(px(4.5))
                                                    .rounded(px(999.0))
                                                    .cursor_pointer()
                                                    .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                                    .border(px(if active { 1.5 } else { 1.0 }))
                                                    .border_color(if active { pal.accent } else { pal.border_hairline })
                                                    .hover(move |s| s.border_color(pal.accent_border))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let dom = this
                                                            .domains
                                                            .entry("screenAnnotator".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "defaultColor", json!(hex));
                                                        this.invoke_host_action(
                                                            "screenAnnotator.updateSettings",
                                                            json!({ "defaultColor": hex }),
                                                            i18n::tr_zh_fmt_str(
                                                                "已切换屏幕画图默认配色为「{{name}}」",
                                                                &[("name", &cname_toast)],
                                                            ),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        h_dir()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .size(px(12.0))
                                                                    .rounded(px(999.0))
                                                                    .bg(rgb(rgb_val))
                                                                    .border_1()
                                                                    .border_color(pal.border_strong),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(cname_i),
                                                            ),
                                                    )
                                            })),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("默认笔刷线宽")),
                                    )
                                    .child(segmented_track(pal).children(ANNOTATOR_STROKE_WIDTHS.iter().map(|&w| {
                                        let active = (cur_width - w).abs() < 0.6;
                                        let label = format!("{}px", w as i32);
                                        segmented_item(
                                            SharedString::from(format!("annotator-width-{}", w as i32)),
                                            label,
                                            active,
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("screenAnnotator".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "defaultStrokeWidth", json!(w));
                                            this.invoke_host_action(
                                                "screenAnnotator.updateSettings",
                                                json!({ "defaultStrokeWidth": w }),
                                                i18n::tr_zh_fmt_str(
                                                    "已设置默认线宽为 {{px}}px",
                                                    &[("px", &format!("{}", w as i32))],
                                                ),
                                                cx,
                                            );
                                        }))
                                    }))),
                            )
                            .child(
                                v_flex()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("默认文本字号")),
                                    )
                                    .child(segmented_track(pal).children(ANNOTATOR_FONT_SIZES.iter().map(|&fs| {
                                        let active = (cur_font_size - fs).abs() < 1.5;
                                        let label = format!("{}px", fs as i32);
                                        segmented_item(
                                            SharedString::from(format!("annotator-fontsize-{}", fs as i32)),
                                            label,
                                            active,
                                            26.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("screenAnnotator".into())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "defaultFontSize", json!(fs));
                                            this.invoke_host_action(
                                                "screenAnnotator.updateSettings",
                                                json!({ "defaultFontSize": fs }),
                                                i18n::tr_zh_fmt_str(
                                                    "已设置默认文本字号为 {{px}}px",
                                                    &[("px", &format!("{}", fs as i32))],
                                                ),
                                                cx,
                                            );
                                        }))
                                    }))),
                            ),
                    )
                    // 3. 退出保留策略 + 数位板压感 + 浮动工具栏开关
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("再次按热键收起行为")),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    "annotator-exit-clear",
                                                    i18n::tr_zh_str("清空并退出"),
                                                    cur_exit != "keep",
                                                    26.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("screenAnnotator".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "exitBehavior", json!("clear"));
                                                    this.invoke_host_action(
                                                        "screenAnnotator.updateSettings",
                                                        json!({ "exitBehavior": "clear" }),
                                                        i18n::tr_zh_str("收起画板时将自动清空笔迹并释放资源"),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    "annotator-exit-keep",
                                                    i18n::tr_zh_str("保留穿透显示"),
                                                    cur_exit == "keep",
                                                    26.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("screenAnnotator".into())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "exitBehavior", json!("keep"));
                                                    this.invoke_host_action(
                                                        "screenAnnotator.updateSettings",
                                                        json!({ "exitBehavior": "keep" }),
                                                        i18n::tr_zh_str("收起画板时将保留标注并进入鼠标穿透态"),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(14.0))
                                    .flex_wrap()
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("数位板压感笔锋")),
                                            )
                                            .child(
                                                Switch::new("annotator-pressure-sw")
                                                    .checked(pen_pressure)
                                                    .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                                        let dom = this
                                                            .domains
                                                            .entry("screenAnnotator".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "enablePenPressure", json!(*next));
                                                        this.invoke_host_action(
                                                            "screenAnnotator.updateSettings",
                                                            json!({ "enablePenPressure": *next }),
                                                            if *next {
                                                                i18n::tr_zh_str("已开启数位板压感笔锋支持")
                                                            } else {
                                                                i18n::tr_zh_str("已关闭数位板压感笔锋支持")
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("显示磨砂黑浮动工具栏")),
                                            )
                                            .child(
                                                Switch::new("annotator-toolbar-sw")
                                                    .checked(show_toolbar)
                                                    .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                                        let dom = this
                                                            .domains
                                                            .entry("screenAnnotator".into())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "showToolbar", json!(*next));
                                                        this.invoke_host_action(
                                                            "screenAnnotator.updateSettings",
                                                            json!({ "showToolbar": *next }),
                                                            if *next {
                                                                i18n::tr_zh_str("已开启画板浮动工具栏")
                                                            } else {
                                                                i18n::tr_zh_str("已隐藏画板浮动工具栏")
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    // 4. 极客快捷键微晶提示条
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_combo(&annotator_shortcut, pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("呼出/收起")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_cap("1-8", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("切工具")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_cap("T", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("文本备注")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_cap("Tab", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("穿透/画图")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_cap("Shift", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("45度/等比锁定")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_cap("E", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("清屏")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(kbd_cap("Esc", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("强制退出")),
                                    ),
                            ),
                    )
            })
    }
}

fn extract_spotlight_rpc_error(val: &Value) -> Option<String> {
    if let Some(err) = val.get("error") {
        if let Some(s) = err.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        let code = err.get("code").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let msg = err
            .get("message")
            .or_else(|| err.get("errorMessage"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (code, msg) {
            (Some(c), Some(m)) if !m.contains(c) => return Some(format!("{c}: {m}")),
            (Some(_), Some(m)) => return Some(m.to_string()),
            (Some(c), None) => return Some(c.to_string()),
            (None, Some(m)) => return Some(m.to_string()),
            (None, None) => {}
        }
    }
    let top_code = val.get("errorCode").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let top_msg = val.get("errorMessage").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    match (top_code, top_msg) {
        (Some(c), Some(m)) if !m.contains(c) => Some(format!("{c}: {m}")),
        (Some(_), Some(m)) => Some(m.to_string()),
        (Some(c), None) => Some(c.to_string()),
        (None, Some(m)) => Some(m.to_string()),
        (None, None) => None,
    }
}

fn build_spotlight_action_toast_payload(resp: &Value, ok_toast: &str) -> (bool, Value) {
    let err_raw = extract_spotlight_rpc_error(resp);
    let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(true)
        && err_raw.is_none()
        && resp.get("error").is_none();
    if ok {
        (true, json!({ "toast": ok_toast, "isError": false }))
    } else {
        let raw = err_raw.unwrap_or_else(|| "spotlight.updateSettings failed".to_string());
        let toast = friendly_backend_error(&raw);
        (false, json!({ "toast": toast, "isError": true, "rawError": raw }))
    }
}

#[cfg(test)]
mod spotlight_action_toast_tests {
    use super::*;

    #[test]
    fn action_toast_extracts_structured_string_and_top_level_errors() {
        let (ok, p_ok) = build_spotlight_action_toast_payload(&json!({ "success": true }), "Done");
        assert!(ok);
        assert_eq!(p_ok["isError"], json!(false));
        assert_eq!(p_ok["toast"], json!("Done"));

        let (ok_str, p_str) =
            build_spotlight_action_toast_payload(&json!({ "error": "E_POLICY_LOCKED" }), "Done");
        assert!(!ok_str);
        assert_eq!(p_str["isError"], json!(true));
        assert_eq!(p_str["rawError"], json!("E_POLICY_LOCKED"));
        assert!(!p_str["toast"].as_str().unwrap_or("").is_empty());

        let (ok_obj, p_obj) = build_spotlight_action_toast_payload(
            &json!({ "success": false, "error": { "code": "E_GUI_ONLY_PROTECTED", "message": "desktop only" } }),
            "Done",
        );
        assert!(!ok_obj);
        assert_eq!(p_obj["isError"], json!(true));
        assert_eq!(p_obj["rawError"], json!("E_GUI_ONLY_PROTECTED: desktop only"));

        let (ok_top, p_top) = build_spotlight_action_toast_payload(
            &json!({ "errorCode": "E_RATE_LIMITED", "errorMessage": "slow down" }),
            "Done",
        );
        assert!(!ok_top);
        assert_eq!(p_top["isError"], json!(true));
        assert_eq!(p_top["rawError"], json!("E_RATE_LIMITED: slow down"));
    }
}
