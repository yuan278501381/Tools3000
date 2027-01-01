//! 演播室舞台交互、键盘全快捷键、内联文本编辑与剪贴板辅助 (`studio_preview/input_actions.rs`)。

use t3k_capture_record::safe_clamp_f32;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::Win32::UI::WindowsAndMessaging::{IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindow};

use super::drawers::DrawerTab;
use super::input::{DragState, is_ctrl_down, is_shift_down};
use super::render::StudioHitLayout;
use super::stage_render::{compute_stage_shell_rect, evaluate_stage_camera_crop_for};
use super::{InlineEditTarget, StudioPreviewWindow};

impl StudioPreviewWindow {
    /// 与 `stage_render::draw_stage` 完全同源：把归一化视频坐标 `(0..1, 0..1)` 映射为舞台 DIP 像素坐标。
    pub(super) fn stage_video_norm_to_dip(
        &self,
        lo: &StudioHitLayout,
        cur_ms: i64,
        nx: f32,
        ny: f32,
    ) -> (f32, f32) {
        let shell = compute_stage_shell_rect(
            lo.canvas_rect,
            self.render_config.padding_ratio,
            self.raw_mode_preview,
        );
        let cam = evaluate_stage_camera_crop_for(
            self.source_width,
            self.source_height,
            &self.render_config,
            &self.timeline,
            self.raw_mode_preview,
            self.playing,
            cur_ms,
            self.selected_zoom_idx,
            self.sample_baked_frame_at_ms(cur_ms).as_ref(),
        );
        let sw = self.source_width.max(16) as f32;
        let sh = self.source_height.max(16) as f32;
        let sh_w = (shell.right - shell.left).max(1.0);
        let sh_h = (shell.bottom - shell.top).max(1.0);
        let u = (nx * sw - cam.crop_x) / cam.crop_w.max(1.0);
        let v = (ny * sh - cam.crop_y) / cam.crop_h.max(1.0);
        (shell.left + u * sh_w, shell.top + v * sh_h)
    }

    /// 与 `stage_render::draw_stage` 严格互逆：把舞台 DIP 点击坐标逆映射回归一化视频坐标 `(0..1, 0..1)`。
    pub(super) fn stage_dip_to_video_norm(
        &self,
        lo: &StudioHitLayout,
        cur_ms: i64,
        lx: f32,
        ly: f32,
    ) -> (f32, f32) {
        let shell = compute_stage_shell_rect(
            lo.canvas_rect,
            self.render_config.padding_ratio,
            self.raw_mode_preview,
        );
        let cam = evaluate_stage_camera_crop_for(
            self.source_width,
            self.source_height,
            &self.render_config,
            &self.timeline,
            self.raw_mode_preview,
            self.playing,
            cur_ms,
            self.selected_zoom_idx,
            self.sample_baked_frame_at_ms(cur_ms).as_ref(),
        );
        let sw = self.source_width.max(16) as f32;
        let sh = self.source_height.max(16) as f32;
        let sh_w = (shell.right - shell.left).max(1.0);
        let sh_h = (shell.bottom - shell.top).max(1.0);
        let u = (lx - shell.left) / sh_w;
        let v = (ly - shell.top) / sh_h;
        let nx = safe_clamp_f32((cam.crop_x + u * cam.crop_w) / sw, 0.01, 0.99);
        let ny = safe_clamp_f32((cam.crop_y + v * cam.crop_h) / sh, 0.01, 0.99);
        (nx, ny)
    }

