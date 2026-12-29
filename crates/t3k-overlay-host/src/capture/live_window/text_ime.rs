//! 截图内联文本编辑与 Win32 IME 候选框跟随全链路 (`text_ime.rs`)。
//!
//! 彻底根治审计条目 `[4.5 P0]` 与 `[4.12 P1]`：
//! 1. 处理 `WM_IME_STARTCOMPOSITION` / `WM_IME_COMPOSITION`：调用 `ImmSetCompositionWindow`
//!    精确将候选框定位到当前文本光标的窗口客户区物理坐标，并通过 `GCS_RESULTSTR` 安全提取结果串防吞字与重复上屏；
//! 2. 拼接 UTF-16 代理对（高代理 `0xD800..=0xDBFF` + 低代理 `0xDC00..=0xDFFF`）防生僻字丢失；
//! 3. 单源消费 `VK_RETURN`（忽略紧随其后的 `WM_CHAR('\r')`），彻底消除按一次 Enter 双插两行；
//! 4. 支持完整编辑操作：`Ctrl+A/C/V/X`、`Ctrl+Backspace`、`Tab`、上下跨行导航、`Shift+方向键/Home/End` 扩选、
//!    650ms 合并撤销 (`update_element_coalesced`) 且编辑态 `Ctrl+Z/Y` 保活不踢出编辑态；
//! 5. 点击文本框内部精确定位光标、拖划选区、双击选词、三击全选，不再把用户直接踢出编辑态；
//! 6. 统一 `commit_inline_text_edit`：非空同步 DirectWrite 布局尺寸（选区右边界软换行与底边回推），
//!    空框走 `remove_element_silent` 静默清除绝不污染 Undo。

use std::cell::Cell;
use std::ffi::c_void;

use t3k_capture_markup::{
    MarkupElement, MarkupTool, PointI, TextRasterStyle, measure_char_advances, measure_text_layout,
};
use t3k_graphics::RectI;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::Ime::{
    CFS_POINT, COMPOSITIONFORM, GCS_RESULTSTR, ImmGetCompositionStringW, ImmGetContext,
    ImmReleaseContext, ImmSetCompositionWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB,
    VK_UP,
};

use crate::capture::capture_overlay::{CaptureOverlayMultiMonitor, InlineTextEditState};
use crate::capture::live_window::hud_renderer::copy_text_to_clipboard;
use crate::native_win::now_epoch_ms;

const CF_UNICODETEXT_FMT: u32 = 13;

thread_local! {
    /// UTF-16 高代理暂存（等待紧随的低代理拼成完整 Unicode 标量值）。
    static PENDING_HIGH_SURROGATE: Cell<Option<u16>> = const { Cell::new(None) };
    /// 刚刚通过 `WM_IME_COMPOSITION(GCS_RESULTSTR)` 直接消费的结果串长度，用于抑制重复 `WM_IME_CHAR`。
    static IME_RESULT_CONSUMED_EPOCH: Cell<u64> = const { Cell::new(0) };
}

/// 清空线程局部 UTF-16 代理对暂存（切换编辑框或退场时调用）。
pub fn reset_ime_transient_state() {
    PENDING_HIGH_SURROGATE.with(|c| c.set(None));
}

/// 判定近期是否已由 `GCS_RESULTSTR` 消费上屏，用于吞掉冗余 `WM_IME_CHAR` 防止双份上屏。
pub fn should_suppress_ime_char() -> bool {
    let ts = IME_RESULT_CONSUMED_EPOCH.with(|c| c.get());
    ts != 0 && now_epoch_ms().saturating_sub(ts) <= 80
}

