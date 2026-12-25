// ─────────────────────────────────────────────────────────────────────────────
// filter_bar.rs — 全站统一声明式筛选与异常诊断框架 (`FacetFilterBar`, SSOT)
//
// 领域架构定位（对标 VS Code / Raycast / Linear / macOS System Settings）：
//   1. 声明式可见性策略 (`FacetVisibility`)：
//      - `Always`            ：常驻锚点（如「全部」复位项）；
//      - `WhenNonEmpty`      ：仅 count > 0 显示（0 值自动裁剪；选中态 Active-Sticky 防丢态）；
//      - `AlertWhenNonEmpty` ：异常/问题专属策略（0 问题时 100% 隐身零红点噪音；> 0 时自动高优浮现）；
//   2. 默认模式 B (`ExceptionOnlyWithMenu` — 极致极简)：
//      - 常态无异常、无筛选时 0 行冗余胶囊墙，仅保留工具栏 1 枚紧凑「筛选」Portal 下拉触发器；
//      - 一旦出现任意异常（内部/外部冲突、待重启、规则冲突、已逾期等），立即在主区域浮现语义诊断胶囊，
//        一键聚焦全部问题条目；
//      - 选中任意普通筛选后，仅浮现当前激活的可关闭 Chip + 一键「清除筛选」；
//      - 修复完最后一条异常归零时，Active-Sticky 保护不闪崩并渲染统一「已全部处理 + 查看全部」收口条；
//   3. 100% 复用 `floating_dropdown` 根级 Portal 几何引擎（自动翻转、整行对齐、常驻滚槽、RTL 镜像），
//      通用层绝对纯净、零 View 反向依赖，全站现有与未来新功能均可几行声明直接接入。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, AnyElement, Bounds, ClickEvent, Div, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, App,
};

use crate::assets_icons::lucide_svg;
use crate::floating_dropdown::{
    compute_floating_dropdown_layout, render_floating_menu_scroll_body, FloatingDropdownInput,
};
use crate::i18n::{self, h_dir, is_rtl, RtlStyledExt};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::typography::{fpx, scale_dim, spx, TypographyExt, TYPE_BODY, TYPE_CAPTION};
use crate::ui_primitives::{
    elevated_card, floating_shadows, pill_shadows, BTN_H_COMPACT, R_CARD, R_CONTROL, STATUSBAR_H,
    TITLEBAR_H,
};

const FACET_MENU_ROW_BASE_H: f32 = 30.0;
const FACET_MENU_ROW_GAP: f32 = 2.0;
const FACET_MENU_PAD_Y_EACH: f32 = 4.0;
const FACET_MENU_BORDER_Y: f32 = 2.0;
const FACET_MENU_MAX_VISIBLE_ROWS: usize = 10;

/// 筛选项可见性策略（单一事实源，消灭各页面散落的 `if count > 0` 与手工归零补丁）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacetVisibility {
    /// 始终保留（如「全部」默认复位项）
    Always,
    /// 仅 `count > 0` 显示；若用户当前正选中则 Active-Sticky 保留防状态丢失
    WhenNonEmpty,
    /// 异常/诊断专属策略：`count == 0` 且未选中时 100% 隐藏；`count > 0` 时自动在主区高亮浮现
    AlertWhenNonEmpty,
}

/// 筛选项语义色调（严格遵守全站 <5% 信号色预算）
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacetTone {
    Neutral,
    Accent,
    Info,
    Warning,
    Danger,
    Success,
}

impl FacetTone {
    #[inline]
    const fn alert_priority(self) -> u8 {
        match self {
            Self::Danger => 0,
            Self::Warning => 1,
            Self::Info => 2,
            Self::Accent => 3,
            Self::Success => 4,
            Self::Neutral => 5,
        }
    }
}

/// 筛选条呈现模式（一套框架兼容两种密度，默认模式 B 极致极简）
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacetBarMode {
    /// 模式 B（默认 · VS Code / Raycast 极致极简）：
    /// 常态 0 行胶囊墙，仅保留工具栏紧凑「筛选」下拉 + 按需浮现异常胶囊 + 当前已激活可关闭 Chip
    ExceptionOnlyWithMenu,
    /// 模式 A（智能内联精简）：
    /// 适合 2~4 个高频主分桶且无下拉需要的轻面板，自动裁剪 0 值项并置前异常项
    InlineAdaptive,
}

/// 单个筛选选项声明
#[derive(Debug, Clone)]
pub struct FacetOptionSpec {
    pub value: String,
    pub label: SharedString,
    pub count: Option<usize>,
    pub visibility: FacetVisibility,
    pub tone: FacetTone,
    pub icon: Option<&'static str>,
}

impl FacetOptionSpec {
    pub fn always(value: impl Into<String>, label: impl Into<SharedString>, count: Option<usize>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            count,
            visibility: FacetVisibility::Always,
            tone: FacetTone::Neutral,
            icon: None,
        }
    }

    pub fn when_non_empty(
        value: impl Into<String>,
        label: impl Into<SharedString>,
        count: usize,
    ) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            count: Some(count),
            visibility: FacetVisibility::WhenNonEmpty,
            tone: FacetTone::Neutral,
            icon: None,
        }
    }

    pub fn alert(
        value: impl Into<String>,
        label: impl Into<SharedString>,
        count: usize,
        tone: FacetTone,
    ) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            count: Some(count),
            visibility: FacetVisibility::AlertWhenNonEmpty,
            tone,
            icon: Some("circle-alert"),
        }
    }

    pub fn with_tone(mut self, tone: FacetTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn with_icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// 一个正交筛选维度声明（例如「状态」「功能域」「收藏」「来源应用」「触发方式」）
#[derive(Debug, Clone)]
pub struct FacetDimensionSpec {
    pub id: &'static str,
    pub title: SharedString,
    pub default_value: String,
    pub active_value: String,
    pub options: Vec<FacetOptionSpec>,
}

impl FacetDimensionSpec {
    pub fn new(
        id: &'static str,
        title: impl Into<SharedString>,
        default_value: impl Into<String>,
        active_value: impl Into<String>,
        options: Vec<FacetOptionSpec>,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            default_value: default_value.into(),
            active_value: active_value.into(),
            options,
        }
    }
}

