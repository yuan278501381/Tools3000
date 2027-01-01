use super::*;

/// 数据驱动材质缩略预览条（标准尺寸 26px，零材质枚举硬编码；新增材质仅需在 `theme_bridge::MATERIAL_PRESETS` 注册）
pub fn material_preview_swatch(spec: &MaterialSpec, is_dark: bool, pal: GpuiPalette) -> Div {
    material_preview_swatch_sized(spec, is_dark, 26.0, 5.0, pal)
}

/// 自定义尺寸的材质缩略预览条（顶栏紧凑浮卡 18px / 系统设置页标准卡 26px 单一事实源复用）
pub fn material_preview_swatch_sized(
    spec: &MaterialSpec,
    is_dark: bool,
    height_px: f32,
    radius_px: f32,
    pal: GpuiPalette,
) -> Div {
    let sw = spec.preview_swatch_spec;
    let sp = if is_dark { sw.dark } else { sw.light };
    let compact = height_px <= 20.0;
    let pad = if compact { 2.5 } else { 3.0 };
    let inner_r = if compact { 2.0 } else { 3.0 };
    let sidebar_w = if compact { 12.0 } else { 17.0 };

    let border_col = if sp.border_alpha == 0 {
        pal.border_hairline
    } else {
        hex_alpha(sp.border_hex, sp.border_alpha)
    };
    let sidebar_bg = hex_alpha(sp.sidebar_hex, sp.sidebar_alpha);
    let card_bg = hex_alpha(sp.card_hex, sp.card_alpha);

    let mut shell = h_flex()
        .relative()
        .h(px(height_px))
        .w_full()
        .rounded(px(radius_px))
        .overflow_hidden()
        .border_1()
        .border_color(border_col);

    if sp.bg_start_hex != sp.bg_end_hex {
        shell = shell.bg(linear_gradient(
            sp.gradient_angle_deg as f32,
            linear_color_stop(calibrated_rgb(sp.bg_start_hex), 0.0),
            linear_color_stop(calibrated_rgb(sp.bg_end_hex), 1.0),
        ));
    } else {
        shell = shell.bg(calibrated_rgb(sp.bg_start_hex));
    }

    if sw.has_frosted_grain || matches!(sw.kind, MaterialSwatchKind::FrostedGlass) {
        if sp.glow_a_alpha > 0 {
            shell = shell.child(
                div()
                    .absolute()
                    .left(px(if compact { 5.0 } else { 8.0 }))
                    .top(px(-2.0))
                    .size(px(if compact { 16.0 } else { 22.0 }))
                    .rounded(px(99.0))
                    .bg(hex_alpha(sp.glow_a_hex, sp.glow_a_alpha)),
            );
        }
        if sp.glow_b_alpha > 0 {
            shell = shell.child(
                div()
                    .absolute()
                    .right(px(if compact { 6.0 } else { 10.0 }))
                    .bottom(px(-3.0))
                    .size(px(if compact { 15.0 } else { 20.0 }))
                    .rounded(px(99.0))
                    .bg(hex_alpha(sp.glow_b_hex, sp.glow_b_alpha)),
            );
        }
        if sw.has_frosted_grain {
            // 极轻微晶磨砂点阵高光（零材质枚举分支，表达毛玻璃折射层次）
            let grain_col = if is_dark {
                hsla(0.0, 0.0, 1.0, 0.16)
            } else {
                hsla(0.0, 0.0, 1.0, 0.55)
            };
            for &(gx, gy) in &[(10.0_f32, 4.0_f32), (26.0, 10.0), (44.0, 5.0)] {
                shell = shell.child(
                    div()
                        .absolute()
                        .left(px(gx))
                        .top(px(gy))
                        .size(px(1.5))
                        .rounded(px(99.0))
                        .bg(grain_col),
                );
            }
        }
    }

    let inner = match sw.kind {
        MaterialSwatchKind::AmbientGradient if !compact => h_flex()
            .relative()
            .size_full()
            .p(px(pad + 0.5))
            .gap(px(pad))
            .child(
                div()
                    .w(px(sidebar_w - 2.0))
                    .h_full()
                    .rounded(px(inner_r))
                    .bg(sidebar_bg),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(inner_r))
                    .bg(card_bg),
            ),
        _ => h_flex()
            .relative()
            .size_full()
            .p(px(pad))
            .gap(px(pad))
            .child(
                div()
                    .w(px(sidebar_w))
                    .h_full()
                    .rounded(px(inner_r))
                    .bg(sidebar_bg),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(inner_r))
                    .bg(card_bg),
            ),
    };

    shell.child(inner)
}

/// Tools3000 官方 3D 折带 T 标志 (T-Ribbon Color Vector · 1:1 复刻 resources/logo.svg)
///
/// 采用 GPUI 原生 GPU 矢量 `PathBuilder::fill` 在 64×64 坐标系按画家顺序精确绘制 3 枚折面：
///   1. 基础轮廓体 `#F15B42`
///   2. 顶部受光高亮切面 `#FF8B62`
///   3. 竖干折影切面 `#D64132`
///
/// 任意字号与 100%~300% 高分屏下均具备数学级无损锐度，绝不使用字母方块占位。
pub fn tools3000_brand_logo(size_px: f32) -> Div {
    const BASE_BODY: &[(f32, f32)] = &[
        (3.0, 11.0),
        (48.0, 3.0),
        (61.0, 15.0),
        (43.0, 23.0),
        (39.0, 56.0),
        (23.0, 62.0),
        (27.0, 27.0),
        (5.0, 30.0),
    ];
    const TOP_FACET: &[(f32, f32)] = &[
        (3.0, 11.0),
        (48.0, 3.0),
        (61.0, 15.0),
        (16.0, 23.0),
    ];
    const STEM_FACET: &[(f32, f32)] = &[
        (27.0, 27.0),
        (43.0, 23.0),
        (39.0, 56.0),
        (23.0, 62.0),
    ];

    div()
        .size(spx(size_px))
        .flex_shrink_0()
        .child(
            canvas(
                |_bounds, _w, _cx| (),
                move |bounds: Bounds<Pixels>, _, window, _cx| {
                    let x0 = f32::from(bounds.origin.x);
                    let y0 = f32::from(bounds.origin.y);
                    let w = f32::from(bounds.size.width).max(1.0);
                    let h = f32::from(bounds.size.height).max(1.0);

                    let mut paint_poly = |pts: &[(f32, f32)], hex: u32| {
                        let mut pb = PathBuilder::fill();
                        for (i, &(vx, vy)) in pts.iter().enumerate() {
                            let pt = point(px(x0 + (vx / 64.0) * w), px(y0 + (vy / 64.0) * h));
                            if i == 0 {
                                pb.move_to(pt);
                            } else {
                                pb.line_to(pt);
                            }
                        }
                        pb.close();
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, Hsla::from(rgb(hex)));
                        }
                    };

                    paint_poly(BASE_BODY, 0xF15B42);
                    paint_poly(TOP_FACET, 0xFF8B62);
                    paint_poly(STEM_FACET, 0xD64132);
                },
            )
            .size_full(),
        )
}

