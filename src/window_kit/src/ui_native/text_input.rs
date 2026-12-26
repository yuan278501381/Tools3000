// ─────────────────────────────────────────────────────────────────────────────
// ui_native/text_input.rs — 纯 Rust Direct2D + DirectWrite + IMM32 单行文本输入框
//
// 完整支持：
//   - 占位符、530ms 闪烁光标、鼠标点击/拖拽/双击全选（基于 IDWriteTextLayout::HitTestPoint）
//   - 全套编辑快捷键（Left/Right/Home/End/Shift 扩选/Ctrl 跳词/Backspace/Delete/Ctrl+A/C/V/X）
//   - 完整 UTF-8 安全字符边界与 UTF-16 代理对合成（绝不切片 panic）
//   - 原生 IMM32 中文/日文/韩文输入法支持（WM_IME_STARTCOMPOSITION / WM_IME_COMPOSITION /
//     ImmSetCompositionWindow + ImmSetCandidateWindow 候选窗精准跟随光标 + 预编辑下划线渲染）
//   - 16 语种 RTL 阿拉伯语自动适配
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::geometry::clamp_finite_f32;
use crate::core::i18n::WindowKitLanguage;
use crate::core::win_utils::copy_text_to_clipboard;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::ui_native::theme::{with_alpha, ThemePalette};
use crate::ui_native::widgets::{fill_rect, RectF};
use std::ffi::c_void;
use std::time::Instant;
use windows::Foundation::Numerics::Vector2 as D2D_POINT_2F;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextLayout, DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow,
    ImmSetCompositionWindow, CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_POINT, COMPOSITIONFORM,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT,
};

const CF_UNICODETEXT_FMT: u32 = 13;
pub const CARET_BLINK_MS: u32 = 530;

/// 纯 Rust Direct2D + IMM32 单行文本输入框状态机
#[derive(Debug, Clone)]
pub struct NativeTextInput {
    pub text: String,
    pub cursor_byte: usize,
    pub anchor_byte: usize,
    pub scroll_x: f32,
    pub focused: bool,
    pub caret_visible: bool,
    pub last_blink_at: Instant,
    pub dragging_select: bool,
    pub ime_composing: bool,
    pub ime_comp_str: String,
    pub ime_comp_cursor_chars: usize,
    pub max_chars: usize,
    pending_high_surrogate: Option<u16>,
    last_caret_dip: (f32, f32),
}

impl Default for NativeTextInput {
    fn default() -> Self {
        Self::new(96)
    }
}

impl NativeTextInput {
    pub fn new(max_chars: usize) -> Self {
        Self {
            text: String::new(),
            cursor_byte: 0,
            anchor_byte: 0,
            scroll_x: 0.0,
            focused: false,
            caret_visible: true,
            last_blink_at: Instant::now(),
            dragging_select: false,
            ime_composing: false,
            ime_comp_str: String::new(),
            ime_comp_cursor_chars: 0,
            max_chars: max_chars.max(1),
            pending_high_surrogate: None,
            last_caret_dip: (0.0, 0.0),
        }
    }

    pub fn set_text_external(&mut self, next: &str) {
        if self.text == next {
            return;
        }
        self.text = next.chars().take(self.max_chars).collect();
        self.cursor_byte = self.text.len();
        self.anchor_byte = self.cursor_byte;
        self.ime_comp_str.clear();
        self.ime_composing = false;
        self.scroll_x = 0.0;
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        self.caret_visible = focused;
        self.last_blink_at = Instant::now();
        if !focused {
            self.dragging_select = false;
            self.ime_composing = false;
            self.ime_comp_str.clear();
            self.pending_high_surrogate = None;
        }
    }

    pub fn reset_caret_blink(&mut self) {
        self.caret_visible = true;
        self.last_blink_at = Instant::now();
    }

    pub fn tick_caret_blink(&mut self) -> bool {
        if !self.focused {
            return false;
        }
        if self.last_blink_at.elapsed().as_millis() >= CARET_BLINK_MS as u128 {
            self.caret_visible = !self.caret_visible;
            self.last_blink_at = Instant::now();
            return true;
        }
        false
    }