/// 读取剪贴板纯文本（`CF_UNICODETEXT`），规范化 `\r\n` -> `\n`。
pub fn read_text_from_clipboard() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT_FMT).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let mut out = None;
        if let Ok(handle) = GetClipboardData(CF_UNICODETEXT_FMT)
            && !handle.0.is_null()
        {
            let hmem = windows::Win32::Foundation::HGLOBAL(handle.0);
            let ptr = GlobalLock(hmem) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 65536 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                out = Some(text);
                let _ = GlobalUnlock(hmem);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// 根据图元样式构造 `TextRasterStyle` 供 DirectWrite 精准测算字形行宽与光标位置。
fn element_to_raster_style(elem: &MarkupElement) -> TextRasterStyle {
    let dpi = elem.dpi_scale.clamp(1.0, 4.0);
    TextRasterStyle {
        font_family: elem.font_family.clone(),
        font_size: (elem.font_size.clamp(10.0, 144.0) * dpi).max(11.8),
        bold: elem.font_bold,
        italic: elem.font_italic,
        underline: elem.font_underline,
        align: elem.text_align,
        color: elem.color,
        max_width: if elem.has_custom_text_width && elem.text_max_width > 16.0 {
            elem.text_max_width
        } else {
            0.0
        },
        outline: elem.text_outline,
        outline_color: elem.text_outline_color,
        outline_thickness: elem.outline_thickness * dpi,
        shadow: elem.text_shadow,
    }
}

/// 同步更新文本框图元的 `end_pt`（按 DirectWrite 实测宽高，选区右界自动软换行与底边回推）。
pub fn sync_text_element_bounds(elem: &mut MarkupElement, selection_bounds: Option<RectI>) {
    if !matches!(elem.tool, MarkupTool::Text | MarkupTool::CurvedText) {
        return;
    }
    let dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let pad_x = (8.0 * dpi).round() as i32;
    let pad_y = (6.0 * dpi).round() as i32;
    if let Some(sel) = selection_bounds
        && !elem.has_custom_text_width
    {
        let avail_w = (sel.right - elem.start_pt.x - pad_x).max((64.0 * dpi) as i32);
        elem.text_max_width = avail_w as f32;
    }
    let style = element_to_raster_style(elem);
    let sample = if elem.text.is_empty() { " " } else { elem.text.as_str() };
    let metrics = measure_text_layout(sample, &style);
    let min_w = (96.0 * dpi).round() as i32;
    let min_h = (elem.font_size.clamp(10.0, 144.0) * dpi * 1.35).round() as i32;
    let target_w = if elem.has_custom_text_width && elem.text_max_width > 16.0 {
        (elem.text_max_width.ceil() as i32).max(min_w)
    } else {
        (metrics.width.ceil() as i32 + pad_x * 2).max(min_w)
    };
    let target_h = (metrics.height.ceil() as i32 + pad_y * 2).max(min_h);

    // 若底边越出选区底部，自动向上回推起点保持输入完整可见
    if let Some(sel) = selection_bounds
        && elem.start_pt.y + target_h > sel.bottom
    {
        let overflow = elem.start_pt.y + target_h - sel.bottom;
        let max_up = (elem.start_pt.y - sel.top).max(0);
        let shift = overflow.min(max_up);
        if shift > 0 {
            elem.start_pt.y -= shift;
        }
    }
    elem.end_pt = PointI::new(elem.start_pt.x + target_w, elem.start_pt.y + target_h);
}

/// 计算当前编辑中文本框光标在虚拟屏幕坐标系中的 `(x, y)`，供 `ImmSetCompositionWindow` 候选框精准跟随。
pub fn compute_inline_caret_screen_pos(
    ov: &CaptureOverlayMultiMonitor,
) -> Option<(i32, i32)> {
    if let Some(ref inline) = ov.inline_text_edit
        && let Some(elem) = ov
            .document
            .elements()
            .iter()
            .find(|e| e.id == inline.element_id)
    {
        let dpi = elem.dpi_scale.clamp(1.0, 4.0);
        let line_h = (elem.font_size.clamp(10.0, 144.0) * dpi * 1.35).max(16.0);
        let chars: Vec<char> = elem.text.chars().collect();
        let caret = inline.caret_pos.min(chars.len());
        let prefix: String = chars[..caret].iter().collect();
        let line_idx = prefix.matches('\n').count();
        let cur_line = prefix.rsplit('\n').next().unwrap_or("");
        let style = element_to_raster_style(elem);
        let x_off = if cur_line.is_empty() {
            0.0
        } else {
            let line_chars: Vec<char> = cur_line.chars().collect();
            measure_char_advances(&line_chars, &style)
                .last()
                .copied()
                .unwrap_or(0.0)
        };
        let cx = elem.start_pt.x + (x_off.round() as i32) + (6.0 * dpi) as i32;
        let cy = elem.start_pt.y + ((line_idx as f32 + 1.0) * line_h).round() as i32;
        return Some((cx, cy));
    }
    if let Some(ref tr) = ov.text_replace_session
        && let Some(rc) = tr.editing_rect
    {
        return Some((rc.left + 8, rc.bottom + 4));
    }
    None
}

/// 获取当前活跃编辑文本框（内联标注文本框或原位改字框）在虚拟屏幕坐标系下的外接矩形，用于精准局部脏区重绘（#110）。
pub fn active_inline_text_box_screen(ov: &CaptureOverlayMultiMonitor) -> Option<RectI> {
    if let Some(ref inline) = ov.inline_text_edit
        && let Some(elem) = ov
            .document
            .elements()
            .iter()
            .find(|e| e.id == inline.element_id)
    {
        return Some(t3k_capture_markup::element_selection_box(elem));
    }
    if let Some(ref tr) = ov.text_replace_session
        && let Some(rc) = tr.editing_rect
    {
        return Some(rc);
    }
    None
}

/// 纯计算：获取当前编辑光标在覆盖层窗口客户区中的 `(x, y)`，无任何 Win32 调用，可安全在锁内执行。
pub fn compute_ime_composition_client_point(
    ov: &CaptureOverlayMultiMonitor,
) -> Option<(i32, i32)> {
    let (sx, sy) = compute_inline_caret_screen_pos(ov)?;
    let client_x = (sx - ov.virtual_bounds.left).clamp(0, ov.virtual_bounds.width().max(1));
    let client_y = (sy - ov.virtual_bounds.top).clamp(0, ov.virtual_bounds.height().max(1));
    Some((client_x, client_y))
}

/// 纯 Win32：将 IME 候选框定位到指定客户区坐标（**必须在释放全部全局互斥锁与 `RefCell` 借用后调用**，
/// 因为 `ImmSetCompositionWindow` 在真机 Windows IME 下会同线程同步重入派发 `WM_IME_NOTIFY (0x0282)`）。
pub fn apply_ime_composition_window(hwnd: HWND, client_pt: (i32, i32)) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return;
        }
        let form = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT {
                x: client_pt.0,
                y: client_pt.1,
            },
            rcArea: Default::default(),
        };
        let _ = ImmSetCompositionWindow(himc, &form);
        let _ = ImmReleaseContext(hwnd, himc);
    }
}

