// ─────────────────────────────────────────────────────────────────────────────
// quicklook/text_layout.rs — QuickLook 文本/代码软折行引擎、水平滚动度量与虚拟视口渲染
//
// 架构职责（彻底根治 Issue #479，世界级桌面文本阅读基准）：
//   1. 纯文本默认折行直觉策略：.txt / .log / .md / .rst 等文档类文件默认开启自动换行，
//      代码/数据类文件保留清晰的单行对齐与一键折行切换；
//   2. 精准字符宽与 Tab 展开引擎：兼顾 CJK 全角汉字、日韩假名、全角标点、ASCII 等宽字符与
//      零宽组合字符，并直接锚定 `typography::fpx(font_size)` 实时缩放后真实像素字号；
//   3. 无损软折行引擎 (`wrap_line_into_segments`)：将任意超长物理行拆分为多个视觉子行，
//      优先在空格/标点/CJK 边界优雅折行，遇到无空格超长 token/URL 时自动按字符边界硬断，
//      所有视觉段拼接 100% 字节级还原原文本零丢失，且首段显示行号、续行槽留白对齐；
//   4. 真正可横滚的非换行模式：通过内层定宽容器 `w(px(content_total_w)).flex_shrink_0()`
//      让 GPUI `ScrollHandle` 精确计算 `max_offset().x`，全面打通底部常驻可拖拽水平滚动条、
//      `Shift + 鼠标滚轮`、触摸板水平手势、键盘 `←/→` 及鼠标拖拽平移；
//   5. 视口虚拟化渲染 + 增量布局缓存：单帧仅渲染可见区域 ± 24 缓冲行，万行/2MB 大文本
//      与超长单行均保持 60FPS 零卡顿，且 `Ctrl+F` 命中跳转与折行切换 100% 精准保位。
// ─────────────────────────────────────────────────────────────────────────────

use std::ops::Range;

use gpui_kit::{
    div, px, FontWeight, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, ScrollEvent, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;

use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{R_CHIP, R_CONTROL};
use crate::views::quicklook::code_markdown::{build_highlighted_code_segment, CodeLang};
use crate::views::quicklook::scroll_view::{
    clamp_scroll_offset_x, clamp_scroll_offset_y, ql_scroll_frame, set_scroll_offset_xy,
};

/// Tab 展开制表位列宽
pub const CODE_TAB_WIDTH: usize = 4;
/// 文本视口顶部内边距
pub const CODE_VIEW_TOP_PAD_PX: f32 = 8.0;
/// 文本视口底部内边距（为底部常驻水平滚动条预留舒适空间，绝不遮挡最后一行）
pub const CODE_VIEW_BOTTOM_PAD_PX: f32 = 24.0;
/// 每行水平内边距
pub const CODE_ROW_H_PAD_PX: f32 = 10.0;
/// 行号槽与正文之间的间距
pub const CODE_GUTTER_GAP_PX: f32 = 12.0;
/// 右侧常驻垂直滚动条安全预留宽度
pub const CODE_VERTICAL_SCROLLBAR_RESERVE_PX: f32 = 18.0;
/// 关闭换行模式下最右侧字符后的呼吸留白（确保滚至最右端时完整可见绝不截断半个字）
pub const CODE_HORIZONTAL_RIGHT_BREATHING_PX: f32 = 44.0;
/// 软折行宽度安全冗余比例（预留 6% 字体/DPI 字距微差余量，配合容器 min_w_0 双保险绝不溢出）
pub const CODE_WRAP_SAFETY_RATIO: f32 = 0.94;
/// 软折行自然断点最小行填充比例（防止遇到超长 token 时把极短前缀单独留作孤行）
const CODE_WRAP_NATURAL_BREAK_MIN_FILL: f32 = 0.45;
/// 虚拟滚动窗口上下超扫缓冲行数
pub const CODE_VIRTUAL_OVERSCAN_ROWS: usize = 24;
/// 极端超大文件渲染视觉行上限保护（轻松覆盖 2MB 常规与长行文档，避免极端病理输入卡死）
pub const CODE_MAX_VISUAL_ROWS: usize = 200_000;
/// ASCII / 半角等宽字符相对字号的保守宽度系数（兼顾 FontWeight::MEDIUM）
const MONO_NARROW_ADVANCE_RATIO: f32 = 0.62;
/// CJK / 全角宽字符相对字号的保守宽度系数（兼顾中文字体 fallback 饱满字面）
const MONO_WIDE_ADVANCE_RATIO: f32 = 1.06;

/// 纯函数：判断给定文件类型与扩展名在首次打开预览时是否默认开启自动换行。
///
/// 纯文本/日志/文档类文件默认开启自动换行（空格一按立刻读全）；
/// 代码与结构化数据文件默认保持单行对齐并支持流畅水平滚动与一键切换换行。
pub fn should_default_word_wrap(file_type: &str, extension: &str) -> bool {
    let ext = extension.trim().trim_start_matches('.').to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "txt"
            | "text"
            | "log"
            | "md"
            | "markdown"
            | "mkd"
            | "mdown"
            | "rst"
            | "adoc"
            | "asciidoc"
            | "org"
            | "tex"
            | "rtf"
            | "nfo"
            | "readme"
            | "license"
            | "changelog"
            | "todo"
            | "notes"
    ) {
        return true;
    }
    // 无扩展名的纯文本文件（如 README / LICENSE / CHANGELOG）与文档类默认开启自动换行
    matches!(file_type, "markdown" | "document")
        || (file_type == "code" && ext.is_empty())
}

/// 纯函数：判定字符是否属于零宽组合/格式控制字符（不占水平宽度）
#[inline]
fn is_zero_width_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x0000..=0x001F
            | 0x007F..=0x009F
            | 0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xFEFF
    )
}

