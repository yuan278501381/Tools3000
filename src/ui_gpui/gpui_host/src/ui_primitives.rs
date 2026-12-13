// ─────────────────────────────────────────────────────────────────────────────
// ui_primitives.rs — 『Luminous Craft 澄澈工坊』世界级原子视觉原语库
//
// 所有 GPUI 窗口（设置中心 / 全局秒搜 / Tools3000 To Do）共享此统一设计语言：
//   - 真实 GPU 双层柔和弥散投影 (BoxShadow)，让卡片拥有空间景深而非平面边框噪音；
//   - 彩色半透明 Squircle 图标徽章，赋予功能入口极高识别度与高级工业质感；
//   - 实体微晶机械键帽 (<Kbd>)，底部微厚阴影，呈现清晰物理触感；
//   - GPU 线性渐变 Hero 氛围横幅与动作流节点流水线胶囊链。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::{h_flex, v_flex, Icon, IconName};
use gpui_kit::{
    div, hsla, linear_color_stop, linear_gradient, point, px, rgb, BoxShadow, Div, FontWeight,
    Hsla, IntoElement, ParentElement as _, Styled as _,
};

use crate::theme_bridge::{hex_alpha, GpuiPalette};

/// 旗舰级浮起卡片阴影（浅色柔和空气影，深色厚重环境影）
pub fn card_shadows(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.36),
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(22.0),
                spread_radius: px(-6.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.20),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(3.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hsla(0.61, 0.35, 0.15, 0.055),
                offset: point(px(0.0), px(4.0)),
                blur_radius: px(16.0),
                spread_radius: px(-3.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.61, 0.35, 0.15, 0.035),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(2.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    }
}

/// 侧边栏选中胶囊 / 搜索焦点栏的精致微抬投影
pub fn pill_shadows(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.32),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(8.0),
            spread_radius: px(-1.0),
            inset: false,
        }]
    } else {
        vec![
            BoxShadow {
                color: hsla(0.61, 0.35, 0.15, 0.07),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(-1.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.61, 0.35, 0.15, 0.04),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
        ]
    }
}

/// 悬浮 Toast / 强调按钮的空气感浮层阴影
pub fn floating_shadows(dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.61, 0.35, 0.08, if dark { 0.55 } else { 0.14 }),
        offset: point(px(0.0), px(10.0)),
        blur_radius: px(28.0),
        spread_radius: px(-4.0),
        inset: false,
    }]
}

/// 精致品牌 3D 渐层 App 图标徽章
pub fn brand_logo_badge(pal: GpuiPalette, glyph: &'static str, size_px: f32) -> Div {
    div()
        .size(px(size_px))
        .rounded(px(size_px * 0.28))
        .bg(linear_gradient(
            135.0,
            linear_color_stop(pal.accent, 0.0),
            linear_color_stop(pal.accent_grad_end, 1.0),
        ))
        .shadow(vec![BoxShadow {
            color: hex_alpha(pal.accent_hex, if pal.dark { 0x60 } else { 0x45 }),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(8.0),
            spread_radius: px(-1.0),
            inset: false,
        }])
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size_px * 0.55))
        .font_weight(FontWeight::BOLD)
        .text_color(pal.on_accent)
        .child(glyph)
}

/// 彩色半透明 Squircle 矢量图标容器（对标 macOS / Linear 图标视觉语言）
pub fn icon_squircle(icon: IconName, tint_hex: u32, dark: bool, box_px: f32, icon_px: f32) -> Div {
    let bg = hex_alpha(tint_hex, if dark { 0x26 } else { 0x1A });
    let border = hex_alpha(tint_hex, if dark { 0x44 } else { 0x2E });
    let fg = Hsla::from(rgb(tint_hex));
    div()
        .size(px(box_px))
        .rounded(px((box_px * 0.28).max(6.0)))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(px(icon_px)).text_color(fg))
}