/// 关于页 / 品牌名片卡专用精雕玻璃底座 + 官方 T-Ribbon 矢量徽标（1:1 对标 WebView2 AboutPage）
pub fn tools3000_brand_logo_framed(pal: GpuiPalette, frame_px: f32, logo_px: f32) -> Div {
    let frame_bg = if pal.dark {
        Hsla::from(rgb(0x1E222D))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };
    div()
        .size(spx(frame_px))
        .flex_shrink_0()
        .rounded(spx((frame_px * 0.24).clamp(8.0, 14.0)))
        .bg(frame_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .shadow(pill_shadows(pal.dark))
        .flex()
        .items_center()
        .justify_center()
        .child(tools3000_brand_logo(logo_px))
}

/// 克制单色官方 Lucide 导航图标（未选中静谧中性灰，选中精致宝石强调色）
pub fn mono_nav_icon(lucide_name: &str, active: bool, pal: GpuiPalette, size_px: f32) -> Div {
    div()
        .size(spx(size_px + 3.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            lucide_svg(lucide_name, scale_dim(size_px)).text_color(if active {
                pal.accent_text
            } else {
                pal.text_muted
            }),
        )
}

/// 语义态微晶 SVG 图标（用于搜索结果文件类型分流，自动接入 Per-Monitor Windows ICC 色彩校准）
pub fn svg_squircle(lucide_name: &str, tint_hex: u32, dark: bool, box_px: f32, icon_px: f32) -> Div {
    let bg = hex_alpha(tint_hex, if dark { 0x1E } else { 0x10 });
    let border = hex_alpha(tint_hex, if dark { 0x34 } else { 0x20 });
    let fg = crate::theme_bridge::calibrated_rgb(tint_hex);
    div()
        .size(spx(box_px))
        .rounded(spx(R_CONTROL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(lucide_svg(lucide_name, scale_dim(icon_px)).text_color(fg))
}

/// 雕塑级精致分组卡片（r_10 + 纯净/半透白瓷平面 + 轻细描边 + 轻盈空气影）
pub fn elevated_card(pal: GpuiPalette) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(R_CARD))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .shadow(card_shadows_for_palette(pal))
}

/// 嵌入式纸张画布（嵌于云母 / 亚克力 / 白瓷 / 曜石外框内的 r_10 浮起主画布）
pub fn paper_surface(pal: GpuiPalette) -> Div {
    v_flex()
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .rounded(px(R_CARD))
        .bg(pal.paper_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .shadow(card_shadows_for_palette(pal))
        .overflow_hidden()
}

/// 组内极细 1px 扁平分隔线（取代「盒中套盒」）
pub fn flat_divider(pal: GpuiPalette) -> Div {
    div().w_full().h(px(1.0)).bg(pal.divider)
}

/// Arke / Argus / OneAsr 同款中性灰分段选择器底槽（自动遵循 LTR/RTL 逻辑流）
pub fn segmented_track(pal: GpuiPalette) -> Div {
    h_dir()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(7.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .items_center()
}

/// Windows TitleBar 交互防吞噬包装器：
/// gpui-component TitleBar 将全部子节点包裹在 WindowControlArea::Drag (HTCAPTION) 内；
/// 任何顶栏按钮若未 occlude + 阻断 MouseDown 冒泡，点击会被 DefWindowProcW 拖窗模态循环吃掉导致点不动。
pub fn titlebar_clickable<E: InteractiveElement>(el: E) -> E {
    el.occlude()
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
}

/// gpui-component `TitleBar` 在 Windows 上的起始内边距（`TITLE_BAR_LEFT_PADDING = 12px`）
pub const TITLEBAR_LEFT_PAD_PX: f32 = 12.0;
/// gpui-component `TitleBar` 末端原生最小化/最大化/关闭三键总宽（`3 * 34px`）
pub const TITLEBAR_WIN_CONTROLS_W_PX: f32 = 102.0;

/// 纯函数：计算 `TitleBar::new().child(...)` 内容行的绝对安全最大宽度（逻辑像素），
/// 从数学上保证 `TITLEBAR_LEFT_PAD_PX + max_w + TITLEBAR_WIN_CONTROLS_W_PX <= viewport_w`
/// （预留 2px 亚像素抗漂移余量，极窄场景保底 160px），
/// 彻底封死 gpui-component 内部 `#bar` (`flex_shrink_0`) 将右侧 `[-][□][×]` 挤出视口！
#[inline]
pub fn compute_titlebar_safe_content_max_w(viewport_w: f32) -> f32 {
    (viewport_w - TITLEBAR_LEFT_PAD_PX - TITLEBAR_WIN_CONTROLS_W_PX - 2.0).max(160.0)
}

/// 全站 5 大 GPUI 主窗 `TitleBar` 统一防溢出安全内容行原语：
/// 显式绑定 `w_full() + max_w(compute_titlebar_safe_content_max_w(viewport_w)) + min_w_0() + overflow_hidden()`，
/// 杜绝窄窗、WinServer 1024px、高缩放倍率或德/俄/法长语种顶栏把原生关闭按钮挤出半截。
pub fn titlebar_safe_content_row(viewport_w: Pixels) -> Div {
    let safe_max_w = compute_titlebar_safe_content_max_w(f32::from(viewport_w));
    h_dir()
        .w_full()
        .max_w(px(safe_max_w))
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .justify_between()
}

/// 中性灰白分段项（激活态纯白/微抬面 + 极轻 1px 贴地影，内置防标题栏 HTCAPTION 吞噬保护）
pub fn segmented_item(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    active: bool,
    height_px: f32,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let el = titlebar_clickable(
        div()
            .id(id)
            .h(spx(height_px))
            .px(spx(11.0))
            .flex_shrink_0()
            .rounded(spx(5.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(fpx(TYPE_BODY))
            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(if active { pal.text_primary } else { pal.text_secondary }),
    );

    if active {
        el.bg(pal.control_active)
            .border_1()
            .border_color(pal.border_hairline)
            .shadow(pill_shadows(pal.dark))
            .child(label.into())
    } else {
        el.hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
            .child(label.into())
    }
}

/// Argus 标杆底部 24px 极细状态栏容器（低噪点展示在线态、权限、引擎与内存，支持 RTL 逻辑镜像）
pub fn desktop_status_bar(pal: GpuiPalette) -> Div {
    h_dir()
        .w_full()
        .h(spx(STATUSBAR_H))
        .flex_shrink_0()
        .px(spx(12.0))
        .bg(pal.status_bar_bg)
        .border_t_1()
        .border_color(pal.border_hairline)
        .items_center()
        .justify_between()
        .text_size(fpx(TYPE_CAPTION))
        .text_color(pal.text_muted)
}

/// 分组眉标（大卡片上方简洁克制的区块标题，自动按语言方向逻辑起始对齐）
pub fn section_heading(title: impl Into<String>, pal: GpuiPalette) -> Div {
    div()
        .w_full()
        .px(spx(2.0))
        .type_caption_strong()
        .text_start_dir()
        .text_color(pal.text_muted)
        .child(title.into())
}

/// 克制静谧状态胶囊（用于卡片内联状态指示，零过度饱和，支持 RTL）
pub fn status_pill(dot_color: Hsla, text: impl Into<String>, pal: GpuiPalette) -> Div {
    h_dir()
        .px(spx(8.5))
        .py(spx(2.5))
        .flex_shrink_0()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(spx(5.5))
        .items_center()
        .child(div().size(spx(6.0)).flex_shrink_0().rounded(px(999.0)).bg(dot_color))
        .child(
            div()
                .type_caption()
                .tabular_nums()
                .whitespace_nowrap()
                .text_color(pal.text_secondary)
                .child(text.into()),
        )
}

/// 带 30fps 呼吸脉动光点的轻量状态胶囊（支持 RTL）
pub fn pulsing_status_pill(
    anim_id: impl Into<ElementId>,
    dot_color: Hsla,
    text: impl Into<String>,
    pal: GpuiPalette,
) -> Div {
    h_dir()
        .px(spx(8.5))
        .py(spx(2.5))
        .flex_shrink_0()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(spx(5.5))
        .items_center()
        .child(
            div().size(spx(6.5)).flex_shrink_0().rounded(px(999.0)).bg(dot_color).with_animation(
                anim_id,
                Animation::new(Duration::from_millis(1800))
                    .repeat()
                    .with_max_fps(30.0)
                    .with_easing(pulsating_between(0.40, 1.0)),
                |el, alpha| el.opacity(alpha),
            ),
        )
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.text_secondary)
                .child(text.into()),
        )
}

/// 120ms 轻盈滑入微动画容器（用于可滚动内容区，严禁锁定高度以免裁切顶部）
pub fn animated_page_enter(anim_id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div().w_full().min_w_0().flex_shrink_0().child(content).relative().with_animation(
        anim_id,
        Animation::new(Duration::from_millis(120)).with_easing(ease_out_cubic),
        |el, delta| el.top(px(4.0 * (1.0 - delta))).opacity(0.45 + 0.55 * delta),
    )
}

/// 满窗悬浮弹窗入场微动画容器（用于托盘菜单、超级面板等无边框浮层）
pub fn animated_popup_enter(anim_id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div().size_full().child(content).relative().with_animation(
        anim_id,
        Animation::new(Duration::from_millis(110)).with_easing(ease_out_cubic),
        |el, delta| el.top(px(4.0 * (1.0 - delta))).opacity(0.55 + 0.45 * delta),
    )
}

/// 全局统一高辨识度「快速清空微晶胶囊」：彻底告别 Input 默认隐身细弱小叉（支持多语言与 RTL）
/// - `label = Some("清空")`：主搜索栏圆角胶囊（饱满 x 图标 + 清空标签，悬停柔和警示高亮）；
/// - `label = None`：侧栏/浮层搜索框紧凑圆形微晶胶囊（22×22px 清晰底色 + 1px 描边）。
pub fn clear_search_capsule(
    id: impl Into<ElementId>,
    label: Option<&str>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let hover_bg = hex_alpha(0xEF4444, if pal.dark { 0x2A } else { 0x18 });
    let hover_border = hex_alpha(0xEF4444, if pal.dark { 0x66 } else { 0x52 });
    let icon_col = pal.text_primary;
    let base = h_dir()
        .id(id)
        .flex_shrink_0()
        .rounded(px(99.0))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_strong)
        .text_color(pal.text_primary)
        .hover(move |s| s.bg(hover_bg).border_color(hover_border).text_color(pal.danger));

    if let Some(txt) = label {
        let localized = if txt == "清空" {
            i18n::t_or("common.clear", "清空", "Clear")
        } else {
            i18n::tr_zh(txt)
        };
        base.h(spx(26.0))
            .px(spx(10.0))
            .gap(spx(4.5))
            .child(lucide_svg("x", scale_dim(12.5)).text_color(icon_col))
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .text_color(icon_col)
                    .child(localized),
            )
    } else {
        base.size(spx(22.0))
            .child(lucide_svg("x", scale_dim(12.0)).text_color(icon_col))
    }
}

/// 极净扁平信息卡底座（告别大面积彩色渐变轰炸，改为纯净纸面 + 1px 细线）
pub fn gradient_hero_card(pal: GpuiPalette) -> Div {
    div()
        .p(spx(16.0))
        .rounded(spx(R_CARD))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_subtle)
}

/// 将 Button 图标绑定到内置 24x24 官方 Lucide SVG（全站按钮图标唯一事实源）
pub fn t3k_btn_icon(name: &str) -> Icon {
    Icon::empty().path(t3k_icon_path(name))
}

/// Calm Technology 瑞士 5.5px 全圆角语义微点胶囊（Linear / Apple 级轻盈静谧胶囊，支持 RTL）
pub fn calm_dot_badge(text: impl Into<String>, dot_color: Hsla, pal: GpuiPalette) -> Div {
    h_dir()
        .px(spx(8.5))
        .py(spx(1.5))
        .gap(spx(5.0))
        .items_center()
        .flex_shrink_0()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .child(div().size(spx(5.5)).rounded(px(999.0)).flex_shrink_0().bg(dot_color))
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.text_secondary)
                .child(text.into()),
        )
}