/// 将 Win32 IME 候选框精确锚定到当前编辑光标的窗口客户区坐标（仅限未持全局锁上下文调用）。
#[allow(dead_code)]
pub fn sync_ime_composition_window(hwnd: HWND, ov: &CaptureOverlayMultiMonitor) {
    if let Some(pt) = compute_ime_composition_client_point(ov) {
        apply_ime_composition_window(hwnd, pt);
    }
}

/// 纯 Win32 锁外提取 `WM_IME_COMPOSITION(GCS_RESULTSTR)` 完整 UTF-16 结果串。
pub fn read_ime_composition_result_string(hwnd: HWND, lparam: isize) -> Option<String> {
    if hwnd.0.is_null() || ((lparam as u32) & GCS_RESULTSTR.0) == 0 {
        return None;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0);
        let extracted = if bytes > 0 {
            let mut buf = vec![0u16; (bytes as usize) / 2];
            let read = ImmGetCompositionStringW(
                himc,
                GCS_RESULTSTR,
                Some(buf.as_mut_ptr() as *mut c_void),
                bytes as u32,
            );
            if read > 0 {
                let u16_len = ((read as usize) / 2).min(buf.len());
                Some(String::from_utf16_lossy(&buf[..u16_len]))
            } else {
                None
            }
        } else {
            None
        };
        let _ = ImmReleaseContext(hwnd, himc);
        extracted.filter(|s| !s.is_empty())
    }
}

/// 将已提取的 `GCS_RESULTSTR` 文本写入当前活跃文本编辑器，并标记抑制紧随的重复 `WM_IME_CHAR`。
pub fn apply_ime_composition_result_text(
    ov: &mut CaptureOverlayMultiMonitor,
    text: &str,
) -> bool {
    if text.is_empty() {
        return false;
    }
    IME_RESULT_CONSUMED_EPOCH.with(|c| c.set(now_epoch_ms()));
    insert_text_at_active_editor(ov, text)
}

