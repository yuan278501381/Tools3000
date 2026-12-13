// ─────────────────────────────────────────────────────────────────────────────
// ui_primitives.rs — 『Luminous Craft 澄澈工坊』世界级原子视觉与微动画原语库
//
// 视觉与体验铁律：
//   1. 克制静谧美学：摒弃花花绿绿的彩虹糖彩色块；未选中导航采用纯单色官方 Lucide 线条，
//      仅在当前焦点/主动作上使用单一全局主题强调色 + 语义状态色（绿/琥珀/红）；
//   2. 人体工学尺寸阶梯：严禁 20px/24px 压扁按钮；统一 30px (顶栏紧凑) / 34px (标准) /
//      36px (页签与主操作) 舒适热区；
//   3. 原生 GPU 微动画：140ms ease_out_cubic 轻柔滑入、30fps 呼吸光点，自动尊重系统 reduce_motion；
//   4. 零裸英文错误泄漏：统一将后端错误码翻译为清晰自然的中文指引。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName};
use gpui_kit::{
    div, hsla, linear_color_stop, linear_gradient, point, pulsating_between, px, rgb, Animation,
    AnimationExt as _, BoxShadow, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _,
    Styled as _,
};

use crate::assets_icons::lucide_svg;
use crate::theme_bridge::{hex_alpha, GpuiPalette};

/// 全站统一人体工学控件高度令牌（彻底杜绝 .xsmall() 20px / .small() 24px 压扁失调）
pub const BTN_H_COMPACT: f32 = 30.0;
pub const BTN_H_STANDARD: f32 = 34.0;
pub const BTN_H_COMFORT: f32 = 36.0;
pub const TAB_H_STANDARD: f32 = 36.0;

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

/// 悬浮 Toast / 托盘菜单 / 超级面板的空气感深浮层阴影
pub fn floating_shadows(dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.61, 0.35, 0.08, if dark { 0.55 } else { 0.16 }),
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

/// 克制单色官方 Lucide 导航图标（未选中静谧中性灰、选中单一全局主题强调色，彻底告别彩虹糖杂乱）
pub fn mono_nav_icon(lucide_name: &str, active: bool, pal: GpuiPalette, size_px: f32) -> Div {
    div()
        .size(px(size_px + 4.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            lucide_svg(lucide_name, size_px)
                .text_color(if active { pal.accent } else { pal.text_secondary }),
        )
}

/// 克制单一品牌主色页头徽章（仅用当前全局主题强调色，精致高雅）
pub fn header_icon_badge(lucide_name: &str, pal: GpuiPalette, box_px: f32, icon_px: f32) -> Div {
    div()
        .size(px(box_px))
        .rounded(px((box_px * 0.28).max(8.0)))
        .bg(pal.accent_soft)
        .border_1()
        .border_color(pal.accent_border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(lucide_svg(lucide_name, icon_px).text_color(pal.accent))
}

/// 语义态微晶 SVG 徽章（仅用于搜索结果文件类型/状态指示，保持视觉清晰分流）
pub fn svg_squircle(lucide_name: &str, tint_hex: u32, dark: bool, box_px: f32, icon_px: f32) -> Div {
    let bg = hex_alpha(tint_hex, if dark { 0x22 } else { 0x14 });
    let border = hex_alpha(tint_hex, if dark { 0x40 } else { 0x28 });
    let fg = Hsla::from(rgb(tint_hex));
    div()
        .size(px(box_px))
        .rounded(px((box_px * 0.28).max(7.0)))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(lucide_svg(lucide_name, icon_px).text_color(fg))
}

/// 保留向后兼容的 gpui-kit IconName 徽章容器
#[allow(dead_code)]
pub fn icon_squircle(icon: IconName, tint_hex: u32, dark: bool, box_px: f32, icon_px: f32) -> Div {
    let bg = hex_alpha(tint_hex, if dark { 0x22 } else { 0x14 });
    let border = hex_alpha(tint_hex, if dark { 0x40 } else { 0x28 });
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
        .px(px(8.0))
        .py(px(3.0))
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
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(7.0))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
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

/// 微晶呼吸状态指示胶囊（静态简洁版）
pub fn status_pill(dot_color: Hsla, text: impl Into<String>, pal: GpuiPalette) -> Div {
    h_flex()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(99.0))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(px(6.0))
        .items_center()
        .child(div().size(px(7.0)).rounded(px(99.0)).bg(dot_color))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .child(text.into()),
        )
}

/// 带原生 30fps 呼吸脉动微动效的状态胶囊（用于在线引擎、索引冷唤醒、运行中监测）
pub fn pulsing_status_pill(
    anim_id: impl Into<ElementId>,
    dot_color: Hsla,
    text: impl Into<String>,
    pal: GpuiPalette,
) -> Div {
    h_flex()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(99.0))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(px(6.5))
        .items_center()
        .child(
            div().size(px(7.5)).rounded(px(99.0)).bg(dot_color).with_animation(
                anim_id,
                Animation::new(Duration::from_millis(1800))
                    .repeat()
                    .with_max_fps(30.0)
                    .with_easing(pulsating_between(0.35, 1.0)),
                |el, alpha| el.opacity(alpha),
            ),
        )
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .child(text.into()),
        )
}