/// 实体 3D 机械键盘键帽 (<Kbd>)，清晰可读、底部带微厚键帽影
pub fn kbd_cap(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let label = text.into();
    div()
        .px(px(7.5))
        .py(px(2.5))
        .rounded(px(6.0))
        .bg(pal.kbd_bg)
        .border_1()
        .border_color(pal.kbd_border)
        .shadow(vec![BoxShadow {
            color: hsla(0.61, 0.30, 0.12, if pal.dark { 0.45 } else { 0.12 }),
            offset: point(px(0.0), px(1.5)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_primary)
        .child(label)
}

/// 紧凑组合键胶囊组（如 "Ctrl+Shift+S" 自动拆分为 [Ctrl] + [Shift] + [S] 独立键帽）
pub fn kbd_combo(combo: &str, pal: GpuiPalette) -> Div {
    let parts: Vec<&str> = combo
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return div()
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(pal.surface_elevated)
            .text_size(px(12.0))
            .text_color(pal.text_muted)
            .child("未绑定");
    }
    h_flex()
        .gap(px(4.0))
        .items_center()
        .children(parts.into_iter().map(|p| kbd_cap(p, pal)))
}

/// 旗舰级浮起大卡片容器（自带柔和双层投影 + 极克制微晶描边）
pub fn elevated_card(pal: GpuiPalette) -> Div {
    v_flex()
        .rounded(px(14.0))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(if pal.dark { pal.border_subtle } else { pal.border_hairline })
        .shadow(card_shadows(pal.dark))
}

/// 分组眉标（大卡片上方克制干净的区块标题）
pub fn section_heading(title: impl Into<String>, pal: GpuiPalette) -> Div {
    div()
        .px(px(4.0))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_muted)
        .child(title.into())
}

/// 微晶呼吸状态指示胶囊（0 Emoji，纯几何光环圆点 + 清晰标签）
pub fn status_pill(dot_color: Hsla, text: impl Into<String>, pal: GpuiPalette) -> Div {
    h_flex()
        .px(px(9.0))
        .py(px(3.5))
        .rounded(px(99.0))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(px(6.0))
        .items_center()
        .child(
            div()
                .size(px(7.0))
                .rounded(px(99.0))
                .bg(dot_color),
        )
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .child(text.into()),
        )
}

/// 动作流彩色节点流水线（如：[选中文本] -> [双语翻译] -> [原位静默替换]）
pub fn pipeline_flow_chips(steps: &[(&'static str, u32)], pal: GpuiPalette) -> impl IntoElement {
    let mut row = h_flex().gap(px(6.0)).items_center().flex_wrap();
    for (idx, (label, tint)) in steps.iter().enumerate() {
        if idx > 0 {
            row = row.child(
                Icon::new(IconName::ChevronRight)
                    .size(px(13.0))
                    .text_color(pal.text_muted),
            );
        }
        let chip_bg = hex_alpha(*tint, if pal.dark { 0x24 } else { 0x16 });
        let chip_border = hex_alpha(*tint, if pal.dark { 0x4C } else { 0x38 });
        let chip_fg = Hsla::from(rgb(if pal.dark { *tint } else { *tint }));
        row = row.child(
            div()
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(chip_bg)
                .border_1()
                .border_color(chip_border)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(chip_fg)
                .child(*label),
        );
    }
    row
}

/// 带柔和强调色 GPU 渐变的旗舰页面 Hero 横幅卡片底座
pub fn gradient_hero_card(pal: GpuiPalette) -> Div {
    let start_col = hex_alpha(pal.accent_hex, if pal.dark { 0x28 } else { 0x14 });
    let end_col = hex_alpha(pal.accent_grad_end_hex, if pal.dark { 0x12 } else { 0x06 });
    div()
        .p(px(20.0))
        .rounded(px(16.0))
        .bg(linear_gradient(
            125.0,
            linear_color_stop(start_col, 0.0),
            linear_color_stop(end_col, 1.0),
        ))
        .border_1()
        .border_color(pal.accent_border)
        .shadow(card_shadows(pal.dark))
}