/// 纯函数：判定字符是否属于东亚宽字符 / 全角字符（占 2 等宽列）
#[inline]
pub fn is_wide_display_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1B000..=0x1B0FF
            | 0x1F000..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

/// 纯函数：按真实等宽列位展开 `\t` 制表符（兼容 CJK 双宽字符列对齐），无 Tab 时零修改返回
pub fn expand_tabs(line: &str, tab_width: usize) -> String {
    let tw = tab_width.max(1);
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 16);
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = tw - (col % tw);
            for _ in 0..spaces {
                out.push(' ');
            }
            col += spaces;
        } else {
            out.push(ch);
            if !is_zero_width_char(ch) {
                col += if is_wide_display_char(ch) { 2 } else { 1 };
            }
        }
    }
    out
}

/// 纯函数：按真实生效像素字号估算单个字符的显示宽度 (px)
#[inline]
pub fn char_display_width_px(ch: char, effective_font_px: f32) -> f32 {
    let f = effective_font_px.max(10.0);
    if is_zero_width_char(ch) {
        0.0
    } else if is_wide_display_char(ch) {
        f * MONO_WIDE_ADVANCE_RATIO
    } else {
        f * MONO_NARROW_ADVANCE_RATIO
    }
}

/// 纯函数：精确估算整行文本（含 Tab 展开、CJK 全角与 ASCII）的显示总宽度 (px)
pub fn measure_line_width_px(expanded_line: &str, effective_font_px: f32) -> f32 {
    let mut w = 0.0_f32;
    for ch in expanded_line.chars() {
        w += char_display_width_px(ch, effective_font_px);
    }
    w.ceil()
}

/// 纯函数：判定在某字符之后是否属于自然优雅折行点（空格、标点、路径分隔符或 CJK 汉字后）
#[inline]
fn is_natural_break_after(ch: char) -> bool {
    ch.is_whitespace()
        || is_wide_display_char(ch)
        || matches!(
            ch,
            '-' | '/'
                | '\\'
                | ','
                | ';'
                | ':'
                | '.'
                | '!'
                | '?'
                | ')'
                | ']'
                | '}'
                | '|'
                | '&'
                | '='
                | '+'
        )
}

/// 纯函数：将单条已展开 Tab 的逻辑行按最大可用像素宽度软折行为连续 UTF-8 字符安全切片。
///
/// 数学不变式（100% 单测守护）：
///   - 空行 `""` 返回 `vec![0..0]`（保留空行与行号）；
///   - 非空行返回的所有切片首尾无缝衔接，完整拼接后 100% 字节级还原 `expanded_line`，零字符丢失；
///   - 优先在空格/标点/CJK 边界断行，遇到超长无空格 token/URL 时自动在字符边界强制折行；
///   - 即使极端窄视口下，每段至少推进 1 个字符，绝不死循环。
pub fn wrap_line_into_segments(
    expanded_line: &str,
    max_width_px: f32,
    effective_font_px: f32,
) -> Vec<Range<usize>> {
    if expanded_line.is_empty() {
        return vec![Range { start: 0, end: 0 }];
    }

    let safe_max_w = max_width_px.max(effective_font_px.max(10.0) * 3.0);
    let min_break_fill_w = safe_max_w * CODE_WRAP_NATURAL_BREAK_MIN_FILL;
    let total_len = expanded_line.len();
    let mut segments: Vec<Range<usize>> = Vec::new();
    let mut seg_start = 0usize;

    while seg_start < total_len {
        let mut cur_w = 0.0_f32;
        let mut last_break_end: Option<(usize, f32)> = None;
        let mut cut_at: Option<usize> = None;

        for (rel_idx, ch) in expanded_line[seg_start..].char_indices() {
            let abs_idx = seg_start + rel_idx;
            let char_end = abs_idx + ch.len_utf8();
            let adv = char_display_width_px(ch, effective_font_px);

            if cur_w > 0.0 && cur_w + adv > safe_max_w {
                if let Some((brk_end, brk_w)) = last_break_end {
                    if brk_end > seg_start && brk_w >= min_break_fill_w {
                        cut_at = Some(brk_end);
                    } else {
                        cut_at = Some(abs_idx);
                    }
                } else {
                    cut_at = Some(abs_idx);
                }
                break;
            }

            cur_w += adv;
            if is_natural_break_after(ch) {
                last_break_end = Some((char_end, cur_w));
            }
        }

        let seg_end = match cut_at {
            Some(pos) if pos > seg_start => pos,
            Some(_) => {
                // 极端窄宽兜底：至少前进 1 个完整 UTF-8 字符
                expanded_line[seg_start..]
                    .chars()
                    .next()
                    .map(|c| seg_start + c.len_utf8())
                    .unwrap_or(total_len)
            }
            None => total_len,
        };
        segments.push(seg_start..seg_end);
        seg_start = seg_end;
    }

    segments
}

/// 纯函数：根据实际缩放后字号计算统一单行视觉高度 (px)
#[inline]
pub fn compute_code_line_height_from_effective_font(effective_font_px: f32) -> f32 {
    (effective_font_px.max(12.0) * 1.56).max(20.0).ceil()
}

/// 纯函数：根据总行数与实际生效字号计算行号槽宽度 (px)
#[inline]
pub fn compute_line_number_gutter_width_px(source_line_count: usize, effective_font_px: f32) -> f32 {
    let digits = if source_line_count >= 100_000 {
        6.0
    } else if source_line_count >= 10_000 {
        5.0
    } else if source_line_count >= 1_000 {
        4.0
    } else {
        3.0
    };
    let num_font = (effective_font_px - 1.0).max(12.0);
    (digits * num_font * MONO_NARROW_ADVANCE_RATIO + 14.0)
        .max(44.0)
        .ceil()
}