/// 紧凑单行全圆角语义微标签胶囊（Calm Technology 瑞士微点模式：中性沉降微灰底 + 炭黑字，杜绝满屏高饱和蓝膏药）
pub fn micro_tag(text: impl Into<String>, accent: bool, pal: GpuiPalette) -> Div {
    let label = text.into();
    if accent {
        calm_dot_badge(label, pal.accent, pal)
    } else {
        div()
            .px(spx(8.0))
            .py(spx(1.5))
            .flex_shrink_0()
            .rounded(px(999.0))
            .bg(pal.control_track)
            .border_1()
            .border_color(pal.border_hairline)
            .type_caption()
            .tabular_nums()
            .whitespace_nowrap()
            .text_color(pal.text_secondary)
            .child(label)
    }
}

/// 柔和语义告警/提示横幅（info / warning / danger，支持 RTL 与长语种自动折行）
pub fn notice_banner(
    icon_name: &str,
    tone: Hsla,
    title: impl Into<String>,
    desc: impl Into<String>,
    pal: GpuiPalette,
) -> Div {
    let title_s = title.into();
    let desc_s = desc.into();
    h_dir()
        .w_full()
        .min_w_0()
        .px(spx(12.0))
        .py(spx(9.5))
        .rounded(spx(R_CARD))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(tone)
        .gap(spx(9.0))
        .items_start()
        .child(
            div()
                .pt(spx(1.5))
                .flex_shrink_0()
                .child(lucide_svg(icon_name, scale_dim(14.5)).text_color(tone)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .items_start_dir()
                .gap(spx(2.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(title_s),
                )
                .when(!desc_s.is_empty(), |c| {
                    c.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .line_height(lh_caption_px())
                            .text_color(pal.text_secondary)
                            .child(desc_s),
                    )
                }),
        )
}

// ═════════════════════════════════════════════════════════════════════════════
// 全局可复用「列宽/容器截断自动悬停全文 Tooltip」原语家族 (SSOT)
// ═════════════════════════════════════════════════════════════════════════════

/// 估算混合中英文字符串在给定字号下的物理渲染宽度 (DIP)。
/// 区分全角 CJK/全角标点 (~1.02em)、宽 ASCII 大写/数字 (~0.64em)、常规小写 (~0.56em) 与窄标点 (~0.36em)，
/// 用于在列宽已知的表格单元格中精确判定是否触发截断，避免未截断列频繁弹出冗余 Tooltip 打扰视线。
pub fn estimate_text_display_width_px(text: &str, font_size_px: f32) -> f32 {
    let mut units = 0.0_f32;
    for ch in text.chars() {
        let w = if ch.is_ascii() {
            match ch {
                ' ' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' | 'i' | 'l' | 'I' | 't' | 'f'
                | 'j' | 'r' | '(' | ')' | '[' | ']' | '/' | '\\' => 0.38,
                'W' | 'M' | 'Q' | 'G' | 'O' | 'D' | '@' | '%' | '#' | '&' => 0.80,
                'A'..='Z' | '0'..='9' | 'm' | 'w' => 0.64,
                _ => 0.56,
            }
        } else if ('\u{2E80}'..='\u{9FFF}').contains(&ch)
            || ('\u{F900}'..='\u{FAFF}').contains(&ch)
            || ('\u{FF00}'..='\u{FFEF}').contains(&ch)
            || ('\u{3000}'..='\u{30FF}').contains(&ch)
            || ('\u{AC00}'..='\u{D7AF}').contains(&ch)
        {
            1.02
        } else {
            0.78
        };
        units += w;
    }
    units * font_size_px.max(10.0)
}

/// 判定给定文本在目标可用宽度内是否可能因列宽/容器宽受限而被截断（含 4px 安全裕量）。
#[inline]
pub fn is_text_likely_truncated(text: &str, available_w_px: f32, font_size_px: f32) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if available_w_px <= 8.0 {
        return true;
    }
    estimate_text_display_width_px(trimmed, font_size_px) > (available_w_px - 4.0)
}

