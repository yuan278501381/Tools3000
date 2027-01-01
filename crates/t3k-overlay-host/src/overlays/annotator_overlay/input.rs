//! 屏幕实时画图鼠键交互、图元命中拖动与 IME 内联文本编辑器 (`annotator_overlay/input.rs`)。
//!
//! 职责边界：
//! - `InlineTextEditor`：UTF-8 字符索引安全编辑缓冲（插入/退格/Delete/Ctrl+Backspace/方向键/Home/End/
//!   Ctrl+A/选区/剪贴板/IME 组合串），100% 同步 `t3k_overlays::MAX_TEXT_CHARS`；
//! - 已有图元命中检测与拖动位移（`Text` 与全图形图元命中移动，松手原子提交至 128 步撤销重做栈）；
//! - `KeyboardPipeline` 消息中和（拦截 `SC_KEYMENU` / `SC_CONTEXTHELP` / `WM_HELP`）与动态 IME 开关；
//! - Win32 画布窗口与工具栏窗口的消息分发处理函数。

use std::ffi::c_void;
use std::sync::OnceLock;

use t3k_graphics::{RectI, rect_from_win32};
use t3k_overlays::screen_annotator::{MAX_TEXT_CHARS, normalize_pen_pressure_raw};
use t3k_overlays::{
    ANNOTATOR_COLOR_PALETTE, AnnotatorMode, AnnotatorPoint, AnnotatorStroke, AnnotatorTextEditor,
    AnnotatorTool, CompositionDisplaySnapshot, constrain_shape_endpoint, hit_test_stroke_point,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{
    CFS_EXCLUDE, CFS_POINT, CANDIDATEFORM, COMPOSITIONFORM, GCS_COMPSTR, GCS_RESULTSTR, HIMC,
    IACE_CHILDREN, IACE_DEFAULT, ImmAssociateContext, ImmAssociateContextEx, ImmGetCompositionStringW,
    ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ADD, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F9, VK_HOME, VK_LEFT,
    VK_MENU, VK_OEM_4, VK_OEM_6, VK_OEM_MINUS, VK_OEM_PLUS, VK_PROCESSKEY, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetMessageExtraInfo, GetWindowRect, HTCLIENT, HTTRANSPARENT,
    IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, MA_NOACTIVATE, SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE, SWP_NOSIZE, SetCursor,
    SetWindowPos, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_HELP, WM_IME_CHAR, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER,
};
use windows::core::{PCSTR, PCWSTR};

use crate::native_win::now_epoch_ms;
use crate::overlays::annotator_overlay::render::{ActiveTextEditorView, AnnotatorBoardMode};
use crate::overlays::annotator_overlay::toolbar::{
    ToolbarItemKind, hit_test_toolbar_item,
};
use crate::overlays::annotator_overlay::{ScreenAnnotatorHostOverlay, global_screen_annotator};

pub(crate) const TIMER_CARET_BLINK_ID: usize = 0x7301;
pub(crate) const TIMER_LASER_FADE_ID: usize = 0x7302;
pub(crate) const CARET_BLINK_MS: u64 = 530;

const WM_POINTERUPDATE_RAW: u32 = 0x0245;
const WM_POINTERDOWN_RAW: u32 = 0x0246;
const WM_POINTERUP_RAW: u32 = 0x0247;
const PEN_MASK_PRESSURE: u32 = 0x0000_0001;
const PEN_FLAG_ERASER: u32 = 0x0000_0004;
const MI_WP_SIGNATURE_MASK: usize = 0xFFFF_FF00;
const MI_WP_SIGNATURE: usize = 0xFF51_5700;

#[inline]
fn is_synthesized_pen_mouse_message() -> bool {
    let extra = unsafe { GetMessageExtraInfo() }.0 as usize;
    (extra & MI_WP_SIGNATURE_MASK) == MI_WP_SIGNATURE
}

#[repr(C)]
#[derive(Default)]
struct PointerInfoRaw {
    pointer_type: u32,
    pointer_id: u32,
    frame_id: u32,
    pointer_flags: u32,
    source_device: usize,
    hwnd_target: usize,
    pt_pixel_location: POINT,
    pt_himetric_location: POINT,
    pt_pixel_location_raw: POINT,
    pt_himetric_location_raw: POINT,
    dw_time: u32,
    history_count: u32,
    input_data: i32,
    dw_key_states: u32,
    performance_count: u64,
    button_change_type: i32,
}

#[repr(C)]
#[derive(Default)]
struct PointerPenInfoRaw {
    pointer_info: PointerInfoRaw,
    pen_flags: u32,
    pen_mask: u32,
    pressure: u32,
    rotation: u32,
    tilt_x: i32,
    tilt_y: i32,
}

type GetPointerPenInfoFn = unsafe extern "system" fn(u32, *mut PointerPenInfoRaw) -> i32;

fn load_get_pointer_pen_info() -> Option<GetPointerPenInfoFn> {
    static CACHE: OnceLock<Option<usize>> = OnceLock::new();
    let addr = *CACHE.get_or_init(|| unsafe {
        let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let Ok(hmod) = GetModuleHandleW(PCWSTR(user32.as_ptr())) else {
            return None;
        };
        GetProcAddress(hmod, PCSTR(c"GetPointerPenInfo".as_ptr().cast())).map(|f| f as usize)
    });
    addr.map(|a| unsafe { std::mem::transmute::<usize, GetPointerPenInfoFn>(a) })
}

fn try_query_pointer_pen_info(wparam: WPARAM) -> Option<(Option<f32>, bool)> {
    let func = load_get_pointer_pen_info()?;
    let pointer_id = (wparam.0 & 0xFFFF) as u32;
    let mut info = PointerPenInfoRaw::default();
    let ok = unsafe { func(pointer_id, &mut info) };
    if ok != 0 {
        let pressure = if (info.pen_mask & PEN_MASK_PRESSURE) != 0 {
            Some(normalize_pen_pressure_raw(info.pressure))
        } else {
            None
        };
        let is_eraser = (info.pen_flags & PEN_FLAG_ERASER) != 0;
        Some((pressure, is_eraser))
    } else {
        None
    }
}

/// 完整内联文本备注编辑缓冲（兼容 IME 组合串、选区与多行方向移动）。
#[derive(Debug, Clone, Default)]
pub struct InlineTextEditor {
    chars: Vec<char>,
    caret: usize,
    anchor: usize,
    ime_composition: String,
    preferred_col: Option<usize>,
}

impl InlineTextEditor {
    pub fn new(initial: &str) -> Self {
        let cleaned = AnnotatorTextEditor::normalize_newlines(initial);
        let chars: Vec<char> = cleaned.chars().take(MAX_TEXT_CHARS).collect();
        let len = chars.len();
        Self {
            chars,
            caret: len,
            anchor: len,
            ime_composition: String::new(),
            preferred_col: None,
        }
    }

    #[allow(dead_code)]
    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn is_whitespace_only(&self) -> bool {
        self.chars
            .iter()
            .all(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
    }

    pub fn selection_range(&self) -> (usize, usize) {
        if self.caret <= self.anchor {
            (self.caret, self.anchor)
        } else {
            (self.anchor, self.caret)
        }
    }

    pub fn set_caret(&mut self, pos: usize, extend_selection: bool) {
        let clamped = pos.min(self.chars.len());
        self.caret = clamped;
        if !extend_selection {
            self.anchor = clamped;
        }
        self.preferred_col = None;
    }

    pub fn insert_text(&mut self, raw: &str) -> bool {
        let clean = AnnotatorTextEditor::normalize_newlines(raw);
        let (start, end) = self.selection_range();
        let selected_len = end - start;
        let remaining = MAX_TEXT_CHARS.saturating_sub(self.chars.len() - selected_len);
        let clipped: Vec<char> = clean.chars().take(remaining).collect();
        if clipped.is_empty() && selected_len == 0 {
            return false;
        }
        let inserted = clipped.len();
        self.chars.splice(start..end, clipped);
        self.caret = start + inserted;
        self.anchor = self.caret;
        self.preferred_col = None;
        true
    }

    pub fn backspace(&mut self, by_word: bool) -> bool {
        let (start, end) = self.selection_range();
        if start < end {
            self.chars.drain(start..end);
            self.caret = start;
            self.anchor = start;
            self.preferred_col = None;
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        if by_word {
            let mut pos = self.caret;
            while pos > 0 && self.chars[pos - 1].is_whitespace() {
                pos -= 1;
            }
            while pos > 0 && !self.chars[pos - 1].is_whitespace() {
                pos -= 1;
            }
            self.chars.drain(pos..self.caret);
            self.caret = pos;
            self.anchor = pos;
            self.preferred_col = None;
            return true;
        }
        self.caret -= 1;
        self.chars.remove(self.caret);
        self.anchor = self.caret;
        self.preferred_col = None;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        let (start, end) = self.selection_range();
        if start < end {
            self.chars.drain(start..end);
            self.caret = start;
            self.anchor = start;
            self.preferred_col = None;
            return true;
        }
        if self.caret >= self.chars.len() {
            return false;
        }
        self.chars.remove(self.caret);
        self.preferred_col = None;
        true
    }

    pub fn delete_word_forward(&mut self) -> bool {
        let (start, end) = self.selection_range();
        if start < end {
            self.chars.drain(start..end);
            self.caret = start;
            self.anchor = start;
            self.preferred_col = None;
            return true;
        }
        if self.caret >= self.chars.len() {
            return false;
        }
        let mut pos = self.caret;
        while pos < self.chars.len() && self.chars[pos].is_whitespace() {
            pos += 1;
        }
        while pos < self.chars.len() && !self.chars[pos].is_whitespace() {
            pos += 1;
        }
        self.chars.drain(self.caret..pos);
        self.anchor = self.caret;
        self.preferred_col = None;
        true
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.preferred_col = None;
        let mut pos = self.caret;
        while pos > 0 && self.chars[pos - 1].is_whitespace() {
            pos -= 1;
        }
        while pos > 0 && !self.chars[pos - 1].is_whitespace() {
            pos -= 1;
        }
        self.set_caret(pos, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.preferred_col = None;
        let mut pos = self.caret;
        while pos < self.chars.len() && !self.chars[pos].is_whitespace() {
            pos += 1;
        }
        while pos < self.chars.len() && self.chars[pos].is_whitespace() {
            pos += 1;
        }
        self.set_caret(pos, extend);
    }

    pub fn select_word_at(&mut self, pos: usize) {
        let len = self.chars.len();
        if len == 0 {
            return;
        }
        let idx = pos.min(len.saturating_sub(1));
        let is_ws = self.chars[idx].is_whitespace();
        let mut start = idx;
        while start > 0 && self.chars[start - 1].is_whitespace() == is_ws {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < len && self.chars[end].is_whitespace() == is_ws {
            end += 1;
        }
        self.anchor = start;
        self.caret = end;
        self.preferred_col = None;
    }

    pub fn move_left(&mut self, extend: bool) {
        self.preferred_col = None;
        if !extend {
            let (start, end) = self.selection_range();
            if start < end {
                self.caret = start;
                self.anchor = start;
                return;
            }
        }
        if self.caret > 0 {
            self.caret -= 1;
        }
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        self.preferred_col = None;
        if !extend {
            let (start, end) = self.selection_range();
            if start < end {
                self.caret = end;
                self.anchor = end;
                return;
            }
        }
        if self.caret < self.chars.len() {
            self.caret += 1;
        }
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// 跨多行换行符 (`\n`) 垂直移动文本光标并记忆目标列偏移（对齐 C++ `moveCaretVertical`）。
    pub fn move_vertical(&mut self, delta_lines: i32, extend: bool) {
        if delta_lines == 0 {
            return;
        }
        let mut line_start = self.caret.min(self.chars.len());
        while line_start > 0 && self.chars[line_start - 1] != '\n' {
            line_start -= 1;
        }
        let current_col = self.caret.min(self.chars.len()) - line_start;
        let target_col = self.preferred_col.unwrap_or(current_col);
        self.preferred_col = Some(target_col);

        let next_pos = if delta_lines < 0 {
            if line_start == 0 {
                0
            } else {
                let prev_end = line_start - 1;
                let mut prev_start = prev_end;
                while prev_start > 0 && self.chars[prev_start - 1] != '\n' {
                    prev_start -= 1;
                }
                let prev_len = prev_end - prev_start;
                prev_start + target_col.min(prev_len)
            }
        } else {
            let mut line_end = self.caret.min(self.chars.len());
            while line_end < self.chars.len() && self.chars[line_end] != '\n' {
                line_end += 1;
            }
            if line_end >= self.chars.len() {
                self.chars.len()
            } else {
                let next_start = line_end + 1;
                let mut next_end = next_start;
                while next_end < self.chars.len() && self.chars[next_end] != '\n' {
                    next_end += 1;
                }
                let next_len = next_end - next_start;
                next_start + target_col.min(next_len)
            }
        };

        self.caret = next_pos;
        if !extend {
            self.anchor = next_pos;
        }
    }

    pub fn move_home(&mut self, extend: bool) {
        let mut pos = self.caret;
        while pos > 0 && self.chars[pos - 1] != '\n' {
            pos -= 1;
        }
        self.set_caret(pos, extend);
    }

    pub fn move_end(&mut self, extend: bool) {
        let mut pos = self.caret;
        while pos < self.chars.len() && self.chars[pos] != '\n' {
            pos += 1;
        }
        self.set_caret(pos, extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.chars.len();
        self.preferred_col = None;
    }

    pub fn selected_text(&self) -> String {
        let (s, e) = self.selection_range();
        self.chars[s..e].iter().collect()
    }

    pub fn set_ime_composition(&mut self, comp: &str) {
        self.ime_composition = comp.to_string();
    }

    pub fn clear_ime_composition(&mut self) {
        self.ime_composition.clear();
    }

    pub fn composition_display(&self) -> CompositionDisplaySnapshot {
        let (start, end) = self.selection_range();
        if self.ime_composition.is_empty() {
            return CompositionDisplaySnapshot {
                display_text: self.text(),
                comp_start_chars: self.caret,
                comp_len_chars: 0,
                caret_chars: self.caret,
            };
        }
        let comp_len = self.ime_composition.chars().count();
        let mut display = String::new();
        for ch in &self.chars[..start] {
            display.push(*ch);
        }
        display.push_str(&self.ime_composition);
        for ch in &self.chars[end..] {
            display.push(*ch);
        }
        CompositionDisplaySnapshot {
            display_text: display,
            comp_start_chars: start,
            comp_len_chars: comp_len,
            caret_chars: start + comp_len,
        }
    }

    pub fn to_render_view(
        &self,
        origin: AnnotatorPoint,
        color: t3k_graphics::ColorF,
        font_size: f32,
        caret_visible: bool,
    ) -> ActiveTextEditorView {
        let snap = self.composition_display();
        let (sel_start, sel_end) = self.selection_range();
        ActiveTextEditorView {
            origin,
            display_text: snap.display_text,
            comp_start_chars: snap.comp_start_chars,
            comp_len_chars: snap.comp_len_chars,
            caret_chars: snap.caret_chars,
            sel_start_chars: sel_start,
            sel_end_chars: sel_end,
            color,
            font_size,
            caret_visible,
        }
    }
}

/// 自顶向下查找点命中的最顶层文本图元 ID。
pub fn find_topmost_hit_text_stroke(
    strokes: &[AnnotatorStroke],
    x: f32,
    y: f32,
    pad: f32,
) -> Option<u64> {
    strokes
        .iter()
        .rev()
        .find(|s| s.tool == AnnotatorTool::Text && hit_test_stroke_point(s, x, y, pad))
        .map(|s| s.id)
}

/// 自顶向下查找点命中的最顶层任意图元 ID（支持图形与文本命中拖动）。
pub fn find_topmost_hit_any_stroke(
    strokes: &[AnnotatorStroke],
    x: f32,
    y: f32,
    radius: f32,
) -> Option<u64> {
    strokes
        .iter()
        .rev()
        .find(|s| hit_test_stroke_point(s, x, y, radius))
        .map(|s| s.id)
}

/// 将整个图元按 `(dx, dy)` 整体平移，返回平移后的副本。
pub fn translate_stroke(stroke: &AnnotatorStroke, dx: f32, dy: f32) -> AnnotatorStroke {
    let mut moved = stroke.clone();
    for pt in &mut moved.points {
        pt.x += dx;
        pt.y += dy;
    }
    moved
}

/// 判定屏幕坐标是否落在可见工具栏区域（画布 `WM_NCHITTEST` 返回 `HTTRANSPARENT` 镂空让路）。
#[inline]
pub const fn should_treat_canvas_point_as_toolbar_hole(
    toolbar_visible: bool,
    toolbar_rect: RectI,
    screen_x: i32,
    screen_y: i32,
) -> bool {
    toolbar_visible
        && toolbar_rect.right > toolbar_rect.left
        && toolbar_rect.bottom > toolbar_rect.top
        && screen_x >= toolbar_rect.left
        && screen_x < toolbar_rect.right
        && screen_y >= toolbar_rect.top
        && screen_y < toolbar_rect.bottom
}

#[inline]
fn is_shift_down() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) & (0x8000u16 as i16)) != 0 }
}

#[inline]
fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) & (0x8000u16 as i16)) != 0 }
}

