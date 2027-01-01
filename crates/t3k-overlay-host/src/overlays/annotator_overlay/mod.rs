//! 屏幕实时画图 / 标注叠加层宿主 (`overlays/annotator_overlay/mod.rs` — `Tools3000_ScreenAnnotatorOverlay`)。
//!
//! 职责边界（1:1 对照 `ScreenAnnotatorOverlay.cpp` / `TextRenderer.cpp` / `Types.h`）：
//! - 接入 `t3k_overlays::ScreenAnnotatorOverlay` 8 大工具 + 激光笔 + 橡皮擦、128 步撤销/重做、内联 IME 文本编辑与白板/黑板/透明底色切换；
//! - 创建双原生 Win32 分层窗口：`Tools3000_ScreenAnnotatorOverlay`（`vw - 1, vh - 1` FocusAssist 避让）与
//!   可拖拽微晶玻璃悬浮工具栏 `Tools3000_ScreenAnnotatorToolbar` (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`)；
//! - 导出纯函数场景渲染器 `render_annotator_scene_d2d` & `render_annotator_toolbar_scene_d2d` 供实机与 `--snapshot-phase4` 共享。

pub mod input;
pub mod render;
pub mod toolbar;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_overlays::screen_annotator::{
    DEFAULT_FONT_SIZE, DEFAULT_HIGHLIGHTER_OPACITY, DEFAULT_STROKE_WIDTH, DOUBLE_ESCAPE_WINDOW_MS,
    clamp_font_size, clamp_stroke_width, normalize_annotator_hex_color, resolve_annotator_color,
    should_append_freehand_point, smooth_pen_pressure,
};
use t3k_overlays::{
    AnnotatorMode, AnnotatorPoint, AnnotatorStroke, AnnotatorTool, DEFAULT_MAX_TEXTURE_DIM,
    ScreenAnnotatorOverlay, ScreenAnnotatorSettings, ZOOM_LASER_FADE_MS, ZOOM_LASER_HOLD_MS,
    ZoomLaserStroke, compute_focus_assist_safe_canvas_rect, compute_zoom_compensated_stroke_width,
    compute_zoom_laser_stroke_opacity, should_exit_passthrough_on_double_escape,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GWLP_HWNDPARENT, GetForegroundWindow, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW,
    IDC_CROSS, IsWindow, IsWindowVisible, KillTimer, MA_NOACTIVATE, SC_CONTEXTHELP, SC_KEYMENU,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE, WM_HELP, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WM_SYSCOMMAND,
};
#[cfg(test)]
use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_TRANSPARENT};