/// 通用截断文本容器（适用于弹性布局中未显式给出像素列宽的窄列/路径/规则摘要/卡片标题）：
/// 自动附加 `.min_w_0().truncate()`，并在文本非空且存在截断风险时挂载悬停全文 Tooltip。
pub fn truncated_text_with_tooltip(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    font_size_px: f32,
    weight: FontWeight,
    color: Hsla,
) -> Stateful<Div> {
    let sz = scale_font(quantize_type_size(font_size_px));
    let safe_weight = if weight.0 < WEIGHT_BODY.0 {
        WEIGHT_BODY
    } else {
        weight
    };
    let full = text.into();
    let show_tip = estimate_text_display_width_px(&full, sz) > scale_dim(108.0);
    let tip = full.clone();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_start_dir()
        .text_size(px(sz))
        .font_weight(safe_weight)
        .text_color(color)
        .when(show_tip, move |el| {
            let t = tip.clone();
            el.tooltip(move |w, cx| Tooltip::new(t.clone()).build(w, cx))
        })
        .child(full)
}

/// 精确列宽自适应截断文本单元（专供 Everything 搜索表格等精确已知列宽场景）：
/// 仅当估算文本宽度超过 `available_w_px` 时才挂载全文悬停 Tooltip；用户拖窄列宽瞬间激活、拖宽后静默。
pub fn auto_tooltip_cell_text(
    id: impl Into<ElementId>,
    text: impl Into<String>,
    available_w_px: f32,
    font_size_px: f32,
    weight: FontWeight,
    color: Hsla,
) -> Stateful<Div> {
    let sz = scale_font(quantize_type_size(font_size_px));
    let safe_weight = if weight.0 < WEIGHT_BODY.0 {
        WEIGHT_BODY
    } else {
        weight
    };
    let full = text.into();
    let truncated = is_text_likely_truncated(&full, available_w_px, sz);
    let tip = full.clone();
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .truncate()
        .text_start_dir()
        .text_size(px(sz))
        .font_weight(safe_weight)
        .text_color(color)
        .when(truncated, move |el| {
            let t = tip.clone();
            el.tooltip(move |w, cx| Tooltip::new(t.clone()).build(w, cx))
        })
        .child(full)
}