/// 处理 `WM_IME_COMPOSITION`（兼容单测/无锁路径）。
#[allow(dead_code)]
pub fn handle_ime_composition_message(
    hwnd: HWND,
    lparam: isize,
    ov: &mut CaptureOverlayMultiMonitor,
) -> bool {
    sync_ime_composition_window(hwnd, ov);
    let Some(text) = read_ime_composition_result_string(hwnd, lparam) else {
        return false;
    };
    apply_ime_composition_result_text(ov, &text)
}

/// 规范化选区区间 `(min, max)`。
#[inline]
fn normalized_sel(sel: Option<(usize, usize)>, len: usize) -> Option<(usize, usize)> {
    let (a, b) = sel?;
    let lo = a.min(b).min(len);
    let hi = a.max(b).min(len);
    (lo < hi).then_some((lo, hi))
}

/// 在当前活跃文本编辑器（内联标注文本或原位改字草稿）光标处插入任意字符串（自动替换选区）。
pub fn insert_text_at_active_editor(ov: &mut CaptureOverlayMultiMonitor, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if ov.active_tool == Some(MarkupTool::TextReplace)
        && let Some(ref mut sess) = ov.text_replace_session
        && sess.active_index.is_some()
    {
        for ch in text.chars() {
            if ch != '\r' && ch != '\n' {
                sess.draft_text.push(ch);
            }
        }
        return true;
    }
    let Some(inline) = ov.inline_text_edit.clone() else {
        return false;
    };
    let Some(mut elem) = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == inline.element_id)
        .cloned()
    else {
        return false;
    };

    let mut chars: Vec<char> = elem.text.chars().collect();
    let insert_chars: Vec<char> = text.chars().collect();
    let new_caret = if let Some((lo, hi)) = normalized_sel(inline.sel_range, chars.len()) {
        chars.splice(lo..hi, insert_chars.iter().copied());
        lo + insert_chars.len()
    } else {
        let pos = inline.caret_pos.min(chars.len());
        chars.splice(pos..pos, insert_chars.iter().copied());
        pos + insert_chars.len()
    };
    elem.text = chars.into_iter().collect();
    let sel_rect = crate::capture::live_window::input_handler::current_selection_rect(ov);
    sync_text_element_bounds(&mut elem, sel_rect);
    ov.document
        .update_element_coalesced(inline.element_id, elem, now_epoch_ms(), 650);
    if let Some(ref mut st) = ov.inline_text_edit {
        st.caret_pos = new_caret;
        st.sel_range = None;
        st.blink_start_ms = now_epoch_ms();
    }
    true
}

/// 处理 `WM_CHAR` 字符输入（自动拼接 UTF-16 代理对，单源忽略 `\r` 避免与 `VK_RETURN` 双插两行）。
pub fn handle_inline_text_char(ov: &mut CaptureOverlayMultiMonitor, ch_u32: u32) -> bool {
    // 1. UTF-16 高/低代理对拼接
    if (0xD800..=0xDBFF).contains(&ch_u32) {
        PENDING_HIGH_SURROGATE.with(|c| c.set(Some(ch_u32 as u16)));
        return false;
    }
    let ch = if (0xDC00..=0xDFFF).contains(&ch_u32) {
        let hi = PENDING_HIGH_SURROGATE.with(|c| c.replace(None));
        let Some(hi_u16) = hi else {
            return false;
        };
        let pair = [hi_u16, ch_u32 as u16];
        let mut iter = char::decode_utf16(pair);
        match iter.next() {
            Some(Ok(c)) => c,
            _ => return false,
        }
    } else {
        PENDING_HIGH_SURROGATE.with(|c| c.set(None));
        let Some(c) = char::from_u32(ch_u32) else {
            return false;
        };
        c
    };

    // 2. 控制字符与 `\r`/`\n`：换行已在 `WM_KEYDOWN(VK_RETURN)` 单源处理，此处严格过滤防双插两行！
    if ch.is_control() {
        return false;
    }
    let mut s = [0u8; 4];
    let slice = ch.encode_utf8(&mut s);
    insert_text_at_active_editor(ov, slice)
}