/// 裁决后的异常诊断浮现胶囊
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAlertPill {
    pub dim_id: &'static str,
    pub value: String,
    pub default_value: String,
    pub label: SharedString,
    pub count: usize,
    pub tone: FacetTone,
    pub icon: &'static str,
    pub active: bool,
    /// 当前正激活且问题已被用户修完归零（Active-Sticky 防闪崩）
    pub resolved_empty: bool,
}

/// 裁决后的已激活筛选 Token Chip（可一键 `×` 取消）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedActiveChip {
    pub dim_id: &'static str,
    pub dim_title: SharedString,
    pub default_value: String,
    pub value: String,
    pub label: SharedString,
    pub count: Option<usize>,
    pub resolved_empty: bool,
}

/// 裁决后的下拉菜单单选项
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMenuOption {
    pub value: String,
    pub label: SharedString,
    pub count: Option<usize>,
    pub tone: FacetTone,
    pub icon: Option<&'static str>,
    pub is_alert: bool,
    pub active: bool,
}

/// 裁决后的下拉菜单维度分区
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMenuGroup {
    pub dim_id: &'static str,
    pub title: SharedString,
    pub default_value: String,
    pub options: Vec<ResolvedMenuOption>,
}

/// 裁决后的模式 A 智能内联胶囊（用于紧凑单维轻面板）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedInlinePill {
    pub dim_id: &'static str,
    pub value: String,
    pub default_value: String,
    pub label: SharedString,
    pub count: Option<usize>,
    pub tone: FacetTone,
    pub icon: Option<&'static str>,
    pub is_alert: bool,
    pub active: bool,
}

