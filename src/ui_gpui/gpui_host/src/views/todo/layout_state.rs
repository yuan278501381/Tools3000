// ─────────────────────────────────────────────────────────────────────────────
// todo/layout_state.rs — 待办三栏宽度持久化、动态防挤爆约束与可拖拽微晶分割条 (SSOT)
//
// 职责：
//   1. 单一事实源维护左栏（列表导航）与右栏（任务详情）的默认/最小/最大宽度及中栏硬保底宽度；
//   2. 持久化至独立 JSON 文件 (`todo_layout.json`)，与核心任务 WAL 日志完全解耦；
//   3. 窗口缩窄时按弹性公式实时收敛有效渲染宽度（绝不覆盖用户记忆的期望宽度），窗口拉宽自动无损复原；
//   4. 统一提供 6px 无缝热区 + 2px 悬停/拖拽态主题色微晶导轨 + 双击还原默认宽度的原生分割条。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::{Path, PathBuf};

use chrono::Weekday;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    div, px, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
use serde::{Deserialize, Serialize};
use tools3000_todo_engine::{ImportSummary, TodoSortBy, TodoStore};

use crate::i18n::{self, is_rtl};
use crate::theme_bridge::GpuiPalette;

use super::{ActivePopover, TodoAppView};

pub const CANVAS_CORNER_RADIUS: f32 = 8.0;
pub const NARROW_DRAWER_BREAKPOINT_DIP: f32 = 720.0;
pub const SIDEBAR_DRAWER_WIDTH_DIP: f32 = 280.0;
pub const MIN_SIDEBAR_DRAWER_WIDTH_DIP: f32 = 240.0;

pub const CURRENT_LAYOUT_VERSION: u32 = 2;
const LEGACY_NARROW_UPGRADE_FLOOR_DIP: f32 = 150.0;

pub const DEFAULT_SIDEBAR_WIDTH_DIP: f32 = 280.0;
pub const MIN_SIDEBAR_WIDTH_DIP: f32 = 252.0;
pub const MAX_SIDEBAR_WIDTH_DIP: f32 = 380.0;

pub const DEFAULT_DETAIL_PANE_WIDTH_DIP: f32 = 336.0;
pub const MIN_DETAIL_PANE_WIDTH_DIP: f32 = 280.0;
pub const MAX_DETAIL_PANE_WIDTH_DIP: f32 = 540.0;

pub const MIN_MAIN_CANVAS_WIDTH_DIP: f32 = 360.0;
pub const SPLITTER_HIT_WIDTH_DIP: f32 = 6.0;

/// 响应式导航抽屉判定（置顶微窗或窗口被拖窄至断点以下时自动收纳为左上角汉堡抽屉）
pub fn should_use_drawer_nav(compact_topmost: bool, viewport_width_dip: f32) -> bool {
    compact_topmost
        || (viewport_width_dip > 1.0 && viewport_width_dip < NARROW_DRAWER_BREAKPOINT_DIP)
}

/// 计算窄窗/置顶微窗覆盖式导航抽屉的安全渲染宽度（兼顾呼吸感与外侧点击收起留白）
pub fn compute_sidebar_drawer_width(viewport_width_dip: f32) -> f32 {
    if viewport_width_dip > 1.0 {
        (viewport_width_dip - 44.0).clamp(MIN_SIDEBAR_DRAWER_WIDTH_DIP, SIDEBAR_DRAWER_WIDTH_DIP)
    } else {
        SIDEBAR_DRAWER_WIDTH_DIP
    }
}

/// 纯函数：将持久化侧栏宽度做版本平滑升级与安全范围夹紧
/// - 历史 v0/v1 文件中处于旧默认/过窄区间 `[150, MIN_SIDEBAR_WIDTH_DIP)` 的值平滑跃迁至新黄金默认宽度 `280px`；
/// - 历史用户已手动拉宽至 `>= MIN_SIDEBAR_WIDTH_DIP` 的自定义宽度完整保留（仅夹紧到新上限 `380px`）；
/// - 损坏、非有限或极端越界值按 `[MIN_SIDEBAR_WIDTH_DIP, MAX_SIDEBAR_WIDTH_DIP]` 严格兜底。
pub fn upgrade_legacy_sidebar_width(layout_version: u32, raw_sidebar_width: f32) -> f32 {
    if !raw_sidebar_width.is_finite() {
        return DEFAULT_SIDEBAR_WIDTH_DIP;
    }
    if layout_version < CURRENT_LAYOUT_VERSION
        && (LEGACY_NARROW_UPGRADE_FLOOR_DIP..MIN_SIDEBAR_WIDTH_DIP).contains(&raw_sidebar_width)
    {
        return DEFAULT_SIDEBAR_WIDTH_DIP;
    }
    raw_sidebar_width.clamp(MIN_SIDEBAR_WIDTH_DIP, MAX_SIDEBAR_WIDTH_DIP)
}