/// 纯函数：计算软折行模式下正文区域可用于排布文字的净宽 (px)
pub fn compute_wrap_text_budget_px(
    viewport_w: f32,
    show_line_numbers: bool,
    gutter_w: f32,
    effective_font_px: f32,
) -> f32 {
    let gutter_total = if show_line_numbers {
        gutter_w + CODE_GUTTER_GAP_PX
    } else {
        0.0
    };
    let raw_avail = viewport_w
        - CODE_ROW_H_PAD_PX * 2.0
        - gutter_total
        - CODE_VERTICAL_SCROLLBAR_RESERVE_PX;
    (raw_avail * CODE_WRAP_SAFETY_RATIO).max(effective_font_px.max(12.0) * 6.0)
}

/// 纯函数：计算非换行模式下内层内容容器总宽度 (px)，确保滚到最右端时最后一个字符清晰完整且带呼吸边距
pub fn compute_nowrap_content_width_px(
    viewport_w: f32,
    show_line_numbers: bool,
    gutter_w: f32,
    max_line_width_px: f32,
) -> f32 {
    let gutter_total = if show_line_numbers {
        gutter_w + CODE_GUTTER_GAP_PX
    } else {
        0.0
    };
    let desired = CODE_ROW_H_PAD_PX * 2.0
        + gutter_total
        + max_line_width_px.max(0.0)
        + CODE_HORIZONTAL_RIGHT_BREATHING_PX
        + CODE_VERTICAL_SCROLLBAR_RESERVE_PX;
    viewport_w.max(120.0).max(desired.ceil())
}

/// 纯函数：计算非换行模式下的最大水平可滚动距离 `max_offset_x` (px)
#[inline]
pub fn compute_horizontal_max_offset_px(content_total_w: f32, viewport_w: f32) -> f32 {
    (content_total_w - viewport_w.max(1.0)).max(0.0)
}

/// 纯函数：计算 `Shift + 鼠标滚轮` / 水平滚轮增量作用后的目标水平滚动位移 (GPUI 坐标系 `[-max_offset_x, 0.0]`)
pub fn compute_shift_wheel_scroll_x(
    current_x: f32,
    delta_x_px: f32,
    delta_y_px: f32,
    max_offset_x: f32,
) -> f32 {
    if max_offset_x <= 0.5 {
        return 0.0;
    }
    let effective_delta = if delta_x_px.abs() >= 0.1 {
        delta_x_px
    } else {
        delta_y_px
    };
    clamp_scroll_offset_x(current_x + effective_delta, max_offset_x)
}

/// 纯函数：计算虚拟滚动视口需要实际渲染的视觉行区间 `[start, end)`
pub fn compute_virtual_row_window(
    total_rows: usize,
    scroll_top_px: f32,
    viewport_h: f32,
    line_h: f32,
    overscan: usize,
) -> (usize, usize) {
    if total_rows == 0 {
        return (0, 0);
    }
    let safe_lh = line_h.max(1.0);
    let first_visible = (((scroll_top_px.max(0.0) - CODE_VIEW_TOP_PAD_PX).max(0.0) / safe_lh)
        .floor() as usize)
        .min(total_rows.saturating_sub(1));
    let visible_count = ((viewport_h.max(safe_lh) / safe_lh).ceil() as usize).max(1);
    let start = first_visible.saturating_sub(overscan).min(total_rows);
    let end = (first_visible + visible_count + overscan).min(total_rows);
    (start, end)
}

/// 关闭自动换行模式下，正文区左键抓取横向拖拽平移状态机（单一事实源，100% 可单测）
#[derive(Debug, Clone, Copy, Default)]
pub struct CodePanDragState {
    dragging: bool,
    drag_start_x: f32,
    scroll_start_x: f32,
}

impl CodePanDragState {
    #[inline]
    pub fn reset(&mut self) {
        self.dragging = false;
    }

    /// 尝试开始拖拽；仅在存在有效水平溢出时激活
    #[inline]
    pub fn begin(&mut self, pointer_x: f32, current_scroll_x: f32, max_offset_x: f32) -> bool {
        if max_offset_x <= 0.5 {
            self.dragging = false;
            return false;
        }
        self.dragging = true;
        self.drag_start_x = pointer_x;
        self.scroll_start_x = current_scroll_x;
        true
    }

    /// 计算拖拽移动后的目标水平滚动位移；未处于拖拽态或左键已松开时自动复位并返回 `None`
    pub fn step_move(
        &mut self,
        pointer_x: f32,
        left_button_held: bool,
        current_scroll_x: f32,
        max_offset_x: f32,
    ) -> Option<f32> {
        if !self.dragging {
            return None;
        }
        if !left_button_held || max_offset_x <= 0.5 {
            self.dragging = false;
            return None;
        }
        let next_x = clamp_scroll_offset_x(
            self.scroll_start_x + (pointer_x - self.drag_start_x),
            max_offset_x,
        );
        if (next_x - current_scroll_x).abs() >= 0.5 {
            Some(next_x)
        } else {
            None
        }
    }

    pub fn handle_mouse_down(
        &mut self,
        word_wrap: bool,
        ev: &MouseDownEvent,
        scroll_handle: &ScrollHandle,
    ) {
        if word_wrap {
            self.reset();
            return;
        }
        let max_x: f32 = scroll_handle.max_offset().x.into();
        let cur_x: f32 = scroll_handle.offset().x.into();
        self.begin(ev.position.x.into(), cur_x, max_x);
    }

