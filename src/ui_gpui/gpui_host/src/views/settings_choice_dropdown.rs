// ─────────────────────────────────────────────────────────────────────────────
// settings_choice_dropdown.rs — 设置中心 >=7 项紧凑单行下拉器、分组依赖横幅规划与高级页搜索穿透
//
// 职责：
//   1. 为 ControlKind::Choice（choices.len() >= 7）提供单行紧凑下拉触发按钮与就地滚动展开面板
//      （彻底消灭 OCR 18 语种、翻译 16 语种、全局搜索 12 分类等芯片墙，同时 100% 免疫卡片裁切）；
//   2. 计算每张分组卡片内共享同一 DepUnmetBehavior::Disable 原因的连续子组，统一收敛为顶部
//      单条柔和 `dependent_group_banner`（消灭 25+ 个重复「需先启用 XXX」灰色胶囊）；
//   3. 为 `Ctrl+K` 全局搜索提供「性能与内存 (`performance`)」高级页面直达穿透卡片。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_settings_model::{
    evaluate_dependency, evaluate_dependency_hints, find_page_by_id, find_setting_by_id,
    is_setting_locked, page_search_aliases, ControlKind, DepCondition, DependencyEval, SettingDef,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::GpuiPalette;
use crate::typography::{fpx, scale_dim, spx, TYPE_BODY, TYPE_CAPTION};
use crate::ui_primitives::{
    compute_popover_list_height, dependent_group_banner, elevated_card, floating_shadows,
    micro_tag, section_heading, segmented_item, segmented_track, BTN_H_COMPACT, BTN_H_STANDARD,
    R_CARD, R_CONTROL,
};

use super::{selectable_chip, std_button, SettingsAppView};

/// 触发单行紧凑下拉选择器的最小选项数量阈值（2~4 分段器 / 5~6 芯片组 / >=7 单行下拉器）
pub(super) const CHOICE_DROPDOWN_THRESHOLD: usize = 7;
/// 下拉选项列表最大滚动高度 (DIP)
pub(super) const CHOICE_DROPDOWN_MAX_H: f32 = 260.0;
const OPEN_CHOICE_DROPDOWN_KEY: &str = "_open_choice_dropdown";

/// 分组内连续禁用子组顶部柔和引导横幅规划规格
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DepGroupBannerSpec {
    pub(super) hint_zh: &'static str,
    pub(super) hint_en: &'static str,
    /// 若父开关位于当前分组卡片之外且为未锁定 Toggle，支持在横幅右侧提供「立即开启」按钮
    pub(super) quick_enable_parent_id: Option<&'static str>,
}

/// 分组内单行的依赖提示治理规划
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SectionRowDepPlan {
    pub(super) banner_before: Option<DepGroupBannerSpec>,
    pub(super) suppress_dep_pill: bool,
}

/// 解析某设置项依赖的可一键开启父级 Toggle ID（仅当父项为 `Toggle`、`DepCondition::Truthy` 且未策略锁定时返回）
pub(super) fn resolve_quick_enable_parent_toggle(
    domains: &HashMap<String, Value>,
    def: &SettingDef,
) -> Option<&'static str> {
    let dep = def.depends_on?;
    if dep.parent_id.is_empty() || dep.condition != DepCondition::Truthy {
        return None;
    }
    let parent = find_setting_by_id(dep.parent_id)?;
    if parent.kind != ControlKind::Toggle || is_setting_locked(domains, parent) {
        return None;
    }
    Some(parent.id)
}

