// ─────────────────────────────────────────────────────────────────────────────
// settings_choice_dropdown.rs — 设置中心 >=7 项顶层浮层下拉器 (Portal)、分组依赖横幅与高级页穿透
//
// 职责：
//   1. 为 ControlKind::Choice（choices.len() >= 7）提供单行紧凑下拉触发按钮 + 窗口根级顶层浮层
//      菜单（Portal Overlay），彻底消灭旧版文档流展开导致的大片留白、行高暴涨与半行腰斩；
//      支持精确整行对齐、底边自动向上翻转、常驻纤细滚动条、选中项居中及全键盘导航；
//   2. 计算每张分组卡片内共享同一 DepUnmetBehavior::Disable 原因的连续子组，统一收敛为顶部
//      单条柔和 `dependent_group_banner`（消灭 25+ 个重复「需先启用 XXX」灰色胶囊）；
//   3. 为 `Ctrl+K` 全局搜索提供「性能与内存 (`performance`)」高级页面直达穿透卡片。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, point, px, AnyElement, Bounds, ClickEvent, Context, Div, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_settings_model::{
    evaluate_dependency, evaluate_dependency_hints, find_page_by_id, find_setting_by_id,
    is_setting_locked, page_search_aliases, resolve_domain_value, ControlKind, DepCondition,
    DependencyEval, SettingDef,
};

use crate::assets_icons::lucide_svg;
use crate::filter_bar::{
    render_facet_filter_popover_overlay, render_facet_filter_trigger,
    render_facet_resolved_empty_banner, render_facet_signal_strip, resolve_facet_bar_plan,
    FacetBarMode, FacetBarPlan, FacetDimensionSpec,
};
use crate::floating_dropdown::{
    compute_dropdown_ensure_visible_offset, compute_dropdown_scroll_offset,
    compute_floating_dropdown_layout, render_floating_menu_scroll_body, FloatingDropdownInput,
    FloatingDropdownLayout, DEFAULT_MAX_VISIBLE_ROWS,
};
use crate::i18n::{self, h_dir, is_rtl, RtlStyledExt};
use crate::theme_bridge::GpuiPalette;
use crate::typography::{fpx, scale_dim, spx, TYPE_BODY, TYPE_CAPTION};
use crate::ui_primitives::{
    dependent_group_banner, elevated_card, floating_shadows, micro_tag, section_heading,
    segmented_item, segmented_track, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL,
    STATUSBAR_H, TITLEBAR_H,
};

use super::{selectable_chip, std_button, SettingsAppView};

/// 触发单行紧凑下拉选择器的最小选项数量阈值（2~4 分段器 / 5~6 芯片组 / >=7 顶层浮层下拉器）
pub(super) const CHOICE_DROPDOWN_THRESHOLD: usize = 7;
/// 下拉选项列表最大整行可见条数（杜绝半行文字腰斩）
pub(super) const CHOICE_DROPDOWN_MAX_VISIBLE_ROWS: usize = DEFAULT_MAX_VISIBLE_ROWS;
const CHOICE_DROPDOWN_ROW_BASE_H: f32 = 30.0;
const CHOICE_DROPDOWN_ROW_GAP: f32 = 2.0;
const CHOICE_DROPDOWN_PAD_Y_EACH: f32 = 4.0;
const CHOICE_DROPDOWN_BORDER_Y: f32 = 2.0;
const OPEN_CHOICE_DROPDOWN_KEY: &str = "_open_choice_dropdown";

/// 全站任意设置页共享的声明式筛选浮层 Portal 活跃态（OCP：新页面零修改 `settings_view.rs` 即可接入）
pub(super) struct ActiveFacetPortalState {
    pub(super) menu_id: &'static str,
    pub(super) plan: FacetBarPlan,
    pub(super) on_select: Rc<
        dyn Fn(&'static str, String, &mut SettingsAppView, &mut Window, &mut Context<SettingsAppView>),
    >,
}

/// 高内聚筛选浮层宿主态（收敛于 settings_choice_dropdown.rs，零污染 SettingsAppView 字段清单）
pub(super) struct FacetPortalHost {
    pub(super) open_menu_id: Option<&'static str>,
    pub(super) anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    pub(super) scroll_handle: ScrollHandle,
    pub(super) active_portal: RefCell<Option<ActiveFacetPortalState>>,
}

impl FacetPortalHost {
    pub(super) fn new() -> Self {
        Self {
            open_menu_id: None,
            anchors: Rc::new(RefCell::new(HashMap::new())),
            scroll_handle: ScrollHandle::new(),
            active_portal: RefCell::new(None),
        }
    }