/// 修饰器：为带自定义子节点（如双色搜索高亮文本）的已知列宽单元格自动按需挂载截断悬停全文 Tooltip。
pub fn wrap_truncated_cell_tooltip(
    id: impl Into<ElementId>,
    full_text: impl Into<String>,
    available_w_px: f32,
    font_size_px: f32,
    inner: impl IntoElement,
) -> Stateful<Div> {
    let full = full_text.into();
    let sz = scale_font(quantize_type_size(font_size_px));
    let truncated = is_text_likely_truncated(&full, available_w_px, sz);
    let tip = full.clone();
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .when(truncated, move |el| {
            let t = tip.clone();
            el.tooltip(move |w, cx| Tooltip::new(t.clone()).build(w, cx))
        })
        .child(inner)
}

// ─────────────────────────────────────────────────────────────────────────────
// 全站统一「真实物理比例阳极氧化铝合金微晶显示器」可视化组件 (SSOT)
// 供窗口管理 SnapZones、屏幕触发角、按键回显 6 方位舞台统一复用，按实际屏幕纵横比渲染
// ─────────────────────────────────────────────────────────────────────────────

/// 按真实物理分辨率 `(phys_w, phys_h)` 在 `(max_w, max_h)` 包围盒内严格等比缩放虚拟显示器内屏尺寸：
/// - 完整支持 16:10 (3456×2160)、16:9 (1920×1080)、3:2 (2880×1920)、4:3、21:9 (3440×1440)、
///   32:9 超宽带鱼屏 (5120×1440) 与 9:16 / 10:16 竖屏副屏；
/// - 仅在物理数据异常 (0) 时默认回退 16:9，并以合理夹紧防极端比例压扁或溢出。
pub fn compute_monitor_mockup_size(
    phys_w: u32,
    phys_h: u32,
    max_w: f32,
    max_h: f32,
) -> (f32, f32) {
    let raw_aspect = if phys_w > 0 && phys_h > 0 {
        phys_w as f32 / phys_h as f32
    } else {
        16.0 / 9.0
    };
    let aspect = raw_aspect.clamp(0.45, 3.6);
    let safe_max_w = max_w.max(120.0);
    let safe_max_h = max_h.max(100.0);

    let mut w = safe_max_w;
    let mut h = w / aspect;
    if h > safe_max_h {
        h = safe_max_h;
        w = h * aspect;
    }
    (w.round(), h.round())
}

/// 将真实物理分辨率映射为人类一眼读懂的比例标识（如 `16:10`、`16:9`、`21:9 超宽`、`9:16 竖屏`）
pub fn format_monitor_aspect_badge(phys_w: u32, phys_h: u32) -> String {
    if phys_w == 0 || phys_h == 0 {
        return "16:9".to_string();
    }
    let r = phys_w as f32 / phys_h as f32;
    let is_portrait = phys_h > phys_w;
    let norm = if is_portrait { 1.0 / r } else { r };
    let base = if (norm - 32.0 / 9.0).abs() <= 0.18 {
        "32:9"
    } else if (norm - 21.0 / 9.0).abs() <= 0.14 {
        "21:9"
    } else if (norm - 16.0 / 9.0).abs() <= 0.06 {
        "16:9"
    } else if (norm - 16.0 / 10.0).abs() <= 0.06 {
        "16:10"
    } else if (norm - 3.0 / 2.0).abs() <= 0.05 {
        "3:2"
    } else if (norm - 4.0 / 3.0).abs() <= 0.06 {
        "4:3"
    } else if (norm - 5.0 / 4.0).abs() <= 0.05 {
        "5:4"
    } else {
        return if is_portrait {
            let portrait = i18n::t_or_str("", "竖屏", "Portrait");
            format!("1:{norm:.2} {portrait}")
        } else {
            format!("{norm:.2}:1")
        };
    };
    if is_portrait {
        let portrait = i18n::t_or_str("", "竖屏", "Portrait");
        let mut parts = base.split(':');
        if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
            return format!("{b}:{a} {portrait}");
        }
        format!("{base} {portrait}")
    } else {
        base.to_string()
    }
}

/// 全站统一「阳极氧化铝合金显示器」几何单一事实源（外框圆角 - 边框厚度 = 屏幕同心内圆角）
pub const MONITOR_BEZEL_OUTER_RADIUS: f32 = 12.0;
pub const MONITOR_BEZEL_PADDING: f32 = 4.5;
pub const MONITOR_SCREEN_INNER_RADIUS: f32 = MONITOR_BEZEL_OUTER_RADIUS - MONITOR_BEZEL_PADDING;
pub const MONITOR_TASKBAR_HEIGHT: f32 = 10.0;

