//! 演播室单行内联文本编辑状态机 (`InlineTextEditState` — 对齐 `v1.7.25::StudioSingleLineEditor`)。
//!
//! 支持 `#107` 鼠标点击定位、拖拽框选（含越过文本框左右边界防消失钳位）、
//! `Shift` 方向扩选、`Ctrl+A/C/X/V` 与选区局部替换。

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::InlineEditTarget;

#[derive(Debug, Clone, Default)]
pub(crate) struct InlineTextEditState {
    pub target: InlineEditTarget,
    pub buffer: String,
    pub cursor_chars: usize,
    pub sel_anchor: usize,
    pub mouse_selecting: bool,
}

impl InlineTextEditState {
    pub fn start(&mut self, target: InlineEditTarget, initial: String) {
        let len = initial.chars().count();
        self.target = target;
        self.buffer = initial;
        self.cursor_chars = len;
        self.sel_anchor = len;
        self.mouse_selecting = false;
    }

    pub fn cancel(&mut self) {
        self.target = InlineEditTarget::None;
        self.buffer.clear();
        self.cursor_chars = 0;
        self.sel_anchor = 0;
        self.mouse_selecting = false;
    }

    pub fn char_len(&self) -> usize {
        self.buffer.chars().count()
    }

    /// 返回按字符索引排序的非空选区 `(start, end)`；若无选区返回 `None`。
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let len = self.char_len();
        let a = self.sel_anchor.min(len);
        let b = self.cursor_chars.min(len);
        if a == b {
            None
        } else {
            Some((a.min(b), a.max(b)))
        }
    }

    /// 返回当前选区文本（若无选区返回空切片）。
    pub fn selected_text(&self) -> &str {
        let Some((lo, hi)) = self.selection_range() else {
            return "";
        };
        let b0 = self.byte_index_at_char(lo);
        let b1 = self.byte_index_at_char(hi);
        &self.buffer[b0..b1]
    }

    pub fn select_all(&mut self) {
        self.sel_anchor = 0;
        self.cursor_chars = self.char_len();
    }

    pub fn clear_selection(&mut self) {
        let pos = self.cursor_chars.min(self.char_len());
        self.cursor_chars = pos;
        self.sel_anchor = pos;
    }

    pub fn move_cursor(&mut self, next_pos: usize, extend_selection: bool) {
        let clamped = next_pos.min(self.char_len());
        self.cursor_chars = clamped;
        if !extend_selection {
            self.sel_anchor = clamped;
        }
    }

    /// 启动鼠标按压/拖拽框选：锚点锁定在落笔字符，松手前即使拖出框外也不丢失。
    pub fn begin_mouse_drag(&mut self, char_idx: usize) {
        let clamped = char_idx.min(self.char_len());
        self.sel_anchor = clamped;
        self.cursor_chars = clamped;
        self.mouse_selecting = true;
    }

    /// 鼠标移动更新框选终点：仅移动 `cursor_chars` 并钳位在 `[0, char_len]`，保持 `sel_anchor` 不变。
    pub fn update_mouse_drag(&mut self, char_idx: usize) {
        if !self.mouse_selecting {
            return;
        }
        self.cursor_chars = char_idx.min(self.char_len());
    }

    /// 结束鼠标拖拽（保留当前框选高亮区间，绝不因越界而清空文本或退出编辑态）。
    pub fn end_mouse_drag(&mut self) {
        self.mouse_selecting = false;
    }

    /// 删除当前选区并返回是否删除成功。
    pub fn delete_selection(&mut self) -> bool {
        let Some((lo, hi)) = self.selection_range() else {
            return false;
        };
        let b0 = self.byte_index_at_char(lo);
        let b1 = self.byte_index_at_char(hi);
        self.buffer.replace_range(b0..b1, "");
        self.cursor_chars = lo;
        self.sel_anchor = lo;
        true
    }

    fn byte_index_at_char(&self, char_idx: usize) -> usize {
        self.buffer
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.buffer.len())
    }

    /// 插入文本：若存在框选区则先局部替换选区再插入新字符。
    pub fn insert_str(&mut self, text: &str) {
        let _ = self.delete_selection();
        let cur_len = self.char_len();
        let avail = 120usize.saturating_sub(cur_len);
        if avail == 0 {
            return;
        }
        let clipped: String = text
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(avail)
            .collect();
        if clipped.is_empty() {
            return;
        }
        let pos = self.cursor_chars.min(cur_len);
        let byte_pos = self.byte_index_at_char(pos);
        self.buffer.insert_str(byte_pos, &clipped);
        let next = pos + clipped.chars().count();
        self.cursor_chars = next;
        self.sel_anchor = next;
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cur_len = self.char_len();
        let pos = self.cursor_chars.min(cur_len);
        if pos == 0 {
            return;
        }
        let b0 = self.byte_index_at_char(pos - 1);
        let b1 = self.byte_index_at_char(pos);
        self.buffer.replace_range(b0..b1, "");
        self.cursor_chars = pos - 1;
        self.sel_anchor = pos - 1;
    }

    pub fn delete_forward(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cur_len = self.char_len();
        let pos = self.cursor_chars.min(cur_len);
        if pos >= cur_len {
            return;
        }
        let b0 = self.byte_index_at_char(pos);
        let b1 = self.byte_index_at_char(pos + 1);
        self.buffer.replace_range(b0..b1, "");
        self.sel_anchor = pos;
    }
}