#[inline]
fn is_alt_down() -> bool {
    unsafe { (GetKeyState(VK_MENU.0 as i32) & (0x8000u16 as i16)) != 0 }
}

#[inline]
fn lparam_xy(lp: LPARAM) -> (f32, f32) {
    let x = (lp.0 as i32 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 as i32 >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}

#[inline]
fn wheel_delta_from_wparam(wp: WPARAM) -> i32 {
    ((wp.0 >> 16) as u16 as i16) as i32
}

/// `KeyboardPipeline` 消息中和：拦截 Alt 系统菜单 (`SC_KEYMENU`) 与帮助弹窗 (`SC_CONTEXTHELP` / `WM_HELP`)。
pub fn filter_annotator_keyboard_pipeline(
    _hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
) -> bool {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP
        }
        WM_HELP => true,
        _ => false,
    }
}

/// 动态启用或解绑画布 IME 上下文（非文本态彻底关闭 IME，保单键热键 0 吞键）。
pub fn sync_window_ime_enabled(hwnd: HWND, enabled: bool) {
    if hwnd.is_invalid() || hwnd.0.is_null() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        if enabled {
            let _ = ImmAssociateContextEx(hwnd, HIMC::default(), IACE_DEFAULT | IACE_CHILDREN);
        } else {
            let _ = ImmAssociateContext(hwnd, HIMC::default());
        }
    }
}

