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
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_overlays::screen_annotator::{
    DEFAULT_FONT_SIZE, DEFAULT_HIGHLIGHTER_OPACITY, DEFAULT_STROKE_WIDTH, clamp_font_size,
    clamp_stroke_width, normalize_annotator_hex_color, resolve_annotator_color,
    should_append_freehand_point, smooth_pen_pressure,
};
use t3k_overlays::{
    AnnotatorMode, AnnotatorPoint, AnnotatorStroke, AnnotatorTool, DEFAULT_MAX_TEXTURE_DIM,
    ScreenAnnotatorOverlay, ScreenAnnotatorSettings, ZOOM_LASER_FADE_MS, ZOOM_LASER_HOLD_MS,
    ZoomLaserStroke, compute_focus_assist_safe_canvas_rect, compute_zoom_laser_stroke_opacity,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_CROSS,
    IsWindow, IsWindowVisible, KillTimer, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    capture_virtual_screen_bgra, ensure_layered_popup_window, hide_native_window, now_epoch_ms,
    present_layered_d2d_window, present_layered_glass_d2d_window, query_primary_work_area,
    resolve_capture_save_dir, with_overlay_gfx, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{overlay_effective_scale, overlay_effective_scale_for_point};
use crate::render::d2d::SharedGraphics;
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
    render_annotator_toolbar_scene_d2d, tool_localized_name,
};

pub const CLASS_SCREEN_ANNOTATOR: &str = "Tools3000_ScreenAnnotatorOverlay";
pub const CLASS_ANNOTATOR_TOOLBAR: &str = "Tools3000_ScreenAnnotatorToolbar";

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
            pending_foreground_claim: false,
            foreground_claim_count: 0,
        }
    }
}