/// 统一提交并退出当前内联文本编辑态：空框静默删除绝不污染 Undo 栈（[4.5] / [4.12]）。
pub fn commit_inline_text_edit(ov: &mut CaptureOverlayMultiMonitor) -> bool {
    reset_ime_transient_state();
    let Some(inline) = ov.inline_text_edit.take() else {
        return false;
    };
    let is_empty = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == inline.element_id)
        .is_some_and(|e| e.text.trim().is_empty());
    if is_empty {
        let _ = ov.document.remove_element_silent(inline.element_id);
        if ov.selected_element_id == Some(inline.element_id) {
            ov.selected_element_id = None;
        }
    } else if let Some(mut elem) = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == inline.element_id)
        .cloned()
    {
        let sel_rect = crate::capture::live_window::input_handler::current_selection_rect(ov);
        sync_text_element_bounds(&mut elem, sel_rect);
        ov.document.update_element_silent(inline.element_id, elem);
    }
    true
}

/// 计算点击坐标 `(pt.0, pt.1)` 对应文本框内的精确字符索引（用于点击定位光标与鼠标划选）。
pub fn hit_test_text_char_index(elem: &MarkupElement, pt: (i32, i32)) -> usize {
    let dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let pad_x = 6.0 * dpi;
    let pad_y = 4.0 * dpi;
    let line_h = (elem.font_size.clamp(10.0, 144.0) * dpi * 1.35).max(16.0);
    let local_x = (pt.0 - elem.start_pt.x) as f32 - pad_x;
    let local_y = (pt.1 - elem.start_pt.y) as f32 - pad_y;
    let lines: Vec<&str> = elem.text.split('\n').collect();
    if lines.is_empty() {
        return 0;
    }
    let target_line = ((local_y / line_h).floor() as isize)
        .clamp(0, lines.len().saturating_sub(1) as isize) as usize;
    let mut base_char_idx = 0usize;
    for l in &lines[..target_line] {
        base_char_idx += l.chars().count() + 1;
    }
    let line_str = lines[target_line];
    if line_str.is_empty() || local_x <= 0.0 {
        return base_char_idx;
    }
    let style = element_to_raster_style(elem);
    let line_chars: Vec<char> = line_str.chars().collect();
    let advances = measure_char_advances(&line_chars, &style);
    if advances.is_empty() {
        return base_char_idx + line_str.chars().count();
    }
    let mut prev = 0.0f32;
    for (i, &edge) in advances.iter().enumerate() {
        let mid = (prev + edge) * 0.5;
        if local_x < mid {
            return base_char_idx + i;
        }
        prev = edge;
    }
    base_char_idx + advances.len()
}

/// 计算指定光标位置上下跨行后的字符索引。
fn move_caret_vertical(text: &str, caret: usize, delta_line: isize) -> usize {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() <= 1 {
        return if delta_line < 0 { 0 } else { text.chars().count() };
    }
    let mut line_starts = Vec::with_capacity(lines.len());
    let mut acc = 0usize;
    for l in &lines {
        line_starts.push(acc);
        acc += l.chars().count() + 1;
    }
    let mut cur_line = lines.len() - 1;
    for (i, &start) in line_starts.iter().enumerate() {
        let end = start + lines[i].chars().count();
        if caret <= end {
            cur_line = i;
            break;
        }
    }
    let col = caret.saturating_sub(line_starts[cur_line]);
    let target_line = (cur_line as isize + delta_line)
        .clamp(0, (lines.len() - 1) as isize) as usize;
    let target_col = col.min(lines[target_line].chars().count());
    line_starts[target_line] + target_col
}