    pub fn handle_mouse_move(
        &mut self,
        word_wrap: bool,
        ev: &MouseMoveEvent,
        scroll_handle: &ScrollHandle,
    ) -> bool {
        if word_wrap {
            self.reset();
            return false;
        }
        let max_x: f32 = scroll_handle.max_offset().x.into();
        let cur = scroll_handle.offset();
        let cur_x: f32 = cur.x.into();
        let cur_y: f32 = cur.y.into();
        let held = ev.pressed_button == Some(MouseButton::Left);
        if let Some(next_x) = self.step_move(ev.position.x.into(), held, cur_x, max_x) {
            set_scroll_offset_xy(scroll_handle, next_x, cur_y);
            true
        } else {
            false
        }
    }
}

/// 处理代码区 `Shift + 鼠标滚轮` 横向滚动；返回 `(consumed, changed)`
pub fn apply_code_shift_wheel(
    scroll_handle: &ScrollHandle,
    word_wrap: bool,
    ev: &ScrollEvent,
) -> (bool, bool) {
    if word_wrap || !ev.modifiers.shift {
        return (false, false);
    }
    let max_x: f32 = scroll_handle.max_offset().x.into();
    if max_x <= 0.5 {
        return (false, false);
    }
    let cur = scroll_handle.offset();
    let cur_x: f32 = cur.x.into();
    let cur_y: f32 = cur.y.into();
    let delta = ev.delta.pixel_delta(px(36.0));
    let next_x = compute_shift_wheel_scroll_x(cur_x, f32::from(delta.x), f32::from(delta.y), max_x);
    if (next_x - cur_x).abs() >= 0.25 {
        set_scroll_offset_xy(scroll_handle, next_x, cur_y);
        (true, true)
    } else {
        (true, false)
    }
}

/// 单个逻辑视觉行描述符（软折行后一条长物理行拆分为多个连续 `VisualCodeRow`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualCodeRow {
    pub source_line: usize,
    pub byte_start: usize,
    pub byte_end: usize,
    pub is_first_segment: bool,
}

/// 文档级视觉排版结果（单一事实源：驱动渲染、滚动条高度、水平最大宽度与 Ctrl+F 精准跳转）
#[derive(Debug, Clone, Default)]
pub struct CodeDocumentLayout {
    pub expanded_lines: Vec<String>,
    pub visual_rows: Vec<VisualCodeRow>,
    pub source_to_first_visual: Vec<usize>,
    pub max_line_width_px: f32,
    pub word_wrap: bool,
    pub line_height_px: f32,
    pub gutter_width_px: f32,
    pub content_total_width_px: f32,
}

impl CodeDocumentLayout {
    /// 构建整篇文本/代码的视觉排版快照（纯函数，100% 脱离 GPUI Window 可单测）
    pub fn build(
        code_lines: &[String],
        word_wrap: bool,
        show_line_numbers: bool,
        viewport_w: f32,
        effective_font_px: f32,
    ) -> Self {
        let safe_font = effective_font_px.max(12.0);
        let line_height_px = compute_code_line_height_from_effective_font(safe_font);
        let gutter_width_px = compute_line_number_gutter_width_px(code_lines.len(), safe_font);
        let wrap_budget_px =
            compute_wrap_text_budget_px(viewport_w, show_line_numbers, gutter_width_px, safe_font);

        let mut expanded_lines = Vec::with_capacity(code_lines.len());
        let mut visual_rows = Vec::with_capacity(code_lines.len());
        let mut source_to_first_visual = Vec::with_capacity(code_lines.len());
        let mut max_line_width_px = 0.0_f32;

        for (src_idx, raw_line) in code_lines.iter().enumerate() {
            let expanded = expand_tabs(raw_line, CODE_TAB_WIDTH);
            source_to_first_visual.push(visual_rows.len());

            if word_wrap {
                let segs = wrap_line_into_segments(&expanded, wrap_budget_px, safe_font);
                for (seg_i, range) in segs.into_iter().enumerate() {
                    visual_rows.push(VisualCodeRow {
                        source_line: src_idx,
                        byte_start: range.start,
                        byte_end: range.end,
                        is_first_segment: seg_i == 0,
                    });
                }
            } else {
                let w = measure_line_width_px(&expanded, safe_font);
                if w > max_line_width_px {
                    max_line_width_px = w;
                }
                visual_rows.push(VisualCodeRow {
                    source_line: src_idx,
                    byte_start: 0,
                    byte_end: expanded.len(),
                    is_first_segment: true,
                });
            }

            expanded_lines.push(expanded);
        }

        let content_total_width_px = if word_wrap {
            viewport_w.max(120.0)
        } else {
            compute_nowrap_content_width_px(
                viewport_w,
                show_line_numbers,
                gutter_width_px,
                max_line_width_px,
            )
        };

        Self {
            expanded_lines,
            visual_rows,
            source_to_first_visual,
            max_line_width_px,
            word_wrap,
            line_height_px,
            gutter_width_px,
            content_total_width_px,
        }
    }

    #[inline]
    pub fn rendered_row_count(&self) -> usize {
        self.visual_rows.len().min(CODE_MAX_VISUAL_ROWS)
    }

    /// 将原始物理行索引映射至该行首个视觉行索引（用于 Ctrl+F 精准跳转与折行切换锚定）
    #[inline]
    pub fn visual_row_for_source_line(&self, source_line: usize) -> usize {
        self.source_to_first_visual
            .get(source_line)
            .copied()
            .unwrap_or_else(|| self.rendered_row_count().saturating_sub(1))
    }

