// ─────────────────────────────────────────────────────────────────────────────
// search_table.rs — Tools3000 旗舰级 Everything + Spotlight 虚拟多列表格引擎
//
// 核心架构（高内聚、零硬编码、0 Emoji、世界级美学与双轴物理滚动隔离）：
//   1. 48+ 统一列模型 (`TableColId`)：
//      - 默认 7 列（Schema v3 无损迁移）：名称 / 路径 / 大小 / 打开次数 / 修改日期 / 创建日期 / 扩展名；
//      - 支持全部 11 个 Tier 1 核心列 + 37 个 Tier 2 Shell 扩展属性 + Tier 3 任意 `System.*` 动态属性；
//      - 1:1 跟手列宽拖拽 + 5px 防误触表头拖拽重排 + 3 态点击排序（默认向 -> 反向 -> 恢复相关性）；
//   2. 旧版图 2 级视觉质感（雪白通透画布 + 圆角悬浮行 + 双色高亮 + 独立多行全文代码块卡片）：
//      - 标准 36px / 紧凑 31px / 舒适 42px 三档行高，文件名 13.5px 饱满字重；
//      - 文件名柔蓝底块高亮 + 正文摘要暖琥珀荧光笔高亮 + 全量 1~5 行内嵌代码块（行号点击即复制）；
//   3. 物理双轴滚动彻底隔离（0 `.overflow_x_scroll()` 垂直滚轮劫持）：
//      - 普通鼠标滚轮 100% 锁死纵向滚动并 `stop_propagation()`，滚到顶/底也绝不横向飘移 1px；
//      - 仅 `Shift+滚轮` / 触摸板原生水平分量 / 拖拽底部横滚条才触发受控横向偏移 (`hscroll_px`)；
//   4. 统一纵滚引擎 + 贴窗最右缘 14px 专属槽 4 态自适应微晶胶囊滚动条：
//      - 支持千万级等高 `f64` 虚拟视口 + 多行全文摘要精确变高前缀和滚动；
//      - 0 压字、静默 4px -> 表体悬停 6px -> 滚槽悬停 11px -> 拖拽 12px 主题色 + `#行号/总数` 定位浮标。
// ─────────────────────────────────────────────────────────────────────────────

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::Ordering as AtomicOrdering;

pub use super::viewport_store::{
    ViewportPageInsertOutcome, VirtualViewportStore, VIEWPORT_PAGE_SIZE,
};

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, px, ClipboardItem, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde::{Deserialize, Serialize};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    auto_tooltip_cell_text, flat_divider, floating_shadows, spx, t3k_input_bare,
    wrap_truncated_cell_tooltip, R_CHIP, R_CONTROL, R_OVERLAY,
};

use super::search_properties::{
    compute_local_extended_property, find_extended_property_spec, ViewportPropertyCache,
};
use super::{
    format_relative_dir_in_scope, format_thousands_u64, render_highlighted_text,
    render_snippet_highlighted_text, visual_for_category, SearchAppView, SearchHit,
};

/// 表头固定高度（轻盈通透，对标 Everything / Windows 11 资源管理器）
pub const TABLE_HEADER_HEIGHT: f32 = 32.0;
/// 表头右端列设置按钮宽度
pub const COLUMN_SETTINGS_BTN_W: f32 = 28.0;
/// 贴窗最右缘独立纵向滚动条槽宽（0 压字 + 14px 费茨定律易抓热区）
pub const SCROLLBAR_GUTTER_W: f32 = 14.0;
/// 底部横向滚动条槽高（仅横向溢出时显示）
pub const HSCROLL_GUTTER_H: f32 = 12.0;
/// 表体列表上下内边距（与 `.py(px(TABLE_BODY_PAD_Y))` 单一事实源绑定，消除末行裁断）
pub const TABLE_BODY_PAD_Y: f32 = 4.0;
/// 单行外层圆角卡片边框 (`border_1()` 上下 2px) + 列表 `gap(2px)` 精确增量
pub const TABLE_ROW_CHROME_EXTRA_H: f32 = 4.0;
/// 滚动条轨道两端微呼吸留白（使滑块顶/底与轨道边缘贴齐而绝不悬空或裁切）
pub const VSCROLL_TRACK_EDGE_PAD: f32 = 2.0;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
    fn GetSystemMetrics(index: i32) -> i32;
}