/// 内联文本编辑器完整键盘分发（含 `Ctrl+A/C/V/X`、`Ctrl+Backspace`、`Tab`、上下行、`Shift` 扩选与保活 Undo/Redo）。
pub fn handle_inline_text_key_down(
    ov: &mut CaptureOverlayMultiMonitor,
    vk: u16,
    ctrl: bool,
    shift: bool,
) -> bool {
    let Some(inline) = ov.inline_text_edit.clone() else {
        return false;
    };

    if vk == VK_ESCAPE.0 {
        commit_inline_text_edit(ov);
        return true;
    }

    if vk == VK_RETURN.0 {
        if ctrl {
            commit_inline_text_edit(ov);
            return true;
        }
        insert_text_at_active_editor(ov, "\n");
        return true;
    }

    if vk == VK_TAB.0 && !ctrl {
        insert_text_at_active_editor(ov, "    ");
        return true;
    }

    let Some(mut elem) = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == inline.element_id)
        .cloned()
    else {
        ov.inline_text_edit = None;
        return true;
    };
    let chars: Vec<char> = elem.text.chars().collect();
    let len = chars.len();
    let cur_caret = inline.caret_pos.min(len);
    let sel_norm = normalized_sel(inline.sel_range, len);

    // Ctrl+A 全选
    if ctrl && vk == b'A' as u16 {
        if let Some(ref mut st) = ov.inline_text_edit {
            st.caret_pos = len;
            st.sel_range = (len > 0).then_some((0, len));
            st.blink_start_ms = now_epoch_ms();
        }
        return true;
    }

    // Ctrl+C 复制
    if ctrl && vk == b'C' as u16 {
        let copied: String = if let Some((lo, hi)) = sel_norm {
            chars[lo..hi].iter().collect()
        } else {
            elem.text.clone()
        };
        if !copied.is_empty() {
            let _ = copy_text_to_clipboard(&copied);
        }
        return true;
    }

    // Ctrl+X 剪切
    if ctrl && vk == b'X' as u16 {
        let (lo, hi) = sel_norm.unwrap_or((0, len));
        if lo < hi {
            let cut: String = chars[lo..hi].iter().collect();
            let _ = copy_text_to_clipboard(&cut);
            let mut next = chars;
            next.drain(lo..hi);
            elem.text = next.into_iter().collect();
            let sel_rect = crate::capture::live_window::input_handler::current_selection_rect(ov);
            sync_text_element_bounds(&mut elem, sel_rect);
            ov.document.update_element(inline.element_id, elem);
            if let Some(ref mut st) = ov.inline_text_edit {
                st.caret_pos = lo;
                st.sel_range = None;
                st.blink_start_ms = now_epoch_ms();
            }
        }
        return true;
    }

    // Ctrl+V 粘贴
    if ctrl && vk == b'V' as u16 {
        if let Some(clip) = read_text_from_clipboard()
            && !clip.is_empty()
        {
            insert_text_at_active_editor(ov, &clip);
        }
        return true;
    }

    // Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z：编辑态撤销/重做保活，不踢出编辑态！
    if ctrl && (vk == b'Z' as u16 || vk == b'Y' as u16) {
        let ok = if vk == b'Z' as u16 && !shift {
            ov.document.undo()
        } else {
            ov.document.redo()
        };
        if ok {
            if let Some(cur) = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == inline.element_id)
            {
                let new_len = cur.text.chars().count();
                if let Some(ref mut st) = ov.inline_text_edit {
                    st.caret_pos = st.caret_pos.min(new_len);
                    st.sel_range = None;
                    st.blink_start_ms = now_epoch_ms();
                }
            } else {
                ov.inline_text_edit = None;
            }
        }
        return true;
    }

    // Backspace / Ctrl+Backspace
    if vk == VK_BACK.0 {
        let mut next = chars;
        let new_caret = if let Some((lo, hi)) = sel_norm {
            next.drain(lo..hi);
            lo
        } else if cur_caret > 0 {
            let del_from = if ctrl {
                let mut i = cur_caret;
                while i > 0 && next[i - 1].is_whitespace() {
                    i -= 1;
                }
                while i > 0 && !next[i - 1].is_whitespace() {
                    i -= 1;
                }
                i
            } else {
                cur_caret - 1
            };
            next.drain(del_from..cur_caret);
            del_from
        } else {
            return true;
        };
        elem.text = next.into_iter().collect();
        let sel_rect = crate::capture::live_window::input_handler::current_selection_rect(ov);
        sync_text_element_bounds(&mut elem, sel_rect);
        ov.document
            .update_element_coalesced(inline.element_id, elem, now_epoch_ms(), 650);
        if let Some(ref mut st) = ov.inline_text_edit {
            st.caret_pos = new_caret;
            st.sel_range = None;
            st.blink_start_ms = now_epoch_ms();
        }
        return true;
    }

    // Delete
    if vk == VK_DELETE.0 {
        let mut next = chars;
        let new_caret = if let Some((lo, hi)) = sel_norm {
            next.drain(lo..hi);
            lo
        } else if cur_caret < next.len() {
            next.remove(cur_caret);
            cur_caret
        } else {
            return true;
        };
        elem.text = next.into_iter().collect();
        let sel_rect = crate::capture::live_window::input_handler::current_selection_rect(ov);
        sync_text_element_bounds(&mut elem, sel_rect);
        ov.document
            .update_element_coalesced(inline.element_id, elem, now_epoch_ms(), 650);
        if let Some(ref mut st) = ov.inline_text_edit {
            st.caret_pos = new_caret;
            st.sel_range = None;
            st.blink_start_ms = now_epoch_ms();
        }
        return true;
    }

    // 方向键 / Home / End（含 Shift 扩选与上下跨行）
    if matches!(
        vk,
        x if x == VK_LEFT.0
            || x == VK_RIGHT.0
            || x == VK_UP.0
            || x == VK_DOWN.0
            || x == VK_HOME.0
            || x == VK_END.0
    ) {
        let target = match vk {
            x if x == VK_LEFT.0 => {
                if !shift && let Some((lo, _)) = sel_norm {
                    lo
                } else {
                    cur_caret.saturating_sub(1)
                }
            }
            x if x == VK_RIGHT.0 => {
                if !shift && let Some((_, hi)) = sel_norm {
                    hi
                } else {
                    (cur_caret + 1).min(len)
                }
            }
            x if x == VK_UP.0 => move_caret_vertical(&elem.text, cur_caret, -1),
            x if x == VK_DOWN.0 => move_caret_vertical(&elem.text, cur_caret, 1),
            x if x == VK_HOME.0 => 0,
            _ => len,
        };
        if let Some(ref mut st) = ov.inline_text_edit {
            if shift {
                let anchor = st
                    .sel_range
                    .map(|(a, b)| if a == cur_caret { b } else { a })
                    .unwrap_or(cur_caret);
                st.sel_range = (anchor != target).then_some((anchor, target));
            } else {
                st.sel_range = None;
            }
            st.caret_pos = target;
            st.blink_start_ms = now_epoch_ms();
        }
        return true;
    }

    // 其余普通字符键与中文 IME `VK_PROCESSKEY` 交由后续 `WM_CHAR`/`WM_IME_COMPOSITION` 实际改字后再绘，
    // 此处返回 `false` 杜绝 `WM_KEYDOWN` 触发无意义的整屏前置重绘（#110）。
    false
}