    #[inline]
    pub fn selection_range(&self) -> (usize, usize) {
        let a = self.clamp_boundary(self.anchor_byte);
        let b = self.clamp_boundary(self.cursor_byte);
        if a <= b { (a, b) } else { (b, a) }
    }

    #[inline]
    pub fn has_selection(&self) -> bool {
        let (s, e) = self.selection_range();
        s != e
    }

    fn clamp_boundary(&self, idx: usize) -> usize {
        let mut i = idx.min(self.text.len());
        while i > 0 && !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn prev_char_boundary(&self, byte_idx: usize) -> usize {
        let idx = self.clamp_boundary(byte_idx);
        if idx == 0 {
            return 0;
        }
        self.text[..idx]
            .char_indices()
            .next_back()
            .map(|(p, _)| p)
            .unwrap_or(0)
    }

    fn next_char_boundary(&self, byte_idx: usize) -> usize {
        let idx = self.clamp_boundary(byte_idx);
        if idx >= self.text.len() {
            return self.text.len();
        }
        self.text[idx..]
            .chars()
            .next()
            .map(|c| idx + c.len_utf8())
            .unwrap_or(self.text.len())
    }

    fn prev_word_boundary(&self, byte_idx: usize) -> usize {
        let mut i = self.clamp_boundary(byte_idx);
        while i > 0 {
            let p = self.prev_char_boundary(i);
            let ch = self.text[p..i].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() {
                break;
            }
            i = p;
        }
        while i > 0 {
            let p = self.prev_char_boundary(i);
            let ch = self.text[p..i].chars().next().unwrap_or(' ');
            if ch.is_whitespace() {
                break;
            }
            i = p;
        }
        i
    }

    fn next_word_boundary(&self, byte_idx: usize) -> usize {
        let mut i = self.clamp_boundary(byte_idx);
        let len = self.text.len();
        while i < len {
            let n = self.next_char_boundary(i);
            let ch = self.text[i..n].chars().next().unwrap_or(' ');
            if ch.is_whitespace() {
                break;
            }
            i = n;
        }
        while i < len {
            let n = self.next_char_boundary(i);
            let ch = self.text[i..n].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() {
                break;
            }
            i = n;
        }
        i
    }

    pub fn select_all(&mut self) {
        self.anchor_byte = 0;
        self.cursor_byte = self.text.len();
        self.reset_caret_blink();
    }

    pub fn delete_selection(&mut self) -> bool {
        let (s, e) = self.selection_range();
        if s == e {
            return false;
        }
        self.text.replace_range(s..e, "");
        self.cursor_byte = s;
        self.anchor_byte = s;
        self.reset_caret_blink();
        true
    }

    pub fn insert_str(&mut self, incoming: &str) -> bool {
        let sanitized: String = incoming
            .chars()
            .filter(|&c| !c.is_control() && c != '\r' && c != '\n')
            .collect();
        if sanitized.is_empty() {
            return false;
        }
        self.delete_selection();
        let existing_chars = self.text.chars().count();
        let remain = self.max_chars.saturating_sub(existing_chars);
        if remain == 0 {
            return false;
        }
        let to_insert: String = sanitized.chars().take(remain).collect();
        if to_insert.is_empty() {
            return false;
        }
        let pos = self.clamp_boundary(self.cursor_byte);
        self.text.insert_str(pos, &to_insert);
        self.cursor_byte = pos + to_insert.len();
        self.anchor_byte = self.cursor_byte;
        self.reset_caret_blink();
        true
    }

    pub fn backspace(&mut self, by_word: bool) -> bool {
        if self.delete_selection() {
            return true;
        }
        let cur = self.clamp_boundary(self.cursor_byte);
        if cur == 0 {
            return false;
        }
        let target = if by_word {
            self.prev_word_boundary(cur)
        } else {
            self.prev_char_boundary(cur)
        };
        self.text.replace_range(target..cur, "");
        self.cursor_byte = target;
        self.anchor_byte = target;
        self.reset_caret_blink();
        true
    }

    pub fn delete_forward(&mut self, by_word: bool) -> bool {
        if self.delete_selection() {
            return true;
        }
        let cur = self.clamp_boundary(self.cursor_byte);
        if cur >= self.text.len() {
            return false;
        }
        let target = if by_word {
            self.next_word_boundary(cur)
        } else {
            self.next_char_boundary(cur)
        };
        self.text.replace_range(cur..target, "");
        self.anchor_byte = cur;
        self.reset_caret_blink();
        true
    }

    pub fn move_left(&mut self, shift: bool, ctrl: bool) {
        if !shift && self.has_selection() {
            let (s, _) = self.selection_range();
            self.cursor_byte = s;
            self.anchor_byte = s;
        } else {
            let cur = self.clamp_boundary(self.cursor_byte);
            self.cursor_byte = if ctrl {
                self.prev_word_boundary(cur)
            } else {
                self.prev_char_boundary(cur)
            };
            if !shift {
                self.anchor_byte = self.cursor_byte;
            }
        }
        self.reset_caret_blink();
    }

    pub fn move_right(&mut self, shift: bool, ctrl: bool) {
        if !shift && self.has_selection() {
            let (_, e) = self.selection_range();
            self.cursor_byte = e;
            self.anchor_byte = e;
        } else {
            let cur = self.clamp_boundary(self.cursor_byte);
            self.cursor_byte = if ctrl {
                self.next_word_boundary(cur)
            } else {
                self.next_char_boundary(cur)
            };
            if !shift {
                self.anchor_byte = self.cursor_byte;
            }
        }
        self.reset_caret_blink();
    }

    pub fn move_home(&mut self, shift: bool) {
        self.cursor_byte = 0;
        if !shift {
            self.anchor_byte = 0;
        }
        self.reset_caret_blink();
    }

    pub fn move_end(&mut self, shift: bool) {
        self.cursor_byte = self.text.len();
        if !shift {
            self.anchor_byte = self.cursor_byte;
        }
        self.reset_caret_blink();
    }

    /// 处理 `WM_CHAR`（完整支持 UTF-16 代理对合成）；返回 `true` 表示文本内容变化
    pub fn handle_wm_char(&mut self, code_unit: u16) -> bool {
        if !self.focused {
            return false;
        }
        // 高代理 (0xD800..=0xDBFF)
        if (0xD800..=0xDBFF).contains(&code_unit) {
            self.pending_high_surrogate = Some(code_unit);
            return false;
        }
        // 低代理 (0xDC00..=0xDFFF)
        if (0xDC00..=0xDFFF).contains(&code_unit) {
            if let Some(high) = self.pending_high_surrogate.take() {
                if let Some(Ok(ch)) = std::char::decode_utf16([high, code_unit]).next() {
                    let mut buf = [0u8; 4];
                    return self.insert_str(ch.encode_utf8(&mut buf));
                }
            }
            return false;
        }
        self.pending_high_surrogate = None;
        if code_unit < 0x20 || code_unit == 0x7F {
            return false;
        }
        let ctrl_down = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
        if ctrl_down {
            return false;
        }
        if let Some(ch) = char::from_u32(code_unit as u32) {
            let mut buf = [0u8; 4];
            return self.insert_str(ch.encode_utf8(&mut buf));
        }
        false
    }

    /// 处理常规编辑 `WM_KEYDOWN`；返回 `(handled, text_changed)`
    pub fn handle_wm_keydown(&mut self, vk: u16) -> (bool, bool) {
        if !self.focused {
            return (false, false);
        }
        let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };

        if ctrl {
            match vk {
                0x41 /* 'A' */ => {
                    self.select_all();
                    return (true, false);
                }
                0x43 /* 'C' */ => {
                    let (s, e) = self.selection_range();
                    if s != e {
                        let _ = copy_text_to_clipboard(&self.text[s..e]);
                    }
                    return (true, false);
                }
                0x58 /* 'X' */ => {
                    let (s, e) = self.selection_range();
                    if s != e {
                        let _ = copy_text_to_clipboard(&self.text[s..e]);
                        let changed = self.delete_selection();
                        return (true, changed);
                    }
                    return (true, false);
                }
                0x56 /* 'V' */ => {
                    if let Some(clip) = read_clipboard_text() {
                        let changed = self.insert_str(&clip);
                        return (true, changed);
                    }
                    return (true, false);
                }
                _ => {}
            }
        }

        match vk {
            x if x == VK_LEFT.0 => {
                self.move_left(shift, ctrl);
                (true, false)
            }
            x if x == VK_RIGHT.0 => {
                self.move_right(shift, ctrl);
                (true, false)
            }
            x if x == VK_HOME.0 => {
                self.move_home(shift);
                (true, false)
            }
            x if x == VK_END.0 => {
                self.move_end(shift);
                (true, false)
            }
            x if x == VK_BACK.0 => (true, self.backspace(ctrl)),
            x if x == VK_DELETE.0 => (true, self.delete_forward(ctrl)),
            _ => (false, false),
        }
    }