    pub(super) fn clear_frame_portal(&self) {
        *self.active_portal.borrow_mut() = None;
    }
}

/// 业务页面调用 `build_page_facet_bar(...)` 后获得的完整筛选 UI 部件包
pub(super) struct PageFacetBarUi {
    pub(super) menu_id: &'static str,
    pub(super) trigger: Option<AnyElement>,
    pub(super) signal_strip: Option<AnyElement>,
    pub(super) plan: FacetBarPlan,
    on_clear_all: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>,
}

impl PageFacetBarUi {
    /// 1 行渲染统一归零收口空态卡片（配合 Active-Sticky，杜绝修完最后一条冲突后死锁在空白页）
    pub(super) fn render_empty_banner(&self, pal: GpuiPalette) -> Div {
        let cb = self.on_clear_all.clone();
        render_facet_resolved_empty_banner(self.menu_id, &self.plan, pal, move |_, w, cx| {
            cb(w, cx);
        })
    }
}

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

fn choice_value_to_string(val: &Value) -> String {
    val.as_str()
        .map(|s| s.to_string())
        .or_else(|| val.as_i64().map(|n| n.to_string()))
        .or_else(|| val.as_f64().map(|f| format!("{f}")))
        .unwrap_or_default()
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

    pub(super) fn should_intercept_choice_dropdown_key(&self, key: &str) -> bool {
        self.modal_feedback.active_modal.is_none()
            && !self.control_pages.gesture_editor_open
            && !self.wf_create_open
            && !self.media_todo.te_form_open
            && self.modal_feedback.active_topbar_popover.is_none()
            && self.open_choice_dropdown_id().is_some()
            && matches!(
                key.to_ascii_lowercase().as_str(),
                "escape"
                    | "up"
                    | "arrowup"
                    | "down"
                    | "arrowdown"
                    | "home"
                    | "end"
                    | "enter"
                    | "space"
                    | " "
            )
    }

    pub(super) fn compute_choice_dropdown_layout(
        &self,
        def: &'static SettingDef,
        viewport_w: f32,
        viewport_h: f32,
    ) -> FloatingDropdownLayout {
        let row_h = scale_dim(CHOICE_DROPDOWN_ROW_BASE_H).round();
        let min_w = scale_dim(228.0);
        let max_w = scale_dim(330.0);
        let (tx, ty, tw, th) = self
            .choice_dropdown_anchors
            .borrow()
            .get(def.id)
            .map(|b| {
                (
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                )
            })
            .unwrap_or_else(|| {
                let fallback_w = scale_dim(260.0).min((viewport_w - 32.0).max(160.0));
                (
                    ((viewport_w - fallback_w) * 0.5).max(12.0),
                    scale_dim(TITLEBAR_H) + 84.0,
                    fallback_w,
                    scale_dim(BTN_H_STANDARD),
                )
            });

        compute_floating_dropdown_layout(&FloatingDropdownInput {
            trigger_x: tx,
            trigger_y: ty,
            trigger_w: tw,
            trigger_h: th,
            viewport_w,
            viewport_h,
            top_safe_inset: scale_dim(TITLEBAR_H) + 6.0,
            bottom_safe_inset: scale_dim(STATUSBAR_H) + 8.0,
            edge_margin: 8.0,
            trigger_gap: 4.0,
            min_panel_w: min_w,
            max_panel_w: max_w,
            item_count: def.choices.len(),
            row_h,
            row_gap: CHOICE_DROPDOWN_ROW_GAP,
            list_pad_y: CHOICE_DROPDOWN_PAD_Y_EACH * 2.0,
            border_y: CHOICE_DROPDOWN_BORDER_Y,
            max_visible_rows: CHOICE_DROPDOWN_MAX_VISIBLE_ROWS,
            rtl: is_rtl(),
        })
    }

    pub(super) fn toggle_choice_dropdown(
        &mut self,
        setting_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_choice_dropdown_id() == Some(setting_id) {
            self.close_choice_dropdown(cx);
            return;
        }
        self.modal_feedback.active_topbar_popover = None;
        self.facet_portal_host.open_menu_id = None;
        self.ui_strings
            .insert(OPEN_CHOICE_DROPDOWN_KEY.to_string(), setting_id.to_string());

        if let Some(def) = find_setting_by_id(setting_id) {
            let cur_s = choice_value_to_string(&resolve_domain_value(&self.domains, def));
            let selected_idx = def
                .choices
                .iter()
                .position(|opt| choice_value_matches(&cur_s, opt.value))
                .unwrap_or(0);
            self.choice_dropdown_highlight_idx = Some(selected_idx);

            let vp = window.viewport_size();
            let layout =
                self.compute_choice_dropdown_layout(def, f32::from(vp.width), f32::from(vp.height));
            let row_h = scale_dim(CHOICE_DROPDOWN_ROW_BASE_H).round();
            let offset_y = compute_dropdown_scroll_offset(
                selected_idx,
                def.choices.len(),
                row_h,
                CHOICE_DROPDOWN_ROW_GAP,
                CHOICE_DROPDOWN_PAD_Y_EACH * 2.0,
                layout.list_h,
            );
            self.choice_dropdown_scroll_handle
                .set_offset(point(px(0.0), px(offset_y)));
        } else {
            self.choice_dropdown_highlight_idx = None;
            self.choice_dropdown_scroll_handle
                .set_offset(point(px(0.0), px(0.0)));
        }
        window.focus(&self.root_focus_handle, cx);
        cx.notify();
    }

    pub(super) fn close_choice_dropdown(&mut self, cx: &mut Context<Self>) {
        let removed = self.ui_strings.remove(OPEN_CHOICE_DROPDOWN_KEY).is_some();
        let cleared_hl = self.choice_dropdown_highlight_idx.take().is_some();
        let closed_facet = self.facet_portal_host.open_menu_id.take().is_some();
        if removed || cleared_hl || closed_facet {
            cx.notify();
        }
    }

    pub(super) fn close_facet_menu(&mut self, cx: &mut Context<Self>) {
        if self.facet_portal_host.open_menu_id.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn toggle_facet_menu(
        &mut self,
        menu_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.facet_portal_host.open_menu_id == Some(menu_id) {
            self.close_facet_menu(cx);
            return;
        }
        self.modal_feedback.active_topbar_popover = None;
        self.ui_strings.remove(OPEN_CHOICE_DROPDOWN_KEY);
        self.choice_dropdown_highlight_idx = None;
        self.facet_portal_host.open_menu_id = Some(menu_id);
        self.facet_portal_host
            .scroll_handle
            .set_offset(point(px(0.0), px(0.0)));
        window.focus(&self.root_focus_handle, cx);
        cx.notify();
    }

    /// 一站式构建当前页面的 `FacetFilterBar` 触发器、按需异常/激活条，并自动挂载根级 Portal 浮层
    pub(super) fn build_page_facet_bar(
        &self,
        menu_id: &'static str,
        dims: Vec<FacetDimensionSpec>,
        mode: FacetBarMode,
        trigger_height: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
        on_select: Rc<
            dyn Fn(&'static str, String, &mut SettingsAppView, &mut Window, &mut Context<SettingsAppView>),
        >,
    ) -> PageFacetBarUi {
        let plan = resolve_facet_bar_plan(&dims, mode);
        let is_open = self.facet_portal_host.open_menu_id == Some(menu_id);
        if is_open {
            *self.facet_portal_host.active_portal.borrow_mut() = Some(ActiveFacetPortalState {
                menu_id,
                plan: plan.clone(),
                on_select: on_select.clone(),
            });
        }

        let trigger = render_facet_filter_trigger(
            menu_id,
            &plan,
            is_open,
            trigger_height,
            self.facet_portal_host.anchors.clone(),
            pal,
            cx.listener(move |this, _, window, cx| {
                this.toggle_facet_menu(menu_id, window, cx);
            }),
        );

        let weak_sel = cx.entity().downgrade();
        let cb_sel = on_select.clone();
        let on_select_app: Rc<dyn Fn(&'static str, String, &mut Window, &mut gpui_kit::App)> =
            Rc::new(move |dim_id, val, window, cx| {
                let _ = weak_sel.update(cx, |this, cx| {
                    cb_sel(dim_id, val, this, window, cx);
                });
            });

        let reset_targets = plan.reset_targets.clone();
        let weak_clr = cx.entity().downgrade();
        let cb_clr = on_select;
        let on_clear_all: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)> =
            Rc::new(move |window, cx| {
                let _ = weak_clr.update(cx, |this, cx| {
                    for (dim_id, def_val) in &reset_targets {
                        cb_clr(dim_id, def_val.clone(), this, window, cx);
                    }
                    this.facet_portal_host.open_menu_id = None;
                });
            });

        let signal_strip = render_facet_signal_strip(
            menu_id,
            &plan,
            pal,
            on_select_app,
            on_clear_all.clone(),
        );

        PageFacetBarUi {
            menu_id,
            trigger,
            signal_strip,
            plan,
            on_clear_all,
        }
    }

    /// 渲染当前打开的页面筛选菜单根级 Portal Overlay（0 布局抖动 / 自动上下翻转 / 外点关闭）
    pub(super) fn render_facet_filter_overlay(
        &self,
        pal: GpuiPalette,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.modal_feedback.active_modal.is_some()
            || self.control_pages.gesture_editor_open
            || self.wf_create_open
            || self.media_todo.te_form_open
            || self.modal_feedback.active_topbar_popover.is_some()
            || self.open_choice_dropdown_id().is_some()
        {
            return None;
        }
        let portal = self.facet_portal_host.active_portal.borrow();
        let active = portal.as_ref()?;
        let menu_id = active.menu_id;
        let plan = &active.plan;
        let trigger_bounds = self.facet_portal_host.anchors.borrow().get(menu_id).copied();

        let weak_sel = cx.entity().downgrade();
        let cb_sel = active.on_select.clone();
        let on_select_app: Rc<dyn Fn(&'static str, String, &mut Window, &mut gpui_kit::App)> =
            Rc::new(move |dim_id, val, window, cx| {
                let _ = weak_sel.update(cx, |this, cx| {
                    cb_sel(dim_id, val, this, window, cx);
                    this.facet_portal_host.open_menu_id = None;
                    cx.notify();
                });
            });

        let reset_targets = plan.reset_targets.clone();
        let weak_clr = cx.entity().downgrade();
        let cb_clr = active.on_select.clone();
        let on_clear_all: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)> =
            Rc::new(move |window, cx| {
                let _ = weak_clr.update(cx, |this, cx| {
                    for (dim_id, def_val) in &reset_targets {
                        cb_clr(dim_id, def_val.clone(), this, window, cx);
                    }
                    this.facet_portal_host.open_menu_id = None;
                    cx.notify();
                });
            });

        let weak_cls = cx.entity().downgrade();
        let on_close: Rc<dyn Fn(&mut Window, &mut gpui_kit::App)> = Rc::new(move |_, cx| {
            let _ = weak_cls.update(cx, |this, cx| {
                this.close_facet_menu(cx);
            });
        });

        render_facet_filter_popover_overlay(
            menu_id,
            plan,
            trigger_bounds,
            self.facet_portal_host.scroll_handle.clone(),
            viewport_w,
            viewport_h,
            pal,
            on_select_app,
            on_clear_all,
            on_close,
        )
    }

    /// 互斥渲染设置项下拉 Portal 或页面声明式筛选菜单 Portal
    pub(super) fn render_inline_dropdown_overlays(
        &self,
        pal: GpuiPalette,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.render_choice_dropdown_overlay(pal, viewport_w, viewport_h, cx)
            .or_else(|| self.render_facet_filter_overlay(pal, viewport_w, viewport_h, cx))
    }

    /// 顶层浮层下拉框键盘全链路导航（Escape / 上下方向键 / Home / End / Enter / Space）
    pub(super) fn handle_choice_dropdown_key_down(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key.eq_ignore_ascii_case("escape") && self.facet_portal_host.open_menu_id.is_some() {
            self.close_facet_menu(cx);
            return true;
        }
        let Some(open_id) = self.open_choice_dropdown_id().map(str::to_string) else {
            return false;
        };
        let Some(def) = find_setting_by_id(&open_id) else {
            self.close_choice_dropdown(cx);
            return true;
        };
        let count = def.choices.len();
        if count == 0 {
            self.close_choice_dropdown(cx);
            return true;
        }
        let low = key.to_ascii_lowercase();
        if low == "escape" {
            self.close_choice_dropdown(cx);
            return true;
        }

        let cur_s = choice_value_to_string(&resolve_domain_value(&self.domains, def));
        let active_idx = def
            .choices
            .iter()
            .position(|opt| choice_value_matches(&cur_s, opt.value))
            .unwrap_or(0);
        let cur_hl = self
            .choice_dropdown_highlight_idx
            .unwrap_or(active_idx)
            .min(count - 1);

        let next_hl = match low.as_str() {
            "down" | "arrowdown" => Some((cur_hl + 1) % count),
            "up" | "arrowup" => Some((cur_hl + count - 1) % count),
            "home" => Some(0),
            "end" => Some(count - 1),
            "enter" | "space" | " " => {
                if let Some(opt) = def.choices.get(cur_hl) {
                    let next_val = opt.value;
                    self.commit_setting(def, json!(next_val), cx);
                }
                self.close_choice_dropdown(cx);
                return true;
            }
            _ => None,
        };

        if let Some(target_idx) = next_hl {
            self.choice_dropdown_highlight_idx = Some(target_idx);
            let vp = window.viewport_size();
            let layout =
                self.compute_choice_dropdown_layout(def, f32::from(vp.width), f32::from(vp.height));
            let row_h = scale_dim(CHOICE_DROPDOWN_ROW_BASE_H).round();
            let cur_off_y = f32::from(self.choice_dropdown_scroll_handle.offset().y);
            let next_off_y = compute_dropdown_ensure_visible_offset(
                cur_off_y,
                target_idx,
                count,
                row_h,
                CHOICE_DROPDOWN_ROW_GAP,
                CHOICE_DROPDOWN_PAD_Y_EACH * 2.0,
                layout.list_h,
            );
            self.choice_dropdown_scroll_handle
                .set_offset(point(px(0.0), px(next_off_y)));
            cx.notify();
            return true;
        }
        false
    }

    /// 统一渲染 ControlKind::Choice（2~4 分段器 / 5~6 芯片组 / >=7 紧凑单行触发按钮，展开面板挂载于窗口根级 Portal）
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
    ) -> AnyElement {
        let cur_s = choice_value_to_string(val);
        if choice_use_dropdown {
            self.render_choice_dropdown_trigger(
                def,
                &cur_s,
                choice_labels,
                choice_dropdown_open,
                is_narrow,
                pal,
                cx,
            )
        } else if def.choices.len() <= 4 {
            segmented_track(pal)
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
                .into_any_element()
        } else {
            h_dir()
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
                .into_any_element()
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

    /// 渲染 `choices.len() >= 7` 的紧凑单行下拉触发按钮（附带零开销 `canvas` 精确捕获窗口坐标锚点）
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
        let anchors = self.choice_dropdown_anchors.clone();

        h_dir()
            .id(SharedString::from(format!("ch-dd-trig-{setting_id}")))
            .relative()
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
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_choice_dropdown(setting_id, window, cx);
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        anchors.borrow_mut().insert(setting_id, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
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

    /// 窗口根级顶层浮层下拉菜单（Portal Overlay）：
    /// - 全屏透明 `.occlude()` 外点关闭遮罩（左/右键关闭，拦截滚轮防止穿透滚动底页）；
    /// - 100% 不透明实体浮卡按触发按钮真实 `Bounds` 智能向下/向上翻转并严格按整数行高对齐；
    /// - 超出视口行数时显示常驻纤细垂直滚动条 + 14px 尾侧安全沟槽，彻底根治大片留白、行高跳动与半行裁切。
    pub(super) fn render_choice_dropdown_overlay(
        &self,
        pal: GpuiPalette,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.modal_feedback.active_modal.is_some()
            || self.control_pages.gesture_editor_open
            || self.wf_create_open
            || self.media_todo.te_form_open
            || self.modal_feedback.active_topbar_popover.is_some()
        {
            return None;
        }
        let open_id = self.open_choice_dropdown_id()?;
        let def = find_setting_by_id(open_id)?;
        if def.choices.is_empty() {
            return None;
        }
        let val = resolve_domain_value(&self.domains, def);
        let cur_s = choice_value_to_string(&val);
        let layout = self.compute_choice_dropdown_layout(def, viewport_w, viewport_h);
        let row_h = scale_dim(CHOICE_DROPDOWN_ROW_BASE_H).round();
        let hl_idx = self.choice_dropdown_highlight_idx;
        let rtl = is_rtl();

        let items: Vec<AnyElement> = def
            .choices
            .iter()
            .enumerate()
            .map(|(idx, opt)| {
                let active = choice_value_matches(&cur_s, opt.value);
                let highlighted = !active && hl_idx == Some(idx);
                let next_val = opt.value;
                let opt_label = i18n::t_or(opt.label_key, opt.fallback_zh, opt.fallback_en);
                h_dir()
                    .id(SharedString::from(format!("ch-dd-opt-{}-{idx}", def.id)))
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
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
                    .when(highlighted, |el| {
                        el.bg(pal.wash_strong)
                            .border_1()
                            .border_color(pal.border_subtle)
                    })
                    .when(!active && !highlighted, |el| {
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
                    .into_any_element()
            })
            .collect();

        let scroll_body = render_floating_menu_scroll_body(
            SharedString::from(format!("ch-dd-scroll-{}", def.id)),
            SharedString::from(format!("ch-dd-sb-{}", def.id)),
            &self.choice_dropdown_scroll_handle,
            layout.list_h,
            layout.scrollable,
            4.0,
            CHOICE_DROPDOWN_PAD_Y_EACH,
            CHOICE_DROPDOWN_ROW_GAP,
            rtl,
            items,
        );

        let panel = div()
            .id(SharedString::from(format!("ch-dd-panel-{}", def.id)))
            .absolute()
            .left(px(layout.x))
            .top(px(layout.y))
            .w(px(layout.width))
            .h(px(layout.panel_h))
            .rounded(spx(R_CARD))
            .bg(pal.popover_bg)
            .border_1()
            .border_color(pal.overlay_border)
            .shadow(floating_shadows(pal.dark))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(scroll_body);

        Some(
            div()
                .id("choice-dd-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_choice_dropdown(cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.close_choice_dropdown(cx);
                    }),
                )
                .child(panel)
                .into_any_element(),
        )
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
        assert_eq!(CHOICE_DROPDOWN_MAX_VISIBLE_ROWS, 8);
        for id in ["ocr-win-lang", "tr-target", "tr-secondary", "srch-def-cat", "gen-language"] {
            let def = find_setting_by_id(id).unwrap();
            assert!(def.choices.len() >= CHOICE_DROPDOWN_THRESHOLD, "{id} should use dropdown");
            let lay = compute_floating_dropdown_layout(&FloatingDropdownInput {
                trigger_x: 780.0,
                trigger_y: 220.0,
                trigger_w: 220.0,
                trigger_h: 32.0,
                viewport_w: 1120.0,
                viewport_h: 820.0,
                top_safe_inset: 42.0,
                bottom_safe_inset: 34.0,
                edge_margin: 8.0,
                trigger_gap: 4.0,
                min_panel_w: 228.0,
                max_panel_w: 330.0,
                item_count: def.choices.len(),
                row_h: CHOICE_DROPDOWN_ROW_BASE_H,
                row_gap: CHOICE_DROPDOWN_ROW_GAP,
                list_pad_y: CHOICE_DROPDOWN_PAD_Y_EACH * 2.0,
                border_y: CHOICE_DROPDOWN_BORDER_Y,
                max_visible_rows: CHOICE_DROPDOWN_MAX_VISIBLE_ROWS,
                rtl: false,
            });
            assert_eq!(lay.visible_rows, def.choices.len().min(CHOICE_DROPDOWN_MAX_VISIBLE_ROWS));
            assert_eq!(lay.scrollable, def.choices.len() > CHOICE_DROPDOWN_MAX_VISIBLE_ROWS);
        }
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