/// 纯裁决引擎输出：单次计算驱动触发器、异常浮现条、已激活 Chip、下拉浮层与归零兜底条
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacetBarPlan {
    pub mode: FacetBarMode,
    pub alert_pills: Vec<ResolvedAlertPill>,
    pub active_chips: Vec<ResolvedActiveChip>,
    pub menu_groups: Vec<ResolvedMenuGroup>,
    pub inline_pills: Vec<ResolvedInlinePill>,
    pub active_filter_count: usize,
    pub has_menu_choices: bool,
    pub any_active_resolved_empty: bool,
    pub active_resolved_empty_was_alert: bool,
    /// 所有当前偏离默认值的维度 `(dim_id, default_value)`，供一键「清除筛选」复用
    pub reset_targets: Vec<(&'static str, String)>,
}

impl FacetBarPlan {
    /// 模式 B 下常态无异常且无已激活筛选时为 `false`，信号条完全不占 1 像素高度
    #[inline]
    pub fn has_signal_strip(&self) -> bool {
        match self.mode {
            FacetBarMode::ExceptionOnlyWithMenu => {
                !self.alert_pills.is_empty() || !self.active_chips.is_empty()
            }
            FacetBarMode::InlineAdaptive => self.inline_pills.len() > 1 || !self.alert_pills.is_empty(),
        }
    }
}

/// 纯函数：根据声明式维度规格与呈现模式，裁决全套可见性、排序、Active-Sticky 与归零兜底计划
pub fn resolve_facet_bar_plan(
    dims: &[FacetDimensionSpec],
    mode: FacetBarMode,
) -> FacetBarPlan {
    let mut alert_pills: Vec<(u8, usize, ResolvedAlertPill)> = Vec::new();
    let mut active_chips: Vec<ResolvedActiveChip> = Vec::new();
    let mut menu_groups: Vec<ResolvedMenuGroup> = Vec::new();
    let mut inline_pills: Vec<ResolvedInlinePill> = Vec::new();
    let mut reset_targets: Vec<(&'static str, String)> = Vec::new();
    let mut active_filter_count = 0usize;
    let mut any_active_resolved_empty = false;
    let mut active_resolved_empty_was_alert = false;
    let mut seq = 0usize;

    for dim in dims {
        let is_dim_filtered = dim.active_value != dim.default_value;
        if is_dim_filtered {
            active_filter_count += 1;
            reset_targets.push((dim.id, dim.default_value.clone()));
        }

        let mut visible_menu_opts: Vec<ResolvedMenuOption> = Vec::new();
        let mut active_covered_by_alert = false;
        let mut matched_active_opt: Option<&FacetOptionSpec> = None;

        for opt in &dim.options {
            let is_active = dim.active_value == opt.value;
            if is_active {
                matched_active_opt = Some(opt);
            }
            let raw_count = opt.count;
            let count_zero = raw_count == Some(0);

            match opt.visibility {
                FacetVisibility::Always => {
                    visible_menu_opts.push(ResolvedMenuOption {
                        value: opt.value.clone(),
                        label: opt.label.clone(),
                        count: raw_count,
                        tone: opt.tone,
                        icon: opt.icon,
                        is_alert: false,
                        active: is_active,
                    });
                }
                FacetVisibility::WhenNonEmpty => {
                    if !count_zero || is_active {
                        if is_active && count_zero && is_dim_filtered {
                            any_active_resolved_empty = true;
                        }
                        visible_menu_opts.push(ResolvedMenuOption {
                            value: opt.value.clone(),
                            label: opt.label.clone(),
                            count: raw_count,
                            tone: opt.tone,
                            icon: opt.icon,
                            is_alert: false,
                            active: is_active,
                        });
                    }
                }
                FacetVisibility::AlertWhenNonEmpty => {
                    let c = raw_count.unwrap_or(0);
                    if c > 0 || is_active {
                        let resolved_empty = c == 0 && is_active;
                        if resolved_empty {
                            any_active_resolved_empty = true;
                            active_resolved_empty_was_alert = true;
                        }
                        if is_active {
                            active_covered_by_alert = true;
                        }
                        let pill = ResolvedAlertPill {
                            dim_id: dim.id,
                            value: opt.value.clone(),
                            default_value: dim.default_value.clone(),
                            label: opt.label.clone(),
                            count: c,
                            tone: opt.tone,
                            icon: opt.icon.unwrap_or("circle-alert"),
                            active: is_active,
                            resolved_empty,
                        };
                        alert_pills.push((opt.tone.alert_priority(), seq, pill));
                        seq += 1;

                        visible_menu_opts.push(ResolvedMenuOption {
                            value: opt.value.clone(),
                            label: opt.label.clone(),
                            count: Some(c),
                            tone: opt.tone,
                            icon: Some(opt.icon.unwrap_or("circle-alert")),
                            is_alert: true,
                            active: is_active,
                        });
                    }
                }
            }
        }

        // 若某维度仅剩默认「全部」1 项，或未筛选时仅剩唯一非异常分桶且其计数与默认总计完全相等（如全部模块均已启用，选它 0 过滤效果），
        // 整组从菜单自动隐去（防无意义空菜单 / 同义反复筛选器）
        let is_tautological_single_bucket = !is_dim_filtered
            && visible_menu_opts.len() == 2
            && visible_menu_opts[0].value == dim.default_value
            && !visible_menu_opts[1].is_alert
            && matches!(
                (visible_menu_opts[0].count, visible_menu_opts[1].count),
                (Some(total), Some(single)) if total == single
            );
        if visible_menu_opts.len() > 1 && !is_tautological_single_bucket {
            menu_groups.push(ResolvedMenuGroup {
                dim_id: dim.id,
                title: dim.title.clone(),
                default_value: dim.default_value.clone(),
                options: visible_menu_opts.clone(),
            });
        }

        // 若维度当前处于筛选态，且未被异常浮现胶囊承接，则生成可一键 `×` 取消的 Active Filter Chip
        if is_dim_filtered && !active_covered_by_alert {
            if let Some(opt) = matched_active_opt {
                let resolved_empty = opt.count == Some(0);
                if resolved_empty {
                    any_active_resolved_empty = true;
                }
                active_chips.push(ResolvedActiveChip {
                    dim_id: dim.id,
                    dim_title: dim.title.clone(),
                    default_value: dim.default_value.clone(),
                    value: opt.value.clone(),
                    label: opt.label.clone(),
                    count: opt.count,
                    resolved_empty,
                });
            } else {
                // 即使动态项已从数据源消失（例如截图来源应用被清空），仍 Active-Sticky 展示并支持一键清除
                any_active_resolved_empty = true;
                active_chips.push(ResolvedActiveChip {
                    dim_id: dim.id,
                    dim_title: dim.title.clone(),
                    default_value: dim.default_value.clone(),
                    value: dim.active_value.clone(),
                    label: SharedString::from(dim.active_value.clone()),
                    count: Some(0),
                    resolved_empty: true,
                });
            }
        }

        // 模式 A（InlineAdaptive）：按「默认锚点 -> 异常置前 -> 非空常规项」组装单行精简胶囊
        if matches!(mode, FacetBarMode::InlineAdaptive) && visible_menu_opts.len() > 1 {
            let mut anchors = Vec::new();
            let mut alerts = Vec::new();
            let mut regulars = Vec::new();
            for opt in visible_menu_opts {
                let item = ResolvedInlinePill {
                    dim_id: dim.id,
                    value: opt.value.clone(),
                    default_value: dim.default_value.clone(),
                    label: opt.label,
                    count: opt.count,
                    tone: opt.tone,
                    icon: opt.icon,
                    is_alert: opt.is_alert,
                    active: opt.active,
                };
                if item.value == dim.default_value {
                    anchors.push(item);
                } else if item.is_alert {
                    alerts.push(item);
                } else {
                    regulars.push(item);
                }
            }
            inline_pills.extend(anchors);
            inline_pills.extend(alerts);
            inline_pills.extend(regulars);
        }
    }

    alert_pills.sort_by_key(|(prio, order, _)| (*prio, *order));
    let resolved_alerts: Vec<ResolvedAlertPill> =
        alert_pills.into_iter().map(|(_, _, p)| p).collect();
    let has_menu_choices = !menu_groups.is_empty();

    FacetBarPlan {
        mode,
        alert_pills: resolved_alerts,
        active_chips,
        menu_groups,
        inline_pills,
        active_filter_count,
        has_menu_choices,
        any_active_resolved_empty,
        active_resolved_empty_was_alert,
        reset_targets,
    }
}

fn tone_colors(tone: FacetTone, pal: GpuiPalette) -> (Hsla, Hsla, Hsla) {
    match tone {
        FacetTone::Danger => (
            hex_alpha(0xEF4444, if pal.dark { 0x26 } else { 0x16 }),
            hex_alpha(0xEF4444, if pal.dark { 0x7A } else { 0x58 }),
            pal.danger,
        ),
        FacetTone::Warning => (
            hex_alpha(0xF59E0B, if pal.dark { 0x26 } else { 0x18 }),
            hex_alpha(0xF59E0B, if pal.dark { 0x7A } else { 0x62 }),
            pal.warning,
        ),
        FacetTone::Info | FacetTone::Accent => (pal.accent_soft, pal.accent_border, pal.accent_text),
        FacetTone::Success => (
            hex_alpha(0x10B981, if pal.dark { 0x24 } else { 0x16 }),
            hex_alpha(0x10B981, if pal.dark { 0x72 } else { 0x54 }),
            pal.success,
        ),
        FacetTone::Neutral => (pal.surface_elevated, pal.border_subtle, pal.text_primary),
    }
}

/// 渲染工具栏紧凑「筛选」下拉触发器（附带零开销 `canvas` 锚点捕获，供根级 Portal 浮层精准对齐）
///
/// 若当前页面全部维度无任何有意义可选项且未处于筛选态（`!plan.has_menu_choices && plan.active_filter_count == 0`），
/// 返回 `None`，做到真正的零存在感隐身。
pub fn render_facet_filter_trigger(
    menu_id: &'static str,
    plan: &FacetBarPlan,
    is_open: bool,
    height: f32,
    anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    pal: GpuiPalette,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    if !plan.has_menu_choices && plan.active_filter_count == 0 {
        return None;
    }
    let has_active = plan.active_filter_count > 0;
    let highlighted = is_open || has_active;
    let trigger_lbl = i18n::t_or("filterBar.trigger", "筛选", "Filter");
    let count_badge = has_active.then(|| plan.active_filter_count.to_string());

    let el = h_dir()
        .id(SharedString::from(format!("facet-trig-{menu_id}")))
        .relative()
        .h(spx(height))
        .flex_shrink_0()
        .px(spx(10.0))
        .gap(spx(5.5))
        .rounded(spx(R_CONTROL))
        .items_center()
        .cursor_pointer()
        .bg(if highlighted {
            pal.accent_soft
        } else {
            pal.surface_elevated
        })
        .border_1()
        .border_color(if is_open {
            pal.accent
        } else if has_active {
            pal.accent_border
        } else {
            pal.border_subtle
        })
        .when(!highlighted, |d| {
            d.hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
        })
        .when(highlighted && !is_open, |d| {
            d.hover(move |s| s.border_color(pal.accent))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_toggle)
        .child(
            canvas(
                move |bounds, _, _| {
                    anchors.borrow_mut().insert(menu_id, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(
            lucide_svg("list-filter", scale_dim(13.5))
                .flex_shrink_0()
                .text_color(if highlighted {
                    pal.accent_text
                } else {
                    pal.text_secondary
                }),
        )
        .child(
            div()
                .whitespace_nowrap()
                .text_size(fpx(TYPE_BODY))
                .font_weight(if highlighted {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if highlighted {
                    pal.accent_text
                } else {
                    pal.text_primary
                })
                .child(trigger_lbl),
        )
        .when_some(count_badge, |row, badge_txt| {
            row.child(
                div()
                    .px(spx(5.5))
                    .py(spx(0.5))
                    .rounded(px(999.0))
                    .bg(pal.accent)
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .tabular_nums()
                    .text_color(pal.on_accent)
                    .child(badge_txt),
            )
        })
        .child(
            lucide_svg(
                if is_open { "chevron-up" } else { "chevron-down" },
                scale_dim(12.5),
            )
            .flex_shrink_0()
            .text_color(if highlighted {
                pal.accent_text
            } else {
                pal.text_muted
            }),
        );

    Some(el.into_any_element())
}

/// 渲染按需浮现的异常诊断与当前激活筛选带：
/// - 模式 B 下无任何异常且无激活筛选时直接返回 `None`（0 高度、0 视觉噪音）；
/// - 一旦存在 `AlertWhenNonEmpty`（`count > 0` 或 Active-Sticky），自动高亮浮现，点一下一键过滤、再点解除；
/// - 一旦用户从「筛选」菜单选中任意条件，浮现可一键 `×` 关闭的微晶 Active Chip 与「清除筛选」。
pub fn render_facet_signal_strip(
    menu_id: &'static str,
    plan: &FacetBarPlan,
    pal: GpuiPalette,
    on_select: Rc<dyn Fn(&'static str, String, &mut Window, &mut App)>,
    on_clear_all: Rc<dyn Fn(&mut Window, &mut App)>,
) -> Option<AnyElement> {
    if !plan.has_signal_strip() {
        return None;
    }

    let mut row = h_dir()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .flex_wrap()
        .items_center();

    match plan.mode {
        FacetBarMode::ExceptionOnlyWithMenu => {
            // 1. 异常/问题浮现胶囊（仅 > 0 或 Active-Sticky 时出现，最高视觉优先级）
            for (idx, alert) in plan.alert_pills.iter().enumerate() {
                let (bg, border, fg) = tone_colors(alert.tone, pal);
                let active = alert.active;
                let dim_id = alert.dim_id;
                let next_val = if active {
                    alert.default_value.clone()
                } else {
                    alert.value.clone()
                };
                let cb = on_select.clone();
                let count_str = alert.count.to_string();

                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("facet-alert-{menu_id}-{idx}")))
                        .h(spx(BTN_H_COMPACT))
                        .px(spx(10.0))
                        .rounded(px(999.0))
                        .gap(spx(5.5))
                        .items_center()
                        .cursor_pointer()
                        .bg(if active { bg } else { pal.surface_bg })
                        .when(active, |el| {
                            el.border(px(1.5))
                                .border_color(fg)
                                .shadow(pill_shadows(pal.dark))
                        })
                        .when(!active, |el| {
                            el.bg(bg)
                                .border_1()
                                .border_color(border)
                                .hover(move |s| s.border_color(fg))
                        })
                        .on_click(move |_, w, cx| cb(dim_id, next_val.clone(), w, cx))
                        .child(
                            lucide_svg(alert.icon, scale_dim(12.5))
                                .flex_shrink_0()
                                .text_color(fg),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if active { fg } else { pal.text_primary })
                                .child(alert.label.clone()),
                        )
                        .child(
                            div()
                                .px(spx(5.5))
                                .py(spx(0.5))
                                .rounded(px(999.0))
                                .bg(if active { fg } else { border })
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(if active {
                                    pal.on_accent
                                } else {
                                    pal.text_primary
                                })
                                .child(count_str),
                        )
                        .when(active, |el| {
                            el.child(
                                lucide_svg("x", scale_dim(11.0))
                                    .flex_shrink_0()
                                    .text_color(fg),
                            )
                        }),
                );
            }

            // 2. 已激活的常规筛选可关闭 Chip（Linear / Raycast 风格）
            let multi_dim = plan.menu_groups.len() > 1 || plan.active_chips.len() > 1;
            for (idx, chip) in plan.active_chips.iter().enumerate() {
                let dim_id = chip.dim_id;
                let reset_val = chip.default_value.clone();
                let cb = on_select.clone();
                let text = if multi_dim {
                    format!("{}: {}", chip.dim_title, chip.label)
                } else {
                    chip.label.to_string()
                };
                let cnt_suffix = chip.count.map(|c| format!(" ({c})"));

                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("facet-chip-{menu_id}-{idx}")))
                        .h(spx(BTN_H_COMPACT))
                        .max_w_full()
                        .overflow_hidden()
                        .px(spx(10.0))
                        .rounded(spx(R_CONTROL))
                        .gap(spx(5.5))
                        .items_center()
                        .cursor_pointer()
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.accent_border)
                        .shadow(pill_shadows(pal.dark))
                        .hover(move |s| s.bg(pal.wash).border_color(pal.accent))
                        .on_click(move |_, w, cx| cb(dim_id, reset_val.clone(), w, cx))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(pal.text_primary)
                                .child(match cnt_suffix {
                                    Some(sfx) => format!("{text}{sfx}"),
                                    None => text,
                                }),
                        )
                        .child(
                            lucide_svg("x", scale_dim(11.5))
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                        ),
                );
            }

            // 3. 激活 >= 2 项筛选（或同时含已激活异常与筛选）时展示一键「清除筛选」轻链接
            if plan.active_filter_count >= 2
                || (plan.active_filter_count >= 1 && !plan.alert_pills.is_empty() && !plan.active_chips.is_empty())
            {
                let clear_lbl = i18n::t_or("filterBar.clearAll", "清除筛选", "Clear filters");
                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("facet-clear-{menu_id}")))
                        .h(spx(BTN_H_COMPACT))
                        .px(spx(8.0))
                        .rounded(spx(R_CONTROL))
                        .gap(spx(4.5))
                        .items_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.wash))
                        .on_click(move |_, w, cx| on_clear_all(w, cx))
                        .child(
                            lucide_svg("rotate-ccw", scale_dim(12.0))
                                .flex_shrink_0()
                                .text_color(pal.text_muted),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(clear_lbl),
                        ),
                );
            }
        }
        FacetBarMode::InlineAdaptive => {
            for (idx, pill) in plan.inline_pills.iter().enumerate() {
                let dim_id = pill.dim_id;
                let next_val = if pill.active && pill.value != pill.default_value {
                    pill.default_value.clone()
                } else {
                    pill.value.clone()
                };
                let cb = on_select.clone();
                let (alert_bg, alert_border, alert_fg) = tone_colors(pill.tone, pal);
                let active = pill.active;
                let lbl = match pill.count {
                    Some(c) => format!("{} ({c})", pill.label),
                    None => pill.label.to_string(),
                };

                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("facet-inline-{menu_id}-{idx}")))
                        .h(spx(BTN_H_COMPACT))
                        .px(spx(10.0))
                        .rounded(spx(R_CONTROL))
                        .gap(spx(5.0))
                        .items_center()
                        .cursor_pointer()
                        .bg(if pill.is_alert {
                            alert_bg
                        } else if active {
                            pal.surface_bg
                        } else {
                            pal.control_track
                        })
                        .border_1()
                        .border_color(if pill.is_alert {
                            if active { alert_fg } else { alert_border }
                        } else if active {
                            pal.accent_border
                        } else {
                            pal.border_hairline
                        })
                        .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                        .when(!active && !pill.is_alert, |el| {
                            el.hover(move |s| {
                                s.bg(pal.surface_elevated)
                                    .border_color(pal.border_subtle)
                            })
                        })
                        .on_click(move |_, w, cx| cb(dim_id, next_val.clone(), w, cx))
                        .when_some(pill.icon, |el, ic| {
                            el.child(
                                lucide_svg(ic, scale_dim(12.0))
                                    .flex_shrink_0()
                                    .text_color(if pill.is_alert { alert_fg } else { pal.text_muted }),
                            )
                        })
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(if active || pill.is_alert {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .tabular_nums()
                                .text_color(if pill.is_alert {
                                    alert_fg
                                } else if active {
                                    pal.text_primary
                                } else {
                                    pal.text_secondary
                                })
                                .child(lbl),
                        ),
                );
            }
        }
    }

    Some(row.into_any_element())
}

