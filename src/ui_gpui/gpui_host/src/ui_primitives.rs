// ─────────────────────────────────────────────────────────────────────────────
// ui_primitives.rs — 『Quiet Precision 静谧精密』桌面视觉与微动画原语库
//
// 视觉铁律（对标 Arke / Argus / OneAsr / Linear 桌面工业美学）：
//   1. 零厚重阴影 + 1px 极细层次：正文卡片与列表全面取消重阴影，以纸张层级 + 1px 细线立骨；
//   2. 极度克制的信号色预算 (<5%)：所有分段器（视图模式/子页签/引擎/云通道/模式切换）统一
//      采用中性浅灰槽 + 纯白微描边激活块，彻底告别满屏刺眼蓝色大块；
//   3. 精密桌面微尺度：26px(紧凑) / 30px(标准) / 32px(主操作) / 28px(分段页签) / 24px(底部状态栏)，
//      严格同心圆圆角（r_4 键帽 / r_6 控件 / r_8 纸张与卡片 / r_12 浮层）；
//   4. 零裸英文错误泄漏：统一将后端错误码翻译为清晰自然的中文指引。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::component::button::{Button, ButtonRounded, ButtonVariant, ButtonVariants};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable, Icon, Selectable, Sizable, Size,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, img, linear_color_stop, linear_gradient, point, pulsating_between, px, rgb,
    Animation, AnimationExt as _, AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId,
    FontWeight, Hsla, Image, ImageFormat, ImageSource, InteractiveElement, Interactivity,
    IntoElement, MouseButton, ObjectFit, ParentElement, PathBuilder, Pixels, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    StyledImage as _, Window,
};

use crate::assets_icons::{lucide_svg, t3k_icon_path};
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{
    cached_mono_font_family, calibrated_rgb, hex_alpha, GpuiPalette, MaterialSpec,
    MaterialSwatchKind,
};
#[allow(unused_imports)]
pub use crate::typography::{
    fpx, lh_body_px, lh_caption_px, lh_display_px, lh_subhead_px, lh_title_px, quantize_type_size,
    scale_dim, scale_font, spx, tabular_num_features, type_caption_px, TypographyExt, LH_CAPTION,
    TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY, TYPE_HARDWARE_SILKSCREEN, TYPE_SUBHEAD, TYPE_TITLE,
    WEIGHT_BODY, WEIGHT_STRONG,
};

/// 精密桌面控件高度令牌（对齐 WinUI 3 Fluent 2 / macOS Sequoia / Linear 舒展按键尺度）
pub const BTN_H_COMPACT: f32 = 28.0;
pub const BTN_H_STANDARD: f32 = 32.0;
pub const TAB_H_STANDARD: f32 = 28.0;
pub const TITLEBAR_H: f32 = 36.0;
pub const STATUSBAR_H: f32 = 26.0;

/// 微晶物理按钮标准字号锚点：`Size::Size(px(19.0))` 让标准按钮内置图标落于 `19.0 * 0.75 = 14.25px` 黄金比例，
/// 紧凑按钮 (`<= 28px`) 采用 `18.0` (`13.5px` 图标)，内嵌自管居中内容行彻底规避 `gpui-component` `button_text_size` 覆盖与 `gap_2` 偏置。
pub const BTN_SIZE_TOKEN_PX: f32 = 19.0;
pub const BTN_SIZE_TOKEN_COMPACT_PX: f32 = 18.0;
pub const BTN_ICON_GAP_STANDARD_PX: f32 = 5.5;
pub const BTN_ICON_GAP_COMPACT_PX: f32 = 5.0;
/// 微晶物理按钮统一圆角（8px 温润现代圆角）
pub const BTN_RADIUS_PX: f32 = 8.0;

/// 次级白瓷 / 暗钛实体按钮两层微晶物理光影（外层触地微影 + 顶部 1px 微白釉面内高光）
pub fn button_surface_shadows(dark: bool) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.30 } else { 0.075 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 1.0, if dark { 0.10 } else { 0.70 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: true,
        },
    ]
}

/// 主行动按钮三层精工微晶光影（紧贴触地微影 + 柔和主题色漫反射轻影 + 顶部 1px 微白釉面内高光）
pub fn button_primary_shadows(dark: bool, accent: Hsla) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.34 } else { 0.14 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(
                accent.h,
                accent.s,
                if dark { 0.45 } else { 0.38 },
                if dark { 0.24 } else { 0.22 },
            ),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(5.0),
            spread_radius: px(-1.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 1.0, if dark { 0.22 } else { 0.26 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: true,
        },
    ]
}

/// 语义实心按钮（Danger / Warning / Success / Info）两层微晶光影（外层触地微影 + 顶部 1px 釉面内高光）
pub fn button_semantic_shadows(dark: bool) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.32 } else { 0.13 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 1.0, if dark { 0.20 } else { 0.24 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: true,
        },
    ]
}

/// Tools3000 全站微晶物理按键原语（透明包装 `gpui-component::Button`，自管对称居中内容行）
#[derive(IntoElement)]
pub struct T3kButton {
    inner: Button,
    height: f32,
    label: Option<SharedString>,
    icon: Option<Icon>,
    loading: bool,
    loading_icon: Option<Icon>,
    accessibility_label: Option<SharedString>,
    extra_children: Vec<AnyElement>,
    variant: ButtonVariant,
    outline: bool,
    disabled: bool,
}

#[allow(dead_code)]
impl T3kButton {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, height: f32) -> Self {
        let is_standard = height >= BTN_H_STANDARD;
        let pad_x = if is_standard { 12.0 } else { 10.0 };
        let size_token = if is_standard { BTN_SIZE_TOKEN_PX } else { BTN_SIZE_TOKEN_COMPACT_PX };
        let label_str: SharedString = label.into();
        let inner = Button::new(id.into())
            .with_size(Size::Size(spx(size_token)))
            .h(spx(height))
            .px(spx(pad_x))
            .rounded(spx(BTN_RADIUS_PX))
            .text_size(fpx(TYPE_BODY))
            .font_weight(FontWeight::MEDIUM);
        Self {
            inner,
            height,
            label: (!label_str.is_empty()).then_some(label_str),
            icon: None,
            loading: false,
            loading_icon: None,
            accessibility_label: None,
            extra_children: Vec::new(),
            variant: ButtonVariant::Default,
            outline: false,
            disabled: false,
        }
    }

    pub fn outline(mut self) -> Self { self.outline = true; self }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        let s: SharedString = label.into();
        self.label = (!s.is_empty()).then_some(s);
        self
    }
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self { self.icon = Some(icon.into()); self }
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.inner = self.inner.tooltip(tooltip); self
    }
    pub fn loading(mut self, loading: bool) -> Self { self.loading = loading; self }
    pub fn loading_icon(mut self, icon: impl Into<Icon>) -> Self {
        self.loading_icon = Some(icon.into()); self
    }
    pub fn compact(mut self) -> Self {
        self.inner = self.inner.compact().px(spx(8.0)); self
    }
    pub fn rounded(mut self, rounded: impl Into<ButtonRounded>) -> Self {
        self.inner = self.inner.rounded(rounded); self
    }
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_click(handler); self
    }
    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_hover(handler); self
    }
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into()); self
    }
    pub fn dropdown_caret(mut self, dropdown_caret: bool) -> Self {
        self.inner = self.inner.dropdown_caret(dropdown_caret); self
    }
}

impl ButtonVariants for T3kButton {
    fn with_variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self.inner = self.inner.with_variant(variant);
        self
    }
}

impl Disableable for T3kButton {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.inner = self.inner.disabled(disabled);
        self
    }
}

impl Selectable for T3kButton {
    fn selected(mut self, selected: bool) -> Self { self.inner = self.inner.selected(selected); self }
    fn is_selected(&self) -> bool { self.inner.is_selected() }
    fn open(mut self, open: bool) -> Self { self.inner = self.inner.open(open); self }
    fn is_open(&self) -> bool { self.inner.is_open() }
}

impl Sizable for T3kButton {
    fn with_size(mut self, size: impl Into<Size>) -> Self { self.inner = self.inner.with_size(size); self }
}

impl gpui_kit::Styled for T3kButton {
    fn style(&mut self) -> &mut StyleRefinement { self.inner.style() }
}

impl InteractiveElement for T3kButton {
    fn interactivity(&mut self) -> &mut Interactivity { self.inner.interactivity() }
}

impl ParentElement for T3kButton {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.extra_children.extend(elements);
    }
}

impl RenderOnce for T3kButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_dark = cx.theme().is_dark();
        let accent = cx.theme().primary;
        let is_standard = self.height >= BTN_H_STANDARD;
        let icon_px = spx(if is_standard { BTN_SIZE_TOKEN_PX } else { BTN_SIZE_TOKEN_COMPACT_PX } * 0.75);
        let icon_gap = spx(if is_standard { BTN_ICON_GAP_STANDARD_PX } else { BTN_ICON_GAP_COMPACT_PX });
        let mut btn = self.inner;
        let resolved_text_size = btn.style().text.font_size.unwrap_or_else(|| fpx(TYPE_BODY).into());

        if let Some(a11y) = self.accessibility_label.or_else(|| self.label.clone()) {
            btn = btn.accessibility_label(a11y);
        }
        if self.loading {
            btn = btn.loading(true).with_size(Size::Small);
            if let Some(li) = self.loading_icon {
                btn = btn.loading_icon(li);
            }
        }

        // 自管水平/垂直双轴绝对居中内容行，彻底打破 gpui-component `button_text_size` 覆盖与 `gap_2` 偏置
        let content_row = h_dir()
            .min_w_0()
            .max_w_full()
            .items_center()
            .justify_center()
            .gap(icon_gap)
            .text_size(resolved_text_size)
            .line_height(gpui_kit::relative(1.25))
            .when(!self.loading, |row| {
                row.when_some(self.icon, |row, icon| {
                    row.child(icon.with_size(Size::Size(icon_px)).flex_shrink_0())
                })
            })
            .when_some(self.label, |row, label| {
                row.child(div().min_w_0().whitespace_nowrap().text_ellipsis().child(label))
            })
            .children(self.extra_children);
        btn = btn.child(content_row);

        match self.variant {
            ButtonVariant::Ghost | ButtonVariant::Link | ButtonVariant::Text => {}
            ButtonVariant::Primary if !self.outline => {
                let rim = if is_dark {
                    hsla(accent.h, accent.s, (accent.l + 0.14).min(0.86), 0.34)
                } else {
                    hsla(accent.h, accent.s, (accent.l - 0.10).max(0.12), 0.68)
                };
                btn = btn.font_weight(FontWeight::SEMIBOLD).border_1().border_color(rim);
                if !self.disabled {
                    btn = btn.shadow(button_primary_shadows(is_dark, accent));
                }
            }
            ButtonVariant::Danger | ButtonVariant::Warning | ButtonVariant::Success | ButtonVariant::Info
                if !self.outline =>
            {
                let rim = hsla(0.0, 0.0, if is_dark { 1.0 } else { 0.0 }, if is_dark { 0.18 } else { 0.16 });
                btn = btn.font_weight(FontWeight::SEMIBOLD).border_1().border_color(rim);
                if !self.disabled {
                    btn = btn.shadow(button_semantic_shadows(is_dark));
                }
            }
            ButtonVariant::Default | ButtonVariant::Secondary => {
                if !self.disabled {
                    btn = btn.shadow(button_surface_shadows(is_dark));
                }
            }
            _ => {
                if self.outline {
                    btn = btn.outline();
                }
                if !self.disabled {
                    btn = btn.shadow(button_surface_shadows(is_dark));
                }
            }
        }
        btn
    }
}