    /// 处理 `WM_IME_STARTCOMPOSITION`：更新系统输入法候选框位置至输入框光标处
    pub fn handle_ime_start_composition(&mut self, hwnd: HWND, dpi_scale: f32) {
        self.ime_composing = true;
        self.ime_comp_str.clear();
        self.ime_comp_cursor_chars = 0;
        self.update_ime_window_position(hwnd, dpi_scale);
    }

    /// 处理 `WM_IME_COMPOSITION`：更新预编辑串并提交最终中文上屏文本；返回 `text_changed`
    pub fn handle_ime_composition(
        &mut self,
        hwnd: HWND,
        _wparam: WPARAM,
        lparam: LPARAM,
        dpi_scale: f32,
    ) -> bool {
        let flags = lparam.0 as u32;
        let mut changed = false;
        unsafe {
            let himc = ImmGetContext(hwnd);
            if !himc.is_invalid() {
                if (flags & GCS_RESULTSTR.0) != 0 {
                    if let Some(res) = read_imm_string(himc, GCS_RESULTSTR) {
                        self.ime_comp_str.clear();
                        self.ime_comp_cursor_chars = 0;
                        if self.insert_str(&res) {
                            changed = true;
                        }
                    }
                }
                if (flags & GCS_COMPSTR.0) != 0 {
                    self.ime_comp_str = read_imm_string(himc, GCS_COMPSTR).unwrap_or_default();
                    self.ime_composing = !self.ime_comp_str.is_empty();
                    if (flags & GCS_CURSORPOS.0) != 0 {
                        let pos = ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0);
                        self.ime_comp_cursor_chars = if pos > 0 { pos as usize } else { 0 };
                    } else {
                        self.ime_comp_cursor_chars = self.ime_comp_str.chars().count();
                    }
                }
                let _ = ImmReleaseContext(hwnd, himc);
            }
        }
        self.update_ime_window_position(hwnd, dpi_scale);
        changed
    }

    /// 处理 `WM_IME_ENDCOMPOSITION`
    pub fn handle_ime_end_composition(&mut self) {
        self.ime_composing = false;
        self.ime_comp_str.clear();
        self.ime_comp_cursor_chars = 0;
    }

    /// 将 Windows IMM32 候选窗与组合窗定位至输入框当前光标物理像素坐标下方
    pub fn update_ime_window_position(&self, hwnd: HWND, dpi_scale: f32) {
        if hwnd.0.is_null() {
            return;
        }
        let s = dpi_scale.max(1.0);
        let pt = POINT {
            x: (self.last_caret_dip.0 * s).round() as i32,
            y: (self.last_caret_dip.1 * s).round() as i32,
        };
        unsafe {
            let himc = ImmGetContext(hwnd);
            if !himc.is_invalid() {
                let comp = COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ptCurrentPos: pt,
                    rcArea: Default::default(),
                };
                let _ = ImmSetCompositionWindow(himc, &comp);
                let cand = CANDIDATEFORM {
                    dwIndex: 0,
                    dwStyle: CFS_CANDIDATEPOS,
                    ptCurrentPos: POINT {
                        x: pt.x,
                        y: pt.y + (22.0 * s).round() as i32,
                    },
                    rcArea: Default::default(),
                };
                let _ = ImmSetCandidateWindow(himc, &cand);
                let _ = ImmReleaseContext(hwnd, himc);
            }
        }
    }

    /// 鼠标按下命中文本字符偏移（支持 Shift 扩选与拖拽划选）
    pub fn handle_mouse_down(
        &mut self,
        gfx: &SharedGraphics,
        rect: RectF,
        mouse_x: f32,
        lang: WindowKitLanguage,
        font_size: f32,
        shift: bool,
    ) {
        self.set_focused(true);
        let byte_pos = self.hit_test_byte_offset(gfx, rect, mouse_x, lang, font_size);
        self.cursor_byte = byte_pos;
        if !shift {
            self.anchor_byte = byte_pos;
        }
        self.dragging_select = true;
        self.reset_caret_blink();
    }

    pub fn handle_mouse_move(
        &mut self,
        gfx: &SharedGraphics,
        rect: RectF,
        mouse_x: f32,
        lang: WindowKitLanguage,
        font_size: f32,
    ) -> bool {
        if !self.dragging_select {
            return false;
        }
        let next = self.hit_test_byte_offset(gfx, rect, mouse_x, lang, font_size);
        if next != self.cursor_byte {
            self.cursor_byte = next;
            self.reset_caret_blink();
            return true;
        }
        false
    }

    pub fn handle_mouse_up(&mut self) {
        self.dragging_select = false;
    }

    fn build_layout(
        &self,
        gfx: &SharedGraphics,
        display_text: &str,
        lang: WindowKitLanguage,
        font_size: f32,
        rect_h: f32,
    ) -> Option<(IDWriteTextLayout, Vec<u16>)> {
        let fmt = gfx
            .ui_text_format_styled(
                lang,
                font_size,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                false,
            )
            .ok()?;
        let wide: Vec<u16> = display_text.encode_utf16().collect();
        let layout = unsafe {
            gfx.dwrite_factory
                .CreateTextLayout(&wide, &fmt, 16384.0, rect_h.max(16.0))
                .ok()?
        };
        Some((layout, wide))
    }

    fn hit_test_byte_offset(
        &self,
        gfx: &SharedGraphics,
        rect: RectF,
        mouse_x: f32,
        lang: WindowKitLanguage,
        font_size: f32,
    ) -> usize {
        if self.text.is_empty() {
            return 0;
        }
        let Some((layout, _)) = self.build_layout(gfx, &self.text, lang, font_size, rect.h) else {
            return self.text.len();
        };
        let local_x = mouse_x - rect.x + self.scroll_x;
        let mut is_trailing = windows::core::BOOL(0);
        let mut is_inside = windows::core::BOOL(0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        let ok = unsafe {
            layout
                .HitTestPoint(
                    local_x,
                    rect.h * 0.5,
                    &mut is_trailing,
                    &mut is_inside,
                    &mut metrics,
                )
                .is_ok()
        };
        if !ok {
            return self.text.len();
        }
        let utf16_idx = metrics.textPosition as usize
            + if is_trailing.as_bool() {
                metrics.length as usize
            } else {
                0
            };
        utf16_offset_to_utf8_byte(&self.text, utf16_idx)
    }

    /// 绘制单行文本输入框（自动裁剪、横向随光标滚动、选区高亮、IME 预编辑下划线与闪烁光标）
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gfx: &SharedGraphics,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        rect: RectF,
        placeholder: &str,
        lang: WindowKitLanguage,
        font_size: f32,
        pal: &ThemePalette,
    ) {
        if rect.w <= 4.0 || rect.h <= 4.0 {
            return;
        }
        let is_rtl = lang.is_rtl();
        let cur = self.clamp_boundary(self.cursor_byte);

        // 组合包含 IME 预编辑串的显示文本
        let (display, comp_range_utf16, caret_utf16) = if !self.ime_comp_str.is_empty() {
            let mut s = String::with_capacity(self.text.len() + self.ime_comp_str.len());
            s.push_str(&self.text[..cur]);
            let comp_start = s.encode_utf16().count();
            s.push_str(&self.ime_comp_str);
            let comp_end = s.encode_utf16().count();
            s.push_str(&self.text[cur..]);
            let comp_caret_prefix: String = self
                .ime_comp_str
                .chars()
                .take(self.ime_comp_cursor_chars)
                .collect();
            let caret_pos = comp_start + comp_caret_prefix.encode_utf16().count();
            (s, Some((comp_start, comp_end)), caret_pos)
        } else {
            let caret_pos = self.text[..cur].encode_utf16().count();
            (self.text.clone(), None, caret_pos)
        };

        // 空串展示占位符
        if display.is_empty() {
            self.scroll_x = 0.0;
            let caret_x = if is_rtl { rect.right() - 2.0 } else { rect.x + 1.0 };
            self.last_caret_dip = (caret_x, rect.y + 2.0);
            if !placeholder.is_empty() {
                crate::ui_native::widgets::draw_text(
                    gfx,
                    rt,
                    brush,
                    placeholder,
                    rect,
                    lang,
                    font_size,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    pal.text_muted,
                    false,
                    true,
                );
            }
            if self.focused && self.caret_visible {
                let caret_h = (font_size * 1.25).min(rect.h - 6.0).max(12.0);
                let cy = rect.y + (rect.h - caret_h) * 0.5;
                fill_rect(rt, brush, RectF::new(caret_x, cy, 1.5, caret_h), pal.accent);
            }
            return;
        }

        let Some((layout, _)) = self.build_layout(gfx, &display, lang, font_size, rect.h) else {
            return;
        };

        let mut caret_local_x = 0.0_f32;
        let mut dummy_y = 0.0_f32;
        let mut htm = DWRITE_HIT_TEST_METRICS::default();
        let _ = unsafe {
            layout.HitTestTextPosition(
                caret_utf16 as u32,
                false,
                &mut caret_local_x,
                &mut dummy_y,
                &mut htm,
            )
        };

        let mut text_metrics = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { layout.GetMetrics(&mut text_metrics) };
        let content_w = text_metrics
            .widthIncludingTrailingWhitespace
            .max(text_metrics.width);

        // 根据光标位置自动平移横向视口，确保光标永不出框
        let visible_w = (rect.w - 4.0).max(12.0);
        if content_w <= visible_w {
            self.scroll_x = 0.0;
        } else {
            if caret_local_x - self.scroll_x > visible_w - 4.0 {
                self.scroll_x = caret_local_x - (visible_w - 4.0);
            } else if caret_local_x - self.scroll_x < 4.0 {
                self.scroll_x = (caret_local_x - 4.0).max(0.0);
            }
            self.scroll_x = clamp_finite_f32(self.scroll_x, 0.0, (content_w - visible_w).max(0.0));
        }

        let draw_origin_x = if is_rtl && content_w < rect.w {
            rect.right() - content_w
        } else {
            rect.x - self.scroll_x
        };
        let caret_draw_x = clamp_finite_f32(draw_origin_x + caret_local_x, rect.x, rect.right() - 2.0);
        self.last_caret_dip = (caret_draw_x, rect.y + 2.0);

        unsafe {
            rt.PushAxisAlignedClip(&rect.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            // 1. 绘制选区背景
            if self.focused && self.has_selection() && comp_range_utf16.is_none() {
                let (sb, eb) = self.selection_range();
                let s16 = self.text[..sb].encode_utf16().count() as u32;
                let e16 = self.text[..eb].encode_utf16().count() as u32;
                let mut sx = 0.0_f32;
                let mut sy = 0.0_f32;
                let mut ex = 0.0_f32;
                let mut ey = 0.0_f32;
                let mut m1 = DWRITE_HIT_TEST_METRICS::default();
                let mut m2 = DWRITE_HIT_TEST_METRICS::default();
                if layout
                    .HitTestTextPosition(s16, false, &mut sx, &mut sy, &mut m1)
                    .is_ok()
                    && layout
                        .HitTestTextPosition(e16, false, &mut ex, &mut ey, &mut m2)
                        .is_ok()
                {
                    let sel_l = draw_origin_x + sx.min(ex);
                    let sel_r = draw_origin_x + sx.max(ex);
                    let sel_h = (font_size * 1.3).min(rect.h - 4.0).max(14.0);
                    let sel_y = rect.y + (rect.h - sel_h) * 0.5;
                    fill_rect(
                        rt,
                        brush,
                        RectF::new(sel_l, sel_y, (sel_r - sel_l).max(2.0), sel_h),
                        with_alpha(pal.accent, 0.30),
                    );
                }
            }

            // 2. 绘制文字本体
            brush.SetColor(&pal.text_primary);
            rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: draw_origin_x,
                    y: rect.y,
                },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );

            // 3. 绘制 IME 预编辑组合串下划线
            if let Some((cs, ce)) = comp_range_utf16 {
                let mut x1 = 0.0_f32;
                let mut y1 = 0.0_f32;
                let mut x2 = 0.0_f32;
                let mut y2 = 0.0_f32;
                let mut m1 = DWRITE_HIT_TEST_METRICS::default();
                let mut m2 = DWRITE_HIT_TEST_METRICS::default();
                if layout
                    .HitTestTextPosition(cs as u32, false, &mut x1, &mut y1, &mut m1)
                    .is_ok()
                    && layout
                        .HitTestTextPosition(ce as u32, false, &mut x2, &mut y2, &mut m2)
                        .is_ok()
                {
                    let ul_l = draw_origin_x + x1.min(x2);
                    let ul_w = (x2 - x1).abs().max(4.0);
                    let ul_y = rect.y + rect.h * 0.5 + font_size * 0.62;
                    fill_rect(
                        rt,
                        brush,
                        RectF::new(ul_l, ul_y, ul_w, 1.5),
                        D2D1_COLOR_F {
                            a: 0.9,
                            ..pal.accent
                        },
                    );
                }
            }

            // 4. 绘制闪烁光标
            if self.focused && self.caret_visible {
                let caret_h = (font_size * 1.25).min(rect.h - 6.0).max(12.0);
                let cy = rect.y + (rect.h - caret_h) * 0.5;
                fill_rect(
                    rt,
                    brush,
                    RectF::new(caret_draw_x, cy, 1.5, caret_h),
                    pal.accent,
                );
            }

            rt.PopAxisAlignedClip();
        }
    }
}