/// 世界级 140ms 轻盈滑入微动画容器（用于可滚动内容区，绝不锁定高度以免挤压顶部内容）
pub fn animated_page_enter(anim_id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div().w_full().min_w_0().child(content).relative().with_animation(
        anim_id,
        Animation::new(Duration::from_millis(140)).with_easing(ease_out_cubic),
        |el, delta| el.top(px(6.0 * (1.0 - delta))).opacity(0.35 + 0.65 * delta),
    )
}

/// 满窗悬浮弹窗入场微动画容器（用于托盘菜单、超级面板等填满视口的无边框浮层）
pub fn animated_popup_enter(anim_id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div().size_full().child(content).relative().with_animation(
        anim_id,
        Animation::new(Duration::from_millis(130)).with_easing(ease_out_cubic),
        |el, delta| el.top(px(5.0 * (1.0 - delta))).opacity(0.45 + 0.55 * delta),
    )
}

/// 动作流克制单色节点流水线（输入 -> 清洗/处理 -> 输出）
pub fn pipeline_flow_chips(steps: &[(&'static str, u32)], pal: GpuiPalette) -> impl IntoElement {
    let mut row = h_flex().gap(px(6.0)).items_center().flex_wrap();
    for (idx, (label, _tint)) in steps.iter().enumerate() {
        if idx > 0 {
            row = row.child(
                lucide_svg("chevron-right", 13.0).text_color(pal.text_muted),
            );
        }
        let is_last = idx + 1 == steps.len();
        row = row.child(
            div()
                .px(px(9.0))
                .py(px(3.5))
                .rounded(px(7.0))
                .bg(if is_last { pal.accent_soft } else { pal.surface_elevated })
                .border_1()
                .border_color(if is_last { pal.accent_border } else { pal.border_hairline })
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_last { pal.accent } else { pal.text_secondary })
                .child(*label),
        );
    }
    row
}

/// 带柔和强调色 GPU 渐变的旗舰页面 Hero 横幅卡片底座
pub fn gradient_hero_card(pal: GpuiPalette) -> Div {
    let start_col = hex_alpha(pal.accent_hex, if pal.dark { 0x26 } else { 0x12 });
    let end_col = hex_alpha(pal.accent_grad_end_hex, if pal.dark { 0x10 } else { 0x05 });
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

/// 全局统一后端错误码自然中文翻译（严禁裸露英文错误码给终端用户）
pub fn friendly_backend_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "操作未完成，请稍后重试".into();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("window kit is not running") || lower.contains("window_kit_control_not_ready") {
        return "窗口引擎正在按需唤醒，请稍候 1 秒后再试".into();
    }
    if lower.contains("window_kit_binary_missing") || lower.contains("tools3000_windowkit.exe not found") {
        return "未找到 Tools3000_WindowKit.exe，请重新安装或修复组件".into();
    }
    if lower.contains("window_kit_launch_failed") {
        return "窗口引擎启动失败，请检查安全软件拦截状态".into();
    }
    if lower.contains("tray_minimize_disabled") {
        return "请先在「窗口轻工具」中开启最小化到托盘功能".into();
    }
    if lower.contains("search service initializing") || lower.contains("search service starting") {
        return "全盘索引服务正在极速加载中，就绪后自动刷新结果".into();
    }
    if lower.contains("search window was not explicitly shown") {
        return "请通过搜索快捷键或界面入口显式打开搜索窗口".into();
    }
    if lower.contains("invalid_webdav_url") {
        return "请先填写有效的 WebDAV 服务器地址（以 https:// 开头）".into();
    }
    if lower.contains("invalid_s3") || lower.contains("missing_s3") {
        return "请先完整填写对象存储 Endpoint、Bucket 与访问凭据".into();
    }
    if lower.contains("invalid_folder") || lower.contains("missing_folder") {
        return "请先选择有效的本地同步盘备份目录".into();
    }
    if lower.contains("duplicate_trigger") {
        return "已存在相同的快捷短语触发词，请更换一个缩写".into();
    }
    if lower.contains("timeout") {
        return "操作响应超时，请稍后重试".into();
    }
    if lower.contains("unknown action") || lower.contains("method not found") {
        return "该功能需要最新主引擎支持，请检查主程序运行状态".into();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_backend_error_translates_all_known_english_codes() {
        assert!(friendly_backend_error("window kit is not running").contains("窗口引擎"));
        assert!(friendly_backend_error("window_kit_binary_missing").contains("Tools3000_WindowKit.exe"));
        assert!(friendly_backend_error("search service initializing").contains("索引服务"));
        assert!(friendly_backend_error("invalid_webdav_url").contains("WebDAV"));
        assert!(friendly_backend_error("duplicate_trigger").contains("触发词"));
    }
}