/// 实时核验物理鼠标主键是否仍处于按下态（兜底防止 Windows WM_CAPTURECHANGED 吞掉 MouseUp 后透明遮罩锁死界面）
pub(in crate::views::search) fn is_primary_mouse_button_physically_down() -> bool {
    #[cfg(windows)]
    unsafe {
        const SM_SWAPBUTTON: i32 = 23;
        const VK_LBUTTON: i32 = 0x01;
        const VK_RBUTTON: i32 = 0x02;
        let vkey = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        (GetAsyncKeyState(vkey) as u16 & 0x8000) != 0
    }
    #[cfg(not(windows))]
    {
        true
    }
}

pub(super) const COLUMNS_CONFIG_SCHEMA_VERSION: u32 = 3;
pub(super) const COLUMNS_CONFIG_FILE_NAME: &str = "search_columns.json";
pub(super) const COLUMN_REORDER_DRAG_THRESHOLD_PX: f32 = 5.0;

// ─────────────────────────────────────────────────────────────────────────────
// 高精度 f64 纵滚（等高千万行 + 变高全文摘要双模）与显式横滚状态机
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct VScrollDrag {
    /// 鼠标按下瞬间相对滑块顶部边缘的像素抓握偏移（绝对位置映射不变量，免疫窗口缩放/分页收紧/扫描增长）
    pub grab_offset: f32,
    pub is_var_height: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct HScrollDrag {
    /// 鼠标按下瞬间相对横向滑块左边缘的像素抓握偏移
    pub grab_offset: f32,
}

/// 世界级绝对坐标滑块比例映射（0.0 = 严格触顶/左，1.0 = 严格触底/右，永远 1:1 咬死鼠标光标且绝不漂移）
pub fn compute_abs_scroll_ratio(
    cursor_pos: f32,
    track_origin: f32,
    track_len: f32,
    thumb_len: f32,
    grab_offset: f32,
) -> f64 {
    let safe_track = track_len.max(1.0);
    let safe_thumb = thumb_len.clamp(1.0, safe_track);
    let travel = (safe_track - safe_thumb).max(0.0);
    if travel <= 0.5 {
        return 0.0;
    }
    let desired_start = (cursor_pos - track_origin - grab_offset).clamp(0.0, travel);
    ((desired_start / travel) as f64).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy)]
pub struct VScrollMetrics {
    #[cfg(test)]
    pub viewport_rows: f64,
    pub max_top_row: f64,
    pub clamped_pos: f64,
    pub first_row: usize,
    pub visible_end: usize,
    pub sub_row_px: f32,
    pub thumb_h: f32,
    pub thumb_top: f32,
    pub scrollable: bool,
}