/// 规划一张 Section 卡片内每行的依赖横幅与行内胶囊抑制：
/// - 同一卡片内连续 >= 2 行共享同一个 `DepUnmetBehavior::Disable` 原因时：
///   仅在该子组首行上方渲染 1 条柔和 `dependent_group_banner`，并抑制该子组全部行内重复灰胶囊；
/// - 仅 1 行独立禁用时保留行内轻量文字提示（不插横幅避免单行膨胀）。
pub(super) fn build_section_dependency_plan(
    domains: &HashMap<String, Value>,
    defs: &[&'static SettingDef],
) -> Vec<SectionRowDepPlan> {
    let len = defs.len();
    let mut plans = vec![
        SectionRowDepPlan {
            banner_before: None,
            suppress_dep_pill: false,
        };
        len
    ];

    let hints: Vec<Option<(&'static str, &'static str)>> = defs
        .iter()
        .map(|def| {
            if is_setting_locked(domains, def) {
                None
            } else {
                evaluate_dependency_hints(domains, def)
            }
        })
        .collect();

    let mut i = 0;
    while i < len {
        let Some((h_zh, h_en)) = hints[i] else {
            i += 1;
            continue;
        };
        let mut j = i + 1;
        while j < len && hints[j].is_some_and(|(zh, _)| zh == h_zh) {
            j += 1;
        }
        if j - i >= 2 {
            let quick_parent = resolve_quick_enable_parent_toggle(domains, defs[i]).filter(|pid| {
                // 父开关就在当前卡片上方直接可见时，横幅保持极简静谧不重复放按钮；
                // 父开关位于卡片外部时（如独立子卡），在横幅右侧提供一键「立即开启」
                !defs.iter().any(|d| d.id == *pid)
            });
            plans[i].banner_before = Some(DepGroupBannerSpec {
                hint_zh: h_zh,
                hint_en: h_en,
                quick_enable_parent_id: quick_parent,
            });
            for p in &mut plans[i..j] {
                p.suppress_dep_pill = true;
            }
        }
        i = j;
    }

    plans
}

/// 判定 `Ctrl+K` 全局搜索关键词是否命中隐藏于非高级模式的「性能与内存 (`performance`)」页面
pub(super) fn matches_performance_search_query(query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return false;
    }
    let Some(page) = find_page_by_id("performance") else {
        return false;
    };
    let loc_title = i18n::t_or_str(page.label_key, page.fallback_zh, page.fallback_en).to_ascii_lowercase();
    let loc_sub =
        i18n::t_or_str(page.subtitle_key, page.sub_fallback_zh, page.sub_fallback_en).to_ascii_lowercase();
    let hay = format!(
        "{} {} {} {} {} {} {} performance ram memory",
        loc_title,
        loc_sub,
        page.fallback_zh.to_ascii_lowercase(),
        page.fallback_en.to_ascii_lowercase(),
        page.sub_fallback_zh.to_ascii_lowercase(),
        page.sub_fallback_en.to_ascii_lowercase(),
        page_search_aliases("performance").to_ascii_lowercase(),
    );
    q.split_whitespace().all(|tok| hay.contains(tok))
}

fn choice_value_matches(cur_s: &str, opt_val: &str) -> bool {
    cur_s.eq_ignore_ascii_case(opt_val)
        || cur_s
            .parse::<f64>()
            .ok()
            .zip(opt_val.parse::<f64>().ok())
            .is_some_and(|(a, b)| (a - b).abs() < 1e-6)
}