/// 纯函数：估算指定侧栏宽度下顶部搜索框内可供占位文字展示的文本净宽（DIP）
#[cfg(test)]
pub fn estimate_sidebar_search_text_width_dip(sidebar_width_dip: f32) -> f32 {
    let outer_pad = TODO_SIDEBAR_SEARCH_OUTER_PAD_X_DIP * 2.0;
    let inner_pad_and_border = TODO_SIDEBAR_SEARCH_INNER_PAD_X_DIP * 2.0 + 2.0;
    let icon_and_gap = 14.0 + TODO_SIDEBAR_SEARCH_ICON_GAP_DIP;
    (sidebar_width_dip - outer_pad - inner_pad_and_border - icon_and_gap).max(0.0)
}

/// 多语言星期简写（周一..周日）
pub fn localized_weekday_short(w: Weekday) -> SharedString {
    match w {
        Weekday::Mon => i18n::tr_zh("周一"),
        Weekday::Tue => i18n::tr_zh("周二"),
        Weekday::Wed => i18n::tr_zh("周三"),
        Weekday::Thu => i18n::tr_zh("周四"),
        Weekday::Fri => i18n::tr_zh("周五"),
        Weekday::Sat => i18n::tr_zh("周六"),
        Weekday::Sun => i18n::tr_zh("周日"),
    }
}

/// 多语言单字/极简星期表头（1=一 .. 7=日）
pub fn localized_weekday_single(day_num: u8) -> SharedString {
    match day_num {
        1 => i18n::tr_zh("一"),
        2 => i18n::tr_zh("二"),
        3 => i18n::tr_zh("三"),
        4 => i18n::tr_zh("四"),
        5 => i18n::tr_zh("五"),
        6 => i18n::tr_zh("六"),
        _ => i18n::tr_zh("日"),
    }
}

/// 多语言排序依据标签
pub fn localized_sort_label(sort: TodoSortBy) -> SharedString {
    match sort {
        TodoSortBy::Default => i18n::tr_zh("默认顺序"),
        TodoSortBy::Importance => i18n::tr_zh("重要性"),
        TodoSortBy::DueDate => i18n::tr_zh("截止日期"),
        TodoSortBy::MyDay => i18n::tr_zh("已添加到「我的一天」"),
        TodoSortBy::Alphabetical => i18n::tr_zh("按字母顺序"),
        TodoSortBy::CreatedAt => i18n::tr_zh("创建日期"),
    }
}

pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_import_notice(prefix: &str, summary: &ImportSummary) -> String {
    let lists_cnt = summary.lists_imported.to_string();
    let tasks_cnt = summary.tasks_imported.to_string();
    let mut parts = vec![
        i18n::tr_zh_fmt_str("新增清单 {{count}}", &[("count", &lists_cnt)]),
        i18n::tr_zh_fmt_str("新增任务 {{count}}", &[("count", &tasks_cnt)]),
    ];
    if summary.tasks_updated > 0 {
        let cnt = summary.tasks_updated.to_string();
        parts.push(i18n::tr_zh_fmt_str("同步更新 {{count}}", &[("count", &cnt)]));
    }
    if summary.steps_imported > 0 {
        let cnt = summary.steps_imported.to_string();
        parts.push(i18n::tr_zh_fmt_str("子步骤 {{count}}", &[("count", &cnt)]));
    }
    if summary.attachments_imported > 0 {
        let cnt = summary.attachments_imported.to_string();
        parts.push(i18n::tr_zh_fmt_str("附件 {{count}}", &[("count", &cnt)]));
    }
    if summary.skipped_duplicates > 0 && summary.tasks_updated == 0 {
        let cnt = summary.skipped_duplicates.to_string();
        parts.push(i18n::tr_zh_fmt_str("跳过重复 {{count}}", &[("count", &cnt)]));
    }
    let summary_joined = parts.join(" · ");
    i18n::tr_zh_fmt_str(
        "{{prefix}}：{{summary}}",
        &[("prefix", prefix), ("summary", &summary_joined)],
    )
}

/// 计算主任务画布四角独立圆角半径 (tl, tr, bl, br) — 彻底消除「上圆下尖」割裂感
pub fn resolve_canvas_corner_radii(
    use_drawer_nav: bool,
    show_detail_docked: bool,
) -> (f32, f32, f32, f32) {
    if use_drawer_nav {
        (0.0, 0.0, 0.0, 0.0)
    } else if show_detail_docked {
        (
            CANVAS_CORNER_RADIUS,
            CANVAS_CORNER_RADIUS,
            CANVAS_CORNER_RADIUS,
            CANVAS_CORNER_RADIUS,
        )
    } else {
        (CANVAS_CORNER_RADIUS, 0.0, CANVAS_CORNER_RADIUS, 0.0)
    }
}