/// 构造全站统一微晶物理质感按钮（13px 清晰字号 / 500+ 饱满字重 / 28px 紧凑或 32px 标准高度）
pub fn t3k_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    height: f32,
) -> T3kButton {
    T3kButton::new(id, label, height)
}

/// 统一单行带框输入框原语（消除 gpui-component 默认 `input_py(8px)` 挤压与 `11.375px` 偏小字号；
/// 显式走 `Styled::h` 避开 `Input::h` 仅多行生效陷阱，并锁定 `items_center` 与 `relative(1.25)` 行高，
/// 无论是否追加 `.cleanable(true)` / `.mask_toggle()` / `.prefix(...)` / `.suffix(...)`，
/// 总高与同排 `t3k_button` 严格像素级等高，且文本/占位符/清除叉/眼睛图标 100% 共享同一水平中线）
pub fn t3k_input(state: &gpui_kit::Entity<InputState>, height: f32) -> Input {
    let mut input = Input::new(state);
    if scale_dim(10.0) >= 12.0 {
        input = input.large();
    }
    let input = input
        .min_w_0()
        .items_center()
        .px(spx(10.0))
        .py(px(0.0))
        .rounded(spx(R_CONTROL))
        .text_size(fpx(TYPE_BODY))
        .line_height(gpui_kit::relative(1.25))
        .font_weight(FontWeight::MEDIUM);
    gpui_kit::Styled::h(input, spx(height))
}

/// 无边框嵌入态单行输入框原语（用于搜索条、新建列表、添加步骤、现代输入槽等自定义容器内，
/// 清除默认 `input_px(10)/input_py(8)` 挤压并锁定 `TYPE_BODY` / `MEDIUM` / `relative(1.25)`，确保文字与图标严格同轴居中）
pub fn t3k_input_bare(state: &gpui_kit::Entity<InputState>) -> Input {
    let input = Input::new(state)
        .appearance(false)
        .xsmall()
        .min_w_0()
        .items_center()
        .px(px(0.0))
        .py(px(0.0))
        .text_size(fpx(TYPE_BODY))
        .line_height(gpui_kit::relative(1.25))
        .font_weight(FontWeight::MEDIUM);
    gpui_kit::Styled::h_full(input)
}

/// 统一多行带框文本域原语（对齐 `TYPE_BODY (13px)` / `FontWeight::MEDIUM` / `lh_body_px (>=1.46x)` 与统一圆角，
/// 完整保留 `gpui-component::Textarea` 的多行自适应 `auto_grow`、垂直滚动与内部 `editor_paddings`，严禁压扁为单行）
pub fn t3k_textarea(state: &gpui_kit::Entity<TextareaState>) -> Textarea {
    Textarea::new(state)
        .min_w_0()
        .rounded(spx(R_CONTROL))
        .text_size(fpx(TYPE_BODY))
        .line_height(lh_body_px())
        .font_weight(FontWeight::MEDIUM)
}

/// 同心圆圆角阶梯（r_5 芯片键帽 / r_7 常规控件 / r_10 纸张卡片 / r_14 浮窗）
pub const R_CHIP: f32 = 5.0;
pub const R_CONTROL: f32 = 7.0;
pub const R_CARD: f32 = 10.0;
pub const R_OVERLAY: f32 = 14.0;

/// 正文卡片轻盈空气阴影（对齐 WebView2 Studio Alabaster / Obsidian Atelier `--shadow-sm`，
/// 既保留精致白瓷浮起感，又绝不产生厚重脏灰晕染）
pub fn card_shadows(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.24),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(3.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    } else {
        vec![
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.038),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(2.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.032),
                offset: point(px(0.0), px(3.0)),
                blur_radius: px(10.0),
                spread_radius: px(-3.0),
                inset: false,
            },
        ]
    }
}

/// 材质色板感知的正文卡片轻盈空气阴影（读取 `GpuiPalette::card_shadow_warm_tint`，护眼暖纸自动带微暖茶影）
pub fn card_shadows_for_palette(pal: GpuiPalette) -> Vec<BoxShadow> {
    if pal.dark {
        vec![BoxShadow {
            color: pal.card_shadow_warm_tint,
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(3.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    } else {
        vec![
            BoxShadow {
                color: pal.card_shadow_warm_tint,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(2.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(
                    pal.card_shadow_warm_tint.h,
                    pal.card_shadow_warm_tint.s,
                    pal.card_shadow_warm_tint.l,
                    (pal.card_shadow_warm_tint.a * 0.85).min(0.06),
                ),
                offset: point(px(0.0), px(3.0)),
                blur_radius: px(10.0),
                spread_radius: px(-3.0),
                inset: false,
            },
        ]
    }
}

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

/// 分段激活块极轻 1px 贴地轮廓影（浅色下令白色分段块自然立起，零脏灰晕染）
pub fn pill_shadows(dark: bool) -> Vec<BoxShadow> {
    if dark {
        vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.28),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    } else {
        vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.07),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        }]
    }
}