/// 统一归零收口空态卡片（当某激活筛选项——尤其是异常诊断项——被用户修完清零后，
/// 配合 Active-Sticky 展示友好确认 + 一键「查看全部」，杜绝孤立死锁空列表）
pub fn render_facet_resolved_empty_banner(
    id: impl Into<SharedString>,
    plan: &FacetBarPlan,
    pal: GpuiPalette,
    on_clear_all: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let is_resolved_alert = plan.active_resolved_empty_was_alert;
    let msg = if is_resolved_alert {
        i18n::t_or(
            "filterBar.resolvedAlertEmpty",
            "该类异常已全部处理完成",
            "All issues in this filter have been resolved",
        )
    } else {
        i18n::t_or(
            "filterBar.filteredEmpty",
            "当前筛选条件下暂无匹配项",
            "No items match the current filters",
        )
    };
    let action_lbl = i18n::t_or("filterBar.showAll", "查看全部", "Show all");
    let icon_name = if is_resolved_alert { "check" } else { "info" };
    let icon_col = if is_resolved_alert {
        pal.success
    } else {
        pal.text_muted
    };

    elevated_card(pal)
        .w_full()
        .px(px(16.0))
        .py(px(14.0))
        .child(
            h_dir()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    h_dir()
                        .gap(px(8.0))
                        .items_center()
                        .child(
                            lucide_svg(icon_name, scale_dim(15.0))
                                .flex_shrink_0()
                                .text_color(icon_col),
                        )
                        .child(
                            div()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(msg),
                        ),
                )
                .child(
                    h_dir()
                        .id(SharedString::from(format!("facet-empty-reset-{}", id.into())))
                        .h(spx(BTN_H_COMPACT))
                        .px(spx(10.0))
                        .rounded(spx(R_CONTROL))
                        .gap(spx(5.0))
                        .items_center()
                        .cursor_pointer()
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                        .on_click(on_clear_all)
                        .child(
                            lucide_svg("rotate-ccw", scale_dim(12.0))
                                .flex_shrink_0()
                                .text_color(pal.text_secondary),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(action_lbl),
                        ),
                ),
        )
}