/// 编辑态内点击文本内部精确定位光标（支持双击选词 / 三击全选）。
pub fn select_word_or_all_at_point(
    elem: &MarkupElement,
    pt: (i32, i32),
    click_count: u8,
) -> InlineTextEditState {
    let chars: Vec<char> = elem.text.chars().collect();
    let len = chars.len();
    let idx = hit_test_text_char_index(elem, pt).min(len);
    let now = now_epoch_ms();
    if click_count >= 3 {
        return InlineTextEditState {
            element_id: elem.id,
            caret_pos: len,
            sel_range: (len > 0).then_some((0, len)),
            blink_start_ms: now,
        };
    }
    if click_count == 2 && len > 0 {
        let probe = idx.min(len - 1);
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || (!c.is_ascii() && !c.is_whitespace());
        if is_word(chars[probe]) {
            let mut lo = probe;
            while lo > 0 && is_word(chars[lo - 1]) {
                lo -= 1;
            }
            let mut hi = probe + 1;
            while hi < len && is_word(chars[hi]) {
                hi += 1;
            }
            return InlineTextEditState {
                element_id: elem.id,
                caret_pos: hi,
                sel_range: Some((lo, hi)),
                blink_start_ms: now,
            };
        }
    }
    InlineTextEditState {
        element_id: elem.id,
        caret_pos: idx,
        sel_range: None,
        blink_start_ms: now,
    }
}
