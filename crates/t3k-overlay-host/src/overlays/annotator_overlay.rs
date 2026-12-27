//! 屏幕实时画图 / 标注叠加层宿主 (`overlays/annotator_overlay.rs` — `Tools3000_ScreenAnnotatorOverlay`)。
//!
//! 职责：
//! - 接入 `t3k_overlays::ScreenAnnotatorOverlay` 8 大工具、文本编辑、128 步撤销/重做；
//! - 创建真实 `Tools3000_ScreenAnnotatorOverlay` HWND (`vw - 1, vh - 1` 专注助手安全边界) + D2D 笔迹实时绘制；
//! - 支持鼠键交互画笔、工具切换与 `Esc` 洁净退场（0 低级钩子，流事件经 Channel 2 `InputStreamConsumer`）。

use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ColorF, RectF, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_overlays::{
    AnnotatorMode, AnnotatorTool, DEFAULT_MAX_TEXTURE_DIM, ScreenAnnotatorOverlay,
    compute_focus_assist_safe_canvas_rect,
};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_CROSS, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE,
};

use crate::native_win::{
    color_to_d2d, draw_themed_text_d2d, ensure_layered_popup_window, hide_native_window,
    present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};

pub const CLASS_SCREEN_ANNOTATOR: &str = "Tools3000_ScreenAnnotatorOverlay";

/// 屏幕画图宿主包装。
pub struct ScreenAnnotatorHostOverlay {
    pub inner: ScreenAnnotatorOverlay,
    pub safe_canvas_rect: RectI,
    pub strokes: Vec<Vec<(i32, i32)>>,
    pub active_stroke: Option<Vec<(i32, i32)>>,
    pub active_tool: AnnotatorTool,
    pub hwnd_raw: usize,
}

impl Default for ScreenAnnotatorHostOverlay {
    fn default() -> Self {
        let safe_canvas_rect =
            compute_focus_assist_safe_canvas_rect(RectI::new(0, 0, 1920, 1080), DEFAULT_MAX_TEXTURE_DIM);
        Self {
            inner: ScreenAnnotatorOverlay::new(),
            safe_canvas_rect,
            strokes: Vec::new(),
            active_stroke: None,
            active_tool: AnnotatorTool::Pen,
            hwnd_raw: 0,
        }
    }
}

impl ScreenAnnotatorHostOverlay {
    pub fn update_virtual_desktop(&mut self, virtual_rect: RectI) {
        self.safe_canvas_rect =
            compute_focus_assist_safe_canvas_rect(virtual_rect, DEFAULT_MAX_TEXTURE_DIM);
    }

    pub fn toggle(&mut self) -> AnnotatorMode {
        let next = self.inner.toggle();
        if next == AnnotatorMode::Inactive {
            hide_native_window("screen_annotator", self.hwnd_raw);
        } else {
            let _ = self.render_canvas();
        }
        next
    }

    pub fn clear_strokes(&mut self) {
        self.strokes.clear();
        self.active_stroke = None;
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
        }
    }

    pub fn select_tool(&mut self, tool: AnnotatorTool) {
        self.active_tool = tool;
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
        }
    }

    pub fn render_canvas(&mut self) -> Result<(), String> {
        let rect = self.safe_canvas_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SCREEN_ANNOTATOR,
            "Tools3000 Screen Annotator",
            Some(annotator_wnd_proc),
            IDC_CROSS,
            rect,
            false,
            false,
            true,
            0,
        )?;
        let strokes = self.strokes.clone();
        let cur_stroke = self.active_stroke.clone();
        let tool_lbl = format!("Annotator: {:?} (Esc exit)", self.active_tool);
        present_layered_d2d_window(
            "screen_annotator",
            hwnd,
            rect,
            0,
            255,
            false,
            None,
            |gfx, rt, palette, _| {
                if let Ok(br) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.94, 0.27, 0.27, 1.0)), None) }
                {
                    for s in strokes.iter().chain(cur_stroke.iter()) {
                        for pair in s.windows(2) {
                            let p0 = Vector2 {
                                x: (pair[0].0 - rect.left) as f32,
                                y: (pair[0].1 - rect.top) as f32,
                            };
                            let p1 = Vector2 {
                                x: (pair[1].0 - rect.left) as f32,
                                y: (pair[1].1 - rect.top) as f32,
                            };
                            unsafe {
                                rt.DrawLine(p0, p1, &br, 3.5, None);
                            }
                        }
                    }
                }
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &tool_lbl,
                    RectF::new(16.0, 14.0, 320.0, 46.0),
                    palette.accent,
                    12.5,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
            },
        )
    }

    pub fn consume_stream_events(&mut self, slots: &[InputStreamSlot]) -> usize {
        let mut count = 0usize;
        for &slot in slots {
            if slot.event_kind == InputStreamEventKind::MouseMove as u32 {
                if let Some(ref mut s) = self.active_stroke {
                    s.push((slot.x, slot.y));
                }
                count += 1;
            }
        }
        if count > 0 && self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
        }
        count
    }
}

static ANNOTATOR_HOST: OnceLock<Mutex<ScreenAnnotatorHostOverlay>> = OnceLock::new();

pub fn global_screen_annotator() -> &'static Mutex<ScreenAnnotatorHostOverlay> {
    ANNOTATOR_HOST.get_or_init(|| Mutex::new(ScreenAnnotatorHostOverlay::default()))
}

unsafe extern "system" fn annotator_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.active_stroke = Some(vec![(pt.x, pt.y)]);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_screen_annotator().lock()
                && let Some(ref mut s) = g.active_stroke
            {
                s.push((pt.x, pt.y));
                let _ = g.render_canvas();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut g) = global_screen_annotator().lock()
                && let Some(s) = g.active_stroke.take()
            {
                g.strokes.push(s);
                let _ = g.render_canvas();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_screen_annotator().lock()
                && g.inner.mode() != AnnotatorMode::Inactive
            {
                g.toggle();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                if g.inner.mode() != AnnotatorMode::Inactive {
                    g.toggle();
                }
            } else {
                let _ = hwnd;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotator_canvas_keeps_focus_assist_safe_bounds() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = ScreenAnnotatorHostOverlay::default();
        host.update_virtual_desktop(RectI::new(-1920, 0, 1920, 1080));
        assert_eq!(host.safe_canvas_rect.width(), 3839);
        assert_eq!(host.safe_canvas_rect.height(), 1079);

        let mode = host.toggle();
        assert_eq!(mode, AnnotatorMode::Drawing);
        let exit = host.toggle();
        assert_eq!(exit, AnnotatorMode::Inactive);
        crate::native_win::destroy_native_window("screen_annotator_overlay", &mut host.hwnd_raw);
    }
}