/// 悬浮浮窗（Toast / 托盘菜单 / 超级面板）的纯净中性空气影（彻底去除冷蓝偏色）
pub fn floating_shadows(dark: bool) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.48 } else { 0.12 }),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(-4.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.24 } else { 0.05 }),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(3.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// 同窗口悬浮下拉/弹出菜单的单一事实源实底外壳原语（零透字重影 + 防锚点漂移）
///
/// 架构铁律：
///   1. GPUI 同 HWND 内半透 `pal.surface_bg` 无局部高斯模糊，叠在文字上必产生重影，
///      因此一切下拉菜单/上下文浮层强制使用 100% 不透明 `pal.popover_bg` + `pal.overlay_border` + `.occlude()`；
///   2. 严禁在本原语返回的 `.absolute()` 外壳上直接链式调用 `.overflow_*_scrollbar()`
///      （`gpui-component` 滚动包装盒会吞掉绝对定位坐标导致菜单飞至左边界）；
///      若内容需滚动，必须通过 `.child(div().w_full().h(px(body_h)).overflow_y_scrollbar()...)` 物理分层挂载。
pub fn opaque_popover_shell(id: impl Into<ElementId>, pal: GpuiPalette) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .rounded(px(R_OVERLAY))
        .bg(pal.popover_bg)
        .border_1()
        .border_color(pal.overlay_border)
        .shadow(floating_shadows(pal.dark))
        .overflow_hidden()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// 计算不透明下拉列表的确定外框高度（含 2px 上下边框，供外层定位壳与内层定高滚动区协同使用）
pub fn compute_popover_list_height(
    item_count: usize,
    row_h: f32,
    gap: f32,
    pad_y: f32,
    max_h: f32,
) -> f32 {
    if item_count == 0 {
        return (pad_y + 2.0).min(max_h);
    }
    let rows_h = item_count as f32 * row_h + (item_count.saturating_sub(1)) as f32 * gap;
    (rows_h + pad_y + 2.0).min(max_h)
}

/// Tools3000 官方 3D 折带 T 标志 (T-Ribbon Color Vector · 1:1 复刻 resources/logo.svg)
///
/// 采用 GPUI 原生 GPU 矢量 `PathBuilder::fill` 在 64×64 坐标系按画家顺序精确绘制 3 枚折面：
///   1. 基础轮廓体 `#F15B42`
///   2. 顶部受光高亮切面 `#FF8B62`
///   3. 竖干折影切面 `#D64132`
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
                pal.text_secondary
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

/// 3D PBT 实体键帽单一事实源（SSOT）材质色彩令牌，自动适配深浅色与护眼暖纸表面材质
#[derive(Clone, Copy)]
struct PbtKeycapTokens {
    face_bg: Hsla,
    border_top_side: Hsla,
    wall_bottom: Hsla,
    text_col: Hsla,
    top_highlight: Hsla,
    contact_shadow: Hsla,
    ambient_shadow: Hsla,
    slot_well_bg: Hsla,
    slot_well_hover_bg: Hsla,
    slot_inset_shadow: Hsla,
}

fn pbt_keycap_tokens(pal: GpuiPalette) -> PbtKeycapTokens {
    if pal.dark {
        PbtKeycapTokens {
            face_bg: pal.keycap_face_bg,
            border_top_side: pal.keycap_border,
            wall_bottom: pal.keycap_wall_bottom,
            text_col: pal.keycap_text,
            top_highlight: hsla(0.0, 0.0, 1.0, 0.11),
            contact_shadow: hsla(0.0, 0.0, 0.0, 0.48),
            ambient_shadow: hsla(0.0, 0.0, 0.0, 0.34),
            slot_well_bg: pal.keycap_slot_bg,
            slot_well_hover_bg: pal.keycap_slot_hover_bg,
            slot_inset_shadow: hsla(0.0, 0.0, 0.0, 0.38),
        }
    } else {
        PbtKeycapTokens {
            face_bg: pal.keycap_face_bg,
            border_top_side: pal.keycap_border,
            wall_bottom: pal.keycap_wall_bottom,
            text_col: pal.keycap_text,
            top_highlight: hsla(0.0, 0.0, 1.0, 0.96),
            contact_shadow: hsla(0.0, 0.0, 0.0, 0.08),
            ambient_shadow: hsla(0.0, 0.0, 0.0, 0.06),
            slot_well_bg: pal.keycap_slot_bg,
            slot_well_hover_bg: pal.keycap_slot_hover_bg,
            slot_inset_shadow: hsla(0.0, 0.0, 0.0, 0.065),
        }
    }
}

/// 严谨切分组合键标记（支持 `"Alt+Shift+Space"`、`"Alt + Space"`、`"Ctrl++"`、`"+"` 等边界情况）
pub fn split_hotkey_tokens(combo: &str) -> Vec<&str> {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed == "+" {
        return vec!["+"];
    }
    let mut parts: Vec<&str> = Vec::new();
    let mut rem = trimmed;
    while !rem.is_empty() {
        if rem == "+" {
            parts.push("+");
            break;
        }
        if let Some(pos) = rem.find('+') {
            let head = rem[..pos].trim();
            if !head.is_empty() {
                parts.push(head);
            }
            let rest = rem[pos + 1..].trim_start();
            if rest.is_empty() {
                break;
            }
            // 处理字面加号结尾（如 "Ctrl++" / "Ctrl+Shift++"）
            if rest == "+" {
                parts.push("+");
                break;
            }
            rem = rest;
        } else {
            let tail = rem.trim();
            if !tail.is_empty() {
                parts.push(tail);
            }
            break;
        }
    }
    parts
}

/// 实体 Windows 键盘键帽视觉表征（唯一事实源 SSOT）：
/// 底层配置/RPC 仍保留原始协议字符串（如 `Win+D` / `MediaPrev` / `Ctrl+Shift+Escape` / `Backspace`），
/// 表现层统一转换为人类低头看实体键盘 0.1 秒即可直觉辨识的印字与高精矢量图标，彻底消除代码感与认知负担。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycapVisual {
    /// 纯矢量图标键帽（Windows 四格田字徽标、四向方向键、退格 ⌫、多媒体上一曲/下一曲/播放暂停/停止、音量三联）
    Icon(&'static str),
    /// 实体键盘标准印字规范化（Esc / Del / Ins / PgUp / PgDn / PrtSc / Caps / ScrLk / Ctrl / 双击 等）
    Text(&'static str),
    /// 原样直出（单字母 A~Z、数字 0~9、F1~F24、Home/End、LAlt/RCtrl、`{path}` 等）
    Verbatim,
}

/// 将任意按键协议 Token 归一为实体 Windows 键盘视觉表征（不区分大小写，零硬编码分散重复）
pub fn resolve_keycap_visual(raw_token: &str) -> KeycapVisual {
    let trimmed = raw_token.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        // Windows 田字格徽标键（显式区分左右侧别 LWin / RWin，泛用 Win 仍显示四格徽标）
        "lwin" => KeycapVisual::Text("LWin"),
        "rwin" => KeycapVisual::Text("RWin"),
        "win" | "windows" | "super" | "meta" => KeycapVisual::Icon("key-win"),
        // 实体四向方向键
        "up" | "arrowup" | "↑" => KeycapVisual::Icon("arrow-up"),
        "down" | "arrowdown" | "↓" => KeycapVisual::Icon("arrow-down"),
        "left" | "arrowleft" | "←" => KeycapVisual::Icon("arrow-left"),
        "right" | "arrowright" | "→" => KeycapVisual::Icon("arrow-right"),
        // 实体退格键（带 × 箭尾廓形，彻底告别晦涩缩写 Bksp）
        "backspace" | "bksp" | "back" | "⌫" => KeycapVisual::Icon("key-backspace"),
        // 实体多媒体键（彻底告别 MediaPrev / MediaNext / VolumeMute 等代码串）
        "mediaprev" | "mediaprevtrack" | "mediaprevioustrack" | "prevtrack" | "⏮" => {
            KeycapVisual::Icon("skip-back")
        }
        "medianext" | "medianexttrack" | "nexttrack" | "⏭" => KeycapVisual::Icon("skip-forward"),
        "mediaplaypause" | "playpause" | "⏯" => KeycapVisual::Icon("key-play-pause"),
        "mediastop" | "⏹" => KeycapVisual::Icon("key-stop"),
        "volumemute" | "mute" => KeycapVisual::Icon("volume-x"),
        "volumedown" => KeycapVisual::Icon("volume-1"),
        "volumeup" => KeycapVisual::Icon("volume-2"),
        // 实体键盘通用标准印字
        "escape" | "esc" => KeycapVisual::Text("Esc"),
        "delete" | "del" => KeycapVisual::Text("Del"),
        "insert" | "ins" => KeycapVisual::Text("Ins"),
        "pageup" | "page up" | "pgup" | "prior" => KeycapVisual::Text("PgUp"),
        "pagedown" | "page down" | "pgdn" | "next" => KeycapVisual::Text("PgDn"),
        "printscreen" | "print screen" | "prtscn" | "prtsc" | "snapshot" => {
            KeycapVisual::Text("PrtSc")
        }
        "control" | "ctrl" => KeycapVisual::Text("Ctrl"),
        "lctrl" | "lcontrol" => KeycapVisual::Text("LCtrl"),
        "rctrl" | "rcontrol" => KeycapVisual::Text("RCtrl"),
        "alt" | "option" => KeycapVisual::Text("Alt"),
        "lalt" | "loption" => KeycapVisual::Text("LAlt"),
        "ralt" | "roption" | "altgr" => KeycapVisual::Text("RAlt"),
        "shift" => KeycapVisual::Text("Shift"),
        "lshift" => KeycapVisual::Text("LShift"),
        "rshift" => KeycapVisual::Text("RShift"),
        "capslock" | "caps lock" | "caps" => KeycapVisual::Text("Caps"),
        "scrolllock" | "scroll lock" | "scrlk" => KeycapVisual::Text("ScrLk"),
        "numlock" | "num lock" => KeycapVisual::Text("NumLock"),
        "return" | "enter" | "↵" => KeycapVisual::Text("Enter"),
        "space" | "spacebar" => KeycapVisual::Text("Space"),
        "tab" => KeycapVisual::Text("Tab"),
        "home" => KeycapVisual::Text("Home"),
        "end" => KeycapVisual::Text("End"),
        "pause" => KeycapVisual::Text("Pause"),
        "apps" | "menu" => KeycapVisual::Text("Menu"),
        "backquote" | "grave" => KeycapVisual::Text("`"),
        "double" => KeycapVisual::Text("双击"),
        "mousemiddle" | "middleclick" | "mbutton" | "midclick" => KeycapVisual::Text("鼠标中键"),
        "mousex1" | "xbutton1" | "mouseback" | "x1" | "side1" => KeycapVisual::Text("侧键 1"),
        "mousex2" | "xbutton2" | "mouseforward" | "x2" | "side2" => KeycapVisual::Text("侧键 2"),
        _ => KeycapVisual::Verbatim,
    }
}

/// 纯文本场景下的实体按键符号规范化（用于提示文案、搜索或测试输出）
#[cfg(test)]
pub fn format_keycap_text_token(raw_token: &str) -> String {
    let trimmed = raw_token.trim();
    match resolve_keycap_visual(trimmed) {
        KeycapVisual::Icon("key-win") => "Win".to_string(),
        KeycapVisual::Icon("arrow-up") => "↑".to_string(),
        KeycapVisual::Icon("arrow-down") => "↓".to_string(),
        KeycapVisual::Icon("arrow-left") => "←".to_string(),
        KeycapVisual::Icon("arrow-right") => "→".to_string(),
        KeycapVisual::Icon("key-backspace") => "⌫".to_string(),
        KeycapVisual::Icon("skip-back") => "⏮".to_string(),
        KeycapVisual::Icon("skip-forward") => "⏭".to_string(),
        KeycapVisual::Icon("key-play-pause") => "⏯".to_string(),
        KeycapVisual::Icon("key-stop") => "⏹".to_string(),
        KeycapVisual::Icon("volume-x") => i18n::t_or_str("", "静音", "Mute"),
        KeycapVisual::Icon("volume-1") => i18n::t_or_str("", "音量-", "Vol-"),
        KeycapVisual::Icon("volume-2") => i18n::t_or_str("", "音量+", "Vol+"),
        KeycapVisual::Icon(_) => trimmed.to_string(),
        KeycapVisual::Text("双击") => i18n::t_or_str("", "双击", "Double"),
        KeycapVisual::Text("鼠标中键") => i18n::t_or_str("", "鼠标中键", "Middle Click"),
        KeycapVisual::Text("侧键 1") => i18n::t_or_str("", "侧键 1", "Mouse X1"),
        KeycapVisual::Text("侧键 2") => i18n::t_or_str("", "侧键 2", "Mouse X2"),
        KeycapVisual::Text(lbl) => lbl.to_string(),
        KeycapVisual::Verbatim => trimmed.to_string(),
    }
}

/// 按统一实体键盘规范渲染单颗键帽内部字形或矢量图标（供所有键帽/菜单提示复用；RTL 下对拉丁/符号键名自动 BiDi 隔离）
fn render_keycap_glyph(
    raw_token: &str,
    icon_px: f32,
    text_px: f32,
    mono_font: SharedString,
    weight: FontWeight,
    color: Hsla,
) -> AnyElement {
    let scaled_text = fpx(text_px.max(TYPE_CAPTION));
    match resolve_keycap_visual(raw_token) {
        KeycapVisual::Icon(icon_name) => {
            let eff_px = if icon_name == "key-win" {
                scale_dim((icon_px - 1.2).max(10.0))
            } else {
                scale_dim(icon_px)
            };
            lucide_svg(icon_name, eff_px)
                .text_color(color)
                .into_any_element()
        }
        KeycapVisual::Text(lbl) => {
            let rendered = if lbl == "双击" {
                i18n::tr_zh("双击")
            } else if lbl == "鼠标中键" {
                i18n::t_or("", "鼠标中键", "Middle Click")
            } else if lbl == "侧键 1" {
                i18n::t_or("", "侧键 1", "Mouse X1")
            } else if lbl == "侧键 2" {
                i18n::t_or("", "侧键 2", "Mouse X2")
            } else {
                ltr_isolate(lbl)
            };
            div()
                .font_family(mono_font)
                .text_size(scaled_text)
                .font_weight(weight)
                .text_color(color)
                .whitespace_nowrap()
                .child(rendered)
                .into_any_element()
        }
        KeycapVisual::Verbatim => div()
            .font_family(mono_font)
            .text_size(scaled_text)
            .font_weight(weight)
            .text_color(color)
            .whitespace_nowrap()
            .child(ltr_isolate(raw_token.trim()))
            .into_any_element(),
    }
}

/// 统一微晶等宽代码胶囊 (`<CodeBadge />`)：
/// 专用于路径、进程名、类名、命令参数与快捷键标记，强制使用等宽字体 + UAX #9 LRI..PDI 隔离，
/// 确保阿拉伯语等 RTL 环境下 `C:\Users\...`、`explorer.exe`、`Ctrl+Shift+A` 绝不倒序乱排。
pub fn code_badge(text: impl AsRef<str>, pal: GpuiPalette) -> Div {
    div()
        .px(spx(7.0))
        .py(spx(2.0))
        .flex_shrink_0()
        .rounded(spx(R_CHIP))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .font_family(cached_mono_font_family())
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_primary)
        .whitespace_nowrap()
        .child(ltr_isolate(text.as_ref()))
}