/// 全站统一「超窄边阳极氧化铝合金微晶显示器」外壳（含仿真 Win11 底部任务栏、双段纤细金属立柱与椭圆形底座）：
/// - 调用方只需提供真实比例的 `(screen_w, screen_h)` 及工作区内容 `screen_body`（自动位于底部 10px 仿真任务栏上方）；
/// - 屏幕内框与顶部工作区 / 底部任务栏均严格对齐 `MONITOR_SCREEN_INNER_RADIUS`（`7.5px` 同心圆角），彻底杜绝 GPUI 直角溢出外框；
/// - 可选底部轻注脚 `caption`（如 `主显示器 · 3456×2160 (16:10)`）。
pub fn aluminum_monitor_mockup(
    screen_w: f32,
    screen_h: f32,
    caption: Option<String>,
    screen_body: impl IntoElement,
    pal: GpuiPalette,
) -> Div {
    let stand_neck_w = (screen_w * 0.085).clamp(28.0, 42.0);
    let stand_base_w = (screen_w * 0.25).clamp(84.0, 128.0);
    let usable_h = (screen_h - MONITOR_TASKBAR_HEIGHT).max(60.0);

    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .py(px(4.0))
        .items_center()
        .child(
            // 超窄 4.5px 阳极氧化深钛铝合金外框
            div()
                .p(px(MONITOR_BEZEL_PADDING))
                .rounded(px(MONITOR_BEZEL_OUTER_RADIUS))
                .bg(if pal.dark {
                    rgb(0x272B36)
                } else {
                    rgb(0x333947)
                })
                .border_1()
                .border_color(if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.14)
                } else {
                    hex_alpha(0x18181B, 0x26)
                })
                .shadow(floating_shadows(pal.dark))
                .child(
                    div()
                        .relative()
                        .w(px(screen_w))
                        .h(px(screen_h))
                        .rounded(px(MONITOR_SCREEN_INNER_RADIUS))
                        .bg(if pal.dark {
                            rgb(0x131722)
                        } else {
                            rgb(0xEEF2F8)
                        })
                        .overflow_hidden()
                        // 屏幕工作区（显式同心顶圆角 7.5px，精确避开底部 10px 仿真任务栏）
                        .child(
                            div()
                                .relative()
                                .w(px(screen_w))
                                .h(px(usable_h))
                                .rounded_t(px(MONITOR_SCREEN_INNER_RADIUS))
                                .overflow_hidden()
                                .child(screen_body),
                        )
                        // 底部 10px 极简仿真 Windows 11 居中任务栏指示条（显式同心底圆角 7.5px）
                        .child(
                            h_flex()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(MONITOR_TASKBAR_HEIGHT))
                                .rounded_b(px(MONITOR_SCREEN_INNER_RADIUS))
                                .border_t_1()
                                .border_color(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.08)
                                } else {
                                    hex_alpha(0x0F172A, 0x14)
                                })
                                .bg(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.06)
                                } else {
                                    hex_alpha(0x0F172A, 0x0B)
                                })
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .w(px(12.0))
                                        .h(px(3.5))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(3.5))
                                        .rounded(px(99.0))
                                        .bg(pal.border_strong),
                                )
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(3.5))
                                        .rounded(px(99.0))
                                        .bg(pal.border_strong),
                                ),
                        ),
                ),
        )
        // 纤细现代金属立柱
        .child(
            div()
                .w(px(stand_neck_w))
                .h(px(7.0))
                .bg(if pal.dark {
                    rgb(0x2D3240)
                } else {
                    rgb(0x9CA3AF)
                }),
        )
        // 纤薄椭圆形金属底座
        .child(
            div()
                .w(px(stand_base_w))
                .h(px(4.5))
                .rounded(px(99.0))
                .bg(if pal.dark {
                    rgb(0x3B4252)
                } else {
                    rgb(0xB4BCC8)
                }),
        )
        .when_some(caption, |col, cap| {
            col.child(
                div()
                    .pt(spx(6.0))
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(cap),
            )
        })
}

/// 计算终章微光修饰线的内端光学峰值色（对标 CSS `color-mix(in srgb, var(--primary) 34%, var(--hairline))`）：
/// - 浅色模式：以柔和低饱和主题色相调和墨色骨架（`alpha = 0.40`），在浅瓷/云母底上温润清晰、绝不隐形；
/// - 深色模式：以高明度主题微光调和银灰骨架（`alpha = 0.44`），在曜石底上呈现丝绒微光而不刺眼。
pub fn closing_motto_rule_peak_color(pal: GpuiPalette) -> Hsla {
    if pal.dark {
        Hsla {
            h: pal.accent_text.h,
            s: (pal.accent_text.s * 0.48).clamp(0.14, 0.50),
            l: 0.72,
            a: 0.44,
        }
    } else {
        Hsla {
            h: pal.accent.h,
            s: (pal.accent.s * 0.46).clamp(0.14, 0.48),
            l: 0.48,
            a: 0.40,
        }
    }
}

/// 单侧发丝级线性渐隐修饰线（外端使用同色相 `a = 0.0` 实现零灰边电影级平滑消隐）
pub fn faded_hairline_rule(peak: Hsla, fade_in_left_to_right: bool) -> Div {
    let outer = Hsla { a: 0.0, ..peak };
    let (from, to) = if fade_in_left_to_right {
        (outer, peak)
    } else {
        (peak, outer)
    };
    div()
        .flex_1()
        .min_w(px(36.0))
        .max_w(px(84.0))
        .h(px(1.0))
        .rounded_full()
        .bg(linear_gradient(
            90.0,
            linear_color_stop(from, 0.0),
            linear_color_stop(to, 1.0),
        ))
}

/// 书刊扉页级「左右对称微光渐隐修饰线 + 居中落款引语」可复用排版原语
pub fn closing_motto_banner(quote: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    let peak = closing_motto_rule_peak_color(pal);
    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(16.0))
        .px(px(16.0))
        .py(px(6.0))
        .child(faded_hairline_rule(peak, true))
        .child(
            div()
                .flex_shrink_0()
                .text_size(fpx(TYPE_SUBHEAD))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .child(quote.into()),
        )
        .child(faded_hairline_rule(peak, false))
}

/// 世界级 Inset Grouped 分组卡片容器（圆角纸张底 + 1px 发丝边框 + 裁剪圆角，与 macOS / Linear / Raycast 统一）
pub fn inset_grouped_card(pal: GpuiPalette) -> Div {
    v_flex()
        .w_full()
        .rounded(px(R_CARD))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .overflow_hidden()
}

