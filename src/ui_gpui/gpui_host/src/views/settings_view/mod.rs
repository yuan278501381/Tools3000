// ─────────────────────────────────────────────────────────────────────────────
// settings_view/mod.rs — Tools3000 GPUI 全量 24 页设置中心主壳体与 Zed 同款单 Entity 7 模块入口
//
// 模块分层（高内聚、低耦合、单 Entity<SettingsAppView> 零借用重入）：
//   - mod.rs               : 侧栏导航、主渲染入口 (`impl Render for SettingsAppView`)、模块路由与单测；
//   - primitives.rs        : 局部微晶原语、颜色选择器、标签图标映射、异步唤醒标记；
//   - state.rs             : `SettingsAppView` 单实体核心状态、构造器、缓存与惰性输入池管理；
//   - ipc_sync.rs          : `fetch_domain_for_page`、`refresh_current_page_on_reopen`、IPC 事件同步；
//   - async_drain.rs       : `drain_async_queues`、动作调用与设置持久化写入/回滚；
//   - hotkeys_and_input.rs : 快捷键安全录制状态机、键盘分发、文本框与模态弹窗调度；
//   - row_renderer.rs      : 10 类通用控件渲染引擎 (`render_setting_row_impl`) 与 Schema 动作分发。
// ─────────────────────────────────────────────────────────────────────────────

#![allow(unused_imports)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarPlacement};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable as _, Size, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, AnyElement, AppContext as _, Bounds, ClipboardItem,
    Context, Div, ElementId, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels,
    Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    action_label_en, build_domain_update_rpc_with_context, default_active_plugins, default_sub_tab,
    default_value, evaluate_dependency, evaluate_dependency_hints, find_page_by_id,
    float_stepper_from_hundredths, float_stepper_to_hundredths, is_modified,
    is_page_visible_in_sidebar_for_mode, is_setting_locked, normalize_plugin_id,
    normalize_setting_value, plugin_id_for_master_toggle, query_settings, resolve_domain_value,
    resolve_hotkey_display_name_i18n, write_dotted_value, ControlKind, DependencyEval,
    PageCategory, QueryFilter, SettingDef, SettingsViewMode, PAGES, PAGE_TABS,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    today_iso_date, DetectedMicrosoftTodoDb, TodoStore,
};

use crate::assets_icons::{lucide_svg, nav_icon_name};
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, detect_system_dark_mode, normalize_accent_id,
    set_current_surface_material, sync_theme_font_for_current_locale, GpuiPalette, SurfaceMaterial,
};
use crate::typography::{fpx, scale_dim, spx};
use crate::ui_primitives::{
    animated_page_enter, cache_process_icon_uri, clear_app_icon_cache, clear_search_capsule,
    desktop_status_bar, elevated_card, flat_divider, floating_shadows, get_cached_process_icon,
    hotkey_empty_prompt, hotkey_recorder_slot, hotkey_recording_prompt, kbd_combo,
    kbd_combo_compact, mono_nav_icon, paper_surface, pill_shadows, segmented_track, t3k_btn_icon,
    t3k_button, t3k_icon_button, t3k_input, t3k_input_bare, titlebar_safe_content_row, T3kButton,
    TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL, TAB_H_STANDARD,
    TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};

#[path = "../settings_modals/mod.rs"]
pub(super) mod settings_modals;
#[path = "../settings_topbar.rs"]
mod settings_topbar;
#[path = "../settings_sticky.rs"]
mod settings_sticky;
#[path = "../settings_choice_dropdown.rs"]
mod settings_choice_dropdown;
#[path = "../settings_hotkey.rs"]
mod settings_hotkey;
#[path = "../settings_domain_sync.rs"]
mod settings_domain_sync;
use self::settings_domain_sync::parse_invalidated_domains_payload;
#[allow(unused_imports)]
pub use self::settings_hotkey::{
    classify_global_hotkey_safety, detect_solo_modifier, extract_shift_only_typing_key,
    is_reserved_or_invalid_hotkey_token, is_valid_recorded_hotkey_combo,
    parse_recorded_hotkey_ex, HotkeySafetyTier, RecordedHotkeyOutcome,
};
#[cfg(test)]
pub use self::settings_hotkey::format_recorded_hotkey_ex;
use self::settings_hotkey::{
    advance_double_modifier_tap, compute_recording_pause_state,
    inline_hotkey_allows_system_combos, inline_hotkey_supports_double_modifier_tap,
    RecordingPauseState,
};
#[path = "../gesture_studio.rs"]
pub(super) mod gesture_studio;
#[path = "../settings_system/mod.rs"]
pub mod pages_system;
use pages_system::{is_bare_single_key_hotkey, sided_space_hotkey_suggestion};
#[path = "../stats_studio.rs"]
mod stats_studio;
#[path = "../stats_policy_bar.rs"]
mod stats_policy_bar;
#[path = "../settings_media/mod.rs"]
mod pages_media;
#[path = "../settings_control/mod.rs"]
mod pages_control;
#[path = "../settings_pages_wm_tabs.rs"]
mod pages_wm_tabs;

use self::settings_sticky::{
    build_hidden_advanced_preview_summary, collect_disabled_search_hit_pages,
    compute_effective_modified_count, group_visible_settings_into_sections, SettingsStickyTracker,
};
use self::settings_choice_dropdown::{
    matches_performance_search_query, CHOICE_DROPDOWN_THRESHOLD,
};
use self::settings_topbar::{localized_material_label, TopBarPopover};

mod async_drain;
mod hotkeys_and_input;
mod ipc_sync;
mod primitives;
mod row_renderer;
mod state;

pub(in crate::views) use self::ipc_sync::{
    collect_known_process_names_from_json_value, normalize_process_icon_lookup_name,
    parse_stats_history_value, plan_process_icon_batches,
};
#[cfg(test)]
pub use self::primitives::format_recorded_hotkey;
pub use self::primitives::{
    canonical_wm_action, extract_snap_layouts_array, AsyncWakeFlag, SnapZoneRect,
    SETTINGS_CANVAS_MAX_W,
};
use self::primitives::paper_ambient_sheen;
pub(in crate::views) use self::primitives::{
    default_demo_snap_layouts, fmt_bilingual, icon_button, inline_hotkey_blocks_hard_reserved,
    localized_color_swatch_name, parse_hex_color, resolve_setting_display_string,
    resolve_snap_layout_zones, segmented_icon_item, selectable_chip, std_button, tab_icon_name,
    ActiveModal, LazyInputSlot, SnapLayoutModel, COLOR_PICKER_SWATCHES, flat_trash_button,
    format_bytes_human,
};
pub use self::state::SettingsAppView;