/// 全局标准 3D PBT 实体单键帽（瓷白/曜石键面 + 2.5px 立体厚底键壁 + 顶缘内高光 + 贴地柔影 + 实体键盘矢量/印字）
pub fn kbd_cap(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let label = text.into();
    let tok = pbt_keycap_tokens(pal);
    let is_icon = matches!(resolve_keycap_visual(&label), KeycapVisual::Icon(_));
    div()
        .h(spx(24.0))
        .min_w(spx(26.0))
        .px(spx(if is_icon { 6.5 } else { 7.5 }))
        .pb(px(1.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(6.0))
        .bg(tok.face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.5))
        .border_color(tok.border_top_side)
        .shadow(vec![
            BoxShadow {
                color: tok.top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: tok.wall_bottom,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.contact_shadow,
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.ambient_shadow,
                offset: point(px(0.0), px(2.5)),
                blur_radius: px(4.5),
                spread_radius: px(-1.0),
                inset: false,
            },
        ])
        .child(render_keycap_glyph(
            &label,
            13.2,
            TYPE_CAPTION,
            cached_mono_font_family(),
            FontWeight::SEMIBOLD,
            tok.text_col,
        ))
}

/// 精致紧凑型 3D PBT 实体单键帽（专供托盘菜单、手势表、触发角快捷组合、搜索/设置底部状态栏等紧致行）
pub fn kbd_cap_compact(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let label = text.into();
    let tok = pbt_keycap_tokens(pal);
    let is_icon = matches!(resolve_keycap_visual(&label), KeycapVisual::Icon(_));
    div()
        .h(spx(21.0))
        .min_w(spx(22.0))
        .px(spx(if is_icon { 5.0 } else { 5.5 }))
        .pb(px(0.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(5.0))
        .bg(tok.face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(tok.border_top_side)
        .shadow(vec![
            BoxShadow {
                color: tok.top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: tok.wall_bottom,
                offset: point(px(0.0), px(0.8)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.contact_shadow,
                offset: point(px(0.0), px(1.2)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
        ])
        .child(render_keycap_glyph(
            &label,
            12.0,
            TYPE_CAPTION,
            cached_mono_font_family(),
            FontWeight::SEMIBOLD,
            tok.text_col,
        ))
}

/// 全局标准 3D PBT 组合键帽组（自动拆分为独立实体键帽并以轻盈等宽 `+` 串联，严格保持物理 LTR 顺序）
pub fn kbd_combo(combo: &str, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div()
            .text_size(fpx(TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .whitespace_nowrap()
            .child(i18n::t_or("hotkey.unbound", "未绑定", "Unbound"));
    }
    let mut row = h_flex().gap(spx(4.0)).items_center().flex_shrink_0();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .font_family(cached_mono_font_family())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        row = row.child(kbd_cap(part, pal));
    }
    row
}

/// 紧凑型 3D PBT 组合键帽组（专供托盘菜单与底部微操作栏，自动拆分并以轻盈 `+` 连接）
pub fn kbd_combo_compact(combo: &str, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div();
    }
    let mut row = h_flex().gap(spx(3.0)).items_center().flex_shrink_0();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .font_family(cached_mono_font_family())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        row = row.child(kbd_cap_compact(part, pal));
    }
    row
}

/// 右键上下文菜单轻盈快捷键提示（对标 WinUI 3 / macOS 菜单：零挤压左侧文案，同步支持实体键盘矢量图标与印字）
pub fn menu_shortcut_hint(combo: &str, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div();
    }
    let mono = cached_mono_font_family();
    let mut row = h_flex()
        .flex_shrink_0()
        .when(!is_rtl(), |d| d.pl(spx(10.0)))
        .when(is_rtl(), |d| d.pr(spx(10.0)))
        .gap(spx(2.5))
        .items_center();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                div()
                    .font_family(mono.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        row = row.child(render_keycap_glyph(
            part,
            12.0,
            TYPE_CAPTION,
            mono.clone(),
            FontWeight::MEDIUM,
            pal.text_muted,
        ));
    }
    row
}

/// 机械键盘内凹定位板录制槽（内容自适应宽度：紧贴内部 3D 实体键帽或提示文案自动伸缩，零多余空白）
/// 34px 高 + 8.5px 同心外圆角 + 6.5px 紧致内边距，与 24px/6px 圆角 3D PBT 键帽构成完美同心贴合比例。
pub fn hotkey_recorder_slot(
    id: impl Into<ElementId>,
    is_recording: bool,
    has_conflict: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tok = pbt_keycap_tokens(pal);
    let bg = if is_recording {
        pal.accent_soft
    } else {
        tok.slot_well_bg
    };
    let border = if is_recording {
        pal.accent
    } else if has_conflict {
        pal.danger
    } else {
        pal.border_subtle
    };
    let shadows = if is_recording {
        vec![BoxShadow {
            color: hex_alpha(pal.accent_hex, if pal.dark { 0x42 } else { 0x26 }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
            inset: false,
        }]
    } else if has_conflict {
        vec![BoxShadow {
            color: hex_alpha(0xE11D48, if pal.dark { 0x38 } else { 0x22 }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.5),
            inset: false,
        }]
    } else {
        vec![BoxShadow {
            color: tok.slot_inset_shadow,
            offset: point(px(0.0), px(1.2)),
            blur_radius: px(2.5),
            spread_radius: px(0.0),
            inset: true,
        }]
    };
    let hover_bg = if is_recording {
        pal.accent_soft
    } else {
        tok.slot_well_hover_bg
    };

    div()
        .id(id)
        .h(spx(34.0))
        .min_w(spx(38.0))
        .px(spx(6.5))
        .rounded(spx(8.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow(shadows)
        .hover(move |s| s.bg(hover_bg).border_color(pal.accent))
}

/// 录制槽内统一等待按键提示（键盘矢量图标 + 主色加粗提示文案 + 自适应水平内边距，自动接入多语言与 RTL）
pub fn hotkey_recording_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    let raw: SharedString = text.into();
    let localized = i18n::tr_zh(raw.as_ref());
    h_dir()
        .px(spx(4.5))
        .gap(spx(6.0))
        .items_center()
        .child(lucide_svg("keyboard", scale_dim(13.5)).text_color(pal.accent_text))
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .whitespace_nowrap()
                .child(localized),
        )
}

/// 录制槽内统一未绑定占位提示（自适应水平内边距，紧贴文案无多余留白，自动接入多语言）
pub fn hotkey_empty_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    let raw: SharedString = text.into();
    let localized = i18n::tr_zh(raw.as_ref());
    div()
        .px(spx(4.5))
        .text_size(fpx(TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .whitespace_nowrap()
        .child(localized)
}

/// 快捷键总览页右侧「避让应用」操作轨固定宽度（保证空态 26px 幽灵盾牌与已配置态柔和微胶囊均不偏移 47 行键帽右边缘）
pub const HOTKEY_EXCLUSION_RAIL_WIDTH_PX: f32 = 38.0;

/// 生成热键避让应用触发器的精准 Tooltip 文案（纯函数，支持预览前 3 个已避让进程名）
pub fn format_hotkey_exclusion_tooltip(excluded_apps: &[String]) -> SharedString {
    if excluded_apps.is_empty() {
        return i18n::t_or(
            "hotkey.exclusionEmptyTip",
            "设置此热键的避让应用（在指定软件内自动让出）",
            "Set app exclusions for this shortcut (yields automatically in selected apps)",
        );
    }
    let preview = if excluded_apps.len() <= 3 {
        excluded_apps.join(", ")
    } else {
        format!("{} ...", excluded_apps[..3].join(", "))
    };
    let count_s = excluded_apps.len().to_string();
    let tpl = i18n::t_or_str(
        "hotkey.exclusionConfiguredTip",
        "已避让 {{count}} 个应用：{{apps}}（点击编辑）",
        "Excluded in {{count}} app(s): {{apps}} (click to edit)",
    );
    SharedString::from(
        tpl.replace("{{count}}", &count_s)
            .replace("{{apps}}", &preview),
    )
}

/// 热键应用避让触发器（方案 B · VS Code / Notion 极简列表流，全站单一事实源）：
/// - 未配置避让（空态）：平时完全隐身（`.invisible()`，零噪点），仅在整行 `row_group` 悬停时显现为
///   26x26 无框无底幽灵盾牌图标（与右侧清空按钮视觉重量 1:1 对称，绝不推动键帽）；
/// - 已配置避让（count > 0）：常驻克制柔和的淡强调色微胶囊（盾牌图标 + 数量），悬停即预览避让进程名单。
pub fn hotkey_exclusion_trigger(
    id: impl Into<ElementId>,
    row_group: SharedString,
    excluded_apps: &[String],
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = format_hotkey_exclusion_tooltip(excluded_apps);
    if excluded_apps.is_empty() {
        div()
            .id(id)
            .size(spx(26.0))
            .flex_shrink_0()
            .rounded(spx(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .invisible()
            .group_hover(row_group, |s| s.visible())
            .text_color(pal.text_muted)
            .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .child(lucide_svg("shield", scale_dim(13.5)).text_color(pal.text_muted))
    } else {
        let count_str = excluded_apps.len().to_string();
        h_dir()
            .id(id)
            .h(spx(24.0))
            .px(spx(8.0))
            .flex_shrink_0()
            .rounded(px(999.0))
            .items_center()
            .justify_center()
            .gap(spx(3.5))
            .cursor_pointer()
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.accent_border)
            .hover(move |s| s.bg(pal.accent_soft))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .child(lucide_svg("shield", scale_dim(12.0)).text_color(pal.accent_text))
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.accent_text)
                    .tabular_nums()
                    .whitespace_nowrap()
                    .child(count_str),
            )
    }
}

/// 将快捷键字符串统一规范为宽敞舒展的物理键帽文本（如 `"Ctrl+Shift+Escape"` -> `"Ctrl + Shift + Esc"`）
#[cfg(test)]
pub fn format_display_keycap_combo(raw: &str) -> String {
    let parts = split_hotkey_tokens(raw);
    if parts.is_empty() {
        String::new()
    } else {
        parts
            .into_iter()
            .map(format_keycap_text_token)
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

/// 逼真 3D 实体机械键帽（高定连贯胶囊或独立实体图标混排，专为新手引导快捷键矩阵打造，共享全站实体键帽语义引擎）
pub fn physical_keycap(combo: &str, mono_font: SharedString, pal: GpuiPalette) -> Div {
    let parts = split_hotkey_tokens(combo);
    if parts.is_empty() {
        return div()
            .px(spx(9.0))
            .py(spx(3.0))
            .rounded(spx(6.5))
            .bg(pal.control_track)
            .border_1()
            .border_color(pal.border_hairline)
            .text_size(fpx(TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .whitespace_nowrap()
            .child(i18n::t_or("hotkey.unbound", "未绑定", "Unbound"));
    }

    let tok = pbt_keycap_tokens(pal);
    let mut inner = h_flex().gap(spx(4.5)).items_center();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            inner = inner.child(
                div()
                    .font_family(mono_font.clone())
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child("+"),
            );
        }
        inner = inner.child(render_keycap_glyph(
            part,
            13.2,
            TYPE_CAPTION,
            mono_font.clone(),
            FontWeight::SEMIBOLD,
            tok.text_col,
        ));
    }

    div()
        .h(spx(27.0))
        .min_w(spx(32.0))
        .px(spx(10.0))
        .pb(px(1.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(7.0))
        .bg(tok.face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.5))
        .border_color(tok.border_top_side)
        .child(inner)
        .shadow(vec![
            BoxShadow {
                color: tok.top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: tok.wall_bottom,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.contact_shadow,
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(1.5),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: tok.ambient_shadow,
                offset: point(px(0.0), px(3.0)),
                blur_radius: px(6.0),
                spread_radius: px(-1.0),
                inset: false,
            },
        ])
}

/// 迷你 3D 实体语法键帽（用于底部搜索前缀速查条：`app:` / `bm:` / `cmd:` / `content:` / `Space`）
pub fn physical_syntax_keycap(
    token: &str,
    accented: bool,
    mono_font: SharedString,
    pal: GpuiPalette,
) -> Div {
    let face_bg = if accented {
        pal.accent_soft
    } else if pal.dark {
        Hsla::from(rgb(0x252A38))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };
    let border_col = if accented {
        pal.accent_border
    } else if pal.dark {
        Hsla::from(rgb(0x3B4357))
    } else {
        Hsla::from(rgb(0xD6DCE8))
    };
    let text_col = if accented {
        pal.text_primary
    } else {
        pal.accent_text
    };
    div()
        .h(spx(23.0))
        .px(spx(7.5))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(spx(6.0))
        .bg(face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(border_col)
        .shadow(vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.32 } else { 0.07 }),
            offset: point(px(0.0), px(1.5)),
            blur_radius: px(2.5),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(
            div()
                .font_family(mono_font)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_col)
                .whitespace_nowrap()
                .child(ltr_isolate(token)),
        )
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

// ═════════════════════════════════════════════════════════════════════════════
// 全仓统一「离线手动下载直链展示 + 本地导入校验热重载」纯数据驱动原语 (SSOT)
// ═════════════════════════════════════════════════════════════════════════════

/// 单个模型文件的镜像直链描述（对接后端 `downloadManifest.packs[].files[].urls[]`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelMirrorLink {
    pub label: String,
    pub host: String,
    pub url: String,
}

/// 单个规范模型文件条目（对接后端 `downloadManifest.packs[].files[]`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelFileSpec {
    pub file_name: String,
    pub expected_bytes: u64,
    pub min_bytes: u64,
    pub installed: bool,
    pub urls: Vec<OfflineModelMirrorLink>,
}

/// 离线模型包规格（对接后端 `downloadManifest.packs[]`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModelPackSpec {
    pub pack_id: String,
    pub pack_title: String,
    pub target_dir: String,
    pub installed: bool,
    pub files: Vec<OfflineModelFileSpec>,
}

/// 离线模型面板交互回调集合（纯回调解耦，不反向依赖任何业务视图）
pub struct OfflineModelPanelActions {
    pub on_copy_url: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_open_url: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_copy_all_urls: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_import_files: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_import_folder: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_rescan: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_open_dir: Rc<dyn Fn(String, &mut Window, &mut App)>,
}

/// 将预期文件字节数格式化为清晰的约略体积字符串（如 `~73.1 MB`、`~512 KB`）
pub fn format_expected_model_size(bytes: u64) -> String {
    if bytes == 0 {
        return i18n::t_or_str("", "体积未知", "Unknown size");
    }
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if bytes >= 1024 * 1024 {
        format!("~{:.1} MB", (bytes as f64) / MIB)
    } else if bytes >= 1024 {
        format!("~{:.0} KB", (bytes as f64) / KIB)
    } else {
        format!("~{bytes} B")
    }
}

/// 从后端 `downloadManifest` JSON 统一解析全部离线模型包清单
pub fn parse_offline_model_manifest(manifest: &serde_json::Value) -> Vec<OfflineModelPackSpec> {
    let default_target_dir = manifest
        .get("targetDir")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(packs_arr) = manifest.get("packs").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(packs_arr.len());
    for pack in packs_arr {
        let pack_id = pack
            .get("packId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if pack_id.is_empty() {
            continue;
        }
        let pack_title = pack
            .get("packTitle")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&pack_id)
            .to_string();
        let target_dir = pack
            .get("targetDir")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| default_target_dir.clone());
        let installed = pack
            .get("installed")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let files = pack
            .get("files")
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|f| {
                        let file_name = f
                            .get("fileName")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if file_name.is_empty() {
                            return None;
                        }
                        let expected_bytes = f
                            .get("expectedBytes")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let min_bytes = f
                            .get("minBytes")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let file_installed = f
                            .get("installed")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let urls = f
                            .get("urls")
                            .and_then(serde_json::Value::as_array)
                            .map(|uarr| {
                                uarr.iter()
                                    .filter_map(|u| {
                                        let url = u
                                            .get("url")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("")
                                            .trim()
                                            .to_string();
                                        if url.is_empty() {
                                            return None;
                                        }
                                        let host = u
                                            .get("host")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("")
                                            .trim()
                                            .to_string();
                                        let label = u
                                            .get("label")
                                            .and_then(serde_json::Value::as_str)
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .map(String::from)
                                            .unwrap_or_else(|| {
                                                if !host.is_empty() {
                                                    host.clone()
                                                } else {
                                                    i18n::t_or_str("", "镜像直链", "Mirror Link")
                                                }
                                            });
                                        Some(OfflineModelMirrorLink { label, host, url })
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        Some(OfflineModelFileSpec {
                            file_name,
                            expected_bytes,
                            min_bytes,
                            installed: file_installed,
                            urls,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        out.push(OfflineModelPackSpec {
            pack_id,
            pack_title,
            target_dir,
            installed,
            files,
        });
    }
    out
}

/// 按 `packId` 从后端 `downloadManifest` 中精准查找单个离线模型包
pub fn find_offline_pack_spec(
    manifest: &serde_json::Value,
    pack_id: &str,
) -> Option<OfflineModelPackSpec> {
    parse_offline_model_manifest(manifest)
        .into_iter()
        .find(|p| p.pack_id.eq_ignore_ascii_case(pack_id))
}

/// 汇总当前模型包的全部真实直链文本（带文件注释头，方便粘贴到浏览器或批量下载器）
pub fn collect_offline_pack_urls_text(pack: &OfflineModelPackSpec) -> String {
    let mut lines = Vec::new();
    for file in &pack.files {
        if file.urls.is_empty() {
            continue;
        }
        lines.push(format!(
            "# {} ({})",
            file.file_name,
            format_expected_model_size(file.expected_bytes)
        ));
        for mirror in &file.urls {
            lines.push(mirror.url.clone());
        }
    }
    lines.join("\n")
}

/// 全仓统一「离线手动下载直链展示 + 本地导入校验热重载」可复用面板原语
///
/// 对标 VS Code / Umi-OCR / Blender 离线安装体验：
///   1. 展示规范文件名 + 预计体积 + 已就绪/待下载状态徽章；
///   2. 展示全部真实镜像直链（ModelScope CN / HF-Mirror / 备源），长 URL 截断防溢出并悬停全文 Tooltip，
///      每条配「复制链接」与「浏览器打开」；
///   3. 底部统一工具栏提供「复制全部链接」「导入本地文件 / 压缩包 (.onnx/.zip)」「导入文件夹」
///      「重新扫描目录」「打开模型目录」。
pub fn offline_model_manifest_panel(
    id_prefix: impl Into<String>,
    pack: &OfflineModelPackSpec,
    is_narrow: bool,
    pal: GpuiPalette,
    actions: OfflineModelPanelActions,
) -> Div {
    let prefix = id_prefix.into();
    let total_files = pack.files.len();
    let ready_files = pack.files.iter().filter(|f| f.installed).count();
    let all_urls_text = collect_offline_pack_urls_text(pack);
    let has_any_url = !all_urls_text.is_empty();
    let target_dir = pack.target_dir.clone();

    let copy_all_cb = actions.on_copy_all_urls.clone();
    let import_files_cb = actions.on_import_files.clone();
    let import_folder_cb = actions.on_import_folder.clone();
    let rescan_cb = actions.on_rescan.clone();
    let open_dir_cb = actions.on_open_dir.clone();

    let ready_pill_text = {
        let tmpl = i18n::t_or_str(
            "",
            "{{ready}}/{{total}} 文件已就绪",
            "{{ready}}/{{total}} files ready",
        );
        tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[
                ("ready", &ready_files.to_string()),
                ("total", &total_files.to_string()),
            ],
            is_rtl(),
        )
    };
    let target_dir_label = {
        let tmpl = i18n::t_or_str("", "目标目录：{{dir}}", "Target directory: {{dir}}");
        tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[("dir", target_dir.as_str())],
            is_rtl(),
        )
    };

    v_flex()
        .w_full()
        .min_w_0()
        .p(px(12.0))
        .rounded(px(R_CARD))
        .bg(pal.surface_elevated)
        .border_1()
        .border_color(pal.border_hairline)
        .gap(px(10.0))
        // ── 顶部标题栏：说明 + 文件就绪计数 ──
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
                        .gap(spx(6.0))
                        .items_center()
                        .min_w_0()
                        .child(lucide_svg("link", scale_dim(13.5)).text_color(pal.accent_text))
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or(
                                    "",
                                    "离线手动下载直链与本地导入",
                                    "Offline Direct Download Links & Local Import",
                                )),
                        ),
                )
                .child(status_pill(
                    if total_files > 0 && ready_files == total_files {
                        pal.success
                    } else if ready_files > 0 {
                        pal.accent
                    } else {
                        pal.warning
                    },
                    ready_pill_text,
                    pal,
                )),
        )
        // ── 目标存放目录（截断防溢出 + 悬停全文） ──
        .when(!target_dir.is_empty(), |col| {
            col.child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(5.0))
                    .items_center()
                    .child(lucide_svg("folder", 12.5).text_color(pal.text_muted))
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("{prefix}-target-dir")),
                            target_dir_label,
                            TYPE_CAPTION,
                            FontWeight::MEDIUM,
                            pal.text_muted,
                        )
                        .flex_1()
                        .font_family(cached_mono_font_family()),
                    ),
            )
        })
        // ── 规范文件与镜像直链清单 ──
        .child(if pack.files.is_empty() {
            div()
                .w_full()
                .px(spx(10.0))
                .py(spx(8.0))
                .rounded(spx(R_CONTROL))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.border_hairline)
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_normal()
                .text_start_dir()
                .text_color(pal.text_muted)
                .child(i18n::t_or(
                    "",
                    "联机状态就绪后将自动展示官方镜像直链；您也可直接点击下方按钮导入已下载的 .onnx / .zip 模型包。",
                    "Official mirror links will appear automatically once connected; you can also import downloaded .onnx / .zip model packs below.",
                ))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(8.0))
                .children(pack.files.iter().enumerate().map(|(fi, file)| {
                    let size_lbl = ltr_isolate(&format_expected_model_size(file.expected_bytes));
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(if file.installed {
                            pal.accent_border
                        } else {
                            pal.border_hairline
                        })
                        .gap(px(7.0))
                        // 文件名 + 预计体积 + 就绪状态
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
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(code_badge(&file.file_name, pal))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .tabular_nums()
                                                .whitespace_nowrap()
                                                .text_color(pal.text_muted)
                                                .child(size_lbl),
                                        ),
                                )
                                .child(if file.installed {
                                    status_pill(
                                        pal.success,
                                        i18n::t_or_str("", "已就绪", "Ready"),
                                        pal,
                                    )
                                } else {
                                    status_pill(
                                        pal.warning,
                                        i18n::t_or_str("", "待下载", "Pending"),
                                        pal,
                                    )
                                }),
                        )
                        // 全部真实镜像直链列表
                        .children(file.urls.iter().enumerate().map(|(ui, mirror)| {
                            let url_copy = mirror.url.clone();
                            let url_open = mirror.url.clone();
                            let on_copy = actions.on_copy_url.clone();
                            let on_open = actions.on_open_url.clone();
                            let row = div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .when(is_narrow, |d| d.flex_col().items_stretch())
                                .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                .gap(px(6.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(R_CHIP))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(micro_tag(
                                            ltr_isolate(&mirror.label).to_string(),
                                            ui == 0,
                                            pal,
                                        ))
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!(
                                                    "{prefix}-f{fi}-u{ui}-txt"
                                                )),
                                                ltr_isolate(&mirror.url).to_string(),
                                                TYPE_CAPTION,
                                                FontWeight::MEDIUM,
                                                pal.text_secondary,
                                            )
                                            .flex_1()
                                            .font_family(cached_mono_font_family()),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            t3k_button(
                                                SharedString::from(format!(
                                                    "{prefix}-f{fi}-u{ui}-cp"
                                                )),
                                                i18n::t_or("", "复制链接", "Copy Link"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .px(px(9.0))
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(move |_, window, cx| {
                                                on_copy(url_copy.clone(), window, cx);
                                            }),
                                        )
                                        .child(
                                            t3k_button(
                                                SharedString::from(format!(
                                                    "{prefix}-f{fi}-u{ui}-open"
                                                )),
                                                i18n::t_or("", "浏览器打开", "Open in Browser"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .px(px(9.0))
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(move |_, window, cx| {
                                                on_open(url_open.clone(), window, cx);
                                            }),
                                        ),
                                );
                            row
                        }))
                }))
                .into_any_element()
        })
        // ── 底部统一离线导入工具栏 ──
        .child(
            h_dir()
                .w_full()
                .min_w_0()
                .pt(px(2.0))
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .when(has_any_url, |bar| {
                    let payload_all = all_urls_text.clone();
                    bar.child(
                        t3k_button(
                            SharedString::from(format!("{prefix}-copy-all")),
                            i18n::t_or("", "复制全部链接", "Copy All Links"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .px(px(10.0))
                        .icon(t3k_btn_icon("copy"))
                        .on_click(move |_, window, cx| {
                            copy_all_cb(payload_all.clone(), window, cx);
                        }),
                    )
                })
                .child(
                    t3k_button(
                        SharedString::from(format!("{prefix}-import-files")),
                        i18n::t_or(
                            "",
                            "导入本地文件 / 压缩包 (.onnx/.zip)",
                            "Import Files / Archive (.onnx/.zip)",
                        ),
                        BTN_H_COMPACT,
                    )
                    .primary()
                    .px(px(11.0))
                    .icon(t3k_btn_icon("upload"))
                    .on_click(move |_, window, cx| {
                        import_files_cb(window, cx);
                    }),
                )
                .child(
                    t3k_button(
                        SharedString::from(format!("{prefix}-import-folder")),
                        i18n::t_or("", "导入文件夹", "Import Folder"),
                        BTN_H_COMPACT,
                    )
                    .outline()
                    .px(px(10.0))
                    .icon(t3k_btn_icon("folder-input"))
                    .on_click(move |_, window, cx| {
                        import_folder_cb(window, cx);
                    }),
                )
                .child(
                    t3k_button(
                        SharedString::from(format!("{prefix}-rescan")),
                        i18n::t_or("", "重新扫描目录", "Rescan Directory"),
                        BTN_H_COMPACT,
                    )
                    .outline()
                    .px(px(10.0))
                    .icon(t3k_btn_icon("refresh-cw"))
                    .on_click(move |_, window, cx| {
                        rescan_cb(window, cx);
                    }),
                )
                .when(!target_dir.is_empty(), |bar| {
                    let dir_arg = target_dir.clone();
                    bar.child(
                        t3k_button(
                            SharedString::from(format!("{prefix}-open-dir")),
                            i18n::t_or("", "打开模型目录", "Open Model Folder"),
                            BTN_H_COMPACT,
                        )
                        .ghost()
                        .px(px(10.0))
                        .icon(t3k_btn_icon("folder-open"))
                        .on_click(move |_, window, cx| {
                            open_dir_cb(dir_arg.clone(), window, cx);
                        }),
                    )
                }),
        )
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
                .font_weight(if checked {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if checked {
                    pal.text_primary
                } else {
                    pal.text_secondary
                })
                .child(label.into()),
        )
}

// ─────────────────────────────────────────────────────────────────────────────
// 纯净通用层原始软件图标缓存与渲染原语（零业务耦合、零反向依赖、128 项有界 LRU）
// ─────────────────────────────────────────────────────────────────────────────

const APP_ICON_CACHE_MAX_ENTRIES: usize = 128;
const APP_ICON_MAX_DECODED_BYTES: usize = 2 * 1024 * 1024;
const PROCESS_ICON_KEY_PREFIX: &str = "proc:";

struct LruAppIconEntry {
    uri_hash: u64,
    image: Option<Arc<Image>>,
    last_used: u64,
}

#[derive(Default)]
struct AppIconCacheState {
    clock: u64,
    entries: HashMap<String, LruAppIconEntry>,
}

impl AppIconCacheState {
    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn evict_lru_if_needed(&mut self) {
        while self.entries.len() >= APP_ICON_CACHE_MAX_ENTRIES {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = victim {
                self.entries.remove(&k);
            } else {
                break;
            }
        }
    }
}

fn app_icon_cache() -> &'static Mutex<AppIconCacheState> {
    static CACHE: OnceLock<Mutex<AppIconCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(AppIconCacheState::default()))
}