impl SettingsAppView {
    pub(super) fn open_choice_dropdown_id(&self) -> Option<&str> {
        self.ui_strings
            .get(OPEN_CHOICE_DROPDOWN_KEY)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub(super) fn toggle_choice_dropdown(
        &mut self,
        setting_id: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.open_choice_dropdown_id() == Some(setting_id) {
            self.ui_strings.remove(OPEN_CHOICE_DROPDOWN_KEY);
        } else {
            self.ui_strings
                .insert(OPEN_CHOICE_DROPDOWN_KEY.to_string(), setting_id.to_string());
        }
        cx.notify();
    }

    pub(super) fn close_choice_dropdown(&mut self, cx: &mut Context<Self>) {
        if self.ui_strings.remove(OPEN_CHOICE_DROPDOWN_KEY).is_some() {
            cx.notify();
        }
    }

    /// 统一渲染 ControlKind::Choice（2~4 分段器 / 5~6 芯片组 / >=7 紧凑单行下拉器 + 可选展开列表）
    pub(super) fn render_choice_control(
        &self,
        def: &'static SettingDef,
        val: &Value,
        choice_labels: &[SharedString],
        choice_use_dropdown: bool,
        choice_dropdown_open: bool,
        choice_use_inline_segmented: bool,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let cur_s = val
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| val.as_i64().map(|n| n.to_string()))
            .or_else(|| val.as_f64().map(|f| format!("{f}")))
            .unwrap_or_default();
        if choice_use_dropdown {
            let panel = if choice_dropdown_open {
                Some(self.render_choice_dropdown_panel(
                    def,
                    &cur_s,
                    choice_labels,
                    is_narrow,
                    pal,
                    cx,
                ))
            } else {
                None
            };
            let trigger = self.render_choice_dropdown_trigger(
                def,
                &cur_s,
                choice_labels,
                choice_dropdown_open,
                is_narrow,
                pal,
                cx,
            );
            (trigger, panel)
        } else if def.choices.len() <= 4 {
            let el = segmented_track(pal)
                .flex_wrap()
                .when(!choice_use_inline_segmented || is_narrow, |el| el.max_w_full())
                .children(def.choices.iter().enumerate().map(|(idx, opt)| {
                    let active = choice_value_matches(&cur_s, opt.value);
                    let next_val = opt.value;
                    let opt_label = choice_labels
                        .get(idx)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            i18n::t_or_str(opt.label_key, opt.fallback_zh, opt.fallback_en)
                        });
                    segmented_item(
                        SharedString::from(format!("ch-{}-{idx}", def.id)),
                        opt_label,
                        active,
                        24.0,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_setting(def, json!(next_val), cx);
                    }))
                }))
                .into_any_element();
            (el, None)
        } else {
            let el = h_dir()
                .w_full()
                .gap(px(6.0))
                .flex_wrap()
                .items_center()
                .children(def.choices.iter().enumerate().map(|(idx, opt)| {
                    let active = choice_value_matches(&cur_s, opt.value);
                    let next_val = opt.value;
                    let opt_label = choice_labels
                        .get(idx)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            i18n::t_or_str(opt.label_key, opt.fallback_zh, opt.fallback_en)
                        });
                    selectable_chip(
                        SharedString::from(format!("ch-{}-{idx}", def.id)),
                        opt_label,
                        active,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_setting(def, json!(next_val), cx);
                    }))
                }))
                .into_any_element();
            (el, None)
        }
    }

    /// 供专属结构化页签按 Schema ID 精准复用统一 SettingRow（共享修改标记、恢复默认、策略锁与依赖横幅收敛）
    pub(super) fn render_setting_row_by_id(
        &mut self,
        setting_id: &str,
        pal: GpuiPalette,
        is_first: bool,
        is_narrow: bool,
        suppress_child_indent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let def = find_setting_by_id(setting_id)?;
        if matches!(evaluate_dependency(&self.domains, def), DependencyEval::Hidden) {
            return None;
        }
        let dep_hint = if is_setting_locked(&self.domains, def) {
            None
        } else {
            evaluate_dependency_hints(&self.domains, def)
        };
        if let Some((h_zh, h_en)) = dep_hint {
            let row = self
                .render_setting_row_impl(
                    def,
                    pal,
                    false,
                    false,
                    is_narrow,
                    suppress_child_indent,
                    true,
                    window,
                    cx,
                )
                .into_any_element();
            if is_first {
                let banner = self.render_dep_group_banner(
                    SharedString::from(format!("dep-byid-{}", def.id)),
                    DepGroupBannerSpec {
                        hint_zh: h_zh,
                        hint_en: h_en,
                        quick_enable_parent_id: resolve_quick_enable_parent_toggle(
                            &self.domains,
                            def,
                        ),
                    },
                    false,
                    pal,
                    cx,
                );
                return Some(v_flex().w_full().min_w_0().child(banner).child(row).into_any_element());
            }
            return Some(row);
        }
        Some(
            self.render_setting_row_impl(
                def,
                pal,
                is_first,
                false,
                is_narrow,
                suppress_child_indent,
                false,
                window,
                cx,
            )
            .into_any_element(),
        )
    }

    /// 构建页面通用设置卡片列表（统一按连续禁用子组注入顶部单条 `dependent_group_banner`，消灭重复灰胶囊）
    pub(super) fn build_rendered_section_cards(
        &mut self,
        grouped_sections: Vec<(&'static str, &'static str, Vec<&'static SettingDef>)>,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut rendered_section_cards = Vec::with_capacity(grouped_sections.len());
        for (sec_zh, sec_en, defs) in grouped_sections {
            let dep_plan = build_section_dependency_plan(&self.domains, &defs);
            let defs_len = defs.len();
            let mut rows = Vec::with_capacity(defs_len + 1);
            for (i, def) in defs.into_iter().enumerate() {
                if let Some(banner_spec) = dep_plan[i].banner_before {
                    rows.push(self.render_dep_group_banner(
                        SharedString::from(format!("dep-grp-{}-{i}", def.id)),
                        banner_spec,
                        !rows.is_empty(),
                        pal,
                        cx,
                    ));
                }
                let extra = self.render_wheel_selector_after_setting(def.id, pal, cx);
                let row_is_first = rows.is_empty();
                let is_last = i + 1 == defs_len && extra.is_none();
                rows.push(
                    self.render_setting_row_impl(
                        def,
                        pal,
                        row_is_first,
                        is_last,
                        is_narrow,
                        false,
                        dep_plan[i].suppress_dep_pill,
                        window,
                        cx,
                    )
                    .into_any_element(),
                );
                if let Some(extra) = extra {
                    rows.push(extra);
                }
            }
            let sec_title = i18n::t_or_str("", sec_zh, sec_en);
            rendered_section_cards.push(
                v_flex()
                    .gap(px(8.0))
                    .child(section_heading(sec_title, pal))
                    .child(elevated_card(pal).overflow_hidden().children(rows)),
            );
        }
        rendered_section_cards
    }

    /// 渲染 `choices.len() >= 7` 的紧凑单行下拉触发按钮（对齐右栏，显示当前选中标签 + 旋转箭头）
    pub(super) fn render_choice_dropdown_trigger(
        &self,
        def: &'static SettingDef,
        cur_s: &str,
        choice_labels: &[SharedString],
        is_open: bool,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_label = def
            .choices
            .iter()
            .enumerate()
            .find(|(_, opt)| choice_value_matches(cur_s, opt.value))
            .map(|(idx, opt)| {
                choice_labels.get(idx).cloned().unwrap_or_else(|| {
                    i18n::t_or(opt.label_key, opt.fallback_zh, opt.fallback_en)
                })
            })
            .unwrap_or_else(|| SharedString::from(cur_s.to_string()));
        let setting_id = def.id;

        h_dir()
            .id(SharedString::from(format!("ch-dd-trig-{setting_id}")))
            .h(spx(BTN_H_STANDARD))
            .when(!is_narrow, |d| d.min_w(spx(188.0)).max_w(spx(280.0)))
            .when(is_narrow, |d| d.w_full())
            .px(spx(10.5))
            .gap(spx(8.0))
            .rounded(spx(R_CONTROL))
            .items_center()
            .justify_between()
            .cursor_pointer()
            .bg(pal.input_bg)
            .border_1()
            .border_color(if is_open { pal.accent } else { pal.border_subtle })
            .when(!is_open, |d| {
                d.hover(move |s| s.bg(pal.surface_elevated).border_color(pal.border_strong))
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_topbar_popover = None;
                this.toggle_choice_dropdown(setting_id, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_start_dir()
                    .text_size(fpx(TYPE_BODY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .child(active_label),
            )
            .child(
                lucide_svg(
                    if is_open { "chevron-up" } else { "chevron-down" },
                    scale_dim(13.5),
                )
                .flex_shrink_0()
                .text_color(if is_open { pal.accent_text } else { pal.text_muted }),
            )
            .into_any_element()
    }

    /// 渲染点击触发按钮后在行下方就地展开的滚动选项面板（`max_h(px(260.0))`，实体不透明防透字，免疫卡片裁切）
    pub(super) fn render_choice_dropdown_panel(
        &self,
        def: &'static SettingDef,
        cur_s: &str,
        choice_labels: &[SharedString],
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_h = scale_dim(30.0);
        let list_h = compute_popover_list_height(
            def.choices.len(),
            row_h,
            2.0,
            10.0,
            CHOICE_DROPDOWN_MAX_H,
        );
        let items_col = v_flex()
            .w_full()
            .p(px(4.0))
            .gap(px(2.0))
            .children(def.choices.iter().enumerate().map(|(idx, opt)| {
                let active = choice_value_matches(cur_s, opt.value);
                let next_val = opt.value;
                let opt_label = choice_labels.get(idx).cloned().unwrap_or_else(|| {
                    i18n::t_or(opt.label_key, opt.fallback_zh, opt.fallback_en)
                });
                h_dir()
                    .id(SharedString::from(format!("ch-dd-opt-{}-{idx}", def.id)))
                    .w_full()
                    .min_w_0()
                    .h(px(row_h))
                    .px(spx(9.0))
                    .gap(spx(8.0))
                    .rounded(spx(R_CONTROL - 1.0))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                    })
                    .when(!active, |el| {
                        el.border_1()
                            .border_color(gpui_kit::transparent_black())
                            .hover(move |s| s.bg(pal.wash))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_setting(def, json!(next_val), cx);
                        this.close_choice_dropdown(cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_start_dir()
                            .text_size(fpx(TYPE_BODY))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                pal.accent_text
                            } else {
                                pal.text_primary
                            })
                            .child(opt_label),
                    )
                    .when(active, |el| {
                        el.child(
                            lucide_svg("check", scale_dim(13.0))
                                .flex_shrink_0()
                                .text_color(pal.accent_text),
                        )
                    })
            }));

        let panel = div()
            .id(SharedString::from(format!("ch-dd-panel-{}", def.id)))
            .when(!is_narrow, |d| d.w(spx(280.0)))
            .when(is_narrow, |d| d.w_full())
            .max_w_full()
            .rounded(spx(R_CARD))
            .bg(pal.popover_bg)
            .border_1()
            .border_color(pal.overlay_border)
            .shadow(floating_shadows(pal.dark))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w_full()
                    .h(px(list_h))
                    .max_h(px(CHOICE_DROPDOWN_MAX_H))
                    .overflow_y_scrollbar()
                    .child(items_col),
            );

        h_dir()
            .w_full()
            .min_w_0()
            .pt(px(6.0))
            .when(!is_narrow, |d| d.justify_end())
            .child(panel)
            .into_any_element()
    }

    /// 根据 `DepGroupBannerSpec` 构造带可选一键开启回调的 `dependent_group_banner`
    pub(super) fn render_dep_group_banner(
        &self,
        banner_id: SharedString,
        spec: DepGroupBannerSpec,
        show_top_divider: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let msg = i18n::t_or("", spec.hint_zh, spec.hint_en);
        let (act_lbl, on_act): (
            Option<SharedString>,
            Option<Rc<dyn Fn(&ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App)>>,
        ) = if let Some(pid) = spec.quick_enable_parent_id {
            if let Some(parent_def) = find_setting_by_id(pid) {
                let handler = cx.listener(move |this, _, _, cx| {
                    this.commit_setting(parent_def, json!(true), cx);
                });
                (
                    Some(i18n::t_or("", "立即开启", "Enable Now")),
                    Some(Rc::new(handler)),
                )
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        dependent_group_banner(banner_id, msg, act_lbl, show_top_divider, pal, on_act)
            .into_any_element()
    }

    /// 渲染 `Ctrl+K` 全局搜索中穿透命中「性能与内存」高级页面的直达卡片
    pub(super) fn render_performance_search_passthrough_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = find_page_by_id("performance")?;
        let p_title = i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
        let p_sub = i18n::t_or(page.subtitle_key, page.sub_fallback_zh, page.sub_fallback_en);
        Some(
            elevated_card(pal)
                .child(
                    h_dir()
                        .w_full()
                        .px(px(16.0))
                        .py(px(12.0))
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .size(spx(30.0))
                                        .flex_shrink_0()
                                        .rounded(spx(R_CONTROL))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            lucide_svg("memory-stick", scale_dim(15.0))
                                                .text_color(pal.accent_text),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(2.0))
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(fpx(TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(p_title),
                                                )
                                                .child(micro_tag(
                                                    i18n::t_or_str("", "高级模式页面", "Advanced Page"),
                                                    false,
                                                    pal,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(p_sub),
                                        ),
                                ),
                        )
                        .child(
                            std_button(
                                "search-open-performance-page",
                                i18n::t_or("", "前往查看", "Open Page"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate("performance", None, cx);
                            })),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tools3000_settings_model::SETTINGS_SCHEMA;

    #[test]
    fn choice_dropdown_threshold_catches_large_option_sets_and_preserves_small_ones() {
        assert_eq!(CHOICE_DROPDOWN_THRESHOLD, 7);
        assert!(find_setting_by_id("ocr-win-lang").unwrap().choices.len() >= CHOICE_DROPDOWN_THRESHOLD);
        assert!(find_setting_by_id("tr-target").unwrap().choices.len() >= CHOICE_DROPDOWN_THRESHOLD);
        assert!(find_setting_by_id("tr-secondary").unwrap().choices.len() >= CHOICE_DROPDOWN_THRESHOLD);
        assert!(find_setting_by_id("srch-def-cat").unwrap().choices.len() >= CHOICE_DROPDOWN_THRESHOLD);
        assert!(find_setting_by_id("gen-language").unwrap().choices.len() >= CHOICE_DROPDOWN_THRESHOLD);
        // 5~6 项仍保持芯片组，不进入下拉器
        assert!(find_setting_by_id("tr-prompt-preset").unwrap().choices.len() < CHOICE_DROPDOWN_THRESHOLD);
        assert!(find_setting_by_id("gen-log-level").unwrap().choices.len() < CHOICE_DROPDOWN_THRESHOLD);
    }

    #[test]
    fn section_dependency_plan_collapses_repeated_disable_pills_into_single_group_banner() {
        let domains = HashMap::new(); // 默认 wm-snap-en=false, hc-enabled=false, wm-qs-en=false

        // 1. SnapZones 分组：10 个连续依赖项合并为 1 条顶部横幅 + 全部抑制行内灰胶囊
        let snap_defs: Vec<&SettingDef> = SETTINGS_SCHEMA
            .iter()
            .filter(|d| d.page_id == "window_manager" && d.tab_id == "snap_zones")
            .filter(|d| !matches!(tools3000_settings_model::evaluate_dependency(&domains, d), tools3000_settings_model::DependencyEval::Hidden))
            .collect();
        let snap_plan = build_section_dependency_plan(&domains, &snap_defs);
        let banner_count = snap_plan.iter().filter(|p| p.banner_before.is_some()).count();
        let suppressed_count = snap_plan.iter().filter(|p| p.suppress_dep_pill).count();
        assert_eq!(banner_count, 1, "SnapZones disabled children must share 1 group banner");
        assert!(suppressed_count >= 9, "expected >=9 suppressed inline pills, got {suppressed_count}");
        // wm-snap-en 就在同分组内，因此横幅不重复附带按钮
        let snap_banner = snap_plan.iter().find_map(|p| p.banner_before).unwrap();
        assert_eq!(snap_banner.quick_enable_parent_id, None);

        // 2. 独立子卡（如 Quick Switch 的外观卡，父开关 wm-qs-en 在卡片外）：附带一键开启父开关 ID
        let qs_sub_defs: Vec<&SettingDef> = ["wm-qs-prev", "wm-qs-nums", "wm-qs-pinyin"]
            .iter()
            .filter_map(|id| find_setting_by_id(id))
            .collect();
        let qs_plan = build_section_dependency_plan(&domains, &qs_sub_defs);
        assert_eq!(qs_plan.iter().filter(|p| p.banner_before.is_some()).count(), 1);
        assert_eq!(
            qs_plan[0].banner_before.unwrap().quick_enable_parent_id,
            Some("wm-qs-en")
        );
        assert!(qs_plan.iter().all(|p| p.suppress_dep_pill));

        // 3. 触发角「触发角与贴边总控」分组（3 个连续禁用项合并为 1 条横幅）
        let hc_defs: Vec<&SettingDef> = SETTINGS_SCHEMA
            .iter()
            .filter(|d| d.page_id == "hotcorner" && d.section_zh == "触发角与贴边总控")
            .collect();
        let hc_plan = build_section_dependency_plan(&domains, &hc_defs);
        assert_eq!(hc_plan.iter().filter(|p| p.banner_before.is_some()).count(), 1);
        assert_eq!(hc_plan.iter().filter(|p| p.suppress_dep_pill).count(), 3);

        // 4. 单行独立依赖（如 fl-shift 仅 1 行禁用）不插横幅
        let fl_defs: Vec<&SettingDef> = SETTINGS_SCHEMA
            .iter()
            .filter(|d| d.page_id == "file_locksmith")
            .collect();
        let fl_plan = build_section_dependency_plan(&domains, &fl_defs);
        assert_eq!(fl_plan.iter().filter(|p| p.banner_before.is_some()).count(), 0);
        assert_eq!(fl_plan.iter().filter(|p| p.suppress_dep_pill).count(), 0);
    }

    #[test]
    fn performance_search_passthrough_matches_bilingual_and_alias_queries() {
        assert!(matches_performance_search_query("性能"));
        assert!(matches_performance_search_query("性能与内存"));
        assert!(matches_performance_search_query("内存策略"));
        assert!(matches_performance_search_query("performance"));
        assert!(matches_performance_search_query("memory"));
        assert!(!matches_performance_search_query(""));
        assert!(!matches_performance_search_query("截图水印"));
    }
}