/// 渲染窗口根级顶层「筛选」浮层菜单（Portal Overlay，100% 复用 `floating_dropdown` 几何求解与滚动体）：
/// - 全屏 `.occlude()` 外点关闭遮罩（防点击穿透与滚轮穿透底页）；
/// - 自动向下/向上翻转、精确整行高度对齐、超长时常驻纤细滚动条、RTL 镜像；
/// - 按正交维度分组展示各有效选项与等宽计数，选中态高亮并带勾选标记。
#[allow(clippy::too_many_arguments)]
pub fn render_facet_filter_popover_overlay(
    menu_id: &'static str,
    plan: &FacetBarPlan,
    trigger_bounds: Option<Bounds<Pixels>>,
    scroll_handle: ScrollHandle,
    viewport_w: f32,
    viewport_h: f32,
    pal: GpuiPalette,
    on_select: Rc<dyn Fn(&'static str, String, &mut Window, &mut App)>,
    on_clear_all: Rc<dyn Fn(&mut Window, &mut App)>,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
) -> Option<AnyElement> {
    if plan.menu_groups.is_empty() {
        return None;
    }

    let rtl = is_rtl();
    let row_h = scale_dim(FACET_MENU_ROW_BASE_H).round();
    let row_gap = FACET_MENU_ROW_GAP;
    let pad_y_each = FACET_MENU_PAD_Y_EACH;
    let show_group_headers = plan.menu_groups.len() > 1 || plan.active_filter_count > 0;

    // 展开所有行元素（分组标题行与选项行严格同高，保证 `exact_rows_heights` 0 像素误差、绝不腰斩半行）
    let mut rows: Vec<AnyElement> = Vec::new();
    for (gi, grp) in plan.menu_groups.iter().enumerate() {
        if show_group_headers {
            let show_clear_btn = gi == 0 && plan.active_filter_count > 0;
            let clear_cb = on_clear_all.clone();
            let clear_lbl = i18n::t_or("filterBar.clearAll", "清除筛选", "Clear filters");
            let hdr = h_dir()
                .w_full()
                .h(px(row_h))
                .px(spx(10.0))
                .items_center()
                .justify_between()
                .when(gi > 0, |el| el.border_t_1().border_color(pal.divider))
                .child(
                    div()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .child(grp.title.clone()),
                )
                .when(show_clear_btn, |el| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("facet-menu-clear-{menu_id}")))
                            .px(spx(6.0))
                            .py(spx(2.0))
                            .rounded(spx(4.0))
                            .cursor_pointer()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent_text)
                            .hover(move |s| s.bg(pal.accent_soft))
                            .on_click(move |_, w, cx| clear_cb(w, cx))
                            .child(clear_lbl),
                    )
                });
            rows.push(hdr.into_any_element());
        }

        for (oi, opt) in grp.options.iter().enumerate() {
            let dim_id = grp.dim_id;
            let next_val = if opt.active && opt.value != grp.default_value {
                grp.default_value.clone()
            } else {
                opt.value.clone()
            };
            let cb = on_select.clone();
            let active = opt.active;
            let (_, _, alert_fg) = tone_colors(opt.tone, pal);
            let count_txt = opt.count.map(|c| c.to_string());

            let item = h_dir()
                .id(SharedString::from(format!("facet-opt-{menu_id}-{gi}-{oi}")))
                .w_full()
                .h(px(row_h))
                .px(spx(10.0))
                .rounded(spx(R_CONTROL))
                .items_center()
                .justify_between()
                .gap(spx(8.0))
                .cursor_pointer()
                .bg(if active {
                    pal.accent_soft
                } else {
                    gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                })
                .when(!active, |el| el.hover(move |s| s.bg(pal.wash)))
                .on_click(move |_, w, cx| cb(dim_id, next_val.clone(), w, cx))
                .child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .gap(spx(6.0))
                        .items_center()
                        .when_some(opt.icon, |el, ic| {
                            el.child(
                                lucide_svg(ic, scale_dim(12.5))
                                    .flex_shrink_0()
                                    .text_color(if opt.is_alert {
                                        alert_fg
                                    } else if active {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_start_dir()
                                .text_size(fpx(TYPE_BODY))
                                .font_weight(if active || opt.is_alert {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if opt.is_alert {
                                    alert_fg
                                } else if active {
                                    pal.accent_text
                                } else {
                                    pal.text_primary
                                })
                                .child(opt.label.clone()),
                        ),
                )
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .gap(spx(6.0))
                        .items_center()
                        .when_some(count_txt, |el, cnt| {
                            el.child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(if opt.is_alert {
                                        alert_fg
                                    } else if active {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(cnt),
                            )
                        })
                        .when(active, |el| {
                            el.child(
                                lucide_svg("check", scale_dim(12.5))
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                            )
                        }),
                );

            rows.push(item.into_any_element());
        }
    }

    let (tx, ty, tw, th) = trigger_bounds
        .map(|b| {
            (
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            )
        })
        .unwrap_or((viewport_w * 0.5 - 120.0, scale_dim(TITLEBAR_H) + 84.0, 100.0, scale_dim(BTN_H_COMPACT)));

    let layout = compute_floating_dropdown_layout(&FloatingDropdownInput {
        trigger_x: tx,
        trigger_y: ty,
        trigger_w: tw,
        trigger_h: th,
        viewport_w,
        viewport_h,
        top_safe_inset: scale_dim(TITLEBAR_H) + 8.0,
        bottom_safe_inset: scale_dim(STATUSBAR_H) + 8.0,
        edge_margin: 12.0,
        trigger_gap: 4.0,
        min_panel_w: scale_dim(236.0),
        max_panel_w: scale_dim(310.0),
        item_count: rows.len(),
        row_h,
        row_gap,
        list_pad_y: pad_y_each * 2.0,
        border_y: FACET_MENU_BORDER_Y,
        max_visible_rows: FACET_MENU_MAX_VISIBLE_ROWS,
        rtl,
    });

    let scroll_body = render_floating_menu_scroll_body(
        SharedString::from(format!("facet-scroll-{menu_id}")),
        SharedString::from(format!("facet-scrollbar-{menu_id}")),
        &scroll_handle,
        layout.list_h,
        layout.scrollable,
        4.0,
        pad_y_each,
        row_gap,
        rtl,
        rows,
    );

    let close_left = on_close.clone();
    let close_right = on_close;

    Some(
        div()
            .id(SharedString::from(format!("facet-portal-backdrop-{menu_id}")))
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                close_left(w, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                cx.stop_propagation();
                close_right(w, cx);
            })
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                v_flex()
                    .id(SharedString::from(format!("facet-portal-panel-{menu_id}")))
                    .absolute()
                    .left(px(layout.x))
                    .top(px(layout.y))
                    .w(px(layout.width))
                    .h(px(layout.panel_h))
                    .overflow_hidden()
                    .rounded(spx(R_CARD))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.border_strong)
                    .shadow(floating_shadows(pal.dark))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(scroll_body),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hotkey_dims(
        active_health: &str,
        active_domain: &str,
        int_conflicts: usize,
        ext_conflicts: usize,
    ) -> Vec<FacetDimensionSpec> {
        vec![
            FacetDimensionSpec::new(
                "health",
                "状态",
                "all",
                active_health,
                vec![
                    FacetOptionSpec::always("all", "全部", Some(53)),
                    FacetOptionSpec::alert("conflict_internal", "内部冲突", int_conflicts, FacetTone::Danger),
                    FacetOptionSpec::alert("conflict_external", "外部冲突", ext_conflicts, FacetTone::Danger),
                    FacetOptionSpec::when_non_empty("active", "生效中", 27),
                    FacetOptionSpec::when_non_empty("session_only", "仅会话生效", 6)
                        .with_tone(FacetTone::Warning),
                    FacetOptionSpec::when_non_empty("unbound", "未绑定", 13),
                    FacetOptionSpec::when_non_empty("contextual", "功能内快捷键", 7),
                ],
            ),
            FacetDimensionSpec::new(
                "domain",
                "功能域",
                "all",
                active_domain,
                vec![
                    FacetOptionSpec::always("all", "全部功能域", None),
                    FacetOptionSpec::when_non_empty("core", "核心效率入口", 15),
                    FacetOptionSpec::when_non_empty("empty_dom", "空业务域", 0),
                ],
            ),
        ]
    }

    #[test]
    fn mode_b_hides_zero_count_alerts_and_renders_zero_noise_strip_when_healthy() {
        let dims = sample_hotkey_dims("all", "all", 0, 0);
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::ExceptionOnlyWithMenu);

        assert!(plan.alert_pills.is_empty(), "0 冲突时绝不可出现内部/外部冲突红点胶囊");
        assert!(plan.active_chips.is_empty());
        assert!(!plan.has_signal_strip(), "常态健康且未筛选时信号条必须 0 像素隐身");
        assert_eq!(plan.active_filter_count, 0);
        assert!(plan.has_menu_choices);

        // 下拉菜单内同样隐藏 0 值异常与 0 值空域
        let health_grp = &plan.menu_groups[0];
        assert!(!health_grp.options.iter().any(|o| o.value == "conflict_internal"));
        assert!(!health_grp.options.iter().any(|o| o.value == "conflict_external"));
        let dom_grp = &plan.menu_groups[1];
        assert!(!dom_grp.options.iter().any(|o| o.value == "empty_dom"));
    }

    #[test]
    fn alert_when_non_empty_surfaces_immediately_sorted_by_severity() {
        let dims = vec![FacetDimensionSpec::new(
            "health",
            "状态",
            "all",
            "all",
            vec![
                FacetOptionSpec::always("all", "全部", Some(10)),
                FacetOptionSpec::alert("pending", "待重启", 2, FacetTone::Warning),
                FacetOptionSpec::alert("conflict_external", "外部冲突", 3, FacetTone::Danger),
                FacetOptionSpec::alert("conflict_internal", "内部冲突", 0, FacetTone::Danger),
            ],
        )];
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::ExceptionOnlyWithMenu);

        assert!(plan.has_signal_strip());
        assert_eq!(plan.alert_pills.len(), 2);
        // Danger 优先于 Warning
        assert_eq!(plan.alert_pills[0].value, "conflict_external");
        assert_eq!(plan.alert_pills[0].count, 3);
        assert_eq!(plan.alert_pills[1].value, "pending");
        assert_eq!(plan.alert_pills[1].count, 2);
    }

    #[test]
    fn active_sticky_preserves_resolved_alert_and_flags_clean_empty_banner() {
        // 用户正停留在「外部冲突」筛选视图，刚把最后一条冲突修复至 0
        let dims = sample_hotkey_dims("conflict_external", "all", 0, 0);
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::ExceptionOnlyWithMenu);

        assert_eq!(plan.alert_pills.len(), 1, "已激活但归零的异常胶囊必须 Active-Sticky 保留");
        assert_eq!(plan.alert_pills[0].value, "conflict_external");
        assert!(plan.alert_pills[0].active);
        assert!(plan.alert_pills[0].resolved_empty);
        assert!(plan.active_chips.is_empty(), "已由异常胶囊承载，绝不重复出双胶囊");
        assert!(plan.any_active_resolved_empty);
        assert!(plan.active_resolved_empty_was_alert);
        assert_eq!(plan.active_filter_count, 1);
    }

    #[test]
    fn single_option_dimension_prunes_menu_cleanly_to_zero_clutter() {
        let dims = vec![FacetDimensionSpec::new(
            "status",
            "状态",
            "all",
            "all",
            vec![
                FacetOptionSpec::always("all", "全部", Some(12)),
                FacetOptionSpec::when_non_empty("disabled", "已停用", 0),
                FacetOptionSpec::alert("pending", "待重启", 0, FacetTone::Warning),
            ],
        )];
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::ExceptionOnlyWithMenu);

        assert!(!plan.has_menu_choices, "全部分桶均为空时应直接隐藏筛选按钮");
        assert!(!plan.has_signal_strip());
    }

    #[test]
    fn active_regular_filters_produce_removable_chips_and_reset_targets() {
        let dims = sample_hotkey_dims("unbound", "core", 0, 1);
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::ExceptionOnlyWithMenu);

        assert_eq!(plan.active_filter_count, 2);
        assert_eq!(plan.alert_pills.len(), 1);
        assert_eq!(plan.alert_pills[0].value, "conflict_external");
        assert_eq!(plan.active_chips.len(), 2);
        assert_eq!(plan.active_chips[0].value, "unbound");
        assert_eq!(plan.active_chips[1].value, "core");
        assert_eq!(plan.reset_targets.len(), 2);
    }

    #[test]
    fn dynamic_missing_active_value_stays_removable_via_active_sticky_chip() {
        // 如截图历史中选中的来源应用刚被清空
        let dims = vec![FacetDimensionSpec::new(
            "app",
            "来源应用",
            "",
            "chrome.exe",
            vec![FacetOptionSpec::always("", "全部应用", Some(0))],
        )];
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::ExceptionOnlyWithMenu);

        assert_eq!(plan.active_filter_count, 1);
        assert_eq!(plan.active_chips.len(), 1);
        assert_eq!(plan.active_chips[0].value, "chrome.exe");
        assert!(plan.active_chips[0].resolved_empty);
        assert!(plan.any_active_resolved_empty);
    }

    #[test]
    fn tautological_single_full_bucket_prunes_redundant_filter_button_but_preserves_alerts() {
        // 全部 14 个模块均已启用、0 停用、0 异常 -> 「已启用 (14)」与「全部 (14)」同义反复，应隐去筛选入口
        let all_enabled_dims = vec![FacetDimensionSpec::new(
            "status",
            "状态",
            "all",
            "all",
            vec![
                FacetOptionSpec::always("all", "全部", Some(14)),
                FacetOptionSpec::alert("error", "加载异常", 0, FacetTone::Danger),
                FacetOptionSpec::when_non_empty("enabled", "已启用", 14),
                FacetOptionSpec::when_non_empty("disabled", "已停用", 0),
            ],
        )];
        let plan = resolve_facet_bar_plan(&all_enabled_dims, FacetBarMode::ExceptionOnlyWithMenu);
        assert!(!plan.has_menu_choices, "单分桶计数等于总计且无异常时应隐藏冗余筛选入口");
        assert!(!plan.has_signal_strip());

        // 若全部 3 项均为异常（AlertWhenNonEmpty），绝不可裁剪！
        let all_alert_dims = vec![FacetDimensionSpec::new(
            "status",
            "状态",
            "all",
            "all",
            vec![
                FacetOptionSpec::always("all", "全部", Some(3)),
                FacetOptionSpec::alert("error", "加载异常", 3, FacetTone::Danger),
            ],
        )];
        let alert_plan = resolve_facet_bar_plan(&all_alert_dims, FacetBarMode::ExceptionOnlyWithMenu);
        assert!(alert_plan.has_menu_choices);
        assert_eq!(alert_plan.alert_pills.len(), 1);
    }

    #[test]
    fn mode_a_inline_adaptive_promotes_alerts_after_anchor_and_drops_zeros() {
        let dims = vec![FacetDimensionSpec::new(
            "status",
            "状态",
            "all",
            "all",
            vec![
                FacetOptionSpec::always("all", "全部", Some(10)),
                FacetOptionSpec::when_non_empty("active", "生效中", 8),
                FacetOptionSpec::when_non_empty("empty", "空项", 0),
                FacetOptionSpec::alert("err", "错误", 2, FacetTone::Danger),
            ],
        )];
        let plan = resolve_facet_bar_plan(&dims, FacetBarMode::InlineAdaptive);
        let vals: Vec<&str> = plan.inline_pills.iter().map(|p| p.value.as_str()).collect();
        assert_eq!(vals, vec!["all", "err", "active"]);
    }
}