fn hash_str_64(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

fn normalize_process_icon_key(process_name: &str) -> String {
    let trimmed = process_name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase()
}

fn decode_base64_icon_bytes(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() || clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

fn detect_icon_image_format(mime_hint: &str, bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(ImageFormat::Bmp);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"\x00\x00\x01\x00" {
        return Some(ImageFormat::Ico);
    }
    let lower = mime_hint.to_ascii_lowercase();
    if lower.contains("png") {
        Some(ImageFormat::Png)
    } else if lower.contains("jpeg") || lower.contains("jpg") {
        Some(ImageFormat::Jpeg)
    } else if lower.contains("webp") {
        Some(ImageFormat::Webp)
    } else if lower.contains("gif") {
        Some(ImageFormat::Gif)
    } else if lower.contains("bmp") {
        Some(ImageFormat::Bmp)
    } else if lower.contains("icon") || lower.contains("ico") {
        Some(ImageFormat::Ico)
    } else {
        None
    }
}

fn decode_icon_data_uri_raw(data_uri: &str) -> Option<Arc<Image>> {
    let trimmed = data_uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (mime_hint, b64_part) = if let Some(comma) = trimmed.find(',') {
        (&trimmed[..comma], &trimmed[comma + 1..])
    } else {
        ("", trimmed)
    };
    let bytes = decode_base64_icon_bytes(b64_part)?;
    if bytes.is_empty() || bytes.len() > APP_ICON_MAX_DECODED_BYTES {
        return None;
    }
    let fmt = detect_icon_image_format(mime_hint, &bytes)?;
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

/// 解码或从有界 128 项 LRU 缓存中 O(1) 读取软件图标（相同键且内容哈希一致时直接复用）
pub fn decode_or_get_cached_app_icon(cache_key: &str, data_uri: &str) -> Option<Arc<Image>> {
    let key = cache_key.trim();
    let uri = data_uri.trim();
    if key.is_empty() || uri.is_empty() {
        return None;
    }
    let uri_hash = hash_str_64(uri);
    if let Ok(mut guard) = app_icon_cache().lock() {
        let tick = guard.next_tick();
        if let Some(entry) = guard.entries.get_mut(key) {
            if entry.uri_hash == uri_hash {
                entry.last_used = tick;
                return entry.image.clone();
            }
        }
    }

    let decoded = decode_icon_data_uri_raw(uri);
    if let Ok(mut guard) = app_icon_cache().lock() {
        let tick = guard.next_tick();
        if !guard.entries.contains_key(key) {
            guard.evict_lru_if_needed();
        }
        guard.entries.insert(
            key.to_string(),
            LruAppIconEntry {
                uri_hash,
                image: decoded.clone(),
                last_used: tick,
            },
        );
    }
    decoded
}

/// 清空全局软件图标 LRU 缓存（供关窗或冷路径内存修剪调用，立即归还位图堆内存）
#[allow(dead_code)]
pub fn clear_app_icon_cache() {
    if let Ok(mut guard) = app_icon_cache().lock() {
        guard.entries.clear();
        guard.clock = 0;
    }
}

/// 将进程名与真实软件图标 Data URI 规范化写入全局 LRU 缓存（统一小写 exe 名，全站进程芯片 O(1) 共享）
pub fn cache_process_icon_uri(process_name: &str, data_uri: &str) {
    let norm = normalize_process_icon_key(process_name);
    if norm.is_empty() || data_uri.trim().is_empty() {
        return;
    }
    let key = format!("{PROCESS_ICON_KEY_PREFIX}{norm}");
    let _ = decode_or_get_cached_app_icon(&key, data_uri);
}

/// 按进程名 O(1) 查询全局软件图标缓存（自动归一化大小写与路径前缀）
pub fn get_cached_process_icon(process_name: &str) -> Option<Arc<Image>> {
    let norm = normalize_process_icon_key(process_name);
    if norm.is_empty() {
        return None;
    }
    let prefixed = format!("{PROCESS_ICON_KEY_PREFIX}{norm}");
    let mut guard = app_icon_cache().lock().ok()?;
    let tick = guard.next_tick();
    if let Some(entry) = guard.entries.get_mut(&prefixed) {
        entry.last_used = tick;
        return entry.image.clone();
    }
    if let Some(entry) = guard.entries.get_mut(&norm) {
        entry.last_used = tick;
        return entry.image.clone();
    }
    None
}

/// 纯净通用软件图标渲染原语：命中真实彩色图标时以高分屏 `ObjectFit::Contain` 锐利渲染，
/// 否则优雅降级为指定 Lucide 矢量图标。
pub fn app_icon_badge(
    icon_img: Option<Arc<Image>>,
    fallback_lucide: &'static str,
    size_px: f32,
    fallback_color: Hsla,
) -> AnyElement {
    let eff = scale_dim(size_px);
    if let Some(image) = icon_img {
        img(ImageSource::Image(image))
            .size(px(eff))
            .flex_shrink_0()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        lucide_svg(fallback_lucide, eff)
            .flex_shrink_0()
            .text_color(fallback_color)
            .into_any_element()
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycap_visual_maps_all_physical_keyboard_symbols_and_abbreviations() {
        assert_eq!(resolve_keycap_visual("Win"), KeycapVisual::Icon("key-win"));
        assert_eq!(resolve_keycap_visual("Super"), KeycapVisual::Icon("key-win"));
        assert_eq!(resolve_keycap_visual("MediaPrev"), KeycapVisual::Icon("skip-back"));
        assert_eq!(resolve_keycap_visual("MediaNext"), KeycapVisual::Icon("skip-forward"));
        assert_eq!(resolve_keycap_visual("PlayPause"), KeycapVisual::Icon("key-play-pause"));
        assert_eq!(resolve_keycap_visual("MediaStop"), KeycapVisual::Icon("key-stop"));
        assert_eq!(resolve_keycap_visual("VolumeMute"), KeycapVisual::Icon("volume-x"));
        assert_eq!(resolve_keycap_visual("VolumeDown"), KeycapVisual::Icon("volume-1"));
        assert_eq!(resolve_keycap_visual("VolumeUp"), KeycapVisual::Icon("volume-2"));
        assert_eq!(resolve_keycap_visual("Backspace"), KeycapVisual::Icon("key-backspace"));
        assert_eq!(resolve_keycap_visual("Bksp"), KeycapVisual::Icon("key-backspace"));
        assert_eq!(resolve_keycap_visual("Up"), KeycapVisual::Icon("arrow-up"));
        assert_eq!(resolve_keycap_visual("Down"), KeycapVisual::Icon("arrow-down"));
        assert_eq!(resolve_keycap_visual("Left"), KeycapVisual::Icon("arrow-left"));
        assert_eq!(resolve_keycap_visual("Right"), KeycapVisual::Icon("arrow-right"));
        assert_eq!(resolve_keycap_visual("Escape"), KeycapVisual::Text("Esc"));
        assert_eq!(resolve_keycap_visual("Delete"), KeycapVisual::Text("Del"));
        assert_eq!(resolve_keycap_visual("Insert"), KeycapVisual::Text("Ins"));
        assert_eq!(resolve_keycap_visual("PageUp"), KeycapVisual::Text("PgUp"));
        assert_eq!(resolve_keycap_visual("PageDown"), KeycapVisual::Text("PgDn"));
        assert_eq!(resolve_keycap_visual("PrintScreen"), KeycapVisual::Text("PrtSc"));
        assert_eq!(resolve_keycap_visual("Double"), KeycapVisual::Text("双击"));
        assert_eq!(resolve_keycap_visual("F1"), KeycapVisual::Verbatim);
        assert_eq!(format_display_keycap_combo("Ctrl+Shift+Escape"), "Ctrl + Shift + Esc");
        assert_eq!(format_display_keycap_combo("Ctrl+Alt+Bksp"), "Ctrl + Alt + ⌫");
        assert_eq!(format_display_keycap_combo("Alt+Left"), "Alt + ←");
    }

    #[test]
    fn monitor_mockup_preserves_real_physical_aspect_ratios_across_displays() {
        // 16:10 笔电屏 (3456x2160) -> 精确 1.60 比例
        let (w1, h1) = compute_monitor_mockup_size(3456, 2160, 480.0, 275.0);
        assert_eq!((w1, h1), (440.0, 275.0));
        assert_eq!(format_monitor_aspect_badge(3456, 2160), "16:10");

        // 16:9 标准屏 (2560x1440) -> 精确 1.778 比例
        let (w2, h2) = compute_monitor_mockup_size(2560, 1440, 480.0, 275.0);
        assert_eq!((w2, h2), (480.0, 270.0));
        assert_eq!(format_monitor_aspect_badge(2560, 1440), "16:9");

        // 21:9 带鱼屏 (3440x1440) -> 更宽更扁
        let (w3, h3) = compute_monitor_mockup_size(3440, 1440, 500.0, 275.0);
        assert_eq!(w3, 500.0);
        assert!((205.0..=215.0).contains(&h3));
        assert_eq!(format_monitor_aspect_badge(3440, 1440), "21:9");

        // 9:16 竖屏副屏 (1080x1920) -> 真正竖起来
        let (w4, h4) = compute_monitor_mockup_size(1080, 1920, 480.0, 275.0);
        assert_eq!(h4, 275.0);
        assert!((150.0..=160.0).contains(&w4));
        assert_eq!(format_monitor_aspect_badge(1080, 1920), "9:16 竖屏");
    }

    #[test]
    fn truncated_text_width_estimator_distinguishes_short_and_overflowing_cells() {
        assert!(!is_text_likely_truncated("main.rs", 120.0, 12.5));
        assert!(is_text_likely_truncated(
            "C:\\Users\\Developer\\Projects\\Tools3000\\src\\ui_gpui\\gpui_host\\src\\views\\search_table.rs",
            220.0,
            12.5
        ));
        assert!(is_text_likely_truncated("全局快速搜索与智能排序配置说明", 140.0, 13.0));
        assert!(!is_text_likely_truncated("全局搜索", 140.0, 13.0));
        assert!(!is_text_likely_truncated("   ", 20.0, 12.0));
    }

    #[test]
    fn studio_alabaster_and_obsidian_palette_have_airy_card_shadows_and_layered_surfaces() {
        assert!(!card_shadows(false).is_empty());
        assert!(!card_shadows(true).is_empty());
        let solid_mat = crate::theme_bridge::find_material_spec_by_id("solid").material;
        let light = GpuiPalette::build_palette(false, "blue", solid_mat, false);
        let dark = GpuiPalette::build_palette(true, "blue", solid_mat, false);
        assert!(!light.dark && dark.dark);
        assert_ne!(light.window_bg, light.paper_bg);
        assert_ne!(dark.window_bg, dark.paper_bg);
        assert_eq!(light.accent_hex, 0x2563EB);
        assert_eq!(dark.accent_hex, 0x3B82F6);
        assert_eq!(format_display_keycap_combo("Alt+Space"), "Alt + Space");
        assert_eq!(format_display_keycap_combo("Win+Shift+~"), "Win + Shift + ~");
        assert_eq!(format_display_keycap_combo(" F1 "), "F1");
        assert_eq!(format_display_keycap_combo("  "), "");
        assert_eq!(split_hotkey_tokens("Alt+Shift+Space"), vec!["Alt", "Shift", "Space"]);
        assert_eq!(split_hotkey_tokens("Ctrl++"), vec!["Ctrl", "+"]);
        assert_eq!(split_hotkey_tokens("+"), vec!["+"]);
        assert_eq!(split_hotkey_tokens("  "), Vec::<&str>::new());
        assert!(!cached_mono_font_family().is_empty());
    }

    #[test]
    fn closing_motto_rule_gradient_has_visible_peak_and_consistent_hue() {
        let mica_mat = crate::theme_bridge::find_material_spec_by_id("mica").material;
        for accent in ["blue", "amber", "emerald", "violet", "rose"] {
            for dark in [false, true] {
                let pal = GpuiPalette::build_palette(dark, accent, mica_mat, true);
                let peak = closing_motto_rule_peak_color(pal);
                // 严禁退回低对比度 accent_soft (alpha ~0.08 隐形线)，确保 1px 细线在深浅色下均温润清晰
                assert!(
                    peak.a >= 0.36 && peak.a <= 0.52,
                    "accent={accent} dark={dark} alpha={}",
                    peak.a
                );
                assert!(peak.s >= 0.14 && peak.s <= 0.52);
            }
        }
    }

    #[test]
    fn material_preview_swatch_renders_all_registered_presets_without_panic() {
        for spec in crate::theme_bridge::MATERIAL_PRESETS {
            for dark in [false, true] {
                let pal = GpuiPalette::build_palette(dark, "blue", spec.material, true);
                let _std_swatch = material_preview_swatch(spec, dark, pal);
                let _mini_swatch = material_preview_swatch_sized(spec, dark, 18.0, 4.5, pal);
                let _shadows = card_shadows_for_palette(pal);
            }
        }
    }

    #[test]
    fn app_icon_lru_cache_normalizes_process_names_and_enforces_128_bound() {
        // 最小合法 1x1 透明 PNG
        const PNG_1X1_URI: &str =
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        clear_app_icon_cache();

        // 非法或空输入安全返回 None
        assert!(decode_or_get_cached_app_icon("", PNG_1X1_URI).is_none());
        assert!(decode_or_get_cached_app_icon("k1", "").is_none());
        assert!(decode_or_get_cached_app_icon("k1", "data:image/png;base64,!!!").is_none());

        // 进程名大小写与路径规范化共享缓存
        cache_process_icon_uri("C:\\Program Files\\VSCode\\Code.EXE", PNG_1X1_URI);
        let hit_a = get_cached_process_icon("code.exe").expect("cached lowercase match");
        let hit_b = get_cached_process_icon("  CODE.exe ").expect("cached trimmed uppercase match");
        assert!(Arc::ptr_eq(&hit_a, &hit_b));

        // 填满 128 项并验证真正 LRU 淘汰最冷条目、保留近期热点条目
        clear_app_icon_cache();
        for idx in 0..APP_ICON_CACHE_MAX_ENTRIES {
            let k = format!("slot-{idx}");
            assert!(decode_or_get_cached_app_icon(&k, PNG_1X1_URI).is_some());
        }
        // 刷新 slot-0 使其成为最新热点，此时 slot-1 成为最冷项
        assert!(decode_or_get_cached_app_icon("slot-0", PNG_1X1_URI).is_some());
        // 插入第 129 项：应淘汰 slot-1，保留 slot-0
        assert!(decode_or_get_cached_app_icon("slot-overflow", PNG_1X1_URI).is_some());
        {
            let guard = app_icon_cache().lock().unwrap();
            assert_eq!(guard.entries.len(), APP_ICON_CACHE_MAX_ENTRIES);
            assert!(guard.entries.contains_key("slot-0"));
            assert!(guard.entries.contains_key("slot-overflow"));
            assert!(!guard.entries.contains_key("slot-1"));
        }

        // 清空释放
        clear_app_icon_cache();
        assert!(get_cached_process_icon("code.exe").is_none());
    }

    #[test]
    fn offline_model_manifest_parser_and_size_formatter_handle_real_backend_payload() {
        let raw = serde_json::json!({
            "targetDir": "C:\\Users\\Demo\\AppData\\Local\\Tools3000\\models\\ocr",
            "packs": [
                {
                    "packId": "server_enhance",
                    "packTitle": "PP-OCRv6 Server High-Precision",
                    "targetDir": "C:\\Users\\Demo\\AppData\\Local\\Tools3000\\models\\ocr",
                    "installed": false,
                    "files": [
                        {
                            "fileName": "ch_PP-OCRv5_rec_server_infer.onnx",
                            "expectedBytes": 76_650_000_u64,
                            "minBytes": 50_000_000_u64,
                            "installed": false,
                            "urls": [
                                {
                                    "label": "ModelScope CN",
                                    "host": "modelscope.cn",
                                    "url": "https://modelscope.cn/models/example/server.onnx"
                                },
                                {
                                    "label": "HF-Mirror CN",
                                    "host": "hf-mirror.com",
                                    "url": "https://hf-mirror.com/example/server.onnx"
                                }
                            ]
                        }
                    ]
                }
            ]
        });

        let pack = find_offline_pack_spec(&raw, "server_enhance").expect("server_enhance pack");
        assert_eq!(pack.files.len(), 1);
        assert_eq!(pack.files[0].file_name, "ch_PP-OCRv5_rec_server_infer.onnx");
        assert_eq!(pack.files[0].urls.len(), 2);
        assert_eq!(pack.files[0].urls[0].label, "ModelScope CN");
        assert_eq!(format_expected_model_size(76_650_000), "~73.1 MB");
        assert_eq!(format_expected_model_size(524_288), "~512 KB");
        assert_eq!(format_expected_model_size(0), "体积未知");

        let all_urls = collect_offline_pack_urls_text(&pack);
        assert!(all_urls.contains("ch_PP-OCRv5_rec_server_infer.onnx"));
        assert!(all_urls.contains("https://modelscope.cn/models/example/server.onnx"));
        assert!(all_urls.contains("https://hf-mirror.com/example/server.onnx"));
    }

    #[test]
    fn microcrystal_button_metrics_and_shadow_stacks_meet_design_floors() {
        assert!(BTN_H_STANDARD >= 32.0, "standard button height must be >= 32px");
        assert!(BTN_H_COMPACT >= 28.0, "compact button height must be >= 28px");
        assert!(BTN_H_STANDARD > BTN_H_COMPACT);
        assert!(BTN_RADIUS_PX >= 8.0);
        // 标准/紧凑按钮图标黄金比例（19*0.75 = 14.25px, 18*0.75 = 13.5px），且内文显式锁定 fpx(TYPE_BODY)
        assert!((BTN_SIZE_TOKEN_PX * 0.75 - 14.25).abs() < 0.01);
        assert!((BTN_SIZE_TOKEN_COMPACT_PX * 0.75 - 13.5).abs() < 0.01);
        assert!(BTN_ICON_GAP_STANDARD_PX >= 5.0 && BTN_ICON_GAP_STANDARD_PX < 7.0);
        assert!(BTN_ICON_GAP_COMPACT_PX >= 4.5 && BTN_ICON_GAP_COMPACT_PX <= BTN_ICON_GAP_STANDARD_PX);
        let prim_src = include_str!("ui_primitives.rs");
        assert!(prim_src.contains(".text_size(fpx(TYPE_BODY))"));
        assert!(prim_src.contains("gpui_kit::Styled::h(input, spx(height))"));
        assert!(prim_src.contains("gpui_kit::Styled::h_full(input)"));
        assert!(prim_src.contains("pub fn t3k_textarea("));
        assert!(prim_src.contains(".py(px(0.0))"));
        assert!(prim_src.contains(".line_height(gpui_kit::relative(1.25))"));
        assert!(prim_src.contains("resolved_text_size"));

        for dark in [false, true] {
            let surf = button_surface_shadows(dark);
            assert_eq!(surf.len(), 2);
            assert!(!surf[0].inset, "outer contact shadow must not be inset");
            assert!(surf[1].inset, "inner top highlight bevel must be inset");

            let prim = button_primary_shadows(dark, hsla(217.0 / 360.0, 0.85, 0.54, 1.0));
            assert_eq!(prim.len(), 3);
            assert!(!prim[0].inset);
            assert!(!prim[1].inset);
            assert!(prim[2].inset);

            let sem = button_semantic_shadows(dark);
            assert_eq!(sem.len(), 2);
            assert!(!sem[0].inset);
            assert!(sem[1].inset);
        }
    }

    #[test]
    fn hotkey_exclusion_tooltip_formats_empty_short_and_truncated_lists() {
        assert!(HOTKEY_EXCLUSION_RAIL_WIDTH_PX >= 36.0);
        let empty = format_hotkey_exclusion_tooltip(&[]);
        assert!(!empty.is_empty());

        let one = format_hotkey_exclusion_tooltip(&["antigravity.exe".to_string()]);
        assert!(one.contains("1"));
        assert!(one.contains("antigravity.exe"));
        assert!(!one.contains("..."));

        let many = format_hotkey_exclusion_tooltip(&[
            "a.exe".to_string(),
            "b.exe".to_string(),
            "c.exe".to_string(),
            "d.exe".to_string(),
        ]);
        assert!(many.contains("4"));
        assert!(many.contains("a.exe, b.exe, c.exe ..."));
        assert!(!many.contains("d.exe"));
    }

    #[test]
    fn resolve_keycap_visual_distinguishes_sided_modifiers() {
        assert_eq!(resolve_keycap_visual("LAlt"), KeycapVisual::Text("LAlt"));
        assert_eq!(resolve_keycap_visual("ralt"), KeycapVisual::Text("RAlt"));
        assert_eq!(resolve_keycap_visual("LCtrl"), KeycapVisual::Text("LCtrl"));
        assert_eq!(resolve_keycap_visual("RCtrl"), KeycapVisual::Text("RCtrl"));
        assert_eq!(resolve_keycap_visual("LShift"), KeycapVisual::Text("LShift"));
        assert_eq!(resolve_keycap_visual("RShift"), KeycapVisual::Text("RShift"));
        assert_eq!(resolve_keycap_visual("LWin"), KeycapVisual::Text("LWin"));
        assert_eq!(resolve_keycap_visual("RWin"), KeycapVisual::Text("RWin"));
        assert_eq!(resolve_keycap_visual("Win"), KeycapVisual::Icon("key-win"));
    }
}