/// 世界级紧凑分组开关行（左清爽标题 + 右标准 30x17 微型 Switch，彻底取代参差浅蓝底复选药丸墙）
pub fn inset_switch_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    show_top_divider: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    h_dir()
        .id(id)
        .w_full()
        .min_h(spx(33.0))
        .px(spx(10.0))
        .py(spx(5.0))
        .gap(spx(10.0))
        .items_center()
        .justify_between()
        .cursor_pointer()
        .when(show_top_divider, |r| {
            r.border_t_1().border_color(pal.border_hairline)
        })
        .hover(move |s| s.bg(pal.wash))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_start_dir()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .child(label.into()),
        )
        .child(
            h_dir()
                .flex_shrink_0()
                .w(spx(30.0))
                .h(spx(17.0))
                .p(px(2.0))
                .rounded(px(99.0))
                .items_center()
                .justify_end()
                .when(!checked, |s| s.justify_start())
                .bg(if checked {
                    pal.accent
                } else {
                    pal.control_track
                })
                .child(
                    div()
                        .size(spx(13.0))
                        .rounded(px(99.0))
                        .bg(gpui_kit::white())
                        .shadow(pill_shadows(pal.dark)),
                ),
        )
}

/// 世界级高克制中性复选格（用于多选集合网格：纯中性纸张底 + 细灰框，仅 14x14 小复选框点亮强调色，零大面积浅蓝补丁）
pub fn neutral_checkbox_tile(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    locked: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let box_border = if checked {
        pal.accent
    } else {
        pal.border_strong
    };
    h_dir()
        .id(id)
        .h(spx(29.0))
        .min_w_0()
        .px(spx(8.5))
        .gap(spx(7.0))
        .rounded(spx(R_CONTROL))
        .items_center()
        .bg(if checked {
            pal.surface_bg
        } else {
            pal.control_track
        })
        .border_1()
        .border_color(if checked {
            pal.border_subtle
        } else {
            pal.border_hairline
        })
        .when(!locked, |el| {
            el.cursor_pointer().hover(move |s| {
                s.bg(pal.surface_elevated)
                    .border_color(pal.border_strong)
            })
        })
        .when(locked, |el| el.opacity(0.72))
        .child(
            div()
                .size(spx(14.0))
                .flex_shrink_0()
                .rounded(spx(4.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(if checked {
                    pal.accent
                } else {
                    pal.surface_elevated
                })
                .border_1()
                .border_color(box_border)
                .when(checked, |b| {
                    b.child(lucide_svg("check", scale_dim(9.5)).text_color(gpui_kit::white()))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_start_dir()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if checked {
                    pal.text_primary
                } else {
                    pal.text_secondary
                })
                .child(label.into()),
        )
}

/// 紧凑实体标签右侧清除小叉按钮原语（搭配 `removable_entity_chip` 复用，全站统一进程/路径/快捷键标签流）
pub fn entity_chip_remove_btn(id: impl Into<ElementId>, pal: GpuiPalette) -> Stateful<Div> {
    div()
        .id(id)
        .size(spx(18.0))
        .flex_shrink_0()
        .rounded(px(99.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .child(lucide_svg("x", scale_dim(11.0)))
}

/// 可定制图标元素的紧凑可移除实体标签胶囊底层封装
pub fn removable_entity_chip_custom_icon(
    icon_el: AnyElement,
    label: impl Into<String>,
    is_mono: bool,
    max_width_px: f32,
    pal: GpuiPalette,
    remove_btn: Stateful<Div>,
) -> Div {
    let text = label.into();
    let display = if is_mono {
        ltr_isolate(&text).to_string()
    } else {
        text.clone()
    };
    let text_el = div()
        .min_w_0()
        .max_w(spx(max_width_px))
        .truncate()
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_primary)
        .when(is_mono, |el| el.font_family(cached_mono_font_family()))
        .child(display);

    h_dir()
        .h(spx(28.0))
        .max_w_full()
        .pl(spx(9.0))
        .pr(spx(5.0))
        .gap(spx(6.0))
        .items_center()
        .rounded(spx(R_CONTROL))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_subtle)
        .child(icon_el)
        .child(text_el)
        .child(remove_btn)
}

/// 世界级紧凑可移除实体标签胶囊（彻底取代 700~1070px 稀疏空洞列表行与原始逗号/分号拼接长输入框）
pub fn removable_entity_chip(
    icon_name: &str,
    label: impl Into<String>,
    is_mono: bool,
    max_width_px: f32,
    pal: GpuiPalette,
    remove_btn: Stateful<Div>,
) -> Div {
    let icon_el = lucide_svg(icon_name, scale_dim(12.5))
        .flex_shrink_0()
        .text_color(pal.text_muted)
        .into_any_element();
    removable_entity_chip_custom_icon(icon_el, label, is_mono, max_width_px, pal, remove_btn)
}

/// 世界级紧凑可移除实体标签胶囊（兄弟原语：支持传入真实软件图标 `AnyElement` + 内置 Tooltip 移除小叉回调）
pub fn removable_entity_chip_with_icon(
    id: impl Into<ElementId>,
    icon_el: AnyElement,
    label: impl Into<String>,
    remove_tip: impl Into<SharedString>,
    pal: GpuiPalette,
    on_remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let tip: SharedString = remove_tip.into();
    let rm_btn = entity_chip_remove_btn(id, pal)
        .when(!tip.is_empty(), move |btn| {
            let tip_c = tip.clone();
            btn.tooltip(move |w, cx| Tooltip::new(tip_c.clone()).build(w, cx))
        })
        .on_click(on_remove);
    removable_entity_chip_custom_icon(icon_el, label, true, 220.0, pal, rm_btn)
}

/// Apple / Linear 风格 Inset Grouped 标准导航行（左图标 + 主副标题 + 右侧轻量徽章与方向箭头）
#[allow(clippy::too_many_arguments)]
pub fn inset_nav_row(
    id: impl Into<ElementId>,
    icon_name: &str,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    trailing_badge: Option<SharedString>,
    show_top_divider: bool,
    external_link: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let sub: SharedString = subtitle.into();
    let arrow_icon = if external_link {
        "external-link"
    } else if i18n::is_rtl() {
        "chevron-left"
    } else {
        "chevron-right"
    };
    h_dir()
        .id(id)
        .w_full()
        .min_h(spx(46.0))
        .px(spx(14.0))
        .py(spx(9.0))
        .gap(spx(12.0))
        .items_center()
        .justify_between()
        .cursor_pointer()
        .when(show_top_divider, |r| {
            r.border_t_1().border_color(pal.border_hairline)
        })
        .hover(move |s| s.bg(pal.wash))
        .child(
            h_dir()
                .flex_1()
                .min_w_0()
                .gap(spx(10.0))
                .items_center()
                .child(
                    div()
                        .size(spx(28.0))
                        .flex_shrink_0()
                        .rounded(spx(7.0))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide_svg(icon_name, scale_dim(14.0)).text_color(pal.text_secondary)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start_dir()
                        .gap(spx(1.5))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_start_dir()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(title.into()),
                        )
                        .when(!sub.is_empty(), |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(sub),
                            )
                        }),
                ),
        )
        .child(
            h_dir()
                .flex_shrink_0()
                .gap(spx(8.0))
                .items_center()
                .when_some(trailing_badge, |row, badge| {
                    row.child(
                        div()
                            .px(spx(8.5))
                            .py(spx(2.0))
                            .rounded(px(999.0))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .tabular_nums()
                            .text_color(pal.text_secondary)
                            .child(badge),
                    )
                })
                .child(lucide_svg(arrow_icon, scale_dim(13.5)).text_color(pal.text_muted)),
        )
}