/// 纯 f64 亚像素等高虚拟视口坐标计算（支持 5,000 万+ 行零抖动精确滚动；
/// `track_h` 为右侧物理轨道与表体容器实测高度，内部自动扣除 `TABLE_BODY_PAD_Y * 2` 计算净可视行数，
/// 并确保滑块在 `0%..100%` 行程中严格贴合轨道顶/底端 0 悬空、末行 100% 完整可见）
pub fn compute_vscroll_metrics(
    total_rows: usize,
    track_h: f32,
    row_h: f32,
    scroll_row_pos: f64,
) -> VScrollMetrics {
    let safe_row_h = row_h.max(16.0);
    let safe_track_h = track_h.max(safe_row_h);
    let content_vp_h = (safe_track_h - TABLE_BODY_PAD_Y * 2.0).max(safe_row_h);
    let viewport_rows = (content_vp_h as f64) / (safe_row_h as f64);
    let max_top_row = ((total_rows as f64) - viewport_rows).max(0.0);
    let clamped_pos = if scroll_row_pos.is_finite() {
        scroll_row_pos.clamp(0.0, max_top_row)
    } else {
        0.0
    };
    let first_row = clamped_pos.floor() as usize;
    let sub_row_px = (clamped_pos.fract() as f32) * safe_row_h;
    let visible_count = (viewport_rows.ceil() as usize).saturating_add(2);
    let visible_end = first_row.saturating_add(visible_count).min(total_rows);
    let scrollable = max_top_row > 0.01;
    let usable_track = (safe_track_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
    let thumb_h = if scrollable && total_rows > 0 {
        (((viewport_rows / (total_rows as f64)) * (usable_track as f64)) as f32)
            .clamp(32.0, usable_track.max(32.0))
    } else {
        usable_track
    };
    let travel = (usable_track - thumb_h).max(0.0);
    let thumb_top = VSCROLL_TRACK_EDGE_PAD
        + if scrollable && travel > 0.0 {
            ((clamped_pos / max_top_row) * (travel as f64)) as f32
        } else {
            0.0
        };
    VScrollMetrics {
        #[cfg(test)]
        viewport_rows,
        max_top_row,
        clamped_pos,
        first_row,
        visible_end,
        sub_row_px,
        thumb_h,
        thumb_top,
        scrollable,
    }
}

/// 变高全文摘要行单行额外像素高度（与 `snippets_card` 真实布局 1:1 严格一致：
/// `mt(3) + mb(6) + py(5)*2 + border_1(2) = 21px` + `lines*22` + `gap(3)*(lines-1)`）
pub fn snippet_card_extra_height(snippet_count: usize) -> f32 {
    if snippet_count == 0 {
        return 0.0;
    }
    let lines = snippet_count.min(5) as f32;
    21.0 + lines * 22.0 + (lines - 1.0).max(0.0) * 3.0
}

#[derive(Debug, Clone, Copy)]
pub struct VarVScrollMetrics {
    pub max_scroll_px: f64,
    pub clamped_px: f64,
    pub first_row: usize,
    pub visible_end: usize,
    pub sub_top_px: f32,
    pub thumb_h: f32,
    pub thumb_top: f32,
    pub scrollable: bool,
}

/// 变高前缀和虚拟视口定位（供多行全文代码块卡片使用，O(log N) 二分定位 + 0 裁切 + 贴底 0 悬空）
pub fn compute_var_vscroll_metrics(
    prefix_tops: &[f64],
    track_h: f32,
    scroll_px: f64,
) -> VarVScrollMetrics {
    let n = prefix_tops.len().saturating_sub(1);
    let safe_track_h = track_h.max(40.0);
    let content_vp = (safe_track_h - TABLE_BODY_PAD_Y * 2.0).max(32.0) as f64;
    let total_h = prefix_tops.last().copied().unwrap_or(0.0);
    let max_scroll_px = (total_h - content_vp).max(0.0);
    let clamped_px = if scroll_px.is_finite() {
        scroll_px.clamp(0.0, max_scroll_px)
    } else {
        0.0
    };
    let first_row = if n == 0 {
        0
    } else {
        let pos = prefix_tops.partition_point(|&top| top <= clamped_px);
        pos.saturating_sub(1).min(n - 1)
    };
    let sub_top_px = if n == 0 {
        0.0
    } else {
        (clamped_px - prefix_tops[first_row]).max(0.0) as f32
    };
    let bottom_px = clamped_px + content_vp + 80.0;
    let visible_end = if n == 0 {
        0
    } else {
        let pos = prefix_tops.partition_point(|&top| top < bottom_px);
        pos.clamp(first_row + 1, n)
    };
    let scrollable = max_scroll_px > 0.5;
    let usable_track = (safe_track_h - VSCROLL_TRACK_EDGE_PAD * 2.0).max(16.0);
    let thumb_h = if scrollable && total_h > 0.0 {
        (((content_vp / total_h) * (usable_track as f64)) as f32)
            .clamp(32.0, usable_track.max(32.0))
    } else {
        usable_track
    };
    let travel = (usable_track - thumb_h).max(0.0);
    let thumb_top = VSCROLL_TRACK_EDGE_PAD
        + if scrollable && travel > 0.0 {
            ((clamped_px / max_scroll_px) * (travel as f64)) as f32
        } else {
            0.0
        };
    VarVScrollMetrics {
        max_scroll_px,
        clamped_px,
        first_row,
        visible_end,
        sub_top_px,
        thumb_h,
        thumb_top,
        scrollable,
    }
}

/// 按列表密度返回旧版图 2 黄金舒展单行高度（标准 36px / 紧凑 31px / 舒适 42px）
pub fn row_height_for_density(density: &str) -> f32 {
    match density {
        "compact" => 31.0,
        "comfortable" => 42.0,
        _ => 36.0,
    }
}

/// 单行真实总步进（`main_row` 高 + 外层 `border_1()` 2px + 列表 `gap(2px)` 2px，全仓单一事实源）
#[inline]
pub fn table_row_stride(density: &str) -> f32 {
    row_height_for_density(density) + TABLE_ROW_CHROME_EXTRA_H
}

mod columns;
mod formatting;
mod interaction;
mod render_rows;
mod render_table;

pub use columns::*;
pub use formatting::*;
pub use interaction::{compute_reorder_target_slot, ColumnMenuState, ColumnReorderDrag, ColumnResizeDrag};
pub(in crate::views::search) use interaction::{can_reveal_hit_in_folder, should_reveal_on_path_cell_left_down};

#[cfg(test)]
mod tests;