/// 按当前 LTR/RTL 方向对称镜像主任务画布四角圆角
pub fn resolve_canvas_corner_radii_for_dir(
    use_drawer_nav: bool,
    show_detail_docked: bool,
    rtl: bool,
) -> (f32, f32, f32, f32) {
    let (tl, tr, bl, br) = resolve_canvas_corner_radii(use_drawer_nav, show_detail_docked);
    if rtl {
        (tr, tl, br, bl)
    } else {
        (tl, tr, bl, br)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoResizePane {
    Sidebar,
    Detail,
}

#[derive(Clone, Copy, Debug)]
pub struct TodoPaneResizeDrag {
    pub pane: TodoResizePane,
    pub start_x: f32,
    pub start_width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TodoLayoutWidths {
    #[serde(default)]
    pub layout_version: u32,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default = "default_detail_width")]
    pub detail_width: f32,
}

fn default_sidebar_width() -> f32 {
    DEFAULT_SIDEBAR_WIDTH_DIP
}

fn default_detail_width() -> f32 {
    DEFAULT_DETAIL_PANE_WIDTH_DIP
}

impl Default for TodoLayoutWidths {
    fn default() -> Self {
        Self {
            layout_version: CURRENT_LAYOUT_VERSION,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH_DIP,
            detail_width: DEFAULT_DETAIL_PANE_WIDTH_DIP,
        }
    }
}

impl TodoLayoutWidths {
    pub fn default_config_path() -> PathBuf {
        TodoStore::default_data_dir().join("todo_layout.json")
    }

    pub fn load_from_default_path() -> Self {
        let path = Self::default_config_path();
        let (loaded, migrated) = Self::load_and_detect_migration(&path);
        if migrated {
            loaded.save_to_path(&path);
        }
        loaded
    }

    #[cfg(test)]
    pub fn load_from_path(path: &Path) -> Self {
        Self::load_and_detect_migration(path).0
    }

    fn load_and_detect_migration(path: &Path) -> (Self, bool) {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return (Self::default(), false);
        };
        let Ok(mut parsed) = serde_json::from_str::<Self>(&raw) else {
            return (Self::default(), false);
        };
        let prev_ver = parsed.layout_version;
        let prev_sw = parsed.sidebar_width;
        parsed.migrate_and_sanitize();
        let migrated = prev_ver < CURRENT_LAYOUT_VERSION || (parsed.sidebar_width - prev_sw).abs() > 0.5;
        (parsed, migrated)
    }

    pub fn save_to_default_path(&self) {
        self.save_to_path(&Self::default_config_path());
    }

    pub fn save_to_path(&self, path: &Path) {
        let mut clean = *self;
        clean.layout_version = CURRENT_LAYOUT_VERSION;
        clean.sanitize();
        let Ok(serialized) = serde_json::to_string_pretty(&clean) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, serialized).is_ok()
            && std::fs::rename(&tmp, path).is_err() {
                let _ = std::fs::copy(&tmp, path);
                let _ = std::fs::remove_file(&tmp);
            }
    }

    pub fn migrate_and_sanitize(&mut self) {
        self.sidebar_width = upgrade_legacy_sidebar_width(self.layout_version, self.sidebar_width);
        self.layout_version = CURRENT_LAYOUT_VERSION;
        self.sanitize();
    }

    pub fn sanitize(&mut self) {
        if !self.sidebar_width.is_finite() {
            self.sidebar_width = DEFAULT_SIDEBAR_WIDTH_DIP;
        }
        if !self.detail_width.is_finite() {
            self.detail_width = DEFAULT_DETAIL_PANE_WIDTH_DIP;
        }
        self.sidebar_width = self
            .sidebar_width
            .clamp(MIN_SIDEBAR_WIDTH_DIP, MAX_SIDEBAR_WIDTH_DIP);
        self.detail_width = self
            .detail_width
            .clamp(MIN_DETAIL_PANE_WIDTH_DIP, MAX_DETAIL_PANE_WIDTH_DIP);
    }

    /// 计算当前窗口宽度下左栏与右栏的安全有效渲染宽度（绝不修改持久化的用户期望值）
    pub fn resolve_effective_widths(
        &self,
        window_width: f32,
        show_sidebar: bool,
        show_detail: bool,
    ) -> (f32, f32) {
        let mut sw = if show_sidebar {
            self.sidebar_width
                .clamp(MIN_SIDEBAR_WIDTH_DIP, MAX_SIDEBAR_WIDTH_DIP)
        } else {
            0.0
        };
        let mut dw = if show_detail {
            self.detail_width
                .clamp(MIN_DETAIL_PANE_WIDTH_DIP, MAX_DETAIL_PANE_WIDTH_DIP)
        } else {
            0.0
        };

        let splitter_budget =
            (if show_sidebar { SPLITTER_HIT_WIDTH_DIP } else { 0.0 })
                + (if show_detail { SPLITTER_HIT_WIDTH_DIP } else { 0.0 });
        let available_for_sides =
            (window_width - MIN_MAIN_CANVAS_WIDTH_DIP - splitter_budget).max(0.0);

        if show_sidebar && show_detail {
            let total = sw + dw;
            if total > available_for_sides {
                let excess = total - available_for_sides;
                // 先优先从右栏回收，再从左栏回收，均不低于最小可用下限（极端窄窗下再软压）
                let detail_slack = (dw - MIN_DETAIL_PANE_WIDTH_DIP).max(0.0);
                let trim_d = excess.min(detail_slack);
                dw -= trim_d;
                let rem1 = excess - trim_d;

                let sidebar_slack = (sw - MIN_SIDEBAR_WIDTH_DIP).max(0.0);
                let trim_s = rem1.min(sidebar_slack);
                sw -= trim_s;
                let rem2 = rem1 - trim_s;

                if rem2 > 0.0 {
                    let soft_d = (rem2 * 0.6).min((dw - 220.0).max(0.0));
                    dw -= soft_d;
                    let soft_s = (rem2 - soft_d).min((sw - 184.0).max(0.0));
                    sw -= soft_s;
                }
            }
        } else if show_sidebar {
            sw = sw.min(available_for_sides.max(MIN_SIDEBAR_WIDTH_DIP));
        } else if show_detail {
            dw = dw.min(available_for_sides.max(MIN_DETAIL_PANE_WIDTH_DIP));
        }

        (sw.round(), dw.round())
    }

    /// 根据水平拖拽偏移计算目标侧栏宽度（原生适配 LTR / RTL，并强制保底中栏最小宽度）
    pub fn compute_dragged_width(
        pane: TodoResizePane,
        start_width: f32,
        delta_x: f32,
        rtl: bool,
        window_width: f32,
        other_pane_visible: bool,
        other_pane_width: f32,
    ) -> f32 {
        let signed_delta = match (pane, rtl) {
            (TodoResizePane::Sidebar, false) => delta_x,
            (TodoResizePane::Sidebar, true) => -delta_x,
            (TodoResizePane::Detail, false) => -delta_x,
            (TodoResizePane::Detail, true) => delta_x,
        };
        let (min_w, max_w) = match pane {
            TodoResizePane::Sidebar => (MIN_SIDEBAR_WIDTH_DIP, MAX_SIDEBAR_WIDTH_DIP),
            TodoResizePane::Detail => (MIN_DETAIL_PANE_WIDTH_DIP, MAX_DETAIL_PANE_WIDTH_DIP),
        };
        let splitter_budget =
            SPLITTER_HIT_WIDTH_DIP + if other_pane_visible { SPLITTER_HIT_WIDTH_DIP } else { 0.0 };
        let other_used = if other_pane_visible {
            other_pane_width
        } else {
            0.0
        };
        let dynamic_max = (window_width - MIN_MAIN_CANVAS_WIDTH_DIP - splitter_budget - other_used)
            .clamp(min_w, max_w);
        (start_width + signed_delta).clamp(min_w, dynamic_max).round()
    }
}