    pub(super) fn handle_stage_mouse_down(
        &mut self,
        hwnd: HWND,
        lo: &StudioHitLayout,
        lx: f32,
        ly: f32,
    ) {
        let cw = (lo.canvas_rect.right - lo.canvas_rect.left).max(1.0);
        let ch = (lo.canvas_rect.bottom - lo.canvas_rect.top).max(1.0);
        let canvas_nx = safe_clamp_f32((lx - lo.canvas_rect.left) / cw, 0.02, 0.98);
        let canvas_ny = safe_clamp_f32((ly - lo.canvas_rect.top) / ch, 0.02, 0.98);

        if self.active_drawer == DrawerTab::Camera
            && let Some(zi) = self.selected_zoom_idx
            && zi < self.timeline.zoom_segments.len()
        {
            self.push_undo_snapshot();
            self.timeline.zoom_segments[zi].focus_x = canvas_nx * (self.source_width.max(16) as f32);
            self.timeline.zoom_segments[zi].focus_y = canvas_ny * (self.source_height.max(16) as f32);
            self.drag_state = DragState::StageZoomFocus { idx: zi };
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        if self.active_drawer == DrawerTab::Watermark && self.render_config.watermark.enabled {
            self.render_config.watermark.anchor = 4;
            self.render_config.watermark.custom_norm_x = canvas_nx;
            self.render_config.watermark.custom_norm_y = canvas_ny;
            self.mark_dirty_for_autosave();
            self.drag_state = DragState::StageWatermarkMove;
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        let cur_ms = t3k_capture_record::StudioTimelineAnalyzer::map_kept_to_source_ms(
            &self.video_clips,
            (self.playhead_sec * 1000.0).round().max(0.0) as i64,
        );
        let (nx, ny) = self.stage_dip_to_video_norm(lo, cur_ms, lx, ly);
        // 优先检测已选中标注的起止/角点拖拽调节手柄（半径 11 DIP，与缩放后渲染坐标 1:1 对齐）
        if let Some(sel_idx) = self.selected_annot_idx
            && let Some(ann) = self.timeline.annotations.get(sel_idx)
            && ann.enabled
            && cur_ms >= ann.start_ms
            && cur_ms <= ann.end_ms
        {
            let (hx0, hy0) = self.stage_video_norm_to_dip(lo, cur_ms, ann.x0, ann.y0);
            let (hx1, hy1) = self.stage_video_norm_to_dip(lo, cur_ms, ann.x1, ann.y1);
            if (lx - hx0).hypot(ly - hy0) <= 11.0 {
                self.push_undo_snapshot();
                self.drag_state = DragState::StageAnnotResizeStart { idx: sel_idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                return;
            }
            if (lx - hx1).hypot(ly - hy1) <= 11.0 {
                self.push_undo_snapshot();
                self.drag_state = DragState::StageAnnotResizeEnd { idx: sel_idx };
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                return;
            }
        }
        let hit_annot = self
            .timeline
            .annotations
            .iter()
            .enumerate()
            .rev()
            .find_map(|(idx, ann)| {
                let ax0 = ann.x0.min(ann.x1);
                let ay0 = ann.y0.min(ann.y1);
                let ax1 = ann.x0.max(ann.x1).max(ax0 + 0.08);
                let ay1 = ann.y0.max(ann.y1).max(ay0 + 0.08);
                (ann.enabled
                    && cur_ms >= ann.start_ms
                    && cur_ms <= ann.end_ms
                    && nx >= ax0
                    && nx <= ax1
                    && ny >= ay0
                    && ny <= ay1)
                    .then_some((idx, nx - ann.x0, ny - ann.y0))
            });
        if let Some((idx, offset_x, offset_y)) = hit_annot {
            self.selected_annot_idx = Some(idx);
            self.selected_zoom_idx = None;
            self.push_undo_snapshot();
            self.drag_state = DragState::StageAnnotMove {
                idx,
                offset_x,
                offset_y,
            };
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }

        if self.active_drawer == DrawerTab::Annotations {
            self.add_annotation_at_playhead(self.active_annot_tool, nx, ny, 0.22, 0.16);
        }
    }

    pub(crate) fn toggle_preview_mute(&mut self) {
        self.preview_muted = !self.preview_muted;
        self.render_config.audio_muted = self.preview_muted;
        self.audio_player.set_muted(self.preview_muted);
        self.mark_dirty_for_autosave();
    }

    /// 切换背景 4×7 画廊分页页码（自动边界夹紧）。
    pub(crate) fn step_backdrop_page(&mut self, delta: isize) {
        let (_, cur, total) = super::drawers::collect_backdrop_page_items(
            self.backdrop_category,
            self.backdrop_page,
        );
        let next = (cur as isize + delta).clamp(0, (total.saturating_sub(1)) as isize) as usize;
        self.backdrop_page = next;
    }

    /// 判断当前是否处于 7 幕 60FPS 动态微缩教学引导卡活跃驱动期。
    pub(crate) fn is_coach_card_animating(&self, now_ms_val: u64) -> bool {
        if self.export_modal_open || self.close_confirm_open || self.drag_state != DragState::None {
            return false;
        }
        matches!(
            self.hovered_part,
            super::HoverPart::TimelineSplit
                | super::HoverPart::TimelineDelete
                | super::HoverPart::TimelineClipSpeed
                | super::HoverPart::TimelineUndo
                | super::HoverPart::TimelineRedo
                | super::HoverPart::TimelineAddMark
                | super::HoverPart::TimelineAddZoom
        ) && now_ms_val.saturating_sub(self.hover_changed_ms) >= 140
    }

    pub(crate) fn toggle_maximize_restore(&mut self, hwnd: HWND) {
        if hwnd.is_invalid() {
            return;
        }
        unsafe {
            let zoomed = IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            self.is_maximized = !zoomed;
        }
    }

    pub(super) fn handle_key_down(&mut self, _hwnd: HWND, vk: u32) {
        const VK_BACK: u32 = 0x08;
        const VK_RETURN: u32 = 0x0D;
        const VK_ESCAPE: u32 = 0x1B;
        const VK_SPACE: u32 = 0x20;
        const VK_END: u32 = 0x23;
        const VK_HOME: u32 = 0x24;
        const VK_LEFT: u32 = 0x25;
        const VK_UP: u32 = 0x26;
        const VK_RIGHT: u32 = 0x27;
        const VK_DOWN: u32 = 0x28;
        const VK_DELETE: u32 = 0x2E;
        const VK_ADD: u32 = 0x6B;
        const VK_SUBTRACT: u32 = 0x6D;
        const VK_OEM_PLUS: u32 = 0xBB;
        const VK_OEM_MINUS: u32 = 0xBD;
        const VK_OEM_4: u32 = 0xDB;
        const VK_OEM_6: u32 = 0xDD;

        if self.inline_edit.target != InlineEditTarget::None {
            let ctrl = is_ctrl_down();
            let shift = is_shift_down();
            match vk {
                VK_BACK => {
                    self.inline_edit.backspace();
                    self.commit_inline_buffer(false);
                }
                VK_DELETE => {
                    self.inline_edit.delete_forward();
                    self.commit_inline_buffer(false);
                }
                VK_LEFT => {
                    let next = self.inline_edit.cursor_chars.saturating_sub(1);
                    self.inline_edit.move_cursor(next, shift);
                }
                VK_RIGHT => {
                    let max_c = self.inline_edit.char_len();
                    let next = (self.inline_edit.cursor_chars + 1).min(max_c);
                    self.inline_edit.move_cursor(next, shift);
                }
                VK_HOME => self.inline_edit.move_cursor(0, shift),
                VK_END => {
                    let end_c = self.inline_edit.char_len();
                    self.inline_edit.move_cursor(end_c, shift);
                }
                0x41 if ctrl => {
                    self.inline_edit.select_all();
                }
                0x43 if ctrl => {
                    let sel = self.inline_edit.selected_text();
                    let text_to_copy = if sel.is_empty() {
                        &self.inline_edit.buffer
                    } else {
                        sel
                    };
                    let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                        text_to_copy,
                    );
                }
                0x58 if ctrl => {
                    let sel = self.inline_edit.selected_text().to_string();
                    if sel.is_empty() {
                        let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                            &self.inline_edit.buffer,
                        );
                        self.inline_edit.buffer.clear();
                        self.inline_edit.cursor_chars = 0;
                        self.inline_edit.sel_anchor = 0;
                    } else {
                        let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                            &sel,
                        );
                        let _ = self.inline_edit.delete_selection();
                    }
                    self.commit_inline_buffer(false);
                }
                0x56 if ctrl => {
                    if let Some(clip) = read_unicode_text_from_clipboard() {
                        self.inline_edit.insert_str(&clip);
                        self.commit_inline_buffer(false);
                    }
                }
                VK_RETURN => {
                    self.commit_inline_buffer(true);
                }
                VK_ESCAPE => {
                    self.inline_edit.cancel();
                }
                _ => {}
            }
            return;
        }

        if self.close_confirm_open {
            match vk {
                VK_ESCAPE => self.close_confirm_open = false,
                VK_RETURN => {
                    self.close_confirm_open = false;
                    self.export_modal_open = true;
                }
                _ => {}
            }
            return;
        }

        if self.export_modal_open {
            let ctrl = is_ctrl_down();
            match vk {
                VK_ESCAPE => {
                    if self.export_active {
                        self.cancel_active_export_async();
                    }
                    self.export_modal_open = false;
                    self.export_completed_card = false;
                }
                0x43 if ctrl && self.export_completed_card && !self.export_result_path.is_empty() => {
                    let _ = crate::capture::pin_window_native::write_unicode_text_to_clipboard(
                        &self.export_result_path,
                    );
                }
                VK_RETURN => {
                    if self.export_completed_card {
                        self.finish_exported_session_and_close();
                    } else if !self.export_active {
                        let _ = self.start_async_export();
                    }
                }
                _ => {}
            }
            return;
        }

        let ctrl = is_ctrl_down();
        let shift = is_shift_down();
        match vk {
            VK_SPACE => self.toggle_play(),
            0x53 => {
                let _ = self.split_at_playhead();
            }
            0x42 if ctrl => {
                let _ = self.split_at_playhead();
            }
            VK_DELETE | VK_BACK => {
                let _ = self.delete_selected_item();
            }
            0x5A if ctrl => {
                if shift {
                    let _ = self.redo_timeline();
                } else {
                    let _ = self.undo_timeline();
                }
            }
            0x59 if ctrl => {
                let _ = self.redo_timeline();
            }
            0x45 if ctrl => {
                self.export_modal_open = true;
                self.export_completed_card = false;
            }
            0x5A if !ctrl => {
                self.add_zoom_at_playhead(0.5, 0.5);
            }
            0x4D => self.toggle_preview_mute(),
            VK_HOME => {
                self.playhead_sec = 0.0;
                self.sync_preview_media_at_playhead(true);
            }
            VK_END => {
                let dur = self.kept_duration_sec();
                self.playhead_sec = dur;
                self.sync_preview_media_at_playhead(true);
            }
            VK_OEM_PLUS | VK_ADD if ctrl => {
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom + 0.5, 1.0, 6.0);
            }
            VK_OEM_MINUS | VK_SUBTRACT if ctrl => {
                self.timeline_zoom = safe_clamp_f32(self.timeline_zoom - 0.5, 1.0, 6.0);
            }
            0x30 if ctrl => {
                self.timeline_zoom = 1.0;
                self.timeline_scroll_px = 0.0;
            }
            VK_LEFT => self.step_frame(if shift { -15 } else { -1 }),
            VK_RIGHT => self.step_frame(if shift { 15 } else { 1 }),
            VK_OEM_4 => self.jump_to_keyframe(false),
            VK_OEM_6 => self.jump_to_keyframe(true),
            VK_UP => self.adjust_zoom_factor_delta(0.15),
            VK_DOWN => self.adjust_zoom_factor_delta(-0.15),
            VK_RETURN if ctrl => {
                self.export_modal_open = true;
                self.export_completed_card = false;
            }
            VK_ESCAPE => self.request_close(),
            _ => {}
        }
    }

    pub(super) fn handle_char_input(&mut self, ch_code: u32) {
        if self.inline_edit.target == InlineEditTarget::None {
            return;
        }
        if ch_code < 0x20 || ch_code == 0x7F {
            return;
        }
        if let Some(ch) = char::from_u32(ch_code) {
            let mut s = [0u8; 4];
            self.inline_edit.insert_str(ch.encode_utf8(&mut s));
            self.commit_inline_buffer(false);
        }
    }

    pub(super) fn commit_inline_buffer(&mut self, close_editor: bool) {
        match self.inline_edit.target {
            InlineEditTarget::None => {}
            InlineEditTarget::WatermarkText => {
                self.render_config.watermark.text_template = self.inline_edit.buffer.clone();
                if self.render_config.watermark.mode == 0 {
                    self.render_config.watermark.mode = 1;
                }
                self.render_config.watermark.enabled = true;
                self.has_unsaved_edits = true;
            }
            InlineEditTarget::ExportFilename => {
                self.export_name = self.inline_edit.buffer.clone();
            }
            InlineEditTarget::AnnotationText(idx) => {
                if let Some(item) = self.timeline.annotations.get_mut(idx) {
                    item.text = self.inline_edit.buffer.clone();
                    if item.kind == t3k_capture_record::StudioAnnotationKind::StepBadge {
                        item.custom_step_text = true;
                    }
                    self.mark_dirty_for_autosave();
                }
            }
        }
        if close_editor {
            self.inline_edit.cancel();
        }
    }
}

fn read_unicode_text_from_clipboard() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let res = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let hmem = windows::Win32::Foundation::HGLOBAL(h.0);
            let ptr = GlobalLock(hmem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 4096 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let txt = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hmem);
            Some(txt)
        });
        let _ = CloseClipboard();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_right_click_deletes_zoom_segment_with_undo_support() {
        let mut win = StudioPreviewWindow::default();
        win.decoder.duration_sec = 4.0;
        win.add_zoom_at_playhead(0.5, 0.5);
        assert_eq!(win.timeline.zoom_segments.len(), 1);
        let lo = win.current_hit_layout(HWND::default());
        let zrect = lo.timeline.zoom_rects[0].rect;
        let cx = (zrect.left + zrect.right) * 0.5;
        let cy = (zrect.top + zrect.bottom) * 0.5;
        win.handle_right_mouse_down(HWND::default(), cx, cy);
        assert!(win.timeline.zoom_segments.is_empty());
        assert!(win.undo_timeline());
        assert_eq!(win.timeline.zoom_segments.len(), 1);
    }
}