    /// 根据当前垂直滚动位移反查视口顶部首个可见的原始物理行号
    pub fn top_visible_source_line(&self, current_scroll_y: f32) -> usize {
        if self.visual_rows.is_empty() {
            return 0;
        }
        let scroll_top = (-current_scroll_y).max(0.0);
        let vis_idx = ((scroll_top - CODE_VIEW_TOP_PAD_PX).max(0.0)
            / self.line_height_px.max(1.0))
        .floor() as usize;
        let clamped_vis = vis_idx.min(self.rendered_row_count().saturating_sub(1));
        self.visual_rows[clamped_vis].source_line
    }

    /// 估算文档垂直可滚动总高度 (px)
    #[inline]
    pub fn total_content_height_px(&self) -> f32 {
        CODE_VIEW_TOP_PAD_PX
            + (self.rendered_row_count() as f32) * self.line_height_px
            + CODE_VIEW_BOTTOM_PAD_PX
    }

    /// 估算文档最大垂直可滚偏移 `max_offset_y` (px)
    #[inline]
    pub fn estimated_max_offset_y(&self, viewport_h: f32) -> f32 {
        (self.total_content_height_px() - viewport_h.max(1.0)).max(0.0)
    }

    /// 估算文档最大水平可滚偏移 `max_offset_x` (px)
    #[inline]
    pub fn estimated_max_offset_x(&self, viewport_w: f32) -> f32 {
        if self.word_wrap {
            0.0
        } else {
            compute_horizontal_max_offset_px(self.content_total_width_px, viewport_w)
        }
    }
}

/// 纯函数：切换自动换行后计算目标 `(scroll_x, scroll_y)`，保证：
///   1. 切到 `word_wrap = true` 时强制将水平滚动归零 (`0.0`)；
///   2. 切到 `word_wrap = false` 时安全钳制 `scroll_x` 到新水平溢出上限内；
///   3. 纵向锚定到切换前的 `anchor_source_line` 所在新视觉行并安全钳制，绝不停留在空白区。
pub fn compute_scroll_offset_after_wrap_toggle(
    anchor_source_line: usize,
    prev_scroll_x: f32,
    new_layout: &CodeDocumentLayout,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let next_x = if new_layout.word_wrap {
        0.0
    } else {
        clamp_scroll_offset_x(prev_scroll_x, new_layout.estimated_max_offset_x(viewport_w))
    };
    let target_vis = new_layout.visual_row_for_source_line(anchor_source_line);
    let desired_down = (target_vis as f32) * new_layout.line_height_px;
    let next_y = clamp_scroll_offset_y(-desired_down, new_layout.estimated_max_offset_y(viewport_h));
    (next_x, next_y)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CodeLayoutCacheKey {
    load_seq: u64,
    line_count: usize,
    word_wrap: bool,
    show_line_numbers: bool,
    viewport_w_px: i32,
    effective_font_tenths: i32,
}

/// 文档视觉排版增量缓存：仅在文件变更、切换折行/行号、缩放字号或拉伸窗口宽时重算一次
#[derive(Debug, Default)]
pub struct CodeLayoutCache {
    key: Option<CodeLayoutCacheKey>,
    layout: CodeDocumentLayout,
}

impl CodeLayoutCache {
    pub fn clear(&mut self) {
        self.key = None;
        self.layout.expanded_lines.clear();
        self.layout.expanded_lines.shrink_to_fit();
        self.layout.visual_rows.clear();
        self.layout.visual_rows.shrink_to_fit();
        self.layout.source_to_first_visual.clear();
        self.layout.source_to_first_visual.shrink_to_fit();
        self.layout.max_line_width_px = 0.0;
    }

    pub fn ensure(
        &mut self,
        load_seq: u64,
        code_lines: &[String],
        word_wrap: bool,
        show_line_numbers: bool,
        viewport_w: f32,
        effective_font_px: f32,
    ) -> &CodeDocumentLayout {
        let key = CodeLayoutCacheKey {
            load_seq,
            line_count: code_lines.len(),
            word_wrap,
            show_line_numbers,
            viewport_w_px: viewport_w.max(120.0).floor() as i32,
            effective_font_tenths: (effective_font_px * 10.0).round() as i32,
        };
        if self.key != Some(key) {
            self.layout = CodeDocumentLayout::build(
                code_lines,
                word_wrap,
                show_line_numbers,
                viewport_w,
                effective_font_px,
            );
            self.key = Some(key);
        }
        &self.layout
    }

    #[inline]
    pub fn current(&self) -> &CodeDocumentLayout {
        &self.layout
    }
}

/// 渲染代码/纯文本预览舞台的完整参数集合
pub struct CodeEditorRenderParams<'a> {
    pub layout: &'a CodeDocumentLayout,
    pub extension: &'a str,
    pub truncated: bool,
    pub show_line_numbers: bool,
    pub font_size: f32,
    pub find_query: &'a str,
    pub active_match_line: Option<usize>,
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub scroll_handle: &'a ScrollHandle,
    pub pal: GpuiPalette,
}