/// 渲染 6px 隐形热区 + 2px 悬停/拖拽主题色微晶导轨（挂在调用方事件绑定之上）
pub fn build_splitter_track(
    id: &'static str,
    active: bool,
    pal: GpuiPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let guide_color = if active {
        pal.accent
    } else {
        gpui_kit::transparent_black()
    };
    let hover_color = pal.accent_soft;

    div()
        .id(SharedString::from(id))
        .w(px(SPLITTER_HIT_WIDTH_DIP))
        .h_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .cursor_col_resize()
        .hover(move |s| s.bg(hover_color))
        .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("拖动调整宽度 · 双击还原默认")).build(w, cx))
        .child(
            div()
                .w(px(if active { 2.0 } else { 1.0 }))
                .h_full()
                .rounded(px(99.0))
                .bg(if active {
                    guide_color
                } else {
                    pal.border_hairline
                }),
        )
}

impl TodoAppView {
    pub(super) fn begin_pane_resize(
        &mut self,
        pane: TodoResizePane,
        start_x: f32,
        start_width: f32,
        cx: &mut Context<Self>,
    ) {
        self.active_popover = ActivePopover::None;
        self.pane_resize_drag = Some(TodoPaneResizeDrag {
            pane,
            start_x,
            start_width,
        });
        cx.notify();
    }

    pub(super) fn reset_pane_width_to_default(
        &mut self,
        pane: TodoResizePane,
        cx: &mut Context<Self>,
    ) {
        self.pane_resize_drag = None;
        match pane {
            TodoResizePane::Sidebar => {
                self.layout_widths.sidebar_width = DEFAULT_SIDEBAR_WIDTH_DIP
            }
            TodoResizePane::Detail => {
                self.layout_widths.detail_width = DEFAULT_DETAIL_PANE_WIDTH_DIP
            }
        }
        self.layout_widths.save_to_default_path();
        self.status_notice = Some(i18n::tr_zh_str("已还原默认分栏宽度"));
        cx.notify();
    }

    pub(super) fn handle_pane_resize_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.pane_resize_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_pane_resize(cx);
            return;
        }
        let cur_x: f32 = ev.position.x.into();
        let show_detail = self.selected_task_id.is_some();
        let (other_vis, other_w) = match drag.pane {
            TodoResizePane::Sidebar => (show_detail, self.layout_widths.detail_width),
            TodoResizePane::Detail => (true, self.layout_widths.sidebar_width),
        };
        let next_w = TodoLayoutWidths::compute_dragged_width(
            drag.pane,
            drag.start_width,
            cur_x - drag.start_x,
            is_rtl(),
            self.last_viewport_width.max(800.0),
            other_vis,
            other_w,
        );
        let target = match drag.pane {
            TodoResizePane::Sidebar => &mut self.layout_widths.sidebar_width,
            TodoResizePane::Detail => &mut self.layout_widths.detail_width,
        };
        if (*target - next_w).abs() >= 0.5 {
            *target = next_w;
            cx.notify();
        }
    }

    pub(super) fn finish_pane_resize(&mut self, cx: &mut Context<Self>) {
        if self.pane_resize_drag.take().is_some() {
            self.layout_widths.save_to_default_path();
            cx.notify();
        }
    }

    pub(super) fn render_pane_splitter(
        &self,
        id: &'static str,
        pane: TodoResizePane,
        current_width: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = matches!(self.pane_resize_drag, Some(d) if d.pane == pane);
        build_splitter_track(id, active, pal).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count >= 2 {
                    this.reset_pane_width_to_default(pane, cx);
                } else {
                    this.begin_pane_resize(pane, ev.position.x.into(), current_width, cx);
                }
            }),
        )
    }

    pub(super) fn render_pane_resize_scrim(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("todo-pane-resize-scrim")
            .absolute()
            .inset_0()
            .cursor_col_resize()
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_pane_resize_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.finish_pane_resize(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.finish_pane_resize(cx);
                }),
            )
    }
}