pub fn sync_text_ime_candidate_pos(hwnd: HWND, x: i32, y: i32, line_h: i32) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return;
        }
        let bot_y = y + line_h + 4;
        let cf = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT { x, y: bot_y },
            rcArea: RECT::default(),
        };
        let _ = ImmSetCompositionWindow(himc, &cf);
        let cand = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT { x, y: bot_y },
            rcArea: RECT {
                left: x,
                top: y,
                right: x + 2,
                bottom: bot_y,
            },
        };
        let _ = ImmSetCandidateWindow(himc, &cand);
        let _ = ImmReleaseContext(hwnd, himc);
    }
}

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let hglobal = std::mem::transmute::<
                windows::Win32::Foundation::HANDLE,
                windows::Win32::Foundation::HGLOBAL,
            >(h);
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                let wptr = ptr as *const u16;
                let mut len = 0usize;
                while *wptr.add(len) != 0 && len < MAX_TEXT_CHARS {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(wptr, len);
                out = Some(String::from_utf16_lossy(slice));
                let _ = GlobalUnlock(hglobal);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

fn write_clipboard_text(hwnd: HWND, text: &str) {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            return;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(Some(hwnd)).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return;
        }
        let _ = EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0))).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        let _ = CloseClipboard();
    }
}

fn clamp_origin_to_bounds(x: i32, y: i32, win_w: i32, win_h: i32, bounds: RectI) -> (i32, i32) {
    let max_x = (bounds.right - win_w).max(bounds.left);
    let max_y = (bounds.bottom - win_h).max(bounds.top);
    (x.clamp(bounds.left, max_x), y.clamp(bounds.top, max_y))
}