impl ScreenAnnotatorHostOverlay {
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
        }
    }

    pub fn toggle(&mut self) -> AnnotatorMode {
        if self.is_editing_text {
            self.commit_active_text_edit(true);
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
            }
            let _ = self.render_canvas();
            if self.show_toolbar {
                let _ = self.render_toolbar();
            } else {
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
        }
        let _ = self.render_canvas();
        if self.show_toolbar {
            let _ = self.render_toolbar();
        }
        self.notify_host_state();
        next
    }

    pub fn dismiss(&mut self) {
        if self.inner.mode() == AnnotatorMode::Inactive {
            return;
        }
        self.passthrough_on_empty = false;
        while self.inner.mode() != AnnotatorMode::Inactive {
            let mut s = self.inner.settings().clone();
            s.exit_behavior = "clear".to_string();
            self.inner.update_settings(s);
            let _ = self.inner.toggle();
        }
        self.cleanup_on_exit();
    }

    fn cleanup_on_exit(&mut self) {
        self.passthrough_on_empty = false;
        self.pending_foreground_claim = false;
        self.active_pen_pressure = None;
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
        hide_native_window("annotator_toolbar", self.toolbar_hwnd_raw);
        hide_native_window("screen_annotator", self.hwnd_raw);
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
        let step = if wheel_delta > 0 { 1.0 } else { -1.0 };
        if self.active_tool == AnnotatorTool::Text || self.is_editing_text {
            self.font_size = clamp_font_size(self.font_size + step * 2.0);
        } else {
            self.stroke_width = clamp_stroke_width(self.stroke_width + step);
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

    pub fn begin_reedit_text_stroke(&mut self, stroke_id: u64) {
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
        self.text_caret_blink_ms = now_epoch_ms();
        self.sync_caret_timer();
        self.notify_host_state();
    }

    pub fn commit_active_text_edit(&mut self, commit: bool) {
        if !self.is_editing_text {
            return;
        }
        let existing_id = self.editing_stroke_id.take();
        self.is_editing_text = false;
        let text = self.text_editor.text();
        let empty = self.text_editor.is_whitespace_only();
        let origin = self.text_origin;
        self.text_editor = InlineTextEditor::default();

        if commit {
            let line_count = text.lines().count().max(1) as f32;
            let max_chars = text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
            let est_w = (max_chars * self.font_size * 0.65).max(32.0);
            let est_h = (line_count * self.font_size * 1.38).max(28.0);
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
        if dirty && self.inner.mode() != AnnotatorMode::Inactive {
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
        let passthrough = self.effective_mode() == AnnotatorMode::Passthrough;
        let was_visible = self.hwnd_raw != 0
            && unsafe { IsWindowVisible(HWND(self.hwnd_raw as *mut c_void)).as_bool() };
        let entering_drawing =
            !passthrough && (self.pending_foreground_claim || (!cfg!(test) && !was_visible));

        let hwnd = ensure_layered_popup_window(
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
        let res = present_layered_d2d_window(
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

    pub fn render_toolbar(&mut self) -> Result<(), String> {
        if !self.show_toolbar || self.inner.mode() == AnnotatorMode::Inactive {
            hide_native_window("annotator_toolbar", self.toolbar_hwnd_raw);
            return Ok(());
        }
        let i18n = OverlayI18n::global();
        let anchor_pt = self
            .toolbar_pos
            .unwrap_or((self.safe_canvas_rect.left + 320, self.safe_canvas_rect.top + 32));
        let dpi_scale = overlay_effective_scale_for_point(anchor_pt);
        let layout = compute_annotator_toolbar_layout(dpi_scale, i18n.is_rtl());
        self.toolbar_layout = layout.clone();

        let rect = if let Some((px, py)) = self.toolbar_pos {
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

        let hwnd = ensure_layered_popup_window(
            &mut self.toolbar_hwnd_raw,
            CLASS_ANNOTATOR_TOOLBAR,
            "Tools3000 Screen Annotator Toolbar",
            Some(input::annotator_toolbar_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            true,
            false, // WDA_NONE：对齐 main:ScreenAnnotatorOverlay.cpp:81，允许截图/录屏捕获画板与工具栏
            0,
        )?;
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
            show_status_pill: true,
        };

        let bq = crate::native_win::make_backdrop_query(rect, &OverlayThemeHub::global().snapshot());
        let res = present_layered_glass_d2d_window(
            "annotator_toolbar",
            hwnd,
            rect,
            layout.corner_radius.round() as i32,
            255,
            true,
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
        res
    }

    pub fn consume_stream_events(&mut self, slots: &[InputStreamSlot]) -> usize {
        let mut count = 0usize;
        for &slot in slots {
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
            let _ = self.render_canvas();
        }
        count
    }

    fn sync_canvas_ex_style(&self, passthrough: bool) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if unsafe { !IsWindow(Some(hwnd)).as_bool() } {
            return;
        }
        unsafe {
            let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let next = if passthrough {
                cur | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0
            } else {
                (cur | WS_EX_LAYERED.0) & !(WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0)
            };
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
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
mod tests {
    use super::*;
    use t3k_graphics::FloatingOverlayStyle;
    use t3k_system::SurfaceMaterialKind;

    #[test]
    fn annotator_canvas_keeps_focus_assist_safe_bounds_and_lifecycle() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = ScreenAnnotatorHostOverlay::default();
        host.update_virtual_desktop(RectI::new(-1920, 0, 1920, 1080));
        assert_eq!(host.safe_canvas_rect.width(), 3839);
        assert_eq!(host.safe_canvas_rect.height(), 1079);

        let mode = host.toggle();
        assert_eq!(mode, AnnotatorMode::Drawing);
        assert_ne!(host.hwnd_raw, 0);
        assert_ne!(host.toolbar_hwnd_raw, 0);

        let pass = host.toggle_passthrough();
        assert_eq!(pass, AnnotatorMode::Passthrough);
        let back = host.toggle_passthrough();
        assert_eq!(back, AnnotatorMode::Drawing);

        let exit = host.toggle();
        assert_eq!(exit, AnnotatorMode::Inactive);
        crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
        crate::native_win::destroy_native_window("screen_annotator_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn annotator_supports_128_step_undo_redo_and_hit_test_element_drag() {
        let mut host = ScreenAnnotatorHostOverlay::default();

        // 1. 连续写入 130 笔，验证 128 步深度上限与可逆撤销/重做
        for i in 0..130 {
            let x = 40.0 + (i as f32) * 3.0;
            host.select_tool(AnnotatorTool::Line);
            host.begin_input_stroke(x, 60.0);
            host.update_input_stroke(x + 20.0, 120.0, false);
            host.end_input_stroke(true);
        }
        assert_eq!(host.inner.document().strokes().len(), 130);

        let mut undo_count = 0usize;
        while host.undo() {
            undo_count += 1;
        }
        assert_eq!(undo_count, 128);
        assert_eq!(host.inner.document().strokes().len(), 2);

        let mut redo_count = 0usize;
        while host.redo() {
            redo_count += 1;
        }
        assert_eq!(redo_count, 128);
        assert_eq!(host.inner.document().strokes().len(), 130);

        // 2. 清屏 + 撤销恢复
        host.clear_strokes();
        assert!(host.inner.document().strokes().is_empty());
        assert!(host.undo());
        assert_eq!(host.inner.document().strokes().len(), 130);

        // 3. 命中已有图元并拖动位移 + 撤销还原坐标
        let target = host.inner.document().strokes().last().unwrap().clone();
        let hit_x = target.points[0].x;
        let hit_y = target.points[0].y;
        let hit_id = find_topmost_hit_any_stroke(
            host.inner.document().strokes(),
            hit_x,
            hit_y,
            10.0,
        )
        .expect("should hit topmost stroke");
        assert_eq!(hit_id, target.id);
        assert!(host.begin_drag_existing_stroke(hit_id, hit_x, hit_y));
        host.update_drag_existing_stroke(hit_x + 45.0, hit_y - 22.0);
        assert!(host.end_drag_existing_stroke());

        let moved = host
            .inner
            .document()
            .strokes()
            .iter()
            .find(|s| s.id == hit_id)
            .unwrap();
        assert!((moved.points[0].x - (hit_x + 45.0)).abs() < 0.01);
        assert!((moved.points[0].y - (hit_y - 22.0)).abs() < 0.01);

        assert!(host.undo());
        let restored = host
            .inner
            .document()
            .strokes()
            .iter()
            .find(|s| s.id == hit_id)
            .unwrap();
        assert!((restored.points[0].x - hit_x).abs() < 0.01);
    }

    #[test]
    fn annotator_inline_text_editor_and_offscreen_d2d_render_all_tools_and_materials() {
        let mut host = ScreenAnnotatorHostOverlay::default();
        host.set_board_mode(AnnotatorBoardMode::Blackboard);
        host.begin_text_edit_at(120.0, 140.0);
        host.text_editor.insert_text("Tools3000 标注");
        host.text_editor.set_ime_composition("测试");
        let snap = host.text_editor.composition_display();
        assert_eq!(snap.display_text, "Tools3000 标注测试");
        host.text_editor.clear_ime_composition();
        host.commit_active_text_edit(true);
        assert_eq!(host.inner.document().strokes().len(), 1);
        assert_eq!(host.inner.document().strokes()[0].tool, AnnotatorTool::Text);

        // 添加其余 7 种矢量工具图元 + 激光笔淡出轨迹
        host.select_tool(AnnotatorTool::Pen);
        host.begin_input_stroke(40.0, 40.0);
        host.update_input_stroke(90.0, 80.0, false);
        host.update_input_stroke(140.0, 60.0, false);
        host.end_input_stroke(true);

        host.select_tool(AnnotatorTool::Highlighter);
        host.begin_input_stroke(40.0, 110.0);
        host.update_input_stroke(180.0, 110.0, false);
        host.end_input_stroke(true);

        host.select_tool(AnnotatorTool::Arrow);
        host.begin_input_stroke(200.0, 180.0);
        host.update_input_stroke(340.0, 260.0, false);
        host.end_input_stroke(true);

        host.select_tool(AnnotatorTool::Rect);
        host.begin_input_stroke(60.0, 200.0);
        host.update_input_stroke(180.0, 300.0, true);
        host.end_input_stroke(true);

        host.select_tool(AnnotatorTool::Ellipse);
        host.begin_input_stroke(360.0, 160.0);
        host.update_input_stroke(460.0, 260.0, false);
        host.end_input_stroke(true);

        host.select_laser();
        host.begin_input_stroke(280.0, 80.0);
        host.update_input_stroke(360.0, 110.0, false);
        host.end_input_stroke(true);
        assert!(host.tick_animations(now_epoch_ms() + 100));

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let scene = host.build_render_scene(now_epoch_ms(), false);
        let canvas_img = render_annotator_snapshot_offscreen(&gfx, &scene, 640, 400)
            .expect("render annotator scene offscreen");
        assert_eq!((canvas_img.width(), canvas_img.height()), (640, 400));

        let layout = compute_annotator_toolbar_layout(1.0, false);
        let hit = hit_test_toolbar_item(
            &layout,
            layout.save_rect.center().x,
            layout.save_rect.center().y,
        );
        assert_eq!(hit, ToolbarItemKind::SaveCopy);

        let i18n = OverlayI18n::global();
        let state = AnnotatorToolbarRenderState {
            mode: AnnotatorMode::Drawing,
            active_tool: AnnotatorTool::Arrow,
            laser_active: false,
            color_hex: "#EF4444".to_string(),
            stroke_width: 4.0,
            font_size: 26.0,
            is_editing_text: false,
            board_mode: AnnotatorBoardMode::Whiteboard,
            can_undo: true,
            can_redo: false,
            has_strokes: true,
            hovered: ToolbarItemKind::ToolArrow,
            pressed: ToolbarItemKind::None,
            dpi_scale: 1.0,
            show_status_pill: true,
        };
        let tb_img = render_d2d_offscreen_premul(
            &gfx,
            layout.window_width as u32,
            layout.window_height as u32,
            |rt| {
                let pal = t3k_graphics::ThemePalette::resolve_for_state(
                    false,
                    false,
                    crate::theme_sync::to_graphics_material(SurfaceMaterialKind::Acrylic),
                    "blue",
                );
                render_annotator_toolbar_scene_d2d(
                    &gfx,
                    rt,
                    (0.0, 0.0),
                    &layout,
                    &state,
                    &pal,
                    FloatingOverlayStyle::Frosted,
                    None,
                    i18n,
                );
            },
        )
        .expect("render annotator toolbar offscreen");
        assert!(tb_img.width() > 300 && tb_img.height() > 50);
    }

    #[test]
    fn empty_canvas_toggle_passthrough_keeps_undo_stack_clean() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = ScreenAnnotatorHostOverlay::default();
        assert_eq!(host.toggle(), AnnotatorMode::Drawing);
        assert!(host.inner.document().strokes().is_empty());
        assert!(!host.inner.document().can_undo());

        assert_eq!(host.toggle_passthrough(), AnnotatorMode::Passthrough);
        assert_eq!(host.effective_mode(), AnnotatorMode::Passthrough);
        assert!(!host.inner.document().can_undo());
        assert!(!host.inner.document().can_redo());

        assert_eq!(host.toggle_passthrough(), AnnotatorMode::Drawing);
        assert_eq!(host.effective_mode(), AnnotatorMode::Drawing);
        assert!(!host.inner.document().can_undo());

        host.dismiss();
        crate::native_win::destroy_native_window("screen_annotator", &mut host.hwnd_raw);
        crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
    }

    #[test]
    fn inline_text_editor_supports_multiline_vertical_caret_navigation() {
        // 行 0: "abcd" (0..4, '\n' at 4)
        // 行 1: "xy"   (5..7, '\n' at 7)
        // 行 2: "12345"(8..13)
        let mut ed = InlineTextEditor::new("abcd\nxy\n12345");
        // 将光标放到第 0 行第 3 列 ('d' 前, index=3)
        ed.set_caret(3, false);
        assert_eq!(ed.caret(), 3);

        // 下移到更短的第 1 行 ("xy") -> 钳位到行尾 (5 + 2 = 7)
        ed.move_vertical(1, false);
        assert_eq!(ed.caret(), 7);

        // 再下移到更长的第 2 行 ("12345") -> 恢复记忆列 3 (8 + 3 = 11)
        ed.move_vertical(1, false);
        assert_eq!(ed.caret(), 11);

        // 上移回第 1 行 (index=7)，再上移回第 0 行 -> 恢复记忆列 3 (index=3)
        ed.move_vertical(-1, false);
        assert_eq!(ed.caret(), 7);
        ed.move_vertical(-1, false);
        assert_eq!(ed.caret(), 3);
    }

    #[test]
    fn drawing_mode_canvas_window_is_interactive_and_capturable() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };

        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = ScreenAnnotatorHostOverlay::default();
        assert_eq!(host.toggle(), AnnotatorMode::Drawing);
        assert!(host.hwnd_raw != 0);

        let hwnd = HWND(host.hwnd_raw as *mut c_void);
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        assert_eq!(
            ex_style & WS_EX_TRANSPARENT.0,
            0,
            "Drawing mode canvas must NOT have WS_EX_TRANSPARENT"
        );
        let mut affinity: u32 = 0;
        let ok = unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) };
        if ok.is_ok() {
            assert_ne!(
                affinity, WDA_EXCLUDEFROMCAPTURE.0,
                "Annotator canvas must NOT exclude annotations from capture/screenshots"
            );
        }
        if host.toolbar_hwnd_raw != 0 {
            let tb_hwnd = HWND(host.toolbar_hwnd_raw as *mut c_void);
            let mut tb_affinity: u32 = 0;
            if unsafe { GetWindowDisplayAffinity(tb_hwnd, &mut tb_affinity) }.is_ok() {
                assert_ne!(
                    tb_affinity, WDA_EXCLUDEFROMCAPTURE.0,
                    "Annotator toolbar must stay WDA_NONE and never set WDA_EXCLUDEFROMCAPTURE"
                );
            }
        }

        // 切到 Passthrough 后应当加上 WS_EX_TRANSPARENT，但仍允许截图捕获标注内容
        assert_eq!(host.toggle_passthrough(), AnnotatorMode::Passthrough);
        let pass_ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        assert_ne!(pass_ex & WS_EX_TRANSPARENT.0, 0);
        let mut pass_affinity: u32 = 0;
        if unsafe { GetWindowDisplayAffinity(hwnd, &mut pass_affinity) }.is_ok() {
            assert_ne!(pass_affinity, WDA_EXCLUDEFROMCAPTURE.0);
        }

        host.dismiss();
        crate::native_win::destroy_native_window("screen_annotator", &mut host.hwnd_raw);
        crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
    }

    #[test]
    fn annotator_toolbar_escape_dismisses_active_annotator() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
        use windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

        let _ui_guard = crate::native_win::lock_test_ui();
        {
            let mut g = global_screen_annotator().lock().unwrap();
            g.update_virtual_desktop(RectI::new(0, 0, 1920, 1080));
            assert_eq!(g.toggle(), AnnotatorMode::Drawing);
            assert_ne!(g.toolbar_hwnd_raw, 0);
        }
        let tb_hwnd = HWND(global_screen_annotator().lock().unwrap().toolbar_hwnd_raw as *mut c_void);
        unsafe {
            let _ = input::annotator_toolbar_wnd_proc(
                tb_hwnd,
                WM_KEYDOWN,
                WPARAM(VK_ESCAPE.0 as usize),
                LPARAM(0),
            );
        }
        let mut g = global_screen_annotator().lock().unwrap();
        assert_eq!(g.inner.mode(), AnnotatorMode::Inactive);
        crate::native_win::destroy_native_window("screen_annotator", &mut g.hwnd_raw);
        crate::native_win::destroy_native_window("annotator_toolbar", &mut g.toolbar_hwnd_raw);
    }

    #[test]
    fn annotator_canvas_redraw_claims_foreground_once_on_entry_and_keeps_toolbar_above_canvas() {
        use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetWindow};

        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = ScreenAnnotatorHostOverlay::default();
        host.update_virtual_desktop(RectI::new(0, 0, 1920, 1080));
        assert_eq!(host.toggle(), AnnotatorMode::Drawing);
        let claims_on_entry = host.foreground_claim_count;
        assert_eq!(claims_on_entry, 1);

        // 连续多次画布重绘：不应重复触发授焦，且工具栏恒在画布之上
        for _ in 0..3 {
            let _ = host.render_canvas();
        }
        assert_eq!(host.foreground_claim_count, claims_on_entry);

        // 校验 Z-Order 链上 toolbar 排在 canvas 之前（即浮于画布上方）
        let canvas_hwnd = HWND(host.hwnd_raw as *mut c_void);
        let toolbar_hwnd = HWND(host.toolbar_hwnd_raw as *mut c_void);
        let mut toolbar_above_canvas = false;
        let mut cur = toolbar_hwnd;
        for _ in 0..64 {
            cur = unsafe { GetWindow(cur, GW_HWNDNEXT) }.unwrap_or_default();
            if cur.0.is_null() {
                break;
            }
            if cur == canvas_hwnd {
                toolbar_above_canvas = true;
                break;
            }
        }
        assert!(
            toolbar_above_canvas,
            "toolbar must stay above annotator canvas in Win32 Z-Order"
        );

        host.dismiss();
        crate::native_win::destroy_native_window("screen_annotator", &mut host.hwnd_raw);
        crate::native_win::destroy_native_window("annotator_toolbar", &mut host.toolbar_hwnd_raw);
    }
}