/// 通用可折叠卡片头部原语（纯净通用层，零业务反向依赖，供全站各子页面复用）：
/// - 展示 Lucide 矢量图标 + 清晰主标题 + 可选副标题 + 可选计数摘要胶囊（如 `10 项` / `22 项`） + 展开/收起箭头；
/// - 返回 `Stateful<Div>`，调用方直接链式 `.on_click(...)` 驱动自身 `ui_flags` 折叠/展开态。
pub fn collapsible_section_header(
    id: impl Into<ElementId>,
    icon_name: &str,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    count_badge: Option<SharedString>,
    expanded: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let sub = subtitle.filter(|s| !s.trim().is_empty());
    let badge = count_badge.filter(|s| !s.trim().is_empty());
    h_dir()
        .id(id)
        .w_full()
        .min_w_0()
        .min_h(spx(44.0))
        .px(spx(16.0))
        .py(spx(10.0))
        .gap(spx(10.0))
        .items_center()
        .justify_between()
        .cursor_pointer()
        .hover(move |s| s.bg(pal.wash))
        .child(
            h_dir()
                .flex_1()
                .min_w_0()
                .gap(spx(10.0))
                .items_center()
                .child(
                    div()
                        .size(spx(26.0))
                        .flex_shrink_0()
                        .rounded(spx(R_CONTROL))
                        .bg(if expanded { pal.accent_soft } else { pal.control_track })
                        .border_1()
                        .border_color(if expanded { pal.accent_border } else { pal.border_hairline })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            lucide_svg(icon_name, scale_dim(13.5)).text_color(if expanded {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            }),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start_dir()
                        .gap(spx(1.5))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title.into()),
                        )
                        .when_some(sub, |col, s| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .line_height(lh_caption_px())
                                    .text_color(pal.text_muted)
                                    .child(s),
                            )
                        }),
                ),
        )
        .child(
            h_dir()
                .flex_shrink_0()
                .gap(spx(8.0))
                .items_center()
                .when_some(badge, |row, b| {
                    row.child(
                        div()
                            .px(spx(8.0))
                            .py(spx(2.0))
                            .rounded(px(999.0))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .whitespace_nowrap()
                            .text_color(pal.text_secondary)
                            .child(b),
                    )
                })
                .child(
                    lucide_svg(
                        if expanded { "chevron-up" } else { "chevron-down" },
                        scale_dim(14.0),
                    )
                    .flex_shrink_0()
                    .text_color(pal.text_muted),
                ),
        )
}

/// 通用可折叠分区卡片原语（纯净通用层，零业务反向依赖，供全站各子页面复用）：
/// - 统一封装 `elevated_card(pal)` + `collapsible_section_header(...)` + 展开态 `flat_divider` + 子内容；
/// - 折叠态仅渲染单行标题栏与计数摘要，调用方在折叠时可直接传 `body = None` 实现零子树构建开销。
#[allow(clippy::too_many_arguments)]
pub fn collapsible_section_card(
    id: impl Into<ElementId>,
    icon_name: &str,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    count_badge: Option<SharedString>,
    expanded: bool,
    pal: GpuiPalette,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    body: Option<AnyElement>,
) -> Div {
    let header = collapsible_section_header(id, icon_name, title, subtitle, count_badge, expanded, pal)
        .on_click(on_toggle);
    elevated_card(pal)
        .child(header)
        .when(expanded, |card| {
            card.when_some(body, |c, content| c.child(flat_divider(pal)).child(content))
        })
}

/// 依赖前置父开关未开启时的分组顶部柔和引导横幅（纯净通用层，零业务反向依赖）：
/// - 彻底取代在每个受禁用子行上逐行重复贴 `需先启用 XXX` 灰色胶囊；
/// - 极度克制中性沉降微灰底 + 柔和信息图标 + 单行清晰文案，支持可选右侧一键开启按钮。
pub fn dependent_group_banner(
    id: impl Into<SharedString>,
    message: impl Into<SharedString>,
    action_label: Option<SharedString>,
    show_top_divider: bool,
    pal: GpuiPalette,
    on_action: Option<ClickCallback>,
) -> Div {
    let id_str: SharedString = id.into();
    let act_btn = action_label
        .filter(|s| !s.trim().is_empty())
        .zip(on_action)
        .map(|(lbl, cb)| {
            t3k_button(SharedString::from(format!("{id_str}-action")), lbl, BTN_H_COMPACT)
                .outline()
                .px(spx(10.0))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
        });

    h_dir()
        .w_full()
        .min_w_0()
        .px(spx(16.0))
        .py(spx(8.5))
        .gap(spx(10.0))
        .items_center()
        .justify_between()
        .bg(pal.surface_elevated)
        .when(show_top_divider, |el| {
            el.border_t_1().border_color(pal.divider)
        })
        .child(
            h_dir()
                .flex_1()
                .min_w_0()
                .gap(spx(8.0))
                .items_center()
                .child(
                    lucide_svg("info", scale_dim(13.5))
                        .flex_shrink_0()
                        .text_color(pal.text_muted),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(lh_caption_px())
                        .text_color(pal.text_secondary)
                        .child(message.into()),
                ),
        )
        .when_some(act_btn, |row, btn| row.child(btn))
}