/// 画布窗口消息处理函数 (`Tools3000_ScreenAnnotatorOverlay`)。
pub unsafe extern "system" fn annotator_canvas_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if filter_annotator_keyboard_pipeline(hwnd, msg, wparam, lparam) {
        return LRESULT(0);
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => {
            if let Ok(g) = global_screen_annotator().try_lock() {
                if g.effective_mode() == AnnotatorMode::Passthrough {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                if g.toolbar_hwnd_raw != 0 {
                    let th = HWND(g.toolbar_hwnd_raw as *mut c_void);
                    if unsafe { IsWindow(Some(th)).as_bool() && IsWindowVisible(th).as_bool() } {
                        let mut trc = RECT::default();
                        if unsafe { GetWindowRect(th, &mut trc).is_ok() } {
                            let (sx, sy) = lparam_xy(lparam);
                            if should_treat_canvas_point_as_toolbar_hole(
                                true,
                                rect_from_win32(trc),
                                sx as i32,
                                sy as i32,
                            ) {
                                return LRESULT(HTTRANSPARENT as isize);
                            }
                        }
                    }
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_SETCURSOR => {
            if let Ok(g) = global_screen_annotator().try_lock()
                && g.effective_mode() == AnnotatorMode::Drawing
            {
                let cur_id = if g.active_tool == AnnotatorTool::Text && !g.laser_active {
                    if !g.is_editing_text && (g.dragging_stroke_id.is_some() || g.hovered_text_id.is_some())
                    {
                        IDC_SIZEALL
                    } else {
                        IDC_IBEAM
                    }
                } else if g.dragging_stroke_id.is_some() {
                    IDC_SIZEALL
                } else {
                    IDC_CROSS
                };
                if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                if wparam.0 == TIMER_CARET_BLINK_ID && g.is_editing_text {
                    let _ = g.render_canvas();
                } else if wparam.0 == TIMER_LASER_FADE_ID {
                    let _ = g.tick_animations(now_epoch_ms());
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let (mx, my) = lparam_xy(lparam);
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.effective_mode() != AnnotatorMode::Drawing {
                    return LRESULT(0);
                }
                if g.is_editing_text {
                    if let Some(box_rc) = g.active_text_box_rect()
                        && mx >= box_rc.left
                        && mx <= box_rc.right
                        && my >= box_rc.top
                        && my <= box_rc.bottom
                    {
                        if let Some(pos) = g.hit_test_active_text_char_index(mx, my) {
                            g.text_editor.select_word_at(pos);
                        } else {
                            g.text_editor.select_all();
                        }
                        g.text_caret_blink_ms = now_epoch_ms();
                        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                        let _ = g.render_canvas();
                        return LRESULT(0);
                    }
                    g.commit_active_text_edit(true);
                    sync_window_ime_enabled(hwnd, false);
                }
                if let Some(tid) = find_topmost_hit_text_stroke(g.inner.document().strokes(), mx, my, 6.0) {
                    g.begin_reedit_text_stroke_at(tid, Some((mx, my)));
                    sync_window_ime_enabled(hwnd, true);
                    let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                    sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                    let _ = g.render_canvas();
                    let _ = g.render_toolbar();
                }
            }
            LRESULT(0)
        }
        WM_POINTERDOWN_RAW | WM_POINTERUPDATE_RAW => {
            let pen_info = try_query_pointer_pen_info(wparam);
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.last_pen_pointer_ms = now_epoch_ms();
                if let Some((pressure, is_eraser)) = pen_info {
                    g.active_pen_pressure = pressure;
                    if is_eraser {
                        if g.active_tool != AnnotatorTool::Eraser {
                            g.pen_eraser_saved_tool = Some(g.active_tool);
                            g.active_tool = AnnotatorTool::Eraser;
                            g.inner.set_active_tool(AnnotatorTool::Eraser);
                            let _ = g.render_toolbar();
                        }
                    } else if let Some(saved) = g.pen_eraser_saved_tool.take() {
                        g.active_tool = saved;
                        g.inner.set_active_tool(saved);
                        let _ = g.render_toolbar();
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_POINTERUP_RAW => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.active_pen_pressure = None;
                if let Some(saved) = g.pen_eraser_saved_tool.take() {
                    g.active_tool = saved;
                    g.inner.set_active_tool(saved);
                    let _ = g.render_toolbar();
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            let (mx, my) = lparam_xy(lparam);
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.effective_mode() != AnnotatorMode::Drawing {
                    return LRESULT(0);
                }
                if is_synthesized_pen_mouse_message()
                    && g.active_stroke_doc.is_some()
                    && now_epoch_ms().saturating_sub(g.last_pen_pointer_ms) < 25
                {
                    return LRESULT(0);
                }
                if !cfg!(test) {
                    unsafe {
                        let _ = SetFocus(Some(hwnd));
                    }
                }
                // 优先：若正处于内联编辑态，点框内精确 HitTest 定位光标并支持拖选，仅点框外才提交
                if g.is_editing_text {
                    if let Some(box_rc) = g.active_text_box_rect()
                        && mx >= box_rc.left
                        && mx <= box_rc.right
                        && my >= box_rc.top
                        && my <= box_rc.bottom
                    {
                        if let Some(pos) = g.hit_test_active_text_char_index(mx, my) {
                            g.text_editor.set_caret(pos, is_shift_down());
                            g.text_selecting = true;
                            g.text_caret_blink_ms = now_epoch_ms();
                            unsafe {
                                let _ = SetCapture(hwnd);
                            }
                            let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                            sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                            let _ = g.render_canvas();
                        }
                        return LRESULT(0);
                    }
                    g.commit_active_text_edit(true);
                    sync_window_ime_enabled(hwnd, false);
                }
                // 文本工具：命中已有文本块 -> 拖动；否则在点击处新建内联编辑框
                if !g.laser_active && g.active_tool == AnnotatorTool::Text {
                    if let Some(tid) =
                        find_topmost_hit_text_stroke(g.inner.document().strokes(), mx, my, 6.0)
                    {
                        g.begin_drag_existing_stroke(tid, mx, my);
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                        return LRESULT(0);
                    }
                    g.begin_text_edit_at(mx, my);
                    sync_window_ime_enabled(hwnd, true);
                    let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                    sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                    let _ = g.render_canvas();
                    let _ = g.render_toolbar();
                    return LRESULT(0);
                }
                // 按住 Ctrl 或 Alt 点击已有图元 -> 命中拖动已有图元
                if (is_ctrl_down() || is_alt_down())
                    && let Some(hit_id) =
                        find_topmost_hit_any_stroke(g.inner.document().strokes(), mx, my, 10.0)
                {
                    g.begin_drag_existing_stroke(hit_id, mx, my);
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    return LRESULT(0);
                }
                g.begin_input_stroke(mx, my);
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                let _ = g.render_canvas();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (mx, my) = lparam_xy(lparam);
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.effective_mode() != AnnotatorMode::Drawing {
                    return LRESULT(0);
                }
                if g.is_editing_text && g.text_selecting {
                    if let Some(pos) = g.hit_test_active_text_char_index(mx, my) {
                        g.text_editor.set_caret(pos, true);
                        g.text_caret_blink_ms = now_epoch_ms();
                        let _ = g.render_canvas_throttled();
                    }
                    return LRESULT(0);
                }
                if g.dragging_stroke_id.is_some() {
                    g.update_drag_existing_stroke(mx, my);
                    let _ = g.render_canvas_throttled();
                    return LRESULT(0);
                }
                g.update_input_stroke(mx, my, is_shift_down());
                let _ = g.render_canvas_throttled();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut need_release = false;
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.text_selecting {
                    g.text_selecting = false;
                    need_release = true;
                    let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                    sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                    let _ = g.render_canvas();
                } else if g.dragging_stroke_id.is_some() {
                    g.end_drag_existing_stroke();
                    need_release = true;
                    let _ = g.render_canvas();
                    let _ = g.render_toolbar();
                } else {
                    g.end_input_stroke(true);
                    need_release = true;
                    let _ = g.render_canvas();
                    let _ = g.render_toolbar();
                }
            }
            // 先释放 MutexGuard 再 ReleaseCapture，杜绝同步 WM_CAPTURECHANGED 同线程自死锁
            if need_release {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let mut need_release = false;
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.is_editing_text {
                    g.commit_active_text_edit(true);
                    sync_window_ime_enabled(hwnd, false);
                    let _ = g.render_canvas();
                    let _ = g.render_toolbar();
                } else if g.active_stroke_doc.is_some() || g.active_stroke.is_some() {
                    g.end_input_stroke(false);
                    need_release = true;
                    let _ = g.render_canvas();
                }
            }
            if need_release {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_screen_annotator().try_lock() {
                if g.dragging_stroke_id.is_some() {
                    g.end_drag_existing_stroke();
                } else if g.active_stroke_doc.is_some() {
                    g.end_input_stroke(true);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = wheel_delta_from_wparam(wparam);
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.adjust_size_by_wheel(delta);
                let _ = g.render_canvas();
                let _ = g.render_toolbar();
            }
            LRESULT(0)
        }
        WM_IME_STARTCOMPOSITION => {
            if let Ok(g) = global_screen_annotator().lock()
                && g.is_editing_text
            {
                let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_COMPOSITION => {
            let mut handled_result = false;
            if let Ok(mut g) = global_screen_annotator().lock()
                && g.is_editing_text
            {
                unsafe {
                    let himc = ImmGetContext(hwnd);
                    if !himc.0.is_null() {
                        let lp = lparam.0 as u32;
                        if (lp & GCS_COMPSTR.0) != 0 {
                            let bytes = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
                            if bytes > 0 {
                                let mut buf = vec![0u16; (bytes as usize) / 2];
                                ImmGetCompositionStringW(
                                    himc,
                                    GCS_COMPSTR,
                                    Some(buf.as_mut_ptr().cast()),
                                    bytes as u32,
                                );
                                g.text_editor
                                    .set_ime_composition(&String::from_utf16_lossy(&buf));
                            } else {
                                g.text_editor.clear_ime_composition();
                            }
                            g.text_caret_blink_ms = now_epoch_ms();
                            let _ = g.render_canvas();
                        }
                        if (lp & GCS_RESULTSTR.0) != 0 {
                            let bytes = ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0);
                            if bytes > 0 {
                                let mut buf = vec![0u16; (bytes as usize) / 2];
                                ImmGetCompositionStringW(
                                    himc,
                                    GCS_RESULTSTR,
                                    Some(buf.as_mut_ptr().cast()),
                                    bytes as u32,
                                );
                                g.text_editor.clear_ime_composition();
                                g.text_editor.insert_text(&String::from_utf16_lossy(&buf));
                                g.text_caret_blink_ms = now_epoch_ms();
                                let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                                sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                                let _ = g.render_canvas();
                            }
                            handled_result = true;
                        }
                        let _ = ImmReleaseContext(hwnd, himc);
                    }
                }
            }
            if handled_result {
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_IME_ENDCOMPOSITION => {
            if let Ok(mut g) = global_screen_annotator().lock()
                && g.is_editing_text
            {
                g.text_editor.clear_ime_composition();
                let _ = g.render_canvas();
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_CHAR => {
            if let Ok(g) = global_screen_annotator().lock()
                && g.is_editing_text
            {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CHAR => {
            let ch_code = wparam.0 as u32;
            if let Ok(mut g) = global_screen_annotator().lock()
                && g.is_editing_text
            {
                if let Some(ch) = char::from_u32(ch_code)
                    && !ch.is_control()
                {
                    let mut buf = [0u8; 4];
                    g.text_editor.insert_text(ch.encode_utf8(&mut buf));
                    g.text_caret_blink_ms = now_epoch_ms();
                    let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                    sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                    let _ = g.render_canvas();
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.is_editing_text {
                    if vk == VK_PROCESSKEY.0 {
                        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                    }
                    let handled = handle_inline_text_keydown(&mut g, hwnd, vk);
                    if handled {
                        return LRESULT(0);
                    }
                    return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                }
                if vk == VK_SHIFT.0
                    && g.active_stroke_doc.is_some()
                    && let Some(pt) = g.cursor_canvas_pt
                {
                    g.update_input_stroke(pt.x, pt.y, true);
                    let _ = g.render_canvas();
                    return LRESULT(0);
                }
                handle_canvas_keydown(&mut g, vk);
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u16;
            if vk == VK_SHIFT.0
                && let Ok(mut g) = global_screen_annotator().lock()
                && !g.is_editing_text
                && g.active_stroke_doc.is_some()
                && let Some(pt) = g.cursor_canvas_pt
            {
                g.update_input_stroke(pt.x, pt.y, false);
                let _ = g.render_canvas();
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            if let Ok(mut g) = global_screen_annotator().try_lock()
                && g.inner.mode() != AnnotatorMode::Inactive
            {
                let virt = crate::native_win::query_virtual_screen_avoidance_rect();
                g.update_virtual_desktop(virt);
                let _ = g.render_canvas();
                let _ = g.render_toolbar();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_screen_annotator().lock()
                && g.inner.mode() != AnnotatorMode::Inactive
            {
                g.dismiss();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_CARET_BLINK_ID);
                let _ = KillTimer(Some(hwnd), TIMER_LASER_FADE_ID);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn handle_inline_text_keydown(
    g: &mut ScreenAnnotatorHostOverlay,
    hwnd: HWND,
    vk: u16,
) -> bool {
    let ctrl = is_ctrl_down();
    let shift = is_shift_down();
    if vk == VK_ESCAPE.0 {
        g.commit_active_text_edit(true);
        sync_window_ime_enabled(hwnd, false);
        let _ = g.render_canvas();
        let _ = g.render_toolbar();
        return true;
    }
    if vk == VK_TAB.0 {
        g.commit_active_text_edit(true);
        sync_window_ime_enabled(hwnd, false);
        g.toggle_passthrough();
        return true;
    }
    if vk == VK_RETURN.0 {
        if ctrl {
            g.commit_active_text_edit(true);
            sync_window_ime_enabled(hwnd, false);
        } else {
            g.text_editor.insert_text("\n");
            g.text_caret_blink_ms = now_epoch_ms();
        }
        let _ = g.render_canvas();
        let _ = g.render_toolbar();
        return true;
    }
    if ctrl {
        match vk as u8 {
            b'A' => {
                g.text_editor.select_all();
                g.text_caret_blink_ms = now_epoch_ms();
                let _ = g.render_canvas();
                return true;
            }
            b'C' => {
                let sel = g.text_editor.selected_text();
                if !sel.is_empty() {
                    write_clipboard_text(hwnd, &sel);
                }
                return true;
            }
            b'X' => {
                let sel = g.text_editor.selected_text();
                if !sel.is_empty() {
                    write_clipboard_text(hwnd, &sel);
                    g.text_editor.backspace(false);
                    g.text_caret_blink_ms = now_epoch_ms();
                    let _ = g.render_canvas();
                }
                return true;
            }
            b'V' => {
                if let Some(txt) = read_clipboard_text(hwnd) {
                    g.text_editor.insert_text(&txt);
                    g.text_caret_blink_ms = now_epoch_ms();
                    let (ix, iy, lh) = g.active_text_caret_canvas_pos();
                    sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
                    let _ = g.render_canvas();
                }
                return true;
            }
            b'Z' => {
                g.commit_active_text_edit(true);
                sync_window_ime_enabled(hwnd, false);
                if shift {
                    g.redo();
                } else {
                    g.undo();
                }
                return true;
            }
            b'Y' => {
                g.commit_active_text_edit(true);
                sync_window_ime_enabled(hwnd, false);
                g.redo();
                return true;
            }
            _ => {}
        }
        if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
            g.adjust_size_by_delta(2.0);
            let (ix, iy, lh) = g.active_text_caret_canvas_pos();
            sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
            let _ = g.render_canvas();
            let _ = g.render_toolbar();
            return true;
        }
        if vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
            g.adjust_size_by_delta(-2.0);
            let (ix, iy, lh) = g.active_text_caret_canvas_pos();
            sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
            let _ = g.render_canvas();
            let _ = g.render_toolbar();
            return true;
        }
    }
    if vk == VK_BACK.0 {
        g.text_editor.backspace(ctrl);
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_DELETE.0 {
        if ctrl {
            g.text_editor.delete_word_forward();
        } else {
            g.text_editor.delete_forward();
        }
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_LEFT.0 {
        if ctrl {
            g.text_editor.move_word_left(shift);
        } else {
            g.text_editor.move_left(shift);
        }
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_RIGHT.0 {
        if ctrl {
            g.text_editor.move_word_right(shift);
        } else {
            g.text_editor.move_right(shift);
        }
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_UP.0 {
        g.text_editor.move_vertical(-1, shift);
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_DOWN.0 {
        g.text_editor.move_vertical(1, shift);
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_HOME.0 {
        g.text_editor.move_home(shift);
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    if vk == VK_END.0 {
        g.text_editor.move_end(shift);
        g.text_caret_blink_ms = now_epoch_ms();
        let (ix, iy, lh) = g.active_text_caret_canvas_pos();
        sync_text_ime_candidate_pos(hwnd, ix, iy, lh);
        let _ = g.render_canvas();
        return true;
    }
    false
}

fn handle_canvas_keydown(g: &mut ScreenAnnotatorHostOverlay, vk: u16) {
    let ctrl = is_ctrl_down();
    let shift = is_shift_down();

    if vk == VK_ESCAPE.0 {
        if g.active_stroke_doc.is_some() {
            g.end_input_stroke(false);
            let _ = g.render_canvas();
            return;
        }
        g.dismiss();
        return;
    }
    if vk == VK_F9.0 || vk == VK_TAB.0 {
        g.toggle_passthrough();
        return;
    }
    if ctrl {
        match vk as u8 {
            b'Z' => {
                if shift {
                    g.redo();
                } else {
                    g.undo();
                }
                return;
            }
            b'Y' => {
                g.redo();
                return;
            }
            b'S' | b'C' => {
                let _ = g.save_and_copy_snapshot();
                return;
            }
            _ => {}
        }
    }
    // 1:1 对齐 main：[ / ] 线宽步进 ±1.0，字号步进 ±2.0
    let delta = if g.active_tool == AnnotatorTool::Text {
        2.0
    } else {
        1.0
    };
    if vk == VK_OEM_4.0 || vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
        g.adjust_size_by_delta(-delta);
        let _ = g.render_canvas();
        let _ = g.render_toolbar();
        return;
    }
    if vk == VK_OEM_6.0 || vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
        g.adjust_size_by_delta(delta);
        let _ = g.render_canvas();
        let _ = g.render_toolbar();
        return;
    }

    match vk as u32 {
        0x31 | 0x61 => g.select_tool(AnnotatorTool::Pen),
        0x32 | 0x62 => g.select_tool(AnnotatorTool::Highlighter),
        0x33 | 0x63 => g.select_tool(AnnotatorTool::Line),
        0x34 | 0x64 => g.select_tool(AnnotatorTool::Arrow),
        0x35 | 0x65 => g.select_tool(AnnotatorTool::Rect),
        0x36 | 0x66 => g.select_tool(AnnotatorTool::Ellipse),
        0x37 | 0x67 | 0x54 => g.select_tool(AnnotatorTool::Text),
        // 1:1 对齐 main:ScreenAnnotatorTypes.h：8 键直接切换橡皮擦
        0x38 | 0x68 => g.select_tool(AnnotatorTool::Eraser),
        // 1:1 恢复键盘一键清屏热键（E / Delete）
        0x45 | 0x2E => g.clear_strokes(),
        0x57 => {
            if ctrl {
                let next = g.board_mode.next();
                g.set_board_mode(next);
            } else {
                g.set_color_hex("#FFFFFF");
            }
        }
        0x52 => g.set_color_hex("#EF4444"),
        0x42 => g.set_color_hex("#3B82F6"),
        0x59 => g.set_color_hex("#FACC15"),
        0x47 => g.set_color_hex("#10B981"),
        0x4F => g.set_color_hex("#F97316"),
        _ => {}
    }
}

/// 浮动工具栏窗口过程 (`Tools3000_ScreenAnnotatorToolbar`)。
pub unsafe extern "system" fn annotator_toolbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if filter_annotator_keyboard_pipeline(hwnd, msg, wparam, lparam) {
        return LRESULT(0);
    }
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_KEYDOWN | WM_SYSKEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.dismiss();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.dismiss();
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(g) = global_screen_annotator().try_lock() {
                let mut cur_id = match g.toolbar_hovered {
                    ToolbarItemKind::None | ToolbarItemKind::Grip => IDC_SIZEALL,
                    _ => IDC_HAND,
                };
                if !g.toolbar_dragging {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() } {
                        let hit = hit_test_toolbar_item(&g.toolbar_layout, pt.x as f32, pt.y as f32);
                        cur_id = match hit {
                            ToolbarItemKind::None | ToolbarItemKind::Grip => IDC_SIZEALL,
                            _ => IDC_HAND,
                        };
                    }
                }
                if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_ARROW) } {
                unsafe {
                    let _ = SetCursor(Some(cur));
                }
            }
            LRESULT(1)
        }
        WM_DPICHANGED => {
            if let Ok(mut g) = global_screen_annotator().try_lock() {
                let _ = g.render_toolbar();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (mx, my) = lparam_xy(lparam);
            let mut want_capture = false;
            if let Ok(mut g) = global_screen_annotator().lock() {
                let hit = hit_test_toolbar_item(&g.toolbar_layout, mx, my);
                if matches!(hit, ToolbarItemKind::None | ToolbarItemKind::Grip) {
                    g.toolbar_dragging = true;
                    g.hide_toolbar_hover_tooltip();
                    let mut cur = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut cur) };
                    g.toolbar_drag_cursor_start = (cur.x, cur.y);
                    let mut wr = RECT::default();
                    let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
                    g.toolbar_drag_win_start = (wr.left, wr.top);
                    want_capture = true;
                } else {
                    g.toolbar_pressed = hit;
                    g.hide_toolbar_hover_tooltip();
                    want_capture = true;
                    let _ = g.render_toolbar();
                }
            }
            if want_capture {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (mx, my) = lparam_xy(lparam);
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let mut moved_origin: Option<(i32, i32)> = None;
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.toolbar_dragging {
                    let mut cur = POINT::default();
                    if unsafe { GetCursorPos(&mut cur).is_ok() } {
                        let raw_x =
                            g.toolbar_drag_win_start.0 + (cur.x - g.toolbar_drag_cursor_start.0);
                        let raw_y =
                            g.toolbar_drag_win_start.1 + (cur.y - g.toolbar_drag_cursor_start.1);
                        let (cx, cy) = clamp_origin_to_bounds(
                            raw_x,
                            raw_y,
                            g.toolbar_layout.window_width,
                            g.toolbar_layout.window_height,
                            g.safe_canvas_rect,
                        );
                        g.toolbar_pos = Some((cx, cy));
                        moved_origin = Some((cx, cy));
                    }
                } else {
                    let hit = hit_test_toolbar_item(&g.toolbar_layout, mx, my);
                    if hit != g.toolbar_hovered {
                        g.toolbar_hovered = hit;
                        let _ = g.render_toolbar();
                    }
                }
            }
            if let Some((cx, cy)) = moved_origin {
                unsafe {
                    let _ = SetWindowPos(hwnd, None, cx, cy, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.hide_toolbar_hover_tooltip();
                if g.toolbar_hovered != ToolbarItemKind::None {
                    g.toolbar_hovered = ToolbarItemKind::None;
                    let _ = g.render_toolbar();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (mx, my) = lparam_xy(lparam);
            let mut click_to_run: Option<ToolbarItemKind> = None;
            let mut need_rerender = false;
            if let Ok(mut g) = global_screen_annotator().lock() {
                let was_dragging = g.toolbar_dragging;
                let pressed = g.toolbar_pressed;
                g.toolbar_dragging = false;
                g.toolbar_pressed = ToolbarItemKind::None;
                if !was_dragging {
                    let hit = hit_test_toolbar_item(&g.toolbar_layout, mx, my);
                    if pressed != ToolbarItemKind::None && pressed == hit {
                        click_to_run = Some(hit);
                    } else {
                        need_rerender = true;
                    }
                }
            }
            // 先释放锁再调 ReleaseCapture，杜绝同步 WM_CAPTURECHANGED 重入锁死锁
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(hit) = click_to_run {
                if let Ok(mut g) = global_screen_annotator().lock() {
                    handle_toolbar_click(&mut g, hit);
                }
            } else if need_rerender
                && let Ok(mut g) = global_screen_annotator().lock()
            {
                let _ = g.render_toolbar();
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_RBUTTONUP => LRESULT(0),
        WM_MOUSEWHEEL => {
            let delta = wheel_delta_from_wparam(wparam);
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.adjust_size_by_wheel(delta);
                let _ = g.render_canvas();
                let _ = g.render_toolbar();
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_screen_annotator().try_lock() {
                let need_redraw = g.toolbar_pressed != ToolbarItemKind::None;
                g.toolbar_dragging = false;
                g.toolbar_pressed = ToolbarItemKind::None;
                g.hide_toolbar_hover_tooltip();
                if need_redraw {
                    let _ = g.render_toolbar();
                }
            }
            if msg == WM_CANCELMODE {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn handle_toolbar_click(g: &mut ScreenAnnotatorHostOverlay, item: ToolbarItemKind) {
    match item {
        ToolbarItemKind::ToolPen => g.select_tool(AnnotatorTool::Pen),
        ToolbarItemKind::ToolHighlighter => g.select_tool(AnnotatorTool::Highlighter),
        ToolbarItemKind::ToolLine => g.select_tool(AnnotatorTool::Line),
        ToolbarItemKind::ToolArrow => g.select_tool(AnnotatorTool::Arrow),
        ToolbarItemKind::ToolRect => g.select_tool(AnnotatorTool::Rect),
        ToolbarItemKind::ToolEllipse => g.select_tool(AnnotatorTool::Ellipse),
        ToolbarItemKind::ToolText => g.select_tool(AnnotatorTool::Text),
        ToolbarItemKind::ToolEraser => g.select_tool(AnnotatorTool::Eraser),
        ToolbarItemKind::Color0 => g.set_color_hex(ANNOTATOR_COLOR_PALETTE[0].hex),
        ToolbarItemKind::Color1 => g.set_color_hex(ANNOTATOR_COLOR_PALETTE[1].hex),
        ToolbarItemKind::Color2 => g.set_color_hex(ANNOTATOR_COLOR_PALETTE[2].hex),
        ToolbarItemKind::Color3 => g.set_color_hex(ANNOTATOR_COLOR_PALETTE[3].hex),
        ToolbarItemKind::Color4 => g.set_color_hex(ANNOTATOR_COLOR_PALETTE[4].hex),
        ToolbarItemKind::Color5 => g.set_color_hex(ANNOTATOR_COLOR_PALETTE[5].hex),
        ToolbarItemKind::StrokeWidthBadge => {
            g.cycle_size_preset();
            let _ = g.render_canvas();
            let _ = g.render_toolbar();
        }
        ToolbarItemKind::TogglePassthrough => {
            g.toggle_passthrough();
        }
        ToolbarItemKind::Undo => {
            g.undo();
        }
        ToolbarItemKind::Redo => {
            g.redo();
        }
        ToolbarItemKind::Clear => {
            g.clear_strokes();
        }
        ToolbarItemKind::Close => {
            g.dismiss();
        }
        ToolbarItemKind::None | ToolbarItemKind::Grip => {}
    }
}

pub fn apply_constrained_endpoint(
    tool: AnnotatorTool,
    start: AnnotatorPoint,
    raw_end: AnnotatorPoint,
    shift_held: bool,
) -> AnnotatorPoint {
    constrain_shape_endpoint(tool, start, raw_end, shift_held)
}

#[allow(dead_code)]
pub fn default_board_label(mode: AnnotatorBoardMode, i18n: &crate::overlay_i18n::OverlayI18n) -> String {
    mode.label(i18n)
}
