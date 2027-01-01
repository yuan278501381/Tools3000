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
pub use crate::responsive_primitives::{
    readable_content_frame, resolve_split_pane_layout, responsive_row, ContainerMetrics,
    ContainerSizeClass, SplitPaneLayout,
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

/// 构造全站统一无文字幽灵图标按钮（带 tooltip 与 r_6 圆角，杜绝视图层裸写 `Button::new`）
pub fn t3k_icon_button(
    id: impl Into<SharedString>,
    lucide_name: &str,
    tip: impl Into<SharedString>,
    size_px: f32,
) -> Button {
    let icon_token = size_px.clamp(16.0, BTN_SIZE_TOKEN_COMPACT_PX);
    Button::new(id.into())
        .ghost()
        .with_size(Size::Size(spx(icon_token)))
        .size(spx(size_px))
        .rounded(spx(R_CONTROL))
        .icon(t3k_btn_icon(lucide_name))
        .tooltip(tip.into())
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

/// 材质色板感知的正文卡片轻盈空气阴影：
/// - 护眼暖纸自动带微暖茶影；
/// - Win11 半透玻璃材质（尤其是磨砂亚克力 / 深层云母）额外叠加 1px 顶部内高光描边（Glass Specular Rim），
///   令半透卡片与透光底槽形成清晰立体的物理景深而不显脏糊。
pub fn card_shadows_for_palette(pal: GpuiPalette) -> Vec<BoxShadow> {
    let mut shadows = if pal.dark {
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
    };

    if pal.translucent_active {
        let rim_alpha = match (pal.dark, pal.material) {
            (true, crate::theme_bridge::SurfaceMaterial::Acrylic) => 0.11,
            (true, crate::theme_bridge::SurfaceMaterial::MicaAlt) => 0.08,
            (true, _) => 0.055,
            (false, crate::theme_bridge::SurfaceMaterial::Acrylic) => 0.68,
            (false, crate::theme_bridge::SurfaceMaterial::MicaAlt) => 0.56,
            (false, _) => 0.42,
        };
        shadows.push(BoxShadow {
            color: hsla(0.0, 0.0, 1.0, rim_alpha),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: true,
        });
    }

    shadows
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

mod app_icons;
mod keycaps;
mod offline_models;
mod surface_and_badges;

pub use app_icons::*;
pub use keycaps::*;
pub use offline_models::*;
pub use surface_and_badges::*;

#[cfg(test)]
use app_icons::{app_icon_cache, APP_ICON_CACHE_MAX_ENTRIES};

#[cfg(test)]
#[path = "../ui_primitives_tests.rs"]
mod tests;