/// 根据单行输入框区域与光标 X 坐标估算字符索引（越出左右边界自动安全钳位至 `0..=char_len`）。
pub(crate) fn estimate_char_index_at_x(text: &str, box_rect: D2D_RECT_F, lx: f32) -> usize {
    let char_len = text.chars().count();
    if char_len == 0 {
        return 0;
    }
    let text_left = box_rect.left + 10.0;
    if lx <= text_left {
        return 0;
    }
    let mut acc_w = 0.0f32;
    for (idx, ch) in text.chars().enumerate() {
        let cw = if ch.is_ascii() { 7.2 } else { 12.2 };
        if lx < text_left + acc_w + cw * 0.5 {
            return idx;
        }
        acc_w += cw;
    }
    char_len
}

/// 计算选中字符区间在单行框内的水平像素偏移 `(x0, x1)`（用于绘制选区高亮背景）。
pub(crate) fn selection_pixel_span(
    text: &str,
    box_rect: D2D_RECT_F,
    sel_lo: usize,
    sel_hi: usize,
) -> (f32, f32) {
    let text_left = box_rect.left + 10.0;
    let max_right = (box_rect.right - 8.0).max(text_left);
    let mut x = text_left;
    let mut x0 = text_left;
    let mut x1 = text_left;
    for (idx, ch) in text.chars().enumerate() {
        if idx == sel_lo {
            x0 = x;
        }
        if idx == sel_hi {
            x1 = x;
            break;
        }
        x += if ch.is_ascii() { 7.2 } else { 12.2 };
    }
    if sel_hi >= text.chars().count() {
        x1 = x;
    }
    (x0.clamp(text_left, max_right), x1.clamp(text_left, max_right))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_text_edit_preserves_drag_selection_on_overshoot() {
        let mut st = InlineTextEditState::default();
        st.start(InlineEditTarget::ExportFilename, "Tools3000_Demo_Clip".to_string());
        let rect = D2D_RECT_F {
            left: 100.0,
            top: 50.0,
            right: 320.0,
            bottom: 80.0,
        };

        // 从第 5 个字符开始按下并向右侧拖拽，随后故意大幅拖出文本框左/右边界（overshoot）
        let anchor_idx = 5usize;
        st.begin_mouse_drag(anchor_idx);
        assert!(st.mouse_selecting);

        // 拖过右边界 (lx = 9999.0) -> 钳位到末尾，不取消编辑态、不清空文本
        let right_over = estimate_char_index_at_x(&st.buffer, rect, 9999.0);
        st.update_mouse_drag(right_over);
        assert_eq!(st.selection_range(), Some((5, st.char_len())));
        assert_eq!(st.selected_text(), "3000_Demo_Clip");

        // 反向拖过左边界 (lx = -500.0) -> 钳位到 0，sel_anchor 保持 5
        let left_over = estimate_char_index_at_x(&st.buffer, rect, -500.0);
        st.update_mouse_drag(left_over);
        assert_eq!(st.selection_range(), Some((0, 5)));
        assert_eq!(st.selected_text(), "Tools");

        st.end_mouse_drag();
        assert!(!st.mouse_selecting);
        assert_eq!(st.target, InlineEditTarget::ExportFilename);
        assert_eq!(st.selection_range(), Some((0, 5)));

        // 局部替换选区 "Tools" -> "MyApp"
        st.insert_str("MyApp");
        assert_eq!(st.buffer, "MyApp3000_Demo_Clip");
        assert_eq!(st.selection_range(), None);
        assert_eq!(st.cursor_chars, 5);
    }
}