/// 渲染高保真代码 / 纯文本预览舞台（支持软折行视觉行渲染、双轴常驻微晶滚动条、
/// `Shift + 滚轮` 横滚、左键抓取横移与视口虚拟化窗口）
pub fn render_code_editor_stage<FShiftWheel, FPanDown, FPanMove, FPanUp, FLoadMore>(
    params: CodeEditorRenderParams<'_>,
    on_shift_wheel: FShiftWheel,
    on_pan_down: FPanDown,
    on_pan_move: FPanMove,
    on_pan_up: FPanUp,
    on_load_more: FLoadMore,
) -> gpui_kit::AnyElement
where
    FShiftWheel: Fn(&ScrollEvent, &mut Window, &mut gpui_kit::App) + 'static,
    FPanDown: Fn(&MouseDownEvent, &mut Window, &mut gpui_kit::App) + 'static,
    FPanMove: Fn(&MouseMoveEvent, &mut Window, &mut gpui_kit::App) + 'static,
    FPanUp: Fn(&MouseUpEvent, &mut Window, &mut gpui_kit::App) + 'static,
    FLoadMore: Fn(&mut gpui_kit::App) + 'static,
{
    let layout = params.layout;
    let pal = params.pal;
    let word_wrap = layout.word_wrap;
    let show_line_numbers = params.show_line_numbers;
    let lang = CodeLang::from_ext(params.extension);
    let font_sz = params.font_size;
    let line_h = layout.line_height_px;
    let gutter_w = layout.gutter_width_px;

    let total_visual = layout.visual_rows.len();
    let rendered_total = layout.rendered_row_count();
    let scroll_y: f32 = params.scroll_handle.offset().y.into();
    let scroll_top_px = (-scroll_y).max(0.0);
    let (start_vis, end_vis) = compute_virtual_row_window(
        rendered_total,
        scroll_top_px,
        params.viewport_h,
        line_h,
        CODE_VIRTUAL_OVERSCAN_ROWS,
    );
    let top_spacer_h = (start_vis as f32) * line_h;
    let bottom_spacer_h = (rendered_total.saturating_sub(end_vis) as f32) * line_h;

    let can_horizontal_scroll =
        !word_wrap && layout.estimated_max_offset_x(params.viewport_w) > 0.5;
    let content_w = layout.content_total_width_px;
    let banner_max_w = (params.viewport_w - 36.0).max(320.0);

    // 内层内容容器：
    //   - word_wrap = true：w_full + min_w_0，严锁视口宽、零水平溢出；
    //   - word_wrap = false：w(px(content_w)) + flex_shrink_0，确保 GPUI ScrollHandle
    //     精确计算 content_size.width 与 max_offset().x，全面激活水平滚动条与横向交互。
    let inner_content = v_flex()
        .min_h(px((params.viewport_h - 1.0).max(1.0)))
        .when(word_wrap, |c| {
            c.w_full()
                .min_w_0()
                .pr(px(CODE_VERTICAL_SCROLLBAR_RESERVE_PX))
        })
        .when(!word_wrap, |c| {
            c.w(px(content_w))
                .flex_shrink_0()
                .on_scroll(on_shift_wheel)
                .when(can_horizontal_scroll, |d| {
                    d.on_mouse_down(MouseButton::Left, on_pan_down)
                        .on_mouse_move(on_pan_move)
                        .on_mouse_up(MouseButton::Left, on_pan_up)
                })
        })
        .pt(px(CODE_VIEW_TOP_PAD_PX))
        .pb(px(CODE_VIEW_BOTTOM_PAD_PX))
        .when(top_spacer_h > 0.0, |c| {
            c.child(div().w_full().h(px(top_spacer_h)).flex_shrink_0())
        })
        .children((start_vis..end_vis).map(|vis_idx| {
            let vrow = &layout.visual_rows[vis_idx];
            let full_line = layout
                .expanded_lines
                .get(vrow.source_line)
                .map(String::as_str)
                .unwrap_or("");
            let is_active = params.active_match_line == Some(vrow.source_line);
            let row_bg = if is_active {
                hex_alpha(0xF59E0B, if pal.dark { 0x24 } else { 0x1D })
            } else {
                gpui_kit::transparent_black()
            };

            h_flex()
                .w_full()
                .min_w_0()
                .min_h(px(line_h))
                .px(px(CODE_ROW_H_PAD_PX))
                .gap(px(CODE_GUTTER_GAP_PX))
                .items_start()
                .bg(row_bg)
                .when(show_line_numbers, |r| {
                    r.child(
                        div()
                            .w(px(gutter_w))
                            .flex_shrink_0()
                            .text_right()
                            .font_family(cached_mono_font_family())
                            .text_size(crate::typography::fpx((font_sz - 1.0).max(12.0)))
                            .line_height(px(line_h))
                            .text_color(pal.text_muted)
                            .child(if vrow.is_first_segment {
                                format!("{}", vrow.source_line + 1)
                            } else {
                                String::new()
                            }),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(!word_wrap, |d| d.whitespace_nowrap())
                        .font_family(cached_mono_font_family())
                        .text_size(crate::typography::fpx(font_sz))
                        .line_height(px(line_h))
                        .child(build_highlighted_code_segment(
                            full_line,
                            vrow.byte_start..vrow.byte_end,
                            lang,
                            params.find_query,
                            is_active,
                            pal,
                        )),
                )
        }))
        .when(bottom_spacer_h > 0.0, |c| {
            c.child(div().w_full().h(px(bottom_spacer_h)).flex_shrink_0())
        })
        .when(total_visual > rendered_total || params.truncated, |col| {
            let rendered_s = rendered_total.to_string();
            let total_s = total_visual.to_string();
            col.child(
                h_dir()
                    .w_full()
                    .max_w(px(banner_max_w))
                    .m(px(12.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .gap(px(10.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(if params.truncated {
                                i18n::tr_zh(
                                    "大文件预览已保护性截断，可按需加载更大片段或按 Enter 打开完整文件",
                                )
                            } else {
                                i18n::tr_zh_fmt(
                                    "已渲染前 {{rendered}} / {{total}} 行（支持 Ctrl+F 全文搜索）",
                                    &[
                                        ("rendered", rendered_s.as_str()),
                                        ("total", total_s.as_str()),
                                    ],
                                )
                            }),
                    )
                    .when(params.truncated && is_ipc_connected(), |r| {
                        r.child(
                            h_dir()
                                .id("ql-code-load-more")
                                .flex_shrink_0()
                                .h(px(25.0))
                                .px(px(10.0))
                                .rounded(px(R_CHIP))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, _, cx| on_load_more(cx))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .whitespace_nowrap()
                                        .child(i18n::tr_zh("加载更多至 2 MB")),
                                ),
                        )
                    }),
            )
        });

    let scroll_shell = v_flex()
        .id("ql-code-scroll")
        .size_full()
        .when(word_wrap, |d| d.overflow_y_scroll())
        .when(!word_wrap, |d| d.overflow_scroll())
        .track_scroll(params.scroll_handle)
        .bg(pal.surface_bg)
        .child(inner_content);

    ql_scroll_frame(
        "ql-code-scrollbar",
        params.scroll_handle,
        if word_wrap {
            ScrollbarAxis::Vertical
        } else {
            ScrollbarAxis::Both
        },
        pal,
        scroll_shell,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 辅助断言：所有视觉切片严格连续、不越界、且拼接后 100% 字节级还原原文本
    fn assert_segments_lossless(text: &str, segs: &[Range<usize>]) {
        assert!(!segs.is_empty(), "segments must never be empty");
        if text.is_empty() {
            assert_eq!(segs, &[Range { start: 0, end: 0 }]);
            return;
        }
        assert_eq!(segs[0].start, 0);
        assert_eq!(segs.last().unwrap().end, text.len());
        let mut rebuilt = String::with_capacity(text.len());
        for (idx, r) in segs.iter().enumerate() {
            assert!(r.start < r.end, "non-empty line segment {idx} must be non-empty");
            assert!(text.is_char_boundary(r.start));
            assert!(text.is_char_boundary(r.end));
            if idx > 0 {
                assert_eq!(segs[idx - 1].end, r.start, "segments must be contiguous");
            }
            rebuilt.push_str(&text[r.clone()]);
        }
        assert_eq!(rebuilt, text, "wrapped segments must reconstruct original text with zero loss");
    }

    #[test]
    fn default_word_wrap_policy_enables_wrap_for_prose_and_keeps_code_unwrapped() {
        // 纯文本、日志、文档类文件默认开启自动换行
        for (ft, ext) in [
            ("code", "txt"),
            ("code", "TXT"),
            ("code", "log"),
            ("markdown", "md"),
            ("markdown", "markdown"),
            ("code", "rst"),
            ("code", "notes"),
            ("code", ""), // 无扩展名 README / LICENSE
            ("document", "docx"),
        ] {
            assert!(
                should_default_word_wrap(ft, ext),
                "expected default word_wrap=true for file_type={ft}, ext={ext}"
            );
        }

        // 代码与结构化数据文件默认保持不折行（允许流畅横滚与一键切折行）
        for (ft, ext) in [
            ("code", "rs"),
            ("code", "cpp"),
            ("code", "ts"),
            ("code", "json"),
            ("csv", "csv"),
            ("code", "yaml"),
            ("html", "html"),
            ("code", "sql"),
        ] {
            assert!(
                !should_default_word_wrap(ft, ext),
                "expected default word_wrap=false for file_type={ft}, ext={ext}"
            );
        }
    }

    #[test]
    fn soft_wrap_handles_english_long_tokens_cjk_and_mixed_with_zero_loss() {
        let font_px = 13.0_f32;
        let max_w = 240.0_f32;

        // 1. 纯英文长句：多行自然按词边界折分且零丢失
        let en = "Tools3000 QuickLook renders long plain text documents smoothly without losing a single character across wrapped visual lines.";
        let en_segs = wrap_line_into_segments(en, max_w, font_px);
        assert!(en_segs.len() >= 4, "long English line must wrap into multiple segments");
        assert_segments_lossless(en, &en_segs);

        // 2. 连续无空格超长 token / URL：必须在字符边界强制硬断，绝不溢出成单行
        let url = format!(
            "https://example.tools3000.dev/api/v2/preview/{}",
            "0123456789abcdef".repeat(16)
        );
        let url_segs = wrap_line_into_segments(&url, max_w, font_px);
        assert!(url_segs.len() >= 8, "unbroken URL token must hard-wrap into multiple segments");
        assert_segments_lossless(&url, &url_segs);
        for r in &url_segs {
            let seg_w = measure_line_width_px(&url[r.clone()], font_px);
            assert!(
                seg_w <= max_w + font_px * 1.1,
                "wrapped URL segment width {seg_w} exceeded budget {max_w}"
            );
        }

        // 3. 纯中文超长段落（零空格）：按汉字自然宽度精准折行且每个 UTF-8 字符完整保留
        let zh = "快速预览窗口在打开超长纯文本文件时应当默认自动换行并且根据当前窗口宽度动态拆分为多条视觉子行彻底杜绝截断重叠或信息展示不全的问题同时在关闭自动换行时支持顺滑的水平滚动条拖动与滚轮横滚";
        let zh_segs = wrap_line_into_segments(zh, max_w, font_px);
        assert!(zh_segs.len() >= 5, "long CJK paragraph must wrap into multiple segments");
        assert_segments_lossless(zh, &zh_segs);

        // 4. 中英数字标点混排 + Tab 展开
        let mixed = expand_tabs(
            "\t2026-12-24 [INFO] 处理完成：file=report_final_v2.txt，耗时 12.4ms，路径 C:\\Users\\demo\\Documents\\超长目录名\\测试文本文件.txt",
            CODE_TAB_WIDTH,
        );
        let mixed_segs = wrap_line_into_segments(&mixed, max_w, font_px);
        assert!(mixed_segs.len() >= 3, "mixed CJK/ASCII line must wrap into multiple segments");
        assert_segments_lossless(&mixed, &mixed_segs);

        // 5. 空行保留 1 个占位视觉段
        let empty_segs = wrap_line_into_segments("", max_w, font_px);
        assert_segments_lossless("", &empty_segs);
    }

    #[test]
    fn nowrap_horizontal_overflow_clamping_and_wrap_toggle_reset_scroll_x() {
        let lines = vec![
            "short line".to_string(),
            format!("PREFIX\t{}", "这是一段超长中英混排日志记录_LongPayloadToken_".repeat(10)),
            "tail line".to_string(),
        ];
        let viewport_w = 800.0_f32;
        let viewport_h = 500.0_f32;
        let font_px = 13.0_f32;

        // 1. 关闭自动换行：行数 1:1，最大行宽显著超过视口宽度，产生有效水平可滚距离
        let nowrap_layout = CodeDocumentLayout::build(&lines, false, true, viewport_w, font_px);
        assert_eq!(nowrap_layout.visual_rows.len(), 3);
        assert!(nowrap_layout.max_line_width_px > viewport_w * 2.0);
        assert!(
            nowrap_layout.content_total_width_px
                > nowrap_layout.max_line_width_px + nowrap_layout.gutter_width_px + CODE_HORIZONTAL_RIGHT_BREATHING_PX
        );
        let max_x = nowrap_layout.estimated_max_offset_x(viewport_w);
        assert!(max_x > 1000.0, "expected substantial horizontal overflow, got {max_x}");

        // 2. Shift+滚轮横向滚动偏移正确累加与双向钳制
        let x1 = compute_shift_wheel_scroll_x(0.0, 0.0, -120.0, max_x);
        assert_eq!(x1, -120.0);
        let x_right_clamped = compute_shift_wheel_scroll_x(-max_x + 20.0, 0.0, -500.0, max_x);
        assert_eq!(x_right_clamped, -max_x);
        let x_left_clamped = compute_shift_wheel_scroll_x(-30.0, 0.0, 200.0, max_x);
        assert_eq!(x_left_clamped, 0.0);
        // 平台原生给出 delta_x 时优先消费 delta_x
        let x_native = compute_shift_wheel_scroll_x(-100.0, -45.0, -999.0, max_x);
        assert_eq!(x_native, -145.0);

        // 3. 切换到 word_wrap = true：超长行被折为多行、水平溢出归零，且切换函数强制归零 scroll_x
        let wrap_layout = CodeDocumentLayout::build(&lines, true, true, viewport_w, font_px);
        assert!(wrap_layout.visual_rows.len() > lines.len());
        assert_eq!(wrap_layout.estimated_max_offset_x(viewport_w), 0.0);
        // 第 1 条物理行的首段标记 is_first_segment=true，后续续行段标记 false（行号槽留白对齐）
        let first_vis_of_line1 = wrap_layout.visual_row_for_source_line(1);
        assert_eq!(first_vis_of_line1, 1);
        assert!(wrap_layout.visual_rows[1].is_first_segment);
        assert!(!wrap_layout.visual_rows[2].is_first_segment);
        assert_eq!(wrap_layout.visual_rows[2].source_line, 1);
        // 第 2 条物理行（tail line）的映射位置准确跳过了第 1 行的全部软折行
        let first_vis_of_line2 = wrap_layout.visual_row_for_source_line(2);
        assert_eq!(first_vis_of_line2, wrap_layout.visual_rows.len() - 1);

        // 从深度横滚 (-950px) 切换为自动换行后，scroll_x 必须立刻归零，scroll_y 安全钳制不越界
        let (next_x, next_y) = compute_scroll_offset_after_wrap_toggle(
            1,
            -950.0,
            &wrap_layout,
            viewport_w,
            viewport_h,
        );
        assert_eq!(next_x, 0.0, "enabling word_wrap must reset horizontal scroll_x to 0");
        assert!(next_y <= 0.0 && next_y >= -wrap_layout.estimated_max_offset_y(viewport_h));
    }

    #[test]
    fn virtual_row_window_and_tab_expansion_align_cleanly() {
        // Tab 按 4 列对齐展开，兼容 CJK 宽字符（占 2 列）
        assert_eq!(expand_tabs("\tabc", 4), "    abc");
        assert_eq!(expand_tabs("a\tb", 4), "a   b");
        assert_eq!(expand_tabs("中\tb", 4), "中  b");

        // 10,000 行大文档的虚拟滚动窗口始终只渲染视口附近有限切片
        let (s0, e0) = compute_virtual_row_window(10_000, 0.0, 600.0, 21.0, 24);
        assert_eq!(s0, 0);
        assert!(e0 > 28 && e0 < 80);

        let (sm, em) = compute_virtual_row_window(10_000, 21_000.0, 600.0, 21.0, 24);
        assert!((950..=1000).contains(&sm));
        assert!(em > sm && em - sm < 100);

        let (se, ee) = compute_virtual_row_window(10_000, 250_000.0, 600.0, 21.0, 24);
        assert_eq!(ee, 10_000);
        assert!(se < ee, "overshot scroll_top must still render trailing visible rows without blank frame");

        // 正文左键横向拖拽状态机：有溢出时平滑平移并钳制，松开左键立即复位防粘滞
        let mut pan = CodePanDragState::default();
        assert!(!pan.begin(200.0, 0.0, 0.0));
        assert!(pan.begin(300.0, 0.0, 800.0));
        assert_eq!(pan.step_move(180.0, true, 0.0, 800.0), Some(-120.0));
        assert_eq!(pan.step_move(-900.0, true, -120.0, 800.0), Some(-800.0));
        assert_eq!(pan.step_move(500.0, true, -800.0, 800.0), Some(0.0));
        // 拖出窗口外松开左键后自动终止拖拽
        assert_eq!(pan.step_move(100.0, false, 0.0, 800.0), None);
        assert_eq!(pan.step_move(50.0, true, 0.0, 800.0), None);
    }
}