impl SettingsAppView {
    fn render_sidebar(
        &self,
        pal: GpuiPalette,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let visible_pages: Vec<_> = PAGES
            .iter()
            .filter(|p| is_page_visible_in_sidebar_for_mode(p, &self.active_plugins, self.view_mode))
            .collect();
        let groups: [(PageCategory, SharedString); 3] = [
            (PageCategory::System, i18n::t_or("", "系统", "System")),
            (PageCategory::CoreTools, i18n::t_or("", "效率工具", "Core Tools")),
            (PageCategory::Insights, i18n::t_or("", "洞察与关于", "Insights & About")),
        ];
        let fb_unread = self.feedback_history_unread_count();
        let feedback_tip = if fb_unread > 0 {
            fmt_bilingual(
                "问题反馈与诊断打包（{{count}} 条新回复或进展）",
                "Feedback & Diagnostic Logs ({{count}} unread updates)",
                &[("count", &fb_unread.to_string())],
            )
        } else {
            i18n::t_or_str("", "问题反馈与诊断打包", "Feedback & Diagnostic Logs")
        };
        let onboarding_tip = i18n::t_or_str("", "打开使用引导", "Open Getting Started Guide");

        if collapsed {
            let fb_tip = feedback_tip.clone();
            let ob_tip = onboarding_tip.clone();
            return v_flex()
                .w(px(52.0))
                .h_full()
                .flex_shrink_0()
                .bg(pal.sidebar_bg)
                .border_end_1()
                .border_color(pal.border_hairline)
                .pt(px(6.0))
                .pb(px(6.0))
                .px(px(6.0))
                .gap(px(6.0))
                .items_center()
                .child(
                    v_flex().flex_1().min_h_0().w_full().child(
                        v_flex().w_full().flex_shrink_0().items_center().gap(px(2.0)).children(visible_pages.into_iter().map(|page| {
                            let pid = page.id.to_string();
                            let active = self.active_page == page.id && self.search_query.trim().is_empty();
                            let tip_text = i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
                            div().id(SharedString::from(format!("rail-{}", page.id))).relative().size(px(32.0)).flex_shrink_0()
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .when(active, |el| {
                                    el.bg(pal.nav_active_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .shadow(pill_shadows(pal.dark))
                                })
                                .when(!active, |el| {
                                    el.bg(gpui_kit::transparent_black())
                                        .hover(move |s| s.bg(pal.wash))
                                })
                                .tooltip(move |w, cx| Tooltip::new(tip_text.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(&pid, None, cx);
                                }))
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .when(!rtl, |d| d.left(px(0.0)))
                                            .when(rtl, |d| d.right(px(0.0)))
                                            .top(px(9.0))
                                            .w(px(2.5))
                                            .h(px(14.0))
                                            .rounded(px(2.0))
                                            .bg(pal.accent),
                                    )
                                })
                                        .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 14.5))
                                })),
                        )
                        .overflow_y_scrollbar(),
                )
                .child(flat_divider(pal))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(3.0))
                        .items_center()
                        .child(
                            div()
                                .id("rail-feedback")
                                .relative()
                                .size(px(28.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash))
                                .tooltip(move |w, cx| Tooltip::new(fb_tip.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_feedback_modal(cx);
                                }))
                                .child(lucide_svg("message-square-plus", 14.0).text_color(pal.text_secondary))
                                .when(fb_unread > 0, |btn| {
                                    btn.child(
                                        div()
                                            .absolute()
                                            .top(px(3.0))
                                            .when(!rtl, |d| d.right(px(3.0)))
                                            .when(rtl, |d| d.left(px(3.0)))
                                            .size(px(7.5))
                                            .rounded(px(99.0))
                                            .bg(pal.danger)
                                            .border_1()
                                            .border_color(pal.sidebar_bg),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("rail-onboarding")
                                .size(px(28.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash))
                                .tooltip(move |w, cx| Tooltip::new(ob_tip.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_onboarding_modal(cx);
                                }))
                                .child(lucide_svg("compass", 14.0).text_color(pal.text_secondary)),
                        ),
                )
                .into_any_element();
        }

        let clear_search_tip = i18n::t_or_str("common.clear", "清空搜索", "Clear search");

        // 展开态 248px 静谧精密侧栏（RTL 自动镜像至右侧 + 逻辑末端 1px 细分隔线，随全局 UI 缩放同步）
        v_flex()
            .w(spx(248.0))
            .h_full()
            .flex_shrink_0()
            .bg(pal.sidebar_bg)
            .border_end_1()
            .border_color(pal.border_hairline)
            .pt(spx(8.0))
            .gap(spx(10.0))
            // 1. 对标 WebView2 侧栏顶部清透搜索框（内置 Ctrl+K 柔和提示徽章）
            .child(
                div().w_full().px(spx(12.0)).child(
                    h_dir()
                        .h(spx(34.0))
                        .w_full()
                        .items_center()
                        .gap(spx(6.5))
                        .px(spx(10.0))
                        .rounded(spx(8.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .child(lucide_svg("search", scale_dim(13.5)).text_color(pal.text_muted))
                        .child(
                            div().flex_1().min_w_0().h_full().child(
                                t3k_input_bare(&self.search_input),
                            ),
                        )
                        .when(!self.search_query.trim().is_empty(), |row| {
                            let tip = clear_search_tip.clone();
                            row.child(
                                clear_search_capsule("settings-clear-search", None, pal)
                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search_query.clear();
                                        this.sticky.clear();
                                        this.search_input.update(cx, |st, cx| {
                                            st.set_value(String::new(), window, cx);
                                            st.focus(window, cx);
                                        });
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(self.search_query.trim().is_empty(), |row| {
                            row.child(
                                div()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate("Ctrl+K")),
                            )
                        }),
                ),
            )
            // 2. 24 页世界级黄金排版导航列表（保持 3 大原生分组，12px 呼吸外留白 + 35px 舒展行高 + 胶囊内嵌微指示条）
            .child(
                v_flex().flex_1().min_h_0().child(
                    v_flex().w_full().flex_shrink_0().px(spx(12.0)).pb(spx(12.0)).children(groups.into_iter().enumerate().map(|(g_idx, (grp, title))| {
                        let items: Vec<_> = visible_pages.iter().copied().filter(|p| p.category == grp).collect();
                        v_flex().flex_shrink_0().gap(spx(2.5))
                            .when(g_idx > 0, |c| {
                                c.mt(spx(16.0))
                                    .child(
                                        div()
                                            .mx(spx(10.0))
                                            .mb(spx(8.0))
                                            .h(px(1.0))
                                            .bg(pal.divider),
                                    )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .px(spx(12.0))
                                    .pb(spx(5.0))
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(title),
                            )
                            .children(items.into_iter().map(|page| {
                                let pid = page.id.to_string();
                                let active = self.active_page == page.id && self.search_query.trim().is_empty();
                                let page_title =
                                    i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
                                let tip_title = page_title.clone();
                                h_dir()
                                    .id(SharedString::from(format!("nav-{}", page.id)))
                                    .relative()
                                    .h(spx(35.0))
                                    .flex_shrink_0()
                                    .px(spx(12.0))
                                    .rounded(spx(9.0))
                                    .items_center()
                                    .gap(spx(10.5))
                                    .cursor_pointer()
                                    .when(active, |el| {
                                        el.bg(pal.nav_active_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .shadow(pill_shadows(pal.dark))
                                    })
                                    .when(!active, |el| {
                                        el.bg(gpui_kit::transparent_black())
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_title.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(&pid, None, cx);
                                    }))
                                    .when(active, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .when(!rtl, |d| d.left(spx(3.5)))
                                                .when(rtl, |d| d.right(spx(3.5)))
                                                .top(spx(9.5))
                                                .w(px(2.5))
                                                .h(spx(16.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 15.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(page_title),
                                    )
                            }))
                            })),
                    )
                    .overflow_y_scrollbar(),
            )
            // 3. 贴合侧栏底部的单行极简透明工具条
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .h(spx(40.0))
                            .px(spx(12.0))
                            .gap(spx(6.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("open-feedback-modal")
                                    .flex_1()
                                    .min_w_0()
                                    .h(spx(28.0))
                                    .px(spx(6.0))
                                    .rounded(spx(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(spx(4.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(feedback_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_feedback_modal(cx);
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("message-square-plus", scale_dim(13.0))
                                                    .text_color(if fb_unread > 0 {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    }),
                                            )
                                            .when(fb_unread > 0, |wrap| {
                                                wrap.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(-2.5))
                                                        .when(!rtl, |d| d.right(px(-3.0)))
                                                        .when(rtl, |d| d.left(px(-3.0)))
                                                        .size(px(7.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.danger)
                                                        .border_1()
                                                        .border_color(pal.sidebar_bg),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(i18n::t_or("nav.feedback", "反馈", "Feedback")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .id("open-onboarding-modal")
                                    .flex_1()
                                    .min_w_0()
                                    .h(spx(28.0))
                                    .px(spx(6.0))
                                    .rounded(spx(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(spx(4.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(onboarding_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_onboarding_modal(cx);
                                    }))
                                    .child(lucide_svg("compass", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(i18n::t_or("", "引导", "Guide")),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    // ── 页面专属工作台路由分发（全部 24 页 0 空屏） ────────────────────────
    fn render_page_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        card_container_w: f32,
        card_metrics: crate::responsive_primitives::ContainerMetrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        match self.active_page.as_str() {
            // 系统与洞察 7 页
            "general" => Some(self.render_general_page(pal, is_narrow, window, cx).into_any_element()),
            "plugins" => Some(self.render_plugins_page(pal, is_narrow, window, cx).into_any_element()),
            "hotkeys" => Some(self.render_hotkeys_page(pal, is_narrow, window, cx).into_any_element()),
            "workflows" => Some(self.render_workflows_page(pal, is_narrow, window, cx).into_any_element()),
            "backup" => Some(self.render_backup_page(pal, is_narrow, window, cx).into_any_element()),
            "stats" => Some(self.render_stats_page(pal, is_narrow, card_container_w, card_metrics, window, cx).into_any_element()),
            "performance" => Some(self.render_performance_page(pal, is_narrow, window, cx).into_any_element()),
            "about" => Some(self.render_about_page(pal, is_narrow, window, cx).into_any_element()),
            // 效率工具 17 页（media 7 页 + control 10 页）
            "todo" => Some(self.render_todo_page(pal, is_narrow, window, cx).into_any_element()),
            "capture" => Some(self.render_capture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "history" => Some(self.render_history_page(pal, is_narrow, window, cx).into_any_element()),
            "ocr" => Some(self.render_ocr_workbench(pal, is_narrow, window, cx).into_any_element()),
            "clipboard" => Some(self.render_clipboard_workbench(pal, is_narrow, window, cx).into_any_element()),
            "gesture" => Some(self.render_gesture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "hotcorner" => Some(self.render_hotcorner_workbench(pal, is_narrow, card_container_w, window, cx).into_any_element()),
            "text_expander" => Some(self.render_text_expander_workbench(pal, is_narrow, window, cx).into_any_element()),
            "window_manager" => Some(self.render_window_manager_stage(pal, is_narrow, card_container_w, window, cx).into_any_element()),
            "keyboard_remapper" => Some(self.render_keyboard_remapper_workbench(pal, is_narrow, window, cx).into_any_element()),
            "search" => Some(self.render_search_workbench(pal, is_narrow, window, cx).into_any_element()),
            "dialog_enhancer" => {
                if self.active_sub_tab == "lists"
                    || self.domains.get("dialog").and_then(|d| d.get("hotkeyConflict")).and_then(Value::as_bool).unwrap_or(false)
                {
                    Some(self.render_dialog_enhancer_workbench(pal, is_narrow, window, cx).into_any_element())
                } else {
                    None
                }
            }
            "file_locksmith" => Some(self.render_file_locksmith_workbench(pal, is_narrow, window, cx).into_any_element()),
            "picasa_viewer" => Some(self.render_picasa_viewer_workbench(pal, is_narrow, window, cx).into_any_element()),
            "keycast" => Some(self.render_keycast_stage(pal, is_narrow, card_container_w, window, cx).into_any_element()),
            "spotlight" => Some(self.render_spotlight_workbench(pal, is_narrow, window, cx).into_any_element()),
            "remote_boost" => Some(self.render_remote_boost_workbench(pal, is_narrow, window, cx).into_any_element()),
            _ => None,
        }
    }
    /// 自动监控 Toast 变更并派发一次性消隐定时器（普通 3.2s、错误 5.5s），根绝过时通知常驻右下角
    fn sync_toast_auto_dismiss(&mut self, cx: &mut Context<Self>) {
        if self.toast_text != self.toast_last_key {
            self.toast_last_key = self.toast_text.clone();
            if let Some((_, is_err)) = &self.toast_text {
                self.toast_seq = self.toast_seq.wrapping_add(1);
                let seq = self.toast_seq;
                let dur = Duration::from_millis(if *is_err { 5500 } else { 3200 });
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(dur).await;
                    let _ = weak.update(cx, |this, cx| {
                        if this.toast_seq == seq {
                            this.toast_text = None;
                            this.toast_last_key = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }
}

impl Render for SettingsAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        self.facet_portal_host.clear_frame_portal();
        // 按当前激活页面与模态窗按需懒建输入控件，并自动淘汰非活跃页的输入实体与订阅
        self.ensure_inputs_for_active_context(window, cx);
        // 若导航刚触发了清空搜索（如全局搜索态下点击左侧菜单/IPC 跳页），先同步重置输入实体，避免旧文本反写覆盖
        if self.pending_clear_search_input {
            self.pending_clear_search_input = false;
            self.search_query.clear();
            self.search_input.update(cx, |st, cx| st.set_value(String::new(), window, cx));
        } else {
            let live_search = self.search_input.read(cx).value().to_string();
            if live_search != self.search_query {
                self.search_query = live_search;
            }
        }
        self.drain_async_queues(window, cx);
        self.sync_toast_auto_dismiss(cx);

        let viewport_w = window.viewport_size().width;
        let viewport_h = window.viewport_size().height;
        let vp_w_f32 = f32::from(viewport_w);
        let collapsed = self.sidebar_user_collapsed.unwrap_or(viewport_w < px(900.0));
        let ui_scale = crate::typography::current_ui_scale_factor();
        let sidebar_occupied_w = if collapsed { 52.0 } else { 248.0 * ui_scale };
        let shell_pad_x = 8.0;
        let prelim_content_w = (vp_w_f32 - sidebar_occupied_w - shell_pad_x).min(SETTINGS_CANVAS_MAX_W);
        let prelim_metrics = crate::responsive_primitives::ContainerMetrics::from_logical(
            prelim_content_w.max(240.0),
            ui_scale,
        );
        let is_compact_canvas = prelim_metrics.is_compact_or_narrower() || prelim_content_w < 760.0;
        let canvas_pad_x = if is_compact_canvas { 40.0 } else { 56.0 };
        let content_container_w = (prelim_content_w - canvas_pad_x).max(240.0);
        let card_container_w = (content_container_w - 34.0).max(200.0);
        let card_metrics =
            crate::responsive_primitives::ContainerMetrics::from_logical(card_container_w, ui_scale);
        let is_narrow = card_metrics.is_compact_or_narrower() || card_container_w < 720.0;
        let is_compact_titlebar = vp_w_f32 < 960.0;

        let rtl = is_rtl();
        let pal = crate::window_shell::palette_for_main_window(self.dark, &self.accent, window);
        let ipc_online = is_ipc_connected();
        let settings_i18n = i18n::current_settings_i18n();
        let page_meta = find_page_by_id(&self.active_page).unwrap_or(&PAGES[0]);
        let is_advanced_vm = matches!(self.view_mode, SettingsViewMode::Advanced);
        let page_tabs: Vec<_> = PAGE_TABS
            .iter()
            .filter(|t| {
                t.page_id == self.active_page
                    && (t.page_id != "search"
                        || is_advanced_vm
                        || (t.id != "integrations"
                            && (t.id != "syntax" || self.active_sub_tab == "syntax")))
            })
            .collect();
        let searching = !self.search_query.trim().is_empty();
        self.ensure_domains_hydrated_for_global_query(searching, self.modified_only, cx);
        let cur_sub_tab = if page_tabs.is_empty() { "" } else { self.active_sub_tab.as_str() };
        self.sticky.sync_scope(
            &self.active_page,
            cur_sub_tab,
            self.view_mode,
            self.modified_only,
            searching,
        );

        let filter = QueryFilter {
            page_id: &self.active_page,
            sub_tab: cur_sub_tab,
            search_query: &self.search_query,
            modified_only: self.modified_only,
            view_mode: self.view_mode,
            page_advanced_expanded: self.advanced_expanded,
            sticky_ids: Some(self.sticky.ids()),
        };
        let query_res = query_settings(&self.domains, &settings_i18n, &filter);
        let modified_count = compute_effective_modified_count(
            &self.domains,
            &settings_i18n,
            &self.active_page,
            cur_sub_tab,
            &self.search_query,
            self.view_mode,
            searching,
        );
        let show_modified_filter_btn = modified_count > 0 || self.modified_only;
        let disabled_hit_pages = collect_disabled_search_hit_pages(
            searching,
            &self.search_query,
            &self.active_plugins,
            &query_res.primary_items,
        );
        let grouped_sections = group_visible_settings_into_sections(
            &query_res.ordered_visible_items,
            searching,
            self.modified_only,
            &self.active_page,
            &self.active_sub_tab,
        );

        // 窗口管理后 3 个子页签（workspaces / quick_switch / utilities）采用经用户验证的 WebView2 完整卡片编排，
        // 直接内嵌统一 Schema 行并抑制底部重复 Schema 卡片（全局搜索与「仅看已修改」筛选时仍走通用 Schema 精确展示）
        let is_custom_wm_tab = self.active_page == "window_manager"
            && matches!(
                self.active_sub_tab.as_str(),
                "workspaces" | "quick_switch" | "utilities"
            );
        let suppress_schema_sections = !searching && !self.modified_only && is_custom_wm_tab;

        let perf_passthrough_card = if searching
            && !matches!(self.view_mode, SettingsViewMode::Advanced)
            && matches_performance_search_query(&self.search_query)
        {
            self.render_performance_search_passthrough_card(pal, cx)
        } else {
            None
        };
        let has_perf_passthrough = perf_passthrough_card.is_some();
        let has_disabled_hits = !disabled_hit_pages.is_empty();

        // 先构建通用设置卡片列表（统一按连续禁用子组注入顶部单条 dependent_group_banner）
        let rendered_section_cards = if suppress_schema_sections {
            Vec::new()
        } else {
            self.build_rendered_section_cards(grouped_sections, pal, is_narrow, window, cx)
        };

        let workbench_el = if !searching && !self.modified_only {
            self.render_page_workbench(pal, is_narrow, card_container_w, card_metrics, window, cx)
        } else {
            None
        };

        // SnapZones 排除应用名单已移至页签最末，位于全部自定义设置与通用 Schema 设置卡之后
        let wm_snap_excluded_tail = if !searching && !self.modified_only {
            self.render_wm_snap_excluded_tail(pal, window, cx)
        } else {
            None
        };

        // 全站唯一 1400px 流体对称居中容器（页头、二级 Tab、工作台、表单与排除名单 100% 同一垂线到底）

        // 打破「工作台永远压顶」一刀切：核心总开关与行为偏好应首屏直出的页面优先展示 Schema 卡片
        let schema_first = !searching
            && matches!(
                self.active_page.as_str(),
                "dialog_enhancer"
                    | "remote_boost"
                    | "hotcorner"
                    | "text_expander"
                    | "picasa_viewer"
            );
        let (top_section_cards, bottom_section_cards) = if schema_first {
            (rendered_section_cards, Vec::new())
        } else {
            (Vec::new(), rendered_section_cards)
        };

        let inner_canvas = v_flex()
            .w_full()
            .min_w_0()
            .max_w(px(SETTINGS_CANVAS_MAX_W))
            .mx_auto()
            .px(px(if is_compact_canvas { 20.0 } else { 28.0 }))
            .pt(px(14.0))
            .pb(px(48.0))
            .gap(px(16.0))
            .when_some(
                if !searching { self.render_nav_return_banner(pal, cx) } else { None },
                |c, el| c.child(el),
            )
            // 搜索命中已停用模块一键启用卡片（扁平无套盒，全面支持 RTL）
            .when(!disabled_hit_pages.is_empty(), |col| {
                col.child(
                    elevated_card(pal)
                        .overflow_hidden()
                        .child(
                            h_dir()
                                .px(px(16.0))
                                .py(px(10.0))
                                .gap(px(8.0))
                                .items_center()
                                .bg(pal.surface_elevated)
                                .child(lucide_svg("boxes", 14.0).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "以下匹配的效率模块当前已停用",
                                            "Matching modules currently disabled",
                                        )),
                                ),
                        )
                        .children(disabled_hit_pages.into_iter().map(|p| {
                            let req = p.requires_plugin.unwrap_or(p.id).to_string();
                            let pid = p.id.to_string();
                            let p_title = i18n::t_or(p.label_key, p.fallback_zh, p.fallback_en);
                            let p_sub =
                                i18n::t_or(p.subtitle_key, p.sub_fallback_zh, p.sub_fallback_en);
                            h_dir()
                                .px(px(16.0))
                                .py(px(11.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(p_title),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(p_sub),
                                        ),
                                )
                                .child(
                                    std_button(
                                        SharedString::from(format!("en-open-{}", p.id)),
                                        i18n::t_or("", "启用并打开", "Enable & Open"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_plugin_enabled(&req, true, cx);
                                        this.navigate(&pid, None, cx);
                                    })),
                                )
                        })),
                )
            })
            // 高级模式专属页面搜索穿透卡片（「性能与内存」在非高级模式下仍可通过 Ctrl+K 搜到并直达）
            .when_some(perf_passthrough_card, |c, card| c.child(card))
            // 按页面主次决定专属工作台与核心设置卡呈现顺序，彻底消除主次倒置
            .children(top_section_cards)
            .when_some(workbench_el, |c, el| c.child(el))
            .children(bottom_section_cards)
            .when_some(wm_snap_excluded_tail, |c, el| c.child(el))
            // 价值兑现后的非模态 GitHub Star 轻横幅（零弹窗打断、零红点、点击即全局收敛）
            .when_some(
                if !searching && !self.modified_only {
                    self.render_settings_star_prompt_banner(pal, cx)
                } else {
                    None
                },
                |c, el| c.child(el),
            )
            // 仅看已修改态下本页已全部恢复默认时的友好空态引导（避免留下空白画布）
            .when(
                !searching
                    && self.modified_only
                    && query_res.ordered_visible_items.is_empty(),
                |c| {
                    c.child(
                        elevated_card(pal)
                            .p(px(28.0))
                            .items_center()
                            .gap(px(10.0))
                            .child(lucide_svg("check-circle-2", 22.0).text_color(pal.success))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::t_or(
                                        "",
                                        "当前页面所有设置均为默认值",
                                        "All settings on this page are at their defaults",
                                    )),
                            )
                            .child(
                                std_button(
                                    "exit-modified-only-empty",
                                    i18n::t_or("", "查看全部设置", "Show All Settings"),
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.modified_only = false;
                                    this.sticky.clear();
                                    cx.notify();
                                })),
                            ),
                    )
                },
            )
            // 空搜索结果友好提示
            .when(
                searching
                    && query_res.ordered_visible_items.is_empty()
                    && !has_disabled_hits
                    && !has_perf_passthrough,
                |c| {
                c.child(
                    elevated_card(pal)
                        .p(px(28.0))
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg("search", 22.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(i18n::t_or(
                                    "",
                                    "未找到匹配的设置项或功能模块",
                                    "No matching settings or modules found",
                                )),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "可尝试搜索关键词、拼音首字母或英文名（如：截图 / 热键 / 托盘 / 水波纹）",
                                    "Try searching by keywords or feature names (e.g. capture, hotkey, tray, ripple)",
                                )),
                        ),
                )
            })
            // 高信息密度「更多可调选项」折叠揭示卡（附隐藏项多语言名摘要，支持 RTL）
            .when(
                !suppress_schema_sections && query_res.hidden_advanced_count > 0 && !self.advanced_expanded,
                |c| {
                let preview_summary = build_hidden_advanced_preview_summary(
                    &self.domains,
                    &settings_i18n,
                    &self.active_page,
                    if page_tabs.is_empty() { "" } else { &self.active_sub_tab },
                    &self.search_query,
                    self.modified_only,
                    self.view_mode,
                    self.sticky.ids(),
                );
                let hidden_cnt_s = query_res.hidden_advanced_count.to_string();
                let count_badge = fmt_bilingual(
                    "{{count}} 项",
                    "{{count}} items",
                    &[("count", hidden_cnt_s.as_str())],
                );
                c.child(
                    h_dir()
                        .id("expand-advanced")
                        .w_full()
                        .h(px(38.0))
                        .px(px(14.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(10.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.wash).border_color(pal.border_subtle))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.advanced_expanded = true;
                            cx.notify();
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    lucide_svg("sliders-horizontal", 13.0)
                                        .flex_shrink_0()
                                        .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_nowrap()
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "展开更多可调选项",
                                            "Show More Options",
                                        )),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .flex_shrink_0()
                                        .rounded(px(99.0))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .tabular_nums()
                                        .text_color(pal.text_secondary)
                                        .child(count_badge),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(preview_summary),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or("", "展开", "Expand")),
                                )
                                .child(lucide_svg("chevron-down", 12.5).text_color(pal.text_muted)),
                        ),
                )
            })
            .when(
                query_res.hidden_advanced_count > 0
                    && self.advanced_expanded
                    && !matches!(self.view_mode, SettingsViewMode::Advanced),
                |c| {
                    c.child(
                        h_flex().w_full().justify_center().pt(px(2.0)).child(
                            std_button(
                                "collapse-advanced",
                                i18n::t_or("", "收起更多选项", "Hide Extra Options"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("chevron-up"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced_expanded = false;
                                this.sticky.clear();
                                cx.notify();
                            })),
                        ),
                    )
                },
            );

        let gpui_ram_mb = current_working_set_mb();
        let page_title_header = if !searching {
            i18n::t_or_str(page_meta.label_key, page_meta.fallback_zh, page_meta.fallback_en)
        } else {
            fmt_bilingual(
                "全局搜索：{{query}}",
                "Global Search: {{query}}",
                &[("query", self.search_query.trim())],
            )
        };
        let page_subtitle_header = if !searching {
            i18n::t_or(
                page_meta.subtitle_key,
                page_meta.sub_fallback_zh,
                page_meta.sub_fallback_en,
            )
        } else {
            i18n::t_or(
                "",
                "跨全部功能模块实时检索设置项，结果同步真实后端状态",
                "Live search across all modules synced with real backend state",
            )
        };
        let modified_filter_label = if modified_count > 0 {
            let cnt_s = modified_count.to_string();
            fmt_bilingual(
                "仅看已修改 ({{count}})",
                "Modified Only ({{count}})",
                &[("count", cnt_s.as_str())],
            )
        } else {
            i18n::t_or_str("sidebar.modifiedOnly", "仅看已修改", "Modified Only")
        };
        let host_ver = self
            .system_info
            .get("appVersion")
            .or_else(|| self.system_info.get("version"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let ver_str = format!(
            "Tools3000 v{}",
            host_ver.unwrap_or(env!("CARGO_PKG_VERSION"))
        );
        let status_left_text = if ipc_online {
            ltr_isolate(&ver_str).to_string()
        } else {
            let preview_lbl = i18n::t_or_str("", "独立预览", "Standalone Preview");
            format!("{} · {preview_lbl}", ltr_isolate(&ver_str))
        };
        let status_mat_text = format!(
            "{} · {}",
            ltr_isolate("GPUI 0.3"),
            localized_material_label(self.surface_material)
        );
        let ram_val_s = format!("{gpui_ram_mb:.1}");
        let status_mem_text = fmt_bilingual(
            "物理内存 {{mb}} MB",
            "Memory {{mb}} MB",
            &[("mb", ram_val_s.as_str())],
        );

        self.sync_recording_pause_state();

        v_flex()
            .id("settings-root-container")
            .track_focus(&self.root_focus_handle)
            .size_full()
            .relative()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.cancel_hotkey_recording_from_outside_mouse_down(cx);
                this.close_choice_dropdown(cx);
            }))
            .on_mouse_down(gpui_kit::MouseButton::Middle, cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back), cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward), cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极净 36px 外框一体顶栏（统一防溢出安全预算 + 窄窗紧凑收窄，绝不挤压原生三键，全面支持 RTL）
            .child(
                TitleBar::new()
                    .h(crate::typography::spx(TITLEBAR_H))
                    .bg(pal.titlebar_bg)
                    .border_0()
                    .child(
                        titlebar_safe_content_row(viewport_w)
                            .gap(px(if is_compact_titlebar { 6.0 } else { 8.0 }))
                            .when(!rtl, |d| d.pr(px(8.0)))
                            .when(rtl, |d| d.pl(px(8.0)))
                            .child(self.render_titlebar_brand_and_sidebar_toggle(
                                pal,
                                collapsed,
                                is_compact_titlebar,
                                cx,
                            ))
                            .child(self.render_titlebar_quick_actions(
                                pal,
                                is_compact_titlebar,
                                cx,
                            )),
                    ),
            )
            // 2. 主工作区：[Sidebar | MainContent] 按 h_dir() 自动镜像，RTL 下侧栏居右、主内容区居左
            .child(
                h_dir()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_sidebar(pal, collapsed, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pb(px(4.0))
                            .px(px(4.0))
                            .overflow_hidden()
                            .child(
                                paper_surface(pal)
                                    .relative()
                                    .size_full()
                                    // 对标 WebView2 `--surface-sheen`：顶部极轻柔主题色环境光泽，消除白底发死感
                                    .child(paper_ambient_sheen(pal))
                                    // 极净页头区（支持 RTL 与长语种自动折行防重叠）
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .max_w(px(SETTINGS_CANVAS_MAX_W))
                                            .mx_auto()
                                            .px(px(if is_compact_canvas { 20.0 } else { 28.0 }))
                                            .pt(px(20.0))
                                            .pb(px(if !searching && !page_tabs.is_empty() { 12.0 } else { 8.0 }))
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.0))
                                            .flex_wrap()
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_start_dir()
                                                    .gap(px(2.5))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(page_title_header),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                            .text_color(pal.text_muted)
                                                            .child(page_subtitle_header),
                                                    ),
                                            )
                                            .when(show_modified_filter_btn, |row| {
                                                let mod_only = self.modified_only;
                                                row.child(
                                                    h_dir()
                                                        .id("toggle-modified-only")
                                                        .h(px(28.0))
                                                        .px(px(10.0))
                                                        .flex_shrink_0()
                                                        .rounded(px(R_CONTROL))
                                                        .gap(px(5.5))
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .bg(if mod_only { pal.accent_soft } else { pal.surface_bg })
                                                        .border_1()
                                                        .border_color(if mod_only {
                                                            pal.accent_border
                                                        } else {
                                                            pal.border_subtle
                                                        })
                                                        .hover(move |s| {
                                                            s.bg(if mod_only { pal.accent_soft } else { pal.wash })
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.modified_only = !this.modified_only;
                                                            this.sticky.clear();
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            lucide_svg("list-filter", 13.0).text_color(if mod_only {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(if mod_only {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::MEDIUM
                                                                })
                                                                .whitespace_nowrap()
                                                                .text_color(if mod_only {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                })
                                                                .child(modified_filter_label),
                                                        ),
                                                )
                                            }),
                                    )
                                    // 紧凑高质感自适应子分页导航栏（支持 RTL 逻辑流与多语言自动换行）
                                    .when(!searching && !page_tabs.is_empty(), |col| {
                                        col.child(
                                            v_flex()
                                                .w_full()
                                                .max_w(px(SETTINGS_CANVAS_MAX_W))
                                                .mx_auto()
                                                .px(px(if is_compact_canvas { 20.0 } else { 28.0 }))
                                                .pb(px(4.0))
                                                .gap(px(10.0))
                                                .child(
                                                    h_dir().w_full().items_center().child(
                                                        segmented_track(pal)
                                                            .flex_wrap()
                                                            .children(page_tabs.iter().map(|tab| {
                                                                let active = self.active_sub_tab == tab.id;
                                                                let next_t = tab.id.to_string();
                                                                let tab_label = i18n::t_or_str(
                                                                    "",
                                                                    tab.label_zh,
                                                                    tab.label_en,
                                                                );
                                                                segmented_icon_item(
                                                                    SharedString::from(format!("subtab-{}", tab.id)),
                                                                    tab_icon_name(tab.icon_id),
                                                                    tab_label,
                                                                    active,
                                                                    TAB_H_STANDARD,
                                                                    pal,
                                                                )
                                                                .px(px(14.0))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.cancel_hotkey_recording(cx);
                                                                    this.close_choice_dropdown(cx);
                                                                    this.active_sub_tab = next_t.clone();
                                                                    this.modified_only = false;
                                                                    this.sticky.clear();
                                                                    this.main_scroll_handle
                                                                        .set_offset(point(px(0.0), px(0.0)));
                                                                    this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                                                    cx.notify();
                                                                }))
                                                            })),
                                                    ),
                                                )
                                                .child(flat_divider(pal)),
                                        )
                                    })
                                    // 主滚动内容画布（LTR 滚动条贴合右侧，RTL 自动翻转贴合纸张最左侧！）
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_0()
                                            .w_full()
                                            .child(
                                                v_flex()
                                                    .id("settings-page-scroll-body")
                                                    .size_full()
                                                    .overflow_y_scroll()
                                                    .track_scroll(&self.main_scroll_handle)
                                                    .child(animated_page_enter(
                                                        ("page-enter", self.page_anim_seq),
                                                        inner_canvas,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .child(
                                                        Scrollbar::vertical(&self.main_scroll_handle)
                                                            .id("settings-main-scrollbar")
                                                            .placement(if rtl {
                                                                ScrollbarPlacement::BottomLeft
                                                            } else {
                                                                ScrollbarPlacement::BottomRight
                                                            })
                                                            .viewport_from_layout(),
                                                    ),
                                            ),
                                    ),
                            )
                            // 悬浮 Toast（LTR 右下角 / RTL 左下角，限宽 420px；模态窗打开时自动隐藏防叠层）
                            .when_some(
                                if self.active_modal.is_none() {
                                    self.toast_text.clone()
                                } else {
                                    None
                                },
                                |overlay, (msg, is_err)| {
                                overlay.child(
                                    h_dir()
                                        .absolute()
                                        .when(!rtl, |d| d.right(px(20.0)))
                                        .when(rtl, |d| d.left(px(20.0)))
                                        .bottom(px(16.0))
                                        .max_w(px(420.0))
                                        .px(px(12.0))
                                        .py(px(9.0))
                                        .rounded(px(R_CARD))
                                        .bg(pal.popover_bg)
                                        .border_1()
                                        .border_color(if is_err { pal.danger } else { pal.overlay_border })
                                        .shadow(floating_shadows(pal.dark))
                                        .occlude()
                                        .gap(px(9.0))
                                        .items_center()
                                        .child(
                                            lucide_svg(
                                                if is_err { "circle-alert" } else { "square-check" },
                                                15.0,
                                            )
                                            .text_color(if is_err { pal.danger } else { pal.accent_text }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(msg),
                                        )
                                        .child(
                                            icon_button(
                                                "dismiss-toast",
                                                "x",
                                                i18n::t_or("common.close", "关闭提示", "Dismiss"),
                                                24.0,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toast_text = None;
                                                cx.notify();
                                            })),
                                        ),
                                )
                            }),
                    ),
            )
            // 3. 极简底部 26px 状态栏（支持 RTL 逻辑镜像 + 16 语种文案）
            .child(
                desktop_status_bar(pal)
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_color(pal.text_muted)
                                    .child(status_left_text),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().whitespace_nowrap().child(status_mat_text))
                            .child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                            .child(div().whitespace_nowrap().tabular_nums().child(status_mem_text))
                            .when(!is_narrow, |r| {
                                r.child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .items_center()
                                            .child(kbd_combo_compact("Ctrl+B", pal))
                                            .child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .child(i18n::t_or("", "侧栏", "Sidebar")),
                                            ),
                                    )
                            }),
                    ),
            )
            // 4. 顶栏语言 / 外观与材质实体浮卡层（严防 Mica 透字重影，与模态窗互斥）
            .when_some(
                if self.active_modal.is_none() && !self.gesture_editor_open && !self.wf_create_open && !self.te_form_open {
                    self.render_topbar_popover_overlay(
                        pal,
                        f32::from(viewport_w),
                        f32::from(viewport_h),
                        cx,
                    )
                } else {
                    None
                },
                |root, pop_el| root.child(pop_el),
            )
            // 4.5 设置项下拉器 / 全站声明式筛选菜单顶层 Portal（0 布局抖动 / 0 裁切 / 自动翻转）
            .when_some(
                self.render_inline_dropdown_overlays(pal, f32::from(viewport_w), f32::from(viewport_h), cx),
                |root, dd_el| root.child(dd_el),
            )
            // 5. 手势规则新建 / 编辑居中悬浮模态窗（独立于列表滚动条，随时点击即在屏幕正中呈现）
            .when_some(
                if self.active_modal.is_none() {
                    self.render_gesture_editor_modal(pal, window, cx)
                } else {
                    None
                },
                |root, gst_modal_el| root.child(gst_modal_el),
            )
            // 5.5 动作流 / 快捷短语可拖动居中悬浮编辑模态窗（独立于列表滚动条，保留底层浏览位置）
            .when_some(
                if self.active_modal.is_none() {
                    self.render_workflow_editor_modal(pal, window, cx)
                        .or_else(|| self.render_text_expander_editor_modal(pal, window, cx))
                } else {
                    None
                },
                |root, modal_el| root.child(modal_el),
            )
            // 6. 全局内嵌模态窗层 (Onboarding / Feedback / WhatsNew / Confirm / WindowPicker / HotkeyExclusion)
            .when_some(self.render_active_modal(pal, window, cx), |root, modal_el| {
                root.child(modal_el)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_layout_grid_parser_resolves_real_cpp_zone_geometry_never_zero() {
        let lay = json!({
            "id": "priority_grid",
            "name": "Priority Grid",
            "type": "grid",
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [25, 50, 25],
            "cellMap": [[0, 1, 2]]
        });
        let zones = resolve_snap_layout_zones(&lay);
        assert_eq!(zones.len(), 3);
        assert!((zones[0].w_pct - 0.25).abs() < 0.01);
        assert!((zones[1].w_pct - 0.50).abs() < 0.01);
        assert!((zones[2].w_pct - 0.25).abs() < 0.01);
    }

    #[test]
    fn window_manager_action_and_nested_layout_contract_match_cpp() {
        assert_eq!(canonical_wm_action("openLayoutEditor"), "open_layout_editor");
        assert_eq!(canonical_wm_action("showZonesPreview"), "show_zones_preview");
        let nested = json!({
            "enabled": true,
            "settings": {
                "snapZones": {
                    "layouts": [
                        { "id": "col3", "name": "三列", "type": "grid", "rows": 1, "columns": 3 }
                    ]
                }
            }
        });
        let arr = extract_snap_layouts_array(&nested).expect("must read /settings/snapZones/layouts");
        assert_eq!(arr.len(), 1);
    }

    #[test]
    fn all_page_tab_icons_resolve_to_embedded_svg() {
        use crate::assets_icons::Tools3000Assets;
        use gpui_kit::AssetSource as _;
        for tab in PAGE_TABS {
            let name = tab_icon_name(tab.icon_id);
            let path = crate::assets_icons::t3k_icon_path(name);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("load ok");
            assert!(loaded.is_some(), "missing svg for tab {} -> {path}", tab.id);
        }
    }

    #[test]
    fn format_recorded_hotkey_builds_canonical_strings_and_blocks_bare_letters() {
        let mut ev = KeyDownEvent {
            keystroke: gpui_kit::Keystroke {
                modifiers: gpui_kit::Modifiers {
                    control: true,
                    alt: true,
                    shift: false,
                    platform: false,
                    function: false,
                },
                key: "x".to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("Ctrl+Alt+X"));

        // 单字母无修饰键应拒绝，防打字劫持
        ev.keystroke.modifiers.control = false;
        ev.keystroke.modifiers.alt = false;
        assert_eq!(format_recorded_hotkey(&ev), None);

        // 单独 F1 允许
        ev.keystroke.key = "f1".to_string();
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("F1"));

        // #249 Ctrl+Space 规范格式化（配合 intercept_keystrokes 的 stop_propagation 阻止 IME 劫持）
        ev.keystroke.modifiers.control = true;
        ev.keystroke.key = "space".to_string();
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("Ctrl+Space"));

        // #475 方案 B：全局模式 (!allow_single_key) 放行纯 Shift + 字母/数字/空格（随后由高危二次确认弹窗拦截确认），
        // 同时继续放行 Shift+F1 与 Ctrl+Shift+A，仅拦截无任何修饰符的裸普通输入键。
        ev.keystroke.modifiers.control = false;
        ev.keystroke.modifiers.alt = false;
        ev.keystroke.modifiers.platform = false;
        ev.keystroke.modifiers.shift = true;
        ev.keystroke.key = "a".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+A"));
        assert_eq!(format_recorded_hotkey_ex(&ev, true).as_deref(), Some("Shift+A"));
        assert_eq!(classify_global_hotkey_safety("Shift+A"), HotkeySafetyTier::DangerousCommon);
        ev.keystroke.key = "1".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+1"));
        ev.keystroke.key = "space".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+Space"));
        ev.keystroke.key = "f1".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+F1"));
        ev.keystroke.modifiers.control = true;
        ev.keystroke.key = "a".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Ctrl+Shift+A"));
    }

    #[test]
    fn classify_global_hotkey_safety_matches_backend_tiers() {
        for blocked in [
            "Win+L",
            "win+l",
            "Ctrl+Alt+Delete",
            "Ctrl+Alt+Del",
            "Alt+Tab",
            "Ctrl+Shift+Esc",
            "Ctrl+Shift+Escape",
            "Alt+F4",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(blocked),
                HotkeySafetyTier::HardBlocked,
                "expected HardBlocked for {blocked}"
            );
        }

        for dangerous in [
            "Ctrl+A", "Ctrl+C", "Ctrl+F", "Ctrl+N", "Ctrl+P", "Ctrl+R", "Ctrl+S",
            "Ctrl+T", "Ctrl+V", "Ctrl+W", "Ctrl+X", "Ctrl+Y", "Ctrl+Z",
            "Ctrl+Tab", "Ctrl+Enter", "Ctrl+Backspace",
            "Shift+A", "Shift+1", "Shift+Space",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(dangerous),
                HotkeySafetyTier::DangerousCommon,
                "expected DangerousCommon for {dangerous}"
            );
        }

        for safe in [
            "",
            "F1",
            "Shift+F1",
            "Alt+Shift+D",
            "Ctrl+Shift+F",
            "Ctrl+Alt+S",
            "Ctrl+Space",
            "Double+Ctrl",
            "Win+V",
            "Ctrl+1",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(safe),
                HotkeySafetyTier::Safe,
                "expected Safe for {safe}"
            );
        }

        assert!(inline_hotkey_allows_system_combos("gst-hotkey"));
        assert!(inline_hotkey_allows_system_combos("hc-hotkey"));
        assert!(inline_hotkey_allows_system_combos("rm-to"));
        assert!(inline_hotkey_allows_system_combos("rm-pt"));
        assert!(!inline_hotkey_allows_system_combos("rm-from"));
        assert!(!inline_hotkey_allows_system_combos("wm-hk:sameAppHotkey"));
        assert!(!inline_hotkey_allows_system_combos("workflow:preset.clean_copy"));
        assert!(!inline_hotkey_allows_system_combos("setting:cap-sc-pin"));
        assert!(inline_hotkey_blocks_hard_reserved("wm-hk:sameAppHotkey"));
        assert!(inline_hotkey_blocks_hard_reserved("workflow:preset.clean_copy"));
        assert!(inline_hotkey_blocks_hard_reserved("setting:rem-shortcut"));
        assert!(!inline_hotkey_blocks_hard_reserved("gst-hotkey"));
    }

    #[test]
    fn async_wake_flag_notifies_immediately_and_exits_cleanly_when_dropped() {
        let (flag, rx) = AsyncWakeFlag::new();
        let raw_dirty = flag.dirty_flag();
        assert!(!raw_dirty.load(Ordering::Acquire));

        flag.store(true, Ordering::Release);
        assert!(raw_dirty.load(Ordering::Acquire));
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_ok());

        // 释放全部 Sender 后接收端自动感知 Disconnected，确保关窗零线程泄漏
        drop(flag);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn parse_stats_history_value_normalizes_and_sorts_object_map() {
        let raw = json!({
            "2026-12-10": {
                "totalKeys": 420,
                "leftClicks": 80,
                "rightClicks": 12,
                "mouseDistance": 9600.0,
                "scrolls": 35,
                "keyMap": { "65": 50, "32": 90 }
            },
            "2026-12-08": {
                "totalKeys": 150,
                "leftClicks": 20,
                "rightClicks": 5,
                "mouseDistance": 3200.0,
                "scrolls": 10,
                "keyMap": { "13": 18 }
            }
        });
        let rows = parse_stats_history_value(&raw);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("date").and_then(Value::as_str), Some("2026-12-08"));
        assert_eq!(rows[0].get("totalKeys").and_then(Value::as_u64), Some(150));
        assert_eq!(rows[1].get("date").and_then(Value::as_str), Some("2026-12-10"));
        assert_eq!(rows[1].get("leftClicks").and_then(Value::as_u64), Some(80));
        assert_eq!(rows[1].pointer("/keyMap/32").and_then(Value::as_u64), Some(90));
    }

    #[test]
    fn process_icon_prefetch_normalizes_dedupes_neg_caches_and_chunks_at_64() {
        assert_eq!(
            normalize_process_icon_lookup_name("  \"C:\\Program Files\\VSCode\\Code.EXE\" "),
            Some("code.exe".to_string())
        );
        assert_eq!(normalize_process_icon_lookup_name(""), None);
        assert_eq!(normalize_process_icon_lookup_name("^(chrome|msedge)\\.exe$"), None);
        assert_eq!(normalize_process_icon_lookup_name("*game*.exe"), None);

        let mut queried = HashSet::new();
        queried.insert("already_queried.exe".to_string());
        let mut inflight = HashSet::new();
        inflight.insert("in_flight.exe".to_string());

        let mut inputs = vec![
            "Code.exe".to_string(),
            "code.exe".to_string(),
            "already_queried.exe".to_string(),
            "in_flight.exe".to_string(),
            "cached.exe".to_string(),
            "*wildcard*".to_string(),
        ];
        for i in 0..70 {
            inputs.push(format!("app_{i}.exe"));
        }

        let batches = plan_process_icon_batches(inputs, &queried, &inflight, |n| n == "cached.exe");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 64);
        assert_eq!(batches[1].len(), 7); // 1 (code.exe) + 70 (app_0..69) = 71 -> 64 + 7
        assert_eq!(batches[0][0], "code.exe");
    }

    #[test]
    fn r34_policy_pointer_normalization_and_ancestor_locks_work() {
        use self::primitives::{normalize_policy_pointer, value_locks_policy_pointer};

        assert_eq!(normalize_policy_pointer("ocr.enabled"), "/ocr/enabled");
        assert_eq!(
            normalize_policy_pointer(" /features/screenshot/enabled/ "),
            "/features/screenshot/enabled"
        );
        let locks = json!({
            "lockedPointers": ["/ocr", "/features/recording/enabled"],
            "pointers": { "/network/airgapMode": true, "/general/theme": false }
        });
        assert!(value_locks_policy_pointer(&locks, "/ocr"));
        assert!(value_locks_policy_pointer(&locks, "/ocr/enabled"));
        assert!(value_locks_policy_pointer(&locks, "/features/recording/enabled"));
        assert!(!value_locks_policy_pointer(&locks, "/features/screenshot/enabled"));
        assert!(value_locks_policy_pointer(&locks, "/network/airgapMode"));
        assert!(!value_locks_policy_pointer(&locks, "/general/theme"));
        assert!(!value_locks_policy_pointer(&locks, "/ocr_other"));
    }
}