/// To Do 侧栏、任务卡片与底部悬浮微晶任务录入器的呼吸感几何令牌（单一事实源）
pub const TODO_SIDEBAR_PAD_X_DIP: f32 = 13.0;
pub const TODO_SIDEBAR_SCROLL_END_PAD_DIP: f32 = 18.0;
pub const TODO_SIDEBAR_SEARCH_OUTER_PAD_X_DIP: f32 = 12.0;
pub const TODO_SIDEBAR_SEARCH_INNER_PAD_X_DIP: f32 = 10.0;
pub const TODO_SIDEBAR_SEARCH_ICON_GAP_DIP: f32 = 8.0;
pub const TODO_SIDEBAR_SEARCH_H_DIP: f32 = 36.0;
pub const TODO_SIDEBAR_SMART_ROW_H_DIP: f32 = 38.0;
pub const TODO_SIDEBAR_LIST_ROW_H_DIP: f32 = 36.0;
pub const TODO_SIDEBAR_FOOTER_CTRL_H_DIP: f32 = 36.0;
pub const TODO_SIDEBAR_ROW_PAD_X_DIP: f32 = 12.0;
pub const TODO_SIDEBAR_ROW_INDENT_START_PAD_DIP: f32 = 14.0;
pub const TODO_SIDEBAR_ICON_TEXT_GAP_DIP: f32 = 11.0;
pub const TODO_SIDEBAR_TEXT_PILL_GAP_DIP: f32 = 10.0;
pub const TODO_SIDEBAR_COUNT_PILL_MIN_W_DIP: f32 = 24.0;
pub const TODO_SIDEBAR_ROW_GAP_DIP: f32 = 4.0;
pub const TODO_TASK_CARD_MIN_H_DIP: f32 = 48.0;
pub const TODO_TASK_CARD_RADIUS_DIP: f32 = 8.0;
pub const TODO_COMPOSER_MIN_H_DIP: f32 = 50.0;
pub const TODO_COMPOSER_RADIUS_DIP: f32 = 10.0;
pub const TODO_COMPOSER_PLUS_BADGE_DIP: f32 = 26.0;

/// 底部任务录入器的稳定视觉快照（#474 抗抖动单一事实源）：
/// 在 IME 组字态下完全冻结，杜绝每敲一个拼音字母就改变多行态或上方 NLP 预览高度导致候选框跳闪。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComposerUiSnapshot {
    pub has_text: bool,
    pub is_multiline: bool,
    pub nlp_text: String,
}

/// 纯函数：根据输入内容、折行数与 IME 组字态裁决底部录入器下一帧视觉快照。
/// - `is_composing == true`：原样冻结 `prev`，0 坐标跳变、0 预览条显隐闪烁；
/// - `is_composing == false`：同步真实已提交文本的 `has_text` / `is_multiline` / `nlp_text`。
pub fn resolve_composer_ui_snapshot(
    prev: &ComposerUiSnapshot,
    live_text: &str,
    wrap_row_count: usize,
    is_composing: bool,
) -> ComposerUiSnapshot {
    if is_composing {
        return prev.clone();
    }
    let trimmed = live_text.trim();
    ComposerUiSnapshot {
        has_text: !trimmed.is_empty(),
        is_multiline: is_composer_multiline(live_text, wrap_row_count),
        nlp_text: trimmed.to_string(),
    }
}