use crate::dcomp_surface::{
    OverlaySurfaceTier, ensure_dcomp_popup_window, present_dcomp_or_layered_d2d_window,
    present_dcomp_or_layered_glass_window, sync_popup_click_through_ex_style,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    capture_virtual_screen_bgra, hide_native_window, now_epoch_ms, query_primary_work_area,
    query_virtual_screen_full_rect, release_native_presenter_for_hwnd, resolve_capture_save_dir,
    with_overlay_gfx, write_image_png_to_dir, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    compute_floating_tooltip_rect, create_dwrite_layout, draw_floating_tooltip_at_rect_d2d,
    floating_tooltip_shadow_pad_px, measure_floating_tooltip_d2d, overlay_effective_scale,
    overlay_effective_scale_for_point, overlay_text_format, query_monitor_work_area_for_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;
use crate::visual_snapshot::{composite_premul_onto, render_d2d_offscreen_premul};

#[allow(unused_imports)]
pub use self::input::{
    InlineTextEditor, apply_constrained_endpoint, find_topmost_hit_any_stroke,
    find_topmost_hit_text_stroke, sync_window_ime_enabled, translate_stroke,
};
#[allow(unused_imports)]
pub use self::render::{
    ActiveTextEditorView, AnnotatorBoardMode, AnnotatorCursorView, AnnotatorRenderScene,
    render_annotator_scene_d2d,
};
#[allow(unused_imports)]
pub use self::toolbar::{
    AnnotatorToolbarLayout, AnnotatorToolbarRenderState, ToolbarItemKind,
    compute_annotator_toolbar_layout, compute_default_toolbar_position, hit_test_toolbar_item,
    render_annotator_toolbar_scene_d2d, tool_localized_name, toolbar_item_anchor_rect,
    toolbar_item_tooltip,
};

pub const CLASS_SCREEN_ANNOTATOR: &str = "Tools3000_ScreenAnnotatorOverlay";
pub const CLASS_ANNOTATOR_TOOLBAR: &str = "Tools3000_ScreenAnnotatorToolbar";
pub const CLASS_ANNOTATOR_TOOLBAR_TOOLTIP: &str = "Tools3000_ScreenAnnotatorToolbarTooltip";

const STATUS_TOAST_DURATION_MS: u64 = 2200;

/// 屏幕画图宿主包装（向后兼容 §2.2 既有公开字段与方法契约）。
pub struct ScreenAnnotatorHostOverlay {
    pub inner: ScreenAnnotatorOverlay,
    pub safe_canvas_rect: RectI,
    pub strokes: Vec<Vec<(i32, i32)>>,
    pub active_stroke: Option<Vec<(i32, i32)>>,
    pub active_tool: AnnotatorTool,
    pub hwnd_raw: usize,
    pub toolbar_hwnd_raw: usize,
    pub toolbar_tooltip_hwnd_raw: usize,

    pub laser_active: bool,
    pub laser_trails: Vec<ZoomLaserStroke>,
    pub active_stroke_doc: Option<AnnotatorStroke>,
    pub drag_start_pt: AnnotatorPoint,
    pub board_mode: AnnotatorBoardMode,
    pub color_hex: String,
    pub stroke_width: f32,
    pub font_size: f32,
    pub highlighter_opacity: f32,
    pub show_toolbar: bool,

    pub text_editor: InlineTextEditor,
    pub is_editing_text: bool,
    pub editing_stroke_id: Option<u64>,
    pub text_origin: AnnotatorPoint,
    pub text_caret_blink_ms: u64,

    pub hovered_erase_id: Option<u64>,
    pub hovered_text_id: Option<u64>,
    pub last_erase_pt: Option<AnnotatorPoint>,

    pub dragging_stroke_id: Option<u64>,
    pub drag_stroke_before: Option<AnnotatorStroke>,
    pub drag_preview: Option<AnnotatorStroke>,
    pub drag_cursor_start: AnnotatorPoint,
    pub drag_moved: bool,

    pub toolbar_layout: AnnotatorToolbarLayout,
    pub toolbar_pos: Option<(i32, i32)>,
    pub toolbar_hovered: ToolbarItemKind,
    pub toolbar_pressed: ToolbarItemKind,
    pub toolbar_dragging: bool,
    pub toolbar_drag_cursor_start: (i32, i32),
    pub toolbar_drag_win_start: (i32, i32),

    pub cursor_canvas_pt: Option<AnnotatorPoint>,
    pub status_feedback: Option<(String, u64)>,
    pub passthrough_on_empty: bool,
    pub active_pen_pressure: Option<f32>,
    pub(crate) pen_eraser_saved_tool: Option<AnnotatorTool>,
    pub(crate) last_pen_pointer_ms: u64,
    pub(crate) text_selecting: bool,
    pub(crate) zoom_quick_draw_active: bool,
    pub(crate) prev_foreground_hwnd: usize,
    pub(crate) last_passthrough_esc_ms: u64,
    pub(crate) last_drag_render_ms: u64,
    pub(crate) pending_foreground_claim: bool,
    pub(crate) foreground_claim_count: u32,
}

impl Default for ScreenAnnotatorHostOverlay {
    fn default() -> Self {
        let safe_canvas_rect = compute_focus_assist_safe_canvas_rect(
            RectI::new(0, 0, 1920, 1080),
            DEFAULT_MAX_TEXTURE_DIM,
        );
        let toolbar_layout = compute_annotator_toolbar_layout(1.0, false);
        Self {
            inner: ScreenAnnotatorOverlay::new(),
            safe_canvas_rect,
            strokes: Vec::new(),
            active_stroke: None,
            active_tool: AnnotatorTool::Pen,
            hwnd_raw: 0,
            toolbar_hwnd_raw: 0,
            toolbar_tooltip_hwnd_raw: 0,
            laser_active: false,
            laser_trails: Vec::new(),
            active_stroke_doc: None,
            drag_start_pt: AnnotatorPoint::default(),
            board_mode: AnnotatorBoardMode::Transparent,
            color_hex: "#EF4444".to_string(),
            stroke_width: DEFAULT_STROKE_WIDTH,
            font_size: DEFAULT_FONT_SIZE,
            highlighter_opacity: DEFAULT_HIGHLIGHTER_OPACITY,
            show_toolbar: true,
            text_editor: InlineTextEditor::default(),
            is_editing_text: false,
            editing_stroke_id: None,
            text_origin: AnnotatorPoint::default(),
            text_caret_blink_ms: 0,
            hovered_erase_id: None,
            hovered_text_id: None,
            last_erase_pt: None,
            dragging_stroke_id: None,
            drag_stroke_before: None,
            drag_preview: None,
            drag_cursor_start: AnnotatorPoint::default(),
            drag_moved: false,
            toolbar_layout,
            toolbar_pos: None,
            toolbar_hovered: ToolbarItemKind::None,
            toolbar_pressed: ToolbarItemKind::None,
            toolbar_dragging: false,
            toolbar_drag_cursor_start: (0, 0),
            toolbar_drag_win_start: (0, 0),
            cursor_canvas_pt: None,
            status_feedback: None,
            passthrough_on_empty: false,
            active_pen_pressure: None,
            pen_eraser_saved_tool: None,
            last_pen_pointer_ms: 0,
            text_selecting: false,
            zoom_quick_draw_active: false,
            prev_foreground_hwnd: 0,
            last_passthrough_esc_ms: 0,
            last_drag_render_ms: 0,
            pending_foreground_claim: false,
            foreground_claim_count: 0,
        }
    }
}

impl ScreenAnnotatorHostOverlay {
    /// 是否需要接收 Channel 2 共享内存键鼠输入流（画板活跃、激光淡出或电影放大活跃期支持 Alt+左键激光画圈）。
    pub fn needs_input_stream(&self) -> bool {
        if self.inner.mode() != AnnotatorMode::Inactive || self.zoom_quick_draw_active {
            return true;
        }
        crate::overlays::spotlight_zoom::global_spotlight_overlay()
            .try_lock()
            .is_ok_and(|sp| sp.is_zoom_active())
    }

    /// 是否有需要每帧推进的动画（激光笔淡出、文本闪烁、瞬态提示）。
    pub fn has_active_animations(&self) -> bool {
        self.inner.mode() != AnnotatorMode::Inactive
            || !self.laser_trails.is_empty()
            || self.status_feedback.is_some()
    }

    /// 电影放大退场时清空全部瞬态激光笔迹，若持久画板未打开则自动隐藏画布窗。
    pub fn clear_zoom_laser_strokes(&mut self) {
        self.zoom_quick_draw_active = false;
        self.laser_trails.clear();
        if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock() {
            sp.set_follow_cursor_paused(false);
        }
        if self.inner.mode() == AnnotatorMode::Inactive {
            hide_native_window("screen_annotator", self.hwnd_raw);
            if self.hwnd_raw != 0 {
                release_native_presenter_for_hwnd(self.hwnd_raw);
            }
        } else {
            let _ = self.render_canvas();
        }
    }

    fn set_cinema_zoom_follow_paused(&self, paused: bool) {
        if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock()
            && sp.is_zoom_active()
        {
            sp.set_follow_cursor_paused(paused);
        }
    }

    fn capture_prev_foreground_hwnd(&mut self) {
        if cfg!(test) {
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if !fg.is_invalid()
            && !fg.0.is_null()
            && fg.0 as usize != self.hwnd_raw
            && fg.0 as usize != self.toolbar_hwnd_raw
        {
            self.prev_foreground_hwnd = fg.0 as usize;
        }
    }

    fn restore_prev_foreground_hwnd(&self) {
        if cfg!(test) || self.prev_foreground_hwnd == 0 {
            return;
        }
        let prev = HWND(self.prev_foreground_hwnd as *mut c_void);
        unsafe {
            if IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() {
                let _ = SetForegroundWindow(prev);
            }
        }
    }

    /// 返回当前有效运行模式（兼容空画布零历史污染透传）。
    pub fn effective_mode(&self) -> AnnotatorMode {
        if self.inner.mode() == AnnotatorMode::Drawing && self.passthrough_on_empty {
            AnnotatorMode::Passthrough
        } else {
            self.inner.mode()
        }
    }

    pub fn update_virtual_desktop(&mut self, virtual_rect: RectI) {
        self.safe_canvas_rect =
            compute_focus_assist_safe_canvas_rect(virtual_rect, DEFAULT_MAX_TEXTURE_DIM);
    }

    /// 同步 P1 推送的 `/screenAnnotator` 配置项。
    #[allow(dead_code)]
    pub fn sync_settings_json(&mut self, patch: &serde_json::Value) {
        let obj = patch.get("screenAnnotator").unwrap_or(patch);
        let mut s: ScreenAnnotatorSettings = self.inner.settings().clone();
        if let Some(v) = obj.get("enabled").and_then(|v| v.as_bool()) {
            s.enabled = v;
        }
        if let Some(v) = obj.get("defaultTool").and_then(|v| v.as_str()) {
            s.default_tool = v.to_string();
        }
        if let Some(v) = obj.get("defaultColor").and_then(|v| v.as_str()) {
            s.default_color = v.to_string();
        }
        if let Some(v) = obj.get("defaultStrokeWidth").and_then(|v| v.as_f64()) {
            s.default_stroke_width = v as f32;
        }
        if let Some(v) = obj.get("defaultFontSize").and_then(|v| v.as_f64()) {
            s.default_font_size = v as f32;
        }
        if let Some(v) = obj.get("highlighterOpacity").and_then(|v| v.as_f64()) {
            s.highlighter_opacity = v as f32;
        }
        if let Some(v) = obj.get("exitBehavior").and_then(|v| v.as_str()) {
            s.exit_behavior = v.to_string();
        }
        if let Some(v) = obj.get("enablePenPressure").and_then(|v| v.as_bool()) {
            s.enable_pen_pressure = v;
        }
        if let Some(v) = obj.get("showToolbar").and_then(|v| v.as_bool()) {
            s.show_toolbar = v;
        }
        self.inner.update_settings(s.clone());
        let norm = self.inner.settings().clone();
        self.show_toolbar = norm.show_toolbar;
        self.highlighter_opacity = norm.highlighter_opacity;
        if self.inner.mode() == AnnotatorMode::Inactive {
            self.active_tool = AnnotatorTool::parse(&norm.default_tool);
            self.color_hex = norm.default_color;
            self.stroke_width = norm.default_stroke_width;
            self.font_size = norm.default_font_size;
        } else if !norm.enabled {
            self.dismiss();
        } else if self.show_toolbar {
            let _ = self.render_toolbar();
        } else {
            self.hide_toolbar_hover_tooltip();
            hide_native_window("annotator_toolbar", self.toolbar_hwnd_raw);
        }
    }

    pub fn toggle(&mut self) -> AnnotatorMode {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        if self.inner.mode() == AnnotatorMode::Inactive {
            self.capture_prev_foreground_hwnd();
        }
        if self.passthrough_on_empty && self.inner.mode() == AnnotatorMode::Drawing {
            self.passthrough_on_empty = false;
            if self.inner.settings().exit_behavior != "keep" {
                let next = self.inner.toggle();
                if next == AnnotatorMode::Inactive {
                    self.cleanup_on_exit();
                }
                return next;
            }
            self.sync_canvas_ex_style(false);
            self.pending_foreground_claim = true;
            let _ = self.render_canvas();
            if self.show_toolbar {
                let _ = self.render_toolbar();
            }
            self.notify_host_state();
            return AnnotatorMode::Drawing;
        }
        let next = self.inner.toggle();
        if next == AnnotatorMode::Inactive {
            self.cleanup_on_exit();
        } else {
            if next == AnnotatorMode::Drawing {
                self.sync_canvas_ex_style(false);
                self.pending_foreground_claim = true;
            } else {
                self.sync_canvas_ex_style(true);
                self.restore_prev_foreground_hwnd();
                let i18n = OverlayI18n::global();
                self.status_feedback = Some((
                    i18n.tr(
                        "穿透模式 · 双击 Esc 退出",
                        "Passthrough · Double Esc to exit",
                    ),
                    now_epoch_ms().saturating_add(STATUS_TOAST_DURATION_MS),
                ));
                self.sync_animation_timer();
            }
            let _ = self.render_canvas();
            if self.show_toolbar {
                let _ = self.render_toolbar();
            } else {
                self.hide_toolbar_hover_tooltip();
                hide_native_window("annotator_toolbar", self.toolbar_hwnd_raw);
            }
            self.notify_host_state();
        }
        next
    }

    pub fn toggle_passthrough(&mut self) -> AnnotatorMode {
        if self.inner.mode() == AnnotatorMode::Inactive {
            return AnnotatorMode::Inactive;
        }
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        let next = if self.inner.document().strokes().is_empty() {
            // 空画布直接切换透传标志，绝不向撤销/重做栈注入虚拟笔迹
            self.passthrough_on_empty = !self.passthrough_on_empty;
            self.effective_mode()
        } else {
            self.passthrough_on_empty = false;
            let mut s = self.inner.settings().clone();
            let saved_exit = s.exit_behavior.clone();
            s.exit_behavior = "keep".to_string();
            self.inner.update_settings(s);
            let m = self.inner.toggle();
            let mut restore_s = self.inner.settings().clone();
            restore_s.exit_behavior = saved_exit;
            self.inner.update_settings(restore_s);
            m
        };

        let passthrough = next == AnnotatorMode::Passthrough;
        self.sync_canvas_ex_style(passthrough);
        if !passthrough {
            self.pending_foreground_claim = true;
        } else {
            self.restore_prev_foreground_hwnd();
            let i18n = OverlayI18n::global();
            self.status_feedback = Some((
                i18n.tr(
                    "穿透模式 · 双击 Esc 退出",
                    "Passthrough · Double Esc to exit",
                ),
                now_epoch_ms().saturating_add(STATUS_TOAST_DURATION_MS),
            ));
            self.sync_animation_timer();
        }
        let _ = self.render_canvas();
        if self.show_toolbar {
            let _ = self.render_toolbar();
        }
        self.notify_host_state();
        next
    }

    pub fn dismiss(&mut self) {
        if self.inner.mode() == AnnotatorMode::Inactive && !self.zoom_quick_draw_active {
            return;
        }
        self.passthrough_on_empty = false;
        // 核心修复：严禁篡改用户配置的 settings.exit_behavior，直调无副作用 force_exit_and_clear()
        self.inner.force_exit_and_clear();
        self.cleanup_on_exit();
    }

    fn cleanup_on_exit(&mut self) {
        self.set_cinema_zoom_follow_paused(false);
        self.passthrough_on_empty = false;
        self.pending_foreground_claim = false;
        self.active_pen_pressure = None;
        self.pen_eraser_saved_tool = None;
        self.text_selecting = false;
        self.zoom_quick_draw_active = false;
        self.last_passthrough_esc_ms = 0;
        self.is_editing_text = false;
        self.editing_stroke_id = None;
        self.text_editor = InlineTextEditor::default();
        self.active_stroke_doc = None;
        self.active_stroke = None;
        self.strokes.clear();
        self.laser_trails.clear();
        self.dragging_stroke_id = None;
        self.drag_preview = None;
        self.drag_stroke_before = None;
        self.hovered_erase_id = None;
        self.hovered_text_id = None;
        self.board_mode = AnnotatorBoardMode::Transparent;
        self.status_feedback = None;
        if self.hwnd_raw != 0 {
            let h = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                if IsWindow(Some(h)).as_bool() {
                    let _ = KillTimer(Some(h), input::TIMER_CARET_BLINK_ID);
                    let _ = KillTimer(Some(h), input::TIMER_LASER_FADE_ID);
                }
            }
            sync_window_ime_enabled(h, false);
        }
        hide_native_window("annotator_toolbar_tooltip", self.toolbar_tooltip_hwnd_raw);
        hide_native_window("annotator_toolbar", self.toolbar_hwnd_raw);
        hide_native_window("screen_annotator", self.hwnd_raw);
        self.restore_prev_foreground_hwnd();
        self.notify_host_state();
    }

    pub fn clear_strokes(&mut self) {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        let _ = self.inner.document_mut().clear_all();
        self.strokes.clear();
        self.active_stroke = None;
        self.active_stroke_doc = None;
        self.laser_trails.clear();
        self.hovered_erase_id = None;
        self.hovered_text_id = None;
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
    }

    pub fn select_tool(&mut self, tool: AnnotatorTool) {
        if self.is_editing_text && tool != AnnotatorTool::Text {
            self.commit_active_text_edit(true);
        }
        self.laser_active = false;
        self.active_tool = tool;
        self.inner.set_active_tool(tool);
        self.hovered_erase_id = None;
        self.hovered_text_id = None;
        if self.effective_mode() == AnnotatorMode::Passthrough {
            self.toggle_passthrough();
            return;
        }
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
    }

    pub fn select_laser(&mut self) {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        self.laser_active = true;
        self.hovered_erase_id = None;
        self.hovered_text_id = None;
        if self.effective_mode() == AnnotatorMode::Passthrough {
            self.toggle_passthrough();
            return;
        }
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
    }

    pub fn set_color_hex(&mut self, hex: &str) {
        self.color_hex = normalize_annotator_hex_color(hex, "#EF4444");
        self.inner.set_active_color_hex(&self.color_hex);
        // 1:1 对齐 main：选色时若当前为橡皮擦则自动切回画笔；若在穿透态则自动切回绘图态
        if self.active_tool == AnnotatorTool::Eraser && !self.laser_active {
            self.active_tool = AnnotatorTool::Pen;
            self.inner.set_active_tool(AnnotatorTool::Pen);
        }
        if self.effective_mode() == AnnotatorMode::Passthrough {
            self.toggle_passthrough();
            return;
        }
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
    }

    #[allow(dead_code)]
    pub fn set_stroke_width(&mut self, width: f32) {
        self.stroke_width = clamp_stroke_width(width);
    }

    #[allow(dead_code)]
    pub fn set_font_size(&mut self, size: f32) {
        self.font_size = clamp_font_size(size);
    }

    pub fn set_board_mode(&mut self, mode: AnnotatorBoardMode) {
        self.board_mode = mode;
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
    }

    pub fn undo(&mut self) -> bool {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        let ok = self.inner.document_mut().undo();
        if ok && self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
        ok
    }

    pub fn redo(&mut self) -> bool {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        let ok = self.inner.document_mut().redo();
        if ok && self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
            let _ = self.render_toolbar();
        }
        ok
    }

    pub fn adjust_size_by_delta(&mut self, delta: f32) {
        if self.active_tool == AnnotatorTool::Text || self.is_editing_text {
            self.font_size = clamp_font_size(self.font_size + delta);
        } else {
            self.stroke_width = clamp_stroke_width(self.stroke_width + delta);
        }
    }

    pub fn adjust_size_by_wheel(&mut self, wheel_delta: i32) {
        if wheel_delta == 0 {
            return;
        }
        let dir = if wheel_delta > 0 { 1.0 } else { -1.0 };
        if self.active_tool == AnnotatorTool::Text || self.is_editing_text {
            // 1:1 对齐 main 大值动态加速步进：>=40 步进 4，>=24 步进 2，其余步进 1
            let step = if self.font_size >= 40.0 {
                4.0
            } else if self.font_size >= 24.0 {
                2.0
            } else {
                1.0
            };
            self.font_size = clamp_font_size(self.font_size + dir * step);
        } else {
            let step = if self.stroke_width >= 12.0 { 2.0 } else { 1.0 };
            self.stroke_width = clamp_stroke_width(self.stroke_width + dir * step);
        }
    }

    pub fn cycle_size_preset(&mut self) {
        if self.active_tool == AnnotatorTool::Text || self.is_editing_text {
            const FONT_PRESETS: [f32; 5] = [16.0, 22.0, 28.0, 38.0, 52.0];
            let next = FONT_PRESETS
                .iter()
                .copied()
                .find(|&v| v > self.font_size + 0.5)
                .unwrap_or(FONT_PRESETS[0]);
            self.font_size = next;
        } else {
            const WIDTH_PRESETS: [f32; 5] = [2.0, 4.0, 7.0, 12.0, 18.0];
            let next = WIDTH_PRESETS
                .iter()
                .copied()
                .find(|&v| v > self.stroke_width + 0.5)
                .unwrap_or(WIDTH_PRESETS[0]);
            self.stroke_width = next;
        }
    }

    pub fn begin_input_stroke(&mut self, cx: f32, cy: f32) {
        // 落笔自动锁镜防放大镜头漂移（1:1 对齐 ScreenAnnotatorZoomBridge）
        self.set_cinema_zoom_follow_paused(true);
        let pressure_enabled = self.inner.settings().enable_pen_pressure;
        let has_pen = pressure_enabled && self.active_pen_pressure.is_some();
        let pressure = if has_pen {
            self.active_pen_pressure.unwrap_or(0.5)
        } else {
            0.5
        };
        let pt = AnnotatorPoint::new(cx, cy, pressure);
        self.cursor_canvas_pt = Some(pt);
        self.drag_start_pt = pt;

        if self.laser_active {
            let stroke = AnnotatorStroke {
                id: 0,
                tool: AnnotatorTool::Pen,
                color: resolve_annotator_color(&self.color_hex, 1.0),
                stroke_width: self.stroke_width.max(4.5),
                font_size: self.font_size,
                variable_width: false,
                points: vec![pt],
                text: String::new(),
            };
            self.laser_trails.push(ZoomLaserStroke {
                stroke,
                drawing: true,
                finished_tick_ms: 0,
            });
            self.sync_animation_timer();
            return;
        }

        if self.active_tool == AnnotatorTool::Eraser {
            self.last_erase_pt = Some(pt);
            self.erase_at_segment(pt, pt);
            return;
        }

        let alpha = if self.active_tool == AnnotatorTool::Highlighter {
            self.highlighter_opacity
        } else {
            1.0
        };
        let mut pts = vec![pt];
        if !matches!(self.active_tool, AnnotatorTool::Pen | AnnotatorTool::Highlighter) {
            pts.push(pt);
        }
        self.active_stroke_doc = Some(AnnotatorStroke {
            id: 0,
            tool: self.active_tool,
            color: resolve_annotator_color(&self.color_hex, alpha),
            stroke_width: self.stroke_width,
            font_size: self.font_size,
            variable_width: has_pen && self.active_tool == AnnotatorTool::Pen,
            points: pts,
            text: String::new(),
        });
        self.active_stroke = Some(vec![(
            cx as i32 + self.safe_canvas_rect.left,
            cy as i32 + self.safe_canvas_rect.top,
        )]);
    }

    pub fn update_input_stroke(&mut self, cx: f32, cy: f32, shift_held: bool) {
        let pressure = if self.inner.settings().enable_pen_pressure
            && let Some(raw_p) = self.active_pen_pressure
        {
            let prev_p = self
                .active_stroke_doc
                .as_ref()
                .and_then(|s| s.points.last())
                .map(|p| p.pressure)
                .unwrap_or(raw_p);
            smooth_pen_pressure(prev_p, raw_p, 0.35)
        } else {
            0.5
        };
        let pt = AnnotatorPoint::new(cx, cy, pressure);
        self.cursor_canvas_pt = Some(pt);

        if self.laser_active {
            if let Some(last) = self.laser_trails.last_mut()
                && last.drawing
                && should_append_freehand_point(&last.stroke.points, pt, 1.75)
            {
                last.stroke.points.push(pt);
            }
            return;
        }

        if self.active_tool == AnnotatorTool::Eraser
            && let Some(prev) = self.last_erase_pt
        {
            self.erase_at_segment(prev, pt);
            self.last_erase_pt = Some(pt);
            return;
        }

        if let Some(ref mut doc_stroke) = self.active_stroke_doc {
            match doc_stroke.tool {
                AnnotatorTool::Pen | AnnotatorTool::Highlighter => {
                    if should_append_freehand_point(&doc_stroke.points, pt, 1.75) {
                        doc_stroke.points.push(pt);
                        if let Some(ref mut legacy) = self.active_stroke {
                            legacy.push((
                                cx as i32 + self.safe_canvas_rect.left,
                                cy as i32 + self.safe_canvas_rect.top,
                            ));
                        }
                    }
                }
                _ => {
                    if doc_stroke.points.len() >= 2 {
                        doc_stroke.points[1] =
                            apply_constrained_endpoint(doc_stroke.tool, self.drag_start_pt, pt, shift_held);
                    }
                }
            }
            return;
        }

        // 悬停高亮检测
        if self.active_tool == AnnotatorTool::Eraser {
            self.hovered_erase_id =
                self.inner.document().find_topmost_hit_stroke(pt, pt, 11.0);
            self.hovered_text_id = None;
        } else if self.active_tool == AnnotatorTool::Text && !self.is_editing_text {
            self.hovered_text_id =
                find_topmost_hit_text_stroke(self.inner.document().strokes(), cx, cy, 6.0);
            self.hovered_erase_id = None;
        } else {
            self.hovered_erase_id = None;
            self.hovered_text_id = None;
        }
    }

    pub fn end_input_stroke(&mut self, commit: bool) {
        self.set_cinema_zoom_follow_paused(false);
        self.last_erase_pt = None;
        if self.laser_active
            && let Some(last) = self.laser_trails.last_mut()
            && last.drawing
        {
            if !commit {
                self.laser_trails.pop();
            } else {
                last.drawing = false;
                last.finished_tick_ms = now_epoch_ms();
            }
            return;
        }

        let legacy = self.active_stroke.take();
        let Some(stroke) = self.active_stroke_doc.take() else {
            return;
        };
        if !commit || stroke.points.is_empty() {
            return;
        }
        let valid = if matches!(stroke.tool, AnnotatorTool::Pen | AnnotatorTool::Highlighter) {
            true
        } else {
            stroke.points.len() >= 2
                && (stroke.points[1].x - stroke.points[0].x)
                    .hypot(stroke.points[1].y - stroke.points[0].y)
                    >= 2.0
        };
        if valid {
            self.inner.document_mut().add_stroke(stroke);
            if let Some(l) = legacy {
                self.strokes.push(l);
            }
        }
    }

    fn erase_at_segment(&mut self, a: AnnotatorPoint, b: AnnotatorPoint) {
        while let Some(id) = self.inner.document().find_topmost_hit_stroke(a, b, 11.0) {
            if !self.inner.document_mut().erase_stroke_by_id(id) {
                break;
            }
        }
        self.hovered_erase_id = None;
    }

    pub fn begin_drag_existing_stroke(&mut self, stroke_id: u64, cx: f32, cy: f32) -> bool {
        let Some(found) = self
            .inner
            .document()
            .strokes()
            .iter()
            .find(|s| s.id == stroke_id)
            .cloned()
        else {
            return false;
        };
        self.dragging_stroke_id = Some(stroke_id);
        self.drag_stroke_before = Some(found.clone());
        self.drag_preview = Some(found);
        self.drag_cursor_start = AnnotatorPoint::new(cx, cy, 0.5);
        self.drag_moved = false;
        true
    }

    pub fn update_drag_existing_stroke(&mut self, cx: f32, cy: f32) {
        let Some(ref before) = self.drag_stroke_before else {
            return;
        };
        let dx = cx - self.drag_cursor_start.x;
        let dy = cy - self.drag_cursor_start.y;
        if dx.hypot(dy) >= 2.0 {
            self.drag_moved = true;
        }
        if self.drag_moved {
            self.drag_preview = Some(translate_stroke(before, dx, dy));
        }
    }

    pub fn end_drag_existing_stroke(&mut self) -> bool {
        let Some(id) = self.dragging_stroke_id.take() else {
            return false;
        };
        let _before = self.drag_stroke_before.take();
        let preview = self.drag_preview.take();
        let moved = self.drag_moved;
        self.drag_moved = false;
        if moved && let Some(final_stroke) = preview {
            return self.inner.document_mut().update_stroke_by_id(id, final_stroke);
        }
        false
    }

    pub fn begin_text_edit_at(&mut self, cx: f32, cy: f32) {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
        }
        let max_x = (self.safe_canvas_rect.width() as f32 - 180.0).max(16.0);
        let max_y = (self.safe_canvas_rect.height() as f32 - 64.0).max(16.0);
        self.is_editing_text = true;
        self.editing_stroke_id = None;
        self.text_origin = AnnotatorPoint::new(
            cx.clamp(12.0, max_x),
            (cy - self.font_size * 0.45).clamp(12.0, max_y),
            0.5,
        );
        self.text_editor = InlineTextEditor::default();
        self.text_caret_blink_ms = now_epoch_ms();
        self.sync_caret_timer();
        self.notify_host_state();
    }

    #[allow(dead_code)]
    pub fn begin_reedit_text_stroke(&mut self, stroke_id: u64) {
        self.begin_reedit_text_stroke_at(stroke_id, None);
    }

    /// 双击已有文本块重新编辑并依据点击坐标精确定位初始光标。
    pub fn begin_reedit_text_stroke_at(
        &mut self,
        stroke_id: u64,
        click_xy: Option<(f32, f32)>,
    ) {
        let Some(existing) = self
            .inner
            .document()
            .strokes()
            .iter()
            .find(|s| s.id == stroke_id && s.tool == AnnotatorTool::Text)
            .cloned()
        else {
            return;
        };
        let Some(origin) = existing.points.first().copied() else {
            return;
        };
        self.is_editing_text = true;
        self.editing_stroke_id = Some(stroke_id);
        self.text_origin = origin;
        self.font_size = clamp_font_size(existing.font_size);
        let r = (existing.color.r * 255.0).round() as u8;
        let g = (existing.color.g * 255.0).round() as u8;
        let b = (existing.color.b * 255.0).round() as u8;
        self.color_hex = format!("#{r:02X}{g:02X}{b:02X}");
        self.text_editor = InlineTextEditor::new(&existing.text);
        if let Some((cx, cy)) = click_xy
            && let Some(char_idx) = self.hit_test_active_text_char_index(cx, cy)
        {
            self.text_editor.set_caret(char_idx, false);
        }
        self.text_caret_blink_ms = now_epoch_ms();
        self.sync_caret_timer();
        self.notify_host_state();
    }

    fn current_canvas_dpi(&self) -> f32 {
        let hwnd_opt = (self.hwnd_raw != 0).then_some(HWND(self.hwnd_raw as *mut c_void));
        overlay_effective_scale(hwnd_opt)
    }

    /// 使用 DirectWrite `GetMetrics` 精确测量文本块包围盒宽高（中英文混排/大字号 0 错位）。
    pub fn measure_text_stroke_size(&self, text: &str, font_size: f32) -> (f32, f32) {
        let dpi = self.current_canvas_dpi();
        let scaled = font_size.clamp(14.0, 72.0) * dpi;
        let max_w = (self.safe_canvas_rect.width() as f32 - self.text_origin.x - 24.0 * dpi)
            .max(220.0 * dpi);
        let measured = with_overlay_gfx(|gfx| {
            let i18n = OverlayI18n::global();
            let fmt = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                scaled,
                TextWeight::Bold,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            )
            .ok()?;
            let layout = create_dwrite_layout(&gfx.dwrite_factory, text, &fmt, max_w, 4096.0).ok()?;
            let mut tm = Default::default();
            if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
                Some((
                    tm.widthIncludingTrailingWhitespace.max(24.0 * dpi),
                    tm.height.max(scaled * 1.25),
                ))
            } else {
                None
            }
        })
        .flatten();
        if let Some(sz) = measured {
            return sz;
        }
        let line_count = text.lines().count().max(1) as f32;
        let max_chars = text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
        (
            (max_chars * font_size * 0.65).max(32.0),
            (line_count * font_size * 1.38).max(28.0),
        )
    }

    /// 计算当前活动内联文本框的可点击矩形（与 `render_active_text_editor_d2d` 1:1 几何同源）。
    pub fn active_text_box_rect(&self) -> Option<RectF> {
        if !self.is_editing_text {
            return None;
        }
        let dpi = self.current_canvas_dpi();
        let snap = self.text_editor.composition_display();
        let (tw, th) = if snap.display_text.is_empty() {
            let scaled = self.font_size.clamp(14.0, 72.0) * dpi;
            (scaled * 2.0, scaled * 1.32)
        } else {
            self.measure_text_stroke_size(&snap.display_text, self.font_size)
        };
        let pad_x = 10.0 * dpi;
        let pad_y = 6.0 * dpi;
        Some(RectF::new(
            self.text_origin.x - pad_x,
            self.text_origin.y - pad_y,
            self.text_origin.x + tw.max(148.0 * dpi) + pad_x,
            self.text_origin.y + th + pad_y,
        ))
    }

    /// 使用 DirectWrite `HitTestPoint` 将画布坐标精确映射至活动文本框 UTF-8 字符索引。
    pub fn hit_test_active_text_char_index(&self, cx: f32, cy: f32) -> Option<usize> {
        if !self.is_editing_text {
            return None;
        }
        let text = self.text_editor.text();
        if text.is_empty() {
            return Some(0);
        }
        let dpi = self.current_canvas_dpi();
        let scaled = self.font_size.clamp(14.0, 72.0) * dpi;
        let max_w = (self.safe_canvas_rect.width() as f32 - self.text_origin.x - 24.0 * dpi)
            .max(220.0 * dpi);
        let rel_x = (cx - self.text_origin.x).max(0.0);
        let rel_y = (cy - self.text_origin.y).max(0.0);

        with_overlay_gfx(|gfx| {
            let i18n = OverlayI18n::global();
            let fmt = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                scaled,
                TextWeight::Bold,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            )
            .ok()?;
            let layout =
                create_dwrite_layout(&gfx.dwrite_factory, &text, &fmt, max_w, 4096.0).ok()?;
            let mut is_trailing = windows::core::BOOL(0);
            let mut is_inside = windows::core::BOOL(0);
            let mut htm = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                layout
                    .HitTestPoint(rel_x, rel_y, &mut is_trailing, &mut is_inside, &mut htm)
                    .ok()?;
            }
            let target_u16 = htm.textPosition + if is_trailing.as_bool() { htm.length } else { 0 };
            let mut acc_u16 = 0u32;
            for (char_idx, ch) in text.chars().enumerate() {
                if acc_u16 >= target_u16 {
                    return Some(char_idx);
                }
                acc_u16 += ch.len_utf16() as u32;
            }
            Some(text.chars().count())
        })
        .flatten()
    }

    /// 计算活动文本光标当前在画布上的精确 `(x, y, line_h)`（用于 IME 候选框实时跟随光标）。
    pub fn active_text_caret_canvas_pos(&self) -> (i32, i32, i32) {
        let dpi = self.current_canvas_dpi();
        let scaled = self.font_size.clamp(14.0, 72.0) * dpi;
        let snap = self.text_editor.composition_display();
        if snap.display_text.is_empty() {
            return (
                self.text_origin.x as i32,
                self.text_origin.y as i32,
                (scaled * 1.25) as i32,
            );
        }
        let max_w = (self.safe_canvas_rect.width() as f32 - self.text_origin.x - 24.0 * dpi)
            .max(220.0 * dpi);
        let pos = with_overlay_gfx(|gfx| {
            let i18n = OverlayI18n::global();
            let fmt = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                scaled,
                TextWeight::Bold,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            )
            .ok()?;
            let layout =
                create_dwrite_layout(&gfx.dwrite_factory, &snap.display_text, &fmt, max_w, 4096.0)
                    .ok()?;
            let u16_caret = snap
                .display_text
                .chars()
                .take(snap.caret_chars)
                .map(char::len_utf16)
                .sum::<usize>() as u32;
            let mut hx = 0.0f32;
            let mut hy = 0.0f32;
            let mut htm = DWRITE_HIT_TEST_METRICS::default();
            if unsafe { layout.HitTestTextPosition(u16_caret, false, &mut hx, &mut hy, &mut htm) }
                .is_ok()
            {
                let lh = if htm.height > 1.0 {
                    htm.height
                } else {
                    scaled * 1.25
                };
                Some((
                    (self.text_origin.x + hx) as i32,
                    (self.text_origin.y + hy) as i32,
                    lh as i32,
                ))
            } else {
                None
            }
        })
        .flatten();
        pos.unwrap_or((
            self.text_origin.x as i32,
            self.text_origin.y as i32,
            (scaled * 1.25) as i32,
        ))
    }

    /// 1000Hz 高回报率鼠标拖拽期间按 8ms 合帧节流呈递画布，避免 D2D 过载掉帧。
    pub fn render_canvas_throttled(&mut self) -> Result<(), String> {
        let now = now_epoch_ms();
        if now.saturating_sub(self.last_drag_render_ms) < 8 {
            return Ok(());
        }
        self.last_drag_render_ms = now;
        self.render_canvas()
    }

    pub fn commit_active_text_edit(&mut self, commit: bool) {
        if !self.is_editing_text {
            return;
        }
        let existing_id = self.editing_stroke_id.take();
        self.is_editing_text = false;
        self.text_selecting = false;
        let text = self.text_editor.text();
        let empty = self.text_editor.is_whitespace_only();
        let origin = self.text_origin;
        self.text_editor = InlineTextEditor::default();

        if commit {
            let (est_w, est_h) = self.measure_text_stroke_size(&text, self.font_size);
            let p1 = AnnotatorPoint::new(origin.x + est_w, origin.y + est_h, 0.5);
            let stroke = AnnotatorStroke {
                id: existing_id.unwrap_or(0),
                tool: AnnotatorTool::Text,
                color: resolve_annotator_color(&self.color_hex, 1.0),
                stroke_width: self.stroke_width,
                font_size: self.font_size,
                variable_width: false,
                points: vec![origin, p1],
                text,
            };
            if let Some(id) = existing_id {
                if empty {
                    let _ = self.inner.document_mut().erase_stroke_by_id(id);
                } else {
                    let _ = self.inner.document_mut().update_stroke_by_id(id, stroke);
                }
            } else if !empty {
                self.inner.document_mut().add_stroke(stroke);
            }
        }
        self.sync_caret_timer();
        self.notify_host_state();
    }

    fn sync_caret_timer(&self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let h = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return;
            }
            if self.is_editing_text {
                let _ = SetTimer(
                    Some(h),
                    input::TIMER_CARET_BLINK_ID,
                    input::CARET_BLINK_MS as u32,
                    None,
                );
            } else {
                let _ = KillTimer(Some(h), input::TIMER_CARET_BLINK_ID);
            }
        }
    }

    fn sync_animation_timer(&self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let h = HWND(self.hwnd_raw as *mut c_void);
        let active = !self.laser_trails.is_empty() || self.status_feedback.is_some();
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return;
            }
            if active {
                let _ = SetTimer(Some(h), input::TIMER_LASER_FADE_ID, 16, None);
            } else {
                let _ = KillTimer(Some(h), input::TIMER_LASER_FADE_ID);
            }
        }
    }

    /// 推进激光笔淡出与文本光标闪烁动画；有活跃动画时返回 `true`。
    pub fn tick_animations(&mut self, now_ms: u64) -> bool {
        let mut dirty = false;
        if !self.laser_trails.is_empty() {
            let prev_len = self.laser_trails.len();
            self.laser_trails.retain(|item| {
                item.drawing
                    || now_ms.saturating_sub(item.finished_tick_ms)
                        < ZOOM_LASER_HOLD_MS + ZOOM_LASER_FADE_MS
            });
            if !self.laser_trails.is_empty() || self.laser_trails.len() != prev_len {
                dirty = true;
            }
        }
        if let Some((_, until)) = self.status_feedback
            && now_ms >= until
        {
            self.status_feedback = None;
            dirty = true;
        }
        if self.is_editing_text {
            dirty = true;
        }
        if !dirty {
            self.sync_animation_timer();
        }
        if self.inner.mode() == AnnotatorMode::Inactive {
            if self.laser_trails.is_empty() && self.status_feedback.is_none() {
                if self.hwnd_raw != 0 {
                    hide_native_window("screen_annotator", self.hwnd_raw);
                    release_native_presenter_for_hwnd(self.hwnd_raw);
                }
            } else if dirty {
                let _ = self.render_canvas();
            }
        } else if dirty {
            let _ = self.render_canvas();
        }
        dirty
    }

    /// 导出合成画板快照至系统剪贴板 (`CF_DIB`) 与截图目录 PNG。
    pub fn save_and_copy_snapshot(&mut self) -> Result<Option<PathBuf>, String> {
        let rect = self.safe_canvas_rect;
        let w = rect.width().max(1) as u32;
        let h = rect.height().max(1) as u32;

        let mut base = if self.board_mode == AnnotatorBoardMode::Transparent {
            // 透明幕布抓拍桌面底图前先临时隐藏自身画布与工具栏，避免将标注和工具栏重复烘焙入底图
            let canvas_h = (self.hwnd_raw != 0).then_some(HWND(self.hwnd_raw as *mut c_void));
            let tb_h =
                (self.toolbar_hwnd_raw != 0).then_some(HWND(self.toolbar_hwnd_raw as *mut c_void));
            let canvas_was_vis = canvas_h
                .is_some_and(|ch| unsafe { IsWindow(Some(ch)).as_bool() && IsWindowVisible(ch).as_bool() });
            let tb_was_vis = tb_h
                .is_some_and(|th| unsafe { IsWindow(Some(th)).as_bool() && IsWindowVisible(th).as_bool() });
            if canvas_was_vis && let Some(ch) = canvas_h {
                unsafe {
                    let _ = ShowWindow(ch, SW_HIDE);
                }
            }
            if tb_was_vis && let Some(th) = tb_h {
                unsafe {
                    let _ = ShowWindow(th, SW_HIDE);
                }
            }
            let captured = capture_virtual_screen_bgra(rect);
            if canvas_was_vis && let Some(ch) = canvas_h {
                unsafe {
                    let _ = ShowWindow(ch, SW_SHOWNOACTIVATE);
                }
            }
            if tb_was_vis && let Some(th) = tb_h {
                unsafe {
                    let _ = ShowWindow(th, SW_SHOWNOACTIVATE);
                }
            }
            captured.unwrap_or_else(|| {
                ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Premul)
                    .expect("alloc fallback annotator snap")
            })
        } else {
            ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Premul)
                .ok_or_else(|| "alloc board snapshot failed".to_string())?
        };
        let mut scene = self.build_render_scene(now_epoch_ms(), false);
        scene.draw_hit_floor = false;
        scene.cursor = None;
        scene.status_toast = None;

        let overlay_img = with_overlay_gfx(|gfx| {
            let i18n = OverlayI18n::global();
            let pal = OverlayThemeHub::global().current_palette();
            render_d2d_offscreen_premul(gfx, w, h, |rt| {
                render_annotator_scene_d2d(gfx, rt, &scene, &pal, i18n);
            })
        })
        .ok_or_else(|| "SharedGraphics unavailable".to_string())??;

        let mut premul_base = base.convert_to(PixelFormat::Bgra8Premul);
        composite_premul_onto(&mut premul_base, &overlay_img, 0, 0);
        base = premul_base;

        let _ = write_image_to_clipboard_dib(&base);
        let dir = resolve_capture_save_dir();
        let saved_path = write_image_png_to_dir(&base, &dir, "Annotator").ok();
        let i18n = OverlayI18n::global();
        self.status_feedback = Some((
            i18n.tr("保存 / 复制", "Save / Copy"),
            now_epoch_ms().saturating_add(STATUS_TOAST_DURATION_MS),
        ));
        if self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas();
        }
        Ok(saved_path)
    }

    pub fn build_render_scene(&self, now_ms: u64, include_hit_floor: bool) -> AnnotatorRenderScene {
        let mut strokes: Vec<AnnotatorStroke> = self
            .inner
            .document()
            .strokes()
            .iter()
            .filter(|s| self.editing_stroke_id != Some(s.id))
            .cloned()
            .collect();

        // 兼容旧版直接向 `self.strokes` 写入的调用方
        if strokes.is_empty() && !self.strokes.is_empty() {
            for (idx, poly) in self.strokes.iter().enumerate() {
                let pts = poly
                    .iter()
                    .map(|&(x, y)| {
                        AnnotatorPoint::new(
                            (x - self.safe_canvas_rect.left) as f32,
                            (y - self.safe_canvas_rect.top) as f32,
                            0.5,
                        )
                    })
                    .collect();
                strokes.push(AnnotatorStroke {
                    id: (idx + 1) as u64,
                    tool: self.active_tool,
                    color: resolve_annotator_color(&self.color_hex, 1.0),
                    stroke_width: self.stroke_width,
                    font_size: self.font_size,
                    variable_width: false,
                    points: pts,
                    text: String::new(),
                });
            }
        }

        let laser_trails = self
            .laser_trails
            .iter()
            .filter_map(|item| {
                let op = if item.drawing {
                    1.0
                } else {
                    compute_zoom_laser_stroke_opacity(
                        now_ms.saturating_sub(item.finished_tick_ms),
                        ZOOM_LASER_HOLD_MS,
                        ZOOM_LASER_FADE_MS,
                    )
                };
                (op > 0.01).then(|| (item.stroke.clone(), op))
            })
            .collect();

        let active_text_edit = if self.is_editing_text {
            let elapsed = now_ms.saturating_sub(self.text_caret_blink_ms);
            let caret_visible = (elapsed / input::CARET_BLINK_MS).is_multiple_of(2);
            Some(self.text_editor.to_render_view(
                self.text_origin,
                resolve_annotator_color(&self.color_hex, 1.0),
                self.font_size,
                caret_visible,
            ))
        } else {
            None
        };

        let mode = self.effective_mode();
        let cursor = if mode == AnnotatorMode::Drawing {
            self.cursor_canvas_pt.map(|p| AnnotatorCursorView {
                x: p.x,
                y: p.y,
                tool: self.active_tool,
                laser_active: self.laser_active,
                color: resolve_annotator_color(&self.color_hex, 1.0),
                stroke_width: self.stroke_width,
            })
        } else {
            None
        };

        let hwnd_opt = (self.hwnd_raw != 0).then_some(HWND(self.hwnd_raw as *mut c_void));
        let ui_scale = overlay_effective_scale(hwnd_opt);

        AnnotatorRenderScene {
            canvas_size: (
                self.safe_canvas_rect.width().max(1) as f32,
                self.safe_canvas_rect.height().max(1) as f32,
            ),
            board_mode: self.board_mode,
            draw_hit_floor: include_hit_floor
                && mode == AnnotatorMode::Drawing
                && self.board_mode == AnnotatorBoardMode::Transparent,
            strokes,
            active_stroke: self.active_stroke_doc.clone(),
            laser_trails,
            hovered_erase_id: self.hovered_erase_id,
            hovered_text_id: self.hovered_text_id,
            dragging_id: self.dragging_stroke_id,
            drag_preview: self.drag_preview.clone(),
            active_text_edit,
            cursor,
            ui_scale,
            status_toast: self.status_feedback.as_ref().map(|(s, _)| s.clone()),
        }
    }

    pub fn render_canvas(&mut self) -> Result<(), String> {
        let rect = self.safe_canvas_rect;
        let passthrough = self.effective_mode() != AnnotatorMode::Drawing;
        let was_visible = self.hwnd_raw != 0
            && unsafe { IsWindowVisible(HWND(self.hwnd_raw as *mut c_void)).as_bool() };
        let entering_drawing =
            !passthrough && (self.pending_foreground_claim || (!cfg!(test) && !was_visible));

        let hwnd = ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_SCREEN_ANNOTATOR,
            "Tools3000 Screen Annotator",
            Some(input::annotator_canvas_wnd_proc),
            IDC_CROSS,
            rect,
            passthrough,
            passthrough,
            false,
            0,
        )?;
        let scene = self.build_render_scene(now_epoch_ms(), true);
        let res = present_dcomp_or_layered_d2d_window(
            OverlaySurfaceTier::DynamicSwapChain,
            "screen_annotator",
            hwnd,
            rect,
            0,
            255,
            passthrough,
            None,
            |gfx, rt, palette, _| {
                let i18n = OverlayI18n::global();
                render_annotator_scene_d2d(gfx, rt, &scene, palette, i18n);
            },
        );
        self.pending_foreground_claim = false;
        let raise_toolbar_topmost = |tb_raw: usize| {
            if tb_raw == 0 {
                return;
            }
            let tb = HWND(tb_raw as *mut c_void);
            unsafe {
                if IsWindow(Some(tb)).as_bool() && IsWindowVisible(tb).as_bool() {
                    let _ = SetWindowPos(
                        tb,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        };
        if entering_drawing {
            let fg_is_canvas = unsafe { GetForegroundWindow() == hwnd };
            if !fg_is_canvas {
                self.foreground_claim_count = self.foreground_claim_count.saturating_add(1);
                if !cfg!(test) {
                    raise_toolbar_topmost(self.toolbar_hwnd_raw);
                    let _ = crate::native_win::claim_modal_overlay_foreground(hwnd);
                    raise_toolbar_topmost(self.toolbar_hwnd_raw);
                }
            }
        }
        // 只要工具栏可见，保证其 Z-Order 恒浮于画布上方，绝不因画布提升/重绘反超遮挡
        raise_toolbar_topmost(self.toolbar_hwnd_raw);
        res
    }

    pub(crate) fn hide_toolbar_hover_tooltip(&self) {
        if self.toolbar_tooltip_hwnd_raw != 0 {
            hide_native_window("annotator_toolbar_tooltip", self.toolbar_tooltip_hwnd_raw);
        }
    }

    /// 同步屏幕画笔工具栏悬停微晶 Tooltip + 快捷键键帽胶囊（自动上下避让与工作区防裁切，100% 鼠标穿透不抢焦）。
    fn sync_toolbar_hover_tooltip(&mut self, toolbar_rect: RectI, dpi_scale: f32) {
        if !self.show_toolbar
            || self.inner.mode() == AnnotatorMode::Inactive
            || self.toolbar_dragging
            || self.toolbar_pressed != ToolbarItemKind::None
            || self.toolbar_hovered == ToolbarItemKind::None
            || cfg!(test)
        {
            self.hide_toolbar_hover_tooltip();
            return;
        }
        let i18n = OverlayI18n::global();
        let is_text_mode = self.active_tool == AnnotatorTool::Text || self.is_editing_text;
        let passthrough = self.effective_mode() == AnnotatorMode::Passthrough;
        let Some((label, shortcut)) =
            toolbar_item_tooltip(self.toolbar_hovered, is_text_mode, passthrough, i18n)
        else {
            self.hide_toolbar_hover_tooltip();
            return;
        };
        let Some(local_anchor) = toolbar_item_anchor_rect(&self.toolbar_layout, self.toolbar_hovered)
        else {
            self.hide_toolbar_hover_tooltip();
            return;
        };
        let s = dpi_scale.clamp(0.75, 4.0);
        let Some((tip_w, tip_h)) = with_overlay_gfx(|gfx| {
            measure_floating_tooltip_d2d(gfx, &label, shortcut, s, 11.8, false, 320.0, i18n)
        })
        .flatten() else {
            self.hide_toolbar_hover_tooltip();
            return;
        };

        let cap = self.toolbar_layout.capsule_rect;
        let anchor_screen = RectF::new(
            toolbar_rect.left as f32 + local_anchor.left,
            toolbar_rect.top as f32 + cap.top,
            toolbar_rect.left as f32 + local_anchor.right,
            toolbar_rect.top as f32 + cap.bottom,
        );
        let work = query_monitor_work_area_for_rect(toolbar_rect);
        let margin = 8.0 * s;
        let work_bounds = RectF::new(
            work.left as f32 + margin,
            work.top as f32 + margin,
            (work.right as f32 - margin).max(work.left as f32 + margin + tip_w),
            (work.bottom as f32 - margin).max(work.top as f32 + margin + tip_h),
        );
        let tip_screen =
            compute_floating_tooltip_rect(tip_w, tip_h, anchor_screen, work_bounds, 6.0 * s, false);
        let sp = floating_tooltip_shadow_pad_px(s);
        let pop_rect = RectI::from_xywh(
            (tip_screen.left - sp).floor() as i32,
            (tip_screen.top - sp).floor() as i32,
            (tip_w + sp * 2.0).ceil() as i32,
            (tip_h + sp * 2.0).ceil() as i32,
        );
        let hide_tb = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::AnnotatorToolbar,
        );
        let Ok(tt_hwnd) = ensure_dcomp_popup_window(
            &mut self.toolbar_tooltip_hwnd_raw,
            CLASS_ANNOTATOR_TOOLBAR_TOOLTIP,
            "Tools3000 Screen Annotator Tooltip",
            Some(annotator_toolbar_tooltip_wnd_proc),
            IDC_ARROW,
            pop_rect,
            true,
            true,
            hide_tb,
            0,
        ) else {
            return;
        };
        crate::capture_visibility::apply_category_display_affinity(
            tt_hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::AnnotatorToolbar,
        );
        let snap = OverlayThemeHub::global().snapshot();
        let bq = crate::native_win::make_backdrop_query(pop_rect, &snap);
        let _ = present_dcomp_or_layered_glass_window(
            OverlaySurfaceTier::StaticSurface,
            "annotator_toolbar_tooltip",
            tt_hwnd,
            pop_rect,
            0,
            252,
            true,
            Some(true),
            Some(&bq),
            |gfx, rt, palette, _, _| {
                let local_tip = RectF::from_xywh(sp, sp, tip_w, tip_h);
                draw_floating_tooltip_at_rect_d2d(
                    gfx,
                    rt,
                    local_tip,
                    &label,
                    shortcut,
                    s,
                    11.8,
                    false,
                    palette,
                    OverlayI18n::global(),
                );
            },
        );
        unsafe {
            let _ = SetWindowPos(
                tt_hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn render_toolbar(&mut self) -> Result<(), String> {
        if !self.show_toolbar || self.inner.mode() == AnnotatorMode::Inactive {
            self.hide_toolbar_hover_tooltip();
            hide_native_window("annotator_toolbar", self.toolbar_hwnd_raw);
            return Ok(());
        }
        let i18n = OverlayI18n::global();
        let zoom_ctx = crate::overlays::spotlight_zoom::global_spotlight_overlay()
            .try_lock()
            .ok()
            .and_then(|sp| {
                if sp.is_zoom_active() {
                    Some((sp.current_zoom_factor(), sp.visible_logical_viewport_rect()))
                } else {
                    None
                }
            });
        let anchor_pt = self
            .toolbar_pos
            .unwrap_or((self.safe_canvas_rect.left + 320, self.safe_canvas_rect.top + 32));
        let base_dpi = overlay_effective_scale_for_point(anchor_pt);
        // 放大态工具栏按 1/sqrt(zoom) 柔和缩放（带下限保护），防止 2x~4x 放大后溢出视口或遮满屏幕
        let dpi_scale = if let Some((z, _)) = zoom_ctx {
            (base_dpi / z.max(1.0).sqrt()).max(0.55)
        } else {
            base_dpi
        };
        let layout = compute_annotator_toolbar_layout(dpi_scale, i18n.is_rtl());
        self.toolbar_layout = layout.clone();

        let rect = if let Some((_, Some(vp))) = zoom_ctx {
            // 电影放大活跃时锚定到放大逻辑可见视口内（优先底边中线或用户位置夹紧在视口内）
            if let Some((px, py)) = self.toolbar_pos {
                let max_x = (vp.right - layout.window_width).max(vp.left);
                let max_y = (vp.bottom - layout.window_height).max(vp.top);
                RectI::from_xywh(
                    px.clamp(vp.left, max_x),
                    py.clamp(vp.top, max_y),
                    layout.window_width,
                    layout.window_height,
                )
            } else {
                let x = vp.left + (vp.width() - layout.window_width) / 2;
                let y = (vp.bottom - layout.window_height - (12.0 * dpi_scale) as i32).max(vp.top);
                RectI::from_xywh(x, y, layout.window_width, layout.window_height)
            }
        } else if let Some((px, py)) = self.toolbar_pos {
            RectI::from_xywh(px, py, layout.window_width, layout.window_height)
        } else {
            let work = query_primary_work_area();
            let pos = compute_default_toolbar_position(
                work,
                layout.window_width,
                layout.window_height,
                dpi_scale,
            );
            self.toolbar_pos = Some((pos.left, pos.top));
            pos
        };

        let hide_tb = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::AnnotatorToolbar,
        );
        let hwnd = ensure_dcomp_popup_window(
            &mut self.toolbar_hwnd_raw,
            CLASS_ANNOTATOR_TOOLBAR,
            "Tools3000 Screen Annotator Toolbar",
            Some(input::annotator_toolbar_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            true,
            hide_tb,
            0,
        )?;
        crate::capture_visibility::apply_category_display_affinity(
            hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::AnnotatorToolbar,
        );
        // 内核级 Owner Z-Order 绑定：确保工具栏恒稳浮于画布上方，绝不被画布反超遮挡
        if self.hwnd_raw != 0 {
            let canvas_h = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                if IsWindow(Some(canvas_h)).as_bool() {
                    let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, self.hwnd_raw as isize);
                }
            }
        }
        sync_window_ime_enabled(hwnd, false);

        let state = AnnotatorToolbarRenderState {
            mode: self.effective_mode(),
            active_tool: self.active_tool,
            laser_active: self.laser_active,
            color_hex: self.color_hex.clone(),
            stroke_width: self.stroke_width,
            font_size: self.font_size,
            is_editing_text: self.is_editing_text,
            board_mode: self.board_mode,
            can_undo: self.inner.document().can_undo(),
            can_redo: self.inner.document().can_redo(),
            has_strokes: !self.inner.document().strokes().is_empty(),
            hovered: self.toolbar_hovered,
            pressed: self.toolbar_pressed,
            dpi_scale,
            show_status_pill: false,
        };

        let bq = crate::native_win::make_backdrop_query(rect, &OverlayThemeHub::global().snapshot());
        let res = present_dcomp_or_layered_glass_window(
            OverlaySurfaceTier::StaticSurface,
            "annotator_toolbar",
            hwnd,
            rect,
            layout.corner_radius.round() as i32,
            255,
            true,
            Some(true),
            Some(&bq),
            |gfx, rt, palette, floating_style, bg_ctx| {
                render_annotator_toolbar_scene_d2d(
                    gfx,
                    rt,
                    (0.0, 0.0),
                    &layout,
                    &state,
                    palette,
                    floating_style,
                    bg_ctx,
                    OverlayI18n::global(),
                );
            },
        );
        if !cfg!(test) {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        self.sync_toolbar_hover_tooltip(rect, dpi_scale);
        res
    }

    pub fn consume_stream_events(&mut self, slots: &[InputStreamSlot]) -> usize {
        let mut count = 0usize;
        let now = now_epoch_ms();
        let (zoom_active, zoom_level) = crate::overlays::spotlight_zoom::global_spotlight_overlay()
            .try_lock()
            .map(|sp| (sp.is_zoom_active(), sp.current_zoom_factor()))
            .unwrap_or((false, 1.0));

        // 非放大态下若残留瞬态激光画圈，立即安全收口并解锁跟焦
        if !zoom_active && self.zoom_quick_draw_active {
            self.zoom_quick_draw_active = false;
            self.set_cinema_zoom_follow_paused(false);
            if let Some(last) = self.laser_trails.last_mut()
                && last.drawing
            {
                last.drawing = false;
                last.finished_tick_ms = now;
            }
        }

        for &slot in slots {
            // 1. 穿透模式双击 Esc 450ms 退出门控（接通 on_passthrough_escape）
            if slot.event_kind == InputStreamEventKind::KeyDown as u32
                && slot.vk_or_button as u16 == VK_ESCAPE.0
                && self.effective_mode() == AnnotatorMode::Passthrough
            {
                let should_exit = if self.passthrough_on_empty {
                    let hit = should_exit_passthrough_on_double_escape(
                        self.last_passthrough_esc_ms,
                        now,
                        DOUBLE_ESCAPE_WINDOW_MS,
                    );
                    self.last_passthrough_esc_ms = if hit { 0 } else { now };
                    hit
                } else {
                    self.inner.on_passthrough_escape(now)
                };
                if should_exit {
                    self.dismiss();
                    return count + 1;
                }
                count += 1;
                continue;
            }

            // 2. 电影放大活跃期 + 非持久画图态：Alt+左键瞬态激光画圈（自动锁镜 + 反向倍率线宽补偿 + 实时虚拟桌面同步）
            if zoom_active && self.effective_mode() != AnnotatorMode::Drawing {
                if slot.event_kind == InputStreamEventKind::MouseButtonDown as u32
                    && (slot.vk_or_button & 0x01) != 0
                {
                    let alt_down = unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 };
                    if alt_down {
                        // 1:1 对齐 v1.7.25 ScreenAnnotatorZoomBridge.cpp:117：起手必先同步真实全屏/多屏虚拟桌面，
                        // 彻底根治高分屏（如 3456x2160）停留在 1920x1080 默认画布被裁切 3/4 的缺陷。
                        if !cfg!(test) {
                            self.update_virtual_desktop(query_virtual_screen_full_rect());
                        }
                        let cx = (slot.x - self.safe_canvas_rect.left) as f32;
                        let cy = (slot.y - self.safe_canvas_rect.top) as f32;
                        self.zoom_quick_draw_active = true;
                        self.set_cinema_zoom_follow_paused(true);
                        for s in &mut self.laser_trails {
                            if s.drawing {
                                s.drawing = false;
                                s.finished_tick_ms = now;
                            }
                        }
                        let w = compute_zoom_compensated_stroke_width(
                            self.stroke_width.max(4.5),
                            zoom_level,
                        );
                        self.laser_trails.push(ZoomLaserStroke {
                            stroke: AnnotatorStroke {
                                id: 0,
                                tool: AnnotatorTool::Pen,
                                color: resolve_annotator_color(&self.color_hex, 1.0),
                                stroke_width: w,
                                font_size: self.font_size,
                                variable_width: false,
                                points: vec![AnnotatorPoint::new(cx, cy, 0.5)],
                                text: String::new(),
                            },
                            drawing: true,
                            finished_tick_ms: 0,
                        });
                        if self.laser_trails.len() > 32 {
                            self.laser_trails.remove(0);
                        }
                        self.sync_animation_timer();
                        let _ = self.render_canvas();
                        // 若处于 Track 2 虚拟光标态，立刻将光标层提到画布上方，绝不被红线盖住
                        if let Ok(sp) =
                            crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock()
                            && sp.needs_virtual_cursor_sync()
                        {
                            sp.raise_z_order_above_annotator();
                        }
                        count += 1;
                        continue;
                    }
                } else if slot.event_kind == InputStreamEventKind::MouseMove as u32
                    && self.zoom_quick_draw_active
                {
                    let cx = (slot.x - self.safe_canvas_rect.left) as f32;
                    let cy = (slot.y - self.safe_canvas_rect.top) as f32;
                    let pt = AnnotatorPoint::new(cx, cy, 0.5);
                    if let Some(last) = self.laser_trails.last_mut()
                        && last.drawing
                        && should_append_freehand_point(&last.stroke.points, pt, 1.75)
                    {
                        last.stroke.points.push(pt);
                        let _ = self.render_canvas_throttled();
                    }
                    count += 1;
                    continue;
                } else if slot.event_kind == InputStreamEventKind::MouseButtonUp as u32
                    && self.zoom_quick_draw_active
                {
                    self.zoom_quick_draw_active = false;
                    self.set_cinema_zoom_follow_paused(false);
                    if let Some(last) = self.laser_trails.last_mut()
                        && last.drawing
                    {
                        last.drawing = false;
                        last.finished_tick_ms = now;
                    }
                    self.sync_animation_timer();
                    let _ = self.render_canvas();
                    count += 1;
                    continue;
                }
            }

            if slot.event_kind == InputStreamEventKind::MouseMove as u32 {
                let cx = (slot.x - self.safe_canvas_rect.left) as f32;
                let cy = (slot.y - self.safe_canvas_rect.top) as f32;
                if self.active_stroke_doc.is_some()
                    || (self.laser_active
                        && self.laser_trails.last().is_some_and(|l| l.drawing))
                {
                    self.update_input_stroke(cx, cy, false);
                }
                if let Some(ref mut s) = self.active_stroke {
                    s.push((slot.x, slot.y));
                }
                count += 1;
            }
        }
        if count > 0 && self.inner.mode() != AnnotatorMode::Inactive {
            let _ = self.render_canvas_throttled();
        }
        count
    }

    fn sync_canvas_ex_style(&self, passthrough: bool) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        sync_popup_click_through_ex_style(hwnd, passthrough, Some(passthrough));
    }

    fn notify_host_state(&self) {
        if OverlayIpcClient::global().has_pipe_session() {
            let mode = self.effective_mode();
            let _ = OverlayIpcClient::global().notify_host(
                "annotator.stateChanged",
                json!({
                    "active": mode != AnnotatorMode::Inactive,
                    "passthrough": mode == AnnotatorMode::Passthrough,
                    "textEditing": self.is_editing_text,
                }),
            );
        }
    }
}

static ANNOTATOR_HOST: OnceLock<Mutex<ScreenAnnotatorHostOverlay>> = OnceLock::new();

pub fn global_screen_annotator() -> &'static Mutex<ScreenAnnotatorHostOverlay> {
    ANNOTATOR_HOST.get_or_init(|| Mutex::new(ScreenAnnotatorHostOverlay::default()))
}

unsafe extern "system" fn annotator_toolbar_tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 离屏渲染辅助：供单元测试直接生成场景验证（不创建 Win32 HWND）。
#[allow(dead_code)]
pub fn render_annotator_snapshot_offscreen(
    gfx: &SharedGraphics,
    scene: &AnnotatorRenderScene,
    w: u32,
    h: u32,
) -> Result<ImageBuf, String> {
    let i18n = OverlayI18n::global();
    let pal = OverlayThemeHub::global().current_palette();
    render_d2d_offscreen_premul(gfx, w, h, |rt| {
        render_annotator_scene_d2d(gfx, rt, scene, &pal, i18n);
    })
}

#[cfg(test)]
mod tests;