fn utf16_offset_to_utf8_byte(s: &str, target_utf16: usize) -> usize {
    let mut u16_acc = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if u16_acc >= target_utf16 {
            return byte_idx;
        }
        u16_acc += ch.len_utf16();
    }
    s.len()
}

unsafe fn read_imm_string(
    himc: windows::Win32::UI::Input::Ime::HIMC,
    gcs: IME_COMPOSITION_STRING,
) -> Option<String> {
    let byte_len = unsafe { ImmGetCompositionStringW(himc, gcs, None, 0) };
    if byte_len <= 0 {
        return None;
    }
    let u16_len = (byte_len as usize) / 2;
    let mut buf = vec![0u16; u16_len];
    let copied = unsafe {
        ImmGetCompositionStringW(
            himc,
            gcs,
            Some(buf.as_mut_ptr() as *mut c_void),
            (buf.len() * 2) as u32,
        )
    };
    if copied <= 0 {
        return None;
    }
    let actual = ((copied as usize) / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..actual]))
}

fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT_FMT).ok()?;
            if handle.is_invalid() {
                return None;
            }
            let ptr = GlobalLock(windows::Win32::Foundation::HGLOBAL(handle.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 4096 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(handle.0));
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_multibyte_chinese_and_arabic_editing_without_panic() {
        let mut input = NativeTextInput::new(32);
        input.set_focused(true);
        assert!(input.insert_str("你好 Tools3000 مرحبا"));
        assert_eq!(input.text, "你好 Tools3000 مرحبا");
        assert!(input.backspace(false));
        assert!(input.text.ends_with("مرحب"));

        input.move_home(false);
        input.move_right(true, false); // 选中 "你"
        input.move_right(true, false); // 选中 "你好"
        assert!(input.has_selection());
        assert!(input.insert_str("世界"));
        assert!(input.text.starts_with("世界 Tools3000"));

        input.select_all();
        assert!(input.delete_selection());
        assert!(input.text.is_empty());
    }

    #[test]
    fn respects_max_chars_and_strips_newlines() {
        let mut input = NativeTextInput::new(6);
        input.set_focused(true);
        assert!(input.insert_str("ab\ncd\refgh"));
        assert_eq!(input.text, "abcdef");
        assert!(!input.insert_str("z"));
    }

    #[test]
    fn decodes_utf16_surrogate_pairs_cleanly() {
        let mut input = NativeTextInput::new(16);
        input.set_focused(true);
        // U+20000 CJK Extension B: high 0xD840, low 0xDC00
        assert!(!input.handle_wm_char(0xD840));
        assert!(input.handle_wm_char(0xDC00));
        assert_eq!(input.text, "\u{20000}");
    }
}