/// 判断底部任务录入器是否处于多行态（含显式换行或软折行超过 1 行），
/// 单行态采用 `items_center` 三段严格同轴居中，多行态平滑切换 `items_end` 贴底锚定
pub fn is_composer_multiline(text: &str, wrap_row_count: usize) -> bool {
    text.contains('\n') || text.contains('\r') || wrap_row_count > 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_nav_and_canvas_corner_radii_stay_symmetrical() {
        assert!(!should_use_drawer_nav(false, 1120.0));
        assert!(should_use_drawer_nav(false, 620.0));
        assert!(should_use_drawer_nav(true, 1120.0));
        assert!(should_use_drawer_nav(true, 368.0));
        assert_eq!(resolve_canvas_corner_radii(false, false), (8.0, 0.0, 8.0, 0.0));
        assert_eq!(
            resolve_canvas_corner_radii_for_dir(false, false, true),
            (0.0, 8.0, 0.0, 8.0)
        );
        assert_eq!(resolve_canvas_corner_radii(false, true), (8.0, 8.0, 8.0, 8.0));
        assert_eq!(resolve_canvas_corner_radii(true, false), (0.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn layout_widths_roundtrip_migrate_legacy_and_clamp_corrupted_values() {
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_layout_test_{}",
            std::process::id()
        ));
        let path = dir.join("todo_layout.json");
        let _ = std::fs::remove_dir_all(&dir);

        let custom = TodoLayoutWidths {
            layout_version: CURRENT_LAYOUT_VERSION,
            sidebar_width: 312.0,
            detail_width: 418.0,
        };
        custom.save_to_path(&path);
        let loaded = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(loaded, custom);

        // 旧版 v0/v1 持久化了过窄的默认宽度 236 或 200 -> 平滑跃升至新黄金默认宽度 280px
        std::fs::write(&path, r#"{"sidebar_width": 236, "detail_width": 336}"#).unwrap();
        let migrated_default = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(migrated_default.layout_version, CURRENT_LAYOUT_VERSION);
        assert_eq!(migrated_default.sidebar_width, DEFAULT_SIDEBAR_WIDTH_DIP);
        assert_eq!(migrated_default.detail_width, 336.0);

        std::fs::write(&path, r#"{"sidebar_width": 196, "detail_width": 360}"#).unwrap();
        let migrated_narrow = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(migrated_narrow.sidebar_width, DEFAULT_SIDEBAR_WIDTH_DIP);
        assert_eq!(migrated_narrow.detail_width, 360.0);

        // 旧版用户若曾主动拉宽到 318px -> 完整保留用户偏好
        std::fs::write(&path, r#"{"sidebar_width": 318, "detail_width": 360}"#).unwrap();
        let preserved_wide = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(preserved_wide.sidebar_width, 318.0);
        assert_eq!(preserved_wide.layout_version, CURRENT_LAYOUT_VERSION);

        // 新版 v2 主动调到最小宽度 252px -> 尊重用户设置不再重置
        std::fs::write(
            &path,
            format!(
                r#"{{"layout_version": {}, "sidebar_width": {}, "detail_width": 336}}"#,
                CURRENT_LAYOUT_VERSION, MIN_SIDEBAR_WIDTH_DIP
            ),
        )
        .unwrap();
        let preserved_v2_min = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(preserved_v2_min.sidebar_width, MIN_SIDEBAR_WIDTH_DIP);

        // 越界 / 损坏值容错夹紧
        std::fs::write(&path, r#"{"sidebar_width": 9999, "detail_width": 12}"#).unwrap();
        let clamped = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(clamped.sidebar_width, MAX_SIDEBAR_WIDTH_DIP);
        assert_eq!(clamped.detail_width, MIN_DETAIL_PANE_WIDTH_DIP);

        std::fs::write(
            &path,
            format!(
                r#"{{"layout_version": {}, "sidebar_width": 80, "detail_width": 12}}"#,
                CURRENT_LAYOUT_VERSION
            ),
        )
        .unwrap();
        let clamped_low = TodoLayoutWidths::load_from_path(&path);
        assert_eq!(clamped_low.sidebar_width, MIN_SIDEBAR_WIDTH_DIP);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effective_widths_protect_main_canvas_without_mutating_saved_preferences() {
        let prefs = TodoLayoutWidths {
            layout_version: CURRENT_LAYOUT_VERSION,
            sidebar_width: 360.0,
            detail_width: 460.0,
        };
        // 宽屏 1400px：完全按用户偏好渲染
        assert_eq!(prefs.resolve_effective_widths(1400.0, true, true), (360.0, 460.0));

        // 标准默认窗 1120px + 默认三栏宽度：主内容区仍有 >= 490px 充裕呼吸空间
        let def = TodoLayoutWidths::default();
        let (d_sw, d_dw) = def.resolve_effective_widths(1120.0, true, true);
        assert_eq!((d_sw, d_dw), (DEFAULT_SIDEBAR_WIDTH_DIP, DEFAULT_DETAIL_PANE_WIDTH_DIP));
        let main_w = 1120.0 - d_sw - d_dw - 2.0 * SPLITTER_HIT_WIDTH_DIP;
        assert!(main_w >= 480.0, "1120px 默认三栏主画布应保持充裕空间，实测 {main_w}");

        // 窄屏 920px：留出 >= 360px 主画布 + 12px 分割条，总侧栏预算 548px
        let (sw, dw) = prefs.resolve_effective_widths(920.0, true, true);
        assert!(sw + dw + MIN_MAIN_CANVAS_WIDTH_DIP + 2.0 * SPLITTER_HIT_WIDTH_DIP <= 920.5);
        assert!(sw >= MIN_SIDEBAR_WIDTH_DIP);
        assert!(dw >= MIN_DETAIL_PANE_WIDTH_DIP);

        // 极端窄屏 780px 三栏全开：启动软压仍绝不挤爆中栏
        let (esw, edw) = prefs.resolve_effective_widths(780.0, true, true);
        assert!(esw >= 184.0);
        assert!(edw >= 220.0);
        assert!(780.0 - esw - edw - 2.0 * SPLITTER_HIT_WIDTH_DIP >= 355.0);

        // 窄窗抽屉宽度自适应
        assert_eq!(compute_sidebar_drawer_width(1120.0), SIDEBAR_DRAWER_WIDTH_DIP);
        assert_eq!(compute_sidebar_drawer_width(368.0), SIDEBAR_DRAWER_WIDTH_DIP);
        assert_eq!(compute_sidebar_drawer_width(300.0), 256.0);
        assert_eq!(compute_sidebar_drawer_width(260.0), MIN_SIDEBAR_DRAWER_WIDTH_DIP);
    }

    #[test]
    fn drag_delta_respects_ltr_rtl_and_dynamic_ceiling() {
        // LTR 左栏右拖变宽，RTL 左栏左拖变宽
        assert_eq!(
            TodoLayoutWidths::compute_dragged_width(
                TodoResizePane::Sidebar,
                280.0,
                40.0,
                false,
                1280.0,
                true,
                336.0
            ),
            320.0
        );
        assert_eq!(
            TodoLayoutWidths::compute_dragged_width(
                TodoResizePane::Sidebar,
                280.0,
                -40.0,
                true,
                1280.0,
                true,
                336.0
            ),
            320.0
        );
        // 左栏不可被拖窄于新的舒适下限 MIN_SIDEBAR_WIDTH_DIP
        assert_eq!(
            TodoLayoutWidths::compute_dragged_width(
                TodoResizePane::Sidebar,
                280.0,
                -100.0,
                false,
                1280.0,
                true,
                336.0
            ),
            MIN_SIDEBAR_WIDTH_DIP
        );
        // LTR 右栏左拖变宽，RTL 右栏右拖变宽
        assert_eq!(
            TodoLayoutWidths::compute_dragged_width(
                TodoResizePane::Detail,
                336.0,
                -50.0,
                false,
                1280.0,
                true,
                280.0
            ),
            386.0
        );
        assert_eq!(
            TodoLayoutWidths::compute_dragged_width(
                TodoResizePane::Detail,
                336.0,
                50.0,
                true,
                1280.0,
                true,
                280.0
            ),
            386.0
        );
        // 动态上限保底中栏 >= 360px
        let capped = TodoLayoutWidths::compute_dragged_width(
            TodoResizePane::Detail,
            336.0,
            -500.0,
            false,
            1000.0,
            true,
            280.0,
        );
        assert!(capped <= 1000.0 - MIN_MAIN_CANVAS_WIDTH_DIP - 280.0 - 2.0 * SPLITTER_HIT_WIDTH_DIP + 0.5);
    }

    #[test]
    fn todo_composer_and_sidebar_breathing_tokens_meet_craft_floors() {
        assert!((268.0..=280.0).contains(&DEFAULT_SIDEBAR_WIDTH_DIP));
        assert!((248.0..=256.0).contains(&MIN_SIDEBAR_WIDTH_DIP));
        assert!((360.0..=380.0).contains(&MAX_SIDEBAR_WIDTH_DIP));
        // 默认宽度下搜索框文本净宽必须足以完整呈现中文占位符「搜索任务、跟进人、备注或 #标签...」而不截断
        let search_text_w = estimate_sidebar_search_text_width_dip(DEFAULT_SIDEBAR_WIDTH_DIP);
        assert!(
            search_text_w >= 208.0,
            "默认侧栏搜索框文本净宽应 >= 208px 避免截断占位符，实测 {search_text_w}"
        );
        const {
            assert!(TODO_SIDEBAR_PAD_X_DIP >= 12.0);
            assert!(TODO_SIDEBAR_ROW_PAD_X_DIP >= 12.0);
            assert!(TODO_SIDEBAR_ICON_TEXT_GAP_DIP >= 10.0);
            assert!(TODO_SIDEBAR_TEXT_PILL_GAP_DIP >= 10.0);
            assert!(TODO_SIDEBAR_SEARCH_H_DIP >= 36.0);
            assert!(TODO_SIDEBAR_SMART_ROW_H_DIP >= 38.0);
            assert!(TODO_SIDEBAR_LIST_ROW_H_DIP >= 36.0);
            assert!(TODO_SIDEBAR_FOOTER_CTRL_H_DIP >= 36.0);
            assert!(TODO_TASK_CARD_MIN_H_DIP >= 48.0);
            assert!(TODO_TASK_CARD_RADIUS_DIP >= 8.0);
            assert!(TODO_COMPOSER_MIN_H_DIP >= 50.0);
            assert!(TODO_COMPOSER_RADIUS_DIP >= 10.0);
            assert!(TODO_COMPOSER_PLUS_BADGE_DIP >= 26.0);
        }

        // 单行空态 / 单行输入均居中对齐，换行或软折行立即平滑切换多行态
        assert!(!is_composer_multiline("", 0));
        assert!(!is_composer_multiline("买牛奶", 1));
        assert!(is_composer_multiline("第一行\n第二行", 1));
        assert!(is_composer_multiline("第一行\r\n第二行", 1));
        assert!(is_composer_multiline("单行超长文本触发自动软折行", 2));
    }

    #[test]
    fn issue_432_scroll_flex_shrink_guards_and_unified_form_primitives_stay_enforced() {
        let todo_mod_src = include_str!("mod.rs").replace("\r\n", "\n");
        let detail_src = include_str!("detail_pane.rs").replace("\r\n", "\n");
        let popovers_src = include_str!("popovers.rs").replace("\r\n", "\n");
        let ledger_src = include_str!("ledger_view.rs").replace("\r\n", "\n");
        let quick_add_src = include_str!("quick_add.rs").replace("\r\n", "\n");
        let ai_panel_src = include_str!("ai_panel.rs").replace("\r\n", "\n");
        let reminder_src = include_str!("reminder_popup.rs").replace("\r\n", "\n");
        let todo_settings_src = include_str!("../settings_media/todo_settings.rs").replace("\r\n", "\n");
        let settings_view_src = include_str!("../settings_view/mod.rs").replace("\r\n", "\n");

        // 1. 48+ 列表绝不挤压顶部 8 个智能视图 + 详情抽屉防收缩保护
        assert!(todo_mod_src.contains(".id(\"todo-sidebar-scroll-body\")"));
        assert!(todo_mod_src.contains(".id(\"sidebar-ungrouped-dropzone\")"));
        assert!(todo_mod_src.contains(".h(spx(TODO_SIDEBAR_SMART_ROW_H_DIP))\n                            .flex_shrink_0()"));
        assert!(todo_mod_src.contains(".h(spx(TODO_SIDEBAR_LIST_ROW_H_DIP))\n            .flex_shrink_0()"));
        assert!(todo_mod_src.contains("let single_line_row = !show_meta && !task.title.contains('\\n');"));
        assert!(detail_src.contains(".id(\"todo-detail-scroll-body\")"));
        assert!(settings_view_src.contains(".id(SharedString::from(format!(\"rail-{}\", page.id))).relative().size(px(32.0)).flex_shrink_0()"));
        assert!(settings_view_src.contains(".id(SharedString::from(format!(\"nav-{}\", page.id)))\n                                    .relative()\n                                    .h(spx(35.0))\n                                    .flex_shrink_0()"));

        // 2. To Do 全域清零裸 Button::new，统一收敛至 t3k_button
        for (name, src) in [
            ("todo/mod.rs", todo_mod_src.as_str()),
            ("todo/popovers.rs", popovers_src.as_str()),
            ("todo/ledger_view.rs", ledger_src.as_str()),
            ("todo/quick_add.rs", quick_add_src.as_str()),
            ("todo/ai_panel.rs", ai_panel_src.as_str()),
            ("todo/reminder_popup.rs", reminder_src.as_str()),
        ] {
            assert!(
                !src.contains("Button::new("),
                "{name} must use t3k_button instead of raw gpui-component Button::new"
            );
        }

        // 3. 底部悬浮微晶任务录入器禁用 input_py(8px) 底白泄漏并接入 t3k_button
        assert!(todo_mod_src.contains("Textarea::new(&self.new_task_input)"));
        assert!(todo_mod_src.contains(".xsmall()"));
        assert!(todo_mod_src.contains("t3k_button(\"todo-quick-add\""));
        assert!(todo_mod_src.contains("todo-composer-plus-badge"));

        // 4. 设置页待办工作台快速录入行严格对齐 BTN_H_STANDARD + items_center
        assert!(todo_settings_src.contains("crate::ui_primitives::t3k_input("));
        assert!(todo_settings_src.contains("BTN_H_STANDARD"));
    }

    #[test]
    fn issue_474_todo_ime_composition_freezes_composer_layout_and_guards_key_interception() {
        let initial = ComposerUiSnapshot::default();
        // 组字期间无论输入拼音还是换行预测，快照必须原样冻结，0 坐标跳变
        let frozen_from_empty =
            resolve_composer_ui_snapshot(&initial, "mingtianxiawu3dian\nline2", 2, true);
        assert_eq!(frozen_from_empty, initial);

        // 上屏结束（is_composing == false）立即同步最新文本与多行态
        let committed = resolve_composer_ui_snapshot(&initial, "明天下午3点开会", 1, false);
        assert!(committed.has_text);
        assert!(!committed.is_multiline);
        assert_eq!(committed.nlp_text, "明天下午3点开会");

        // 在已有文本基础上继续中文组字时，冻结上一次已提交快照不动
        let frozen_with_prev =
            resolve_composer_ui_snapshot(&committed, "明天下午3点开会\nzhunbei", 2, true);
        assert_eq!(frozen_with_prev, committed);

        // 架构防回退：禁止对 new_task_input 挂 cx.observe 全窗重绘，且两窗均具备 IME 放行守卫
        let todo_mod_src = include_str!("mod.rs");
        let quick_add_src = include_str!("quick_add.rs");
        assert!(
            !todo_mod_src.contains("cx.observe(&new_task_input"),
            "todo/mod.rs 严禁对 new_task_input 挂 cx.observe 引发每步拼音全窗重绘"
        );
        assert!(todo_mod_src.contains("is_any_text_input_composing"));
        assert!(quick_add_src.contains("is_input_ime_composing"));
    }
}
