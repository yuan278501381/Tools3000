//! 演播室 3 轨 NLE 时间轴：布局计算、D2D 绘制与非线性剪辑操作。

use t3k_capture_record::{
    StudioAnnotationItem, StudioAnnotationKind, StudioCutSegment, StudioTimelineAnalyzer,
    StudioVideoClip, StudioZoomSegment, safe_clamp_f32, safe_clamp_f64,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap, ID2D1RenderTarget, ID2D1SolidColorBrush,
};

use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

use super::render::{
    StudioIcon, StudioUiPalette, draw_studio_icon, draw_studio_text, fill_pill, fill_stroke_pill,
    hex_from_argb, pt, rect_xywh,
};
use super::{HoverPart, StudioPreviewSnapshot, StudioPreviewWindow};

pub(crate) const TIMELINE_HEIGHT_DIP: f32 = 198.0;
const TOOLBAR_H: f32 = 36.0;
const RULER_H: f32 = 22.0;
const GUTTER_W: f32 = 88.0;
const TRACK_PAD_R: f32 = 12.0;
const MAX_UNDO_STEPS: usize = 40;

#[derive(Debug, Clone)]
pub(crate) struct TimelineUndoState {
    pub timeline: t3k_capture_record::StudioTimelineData,
    pub video_clips: Vec<StudioVideoClip>,
    pub selected_clip_idx: Option<usize>,
    pub selected_zoom_idx: Option<usize>,
    pub selected_annot_idx: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TimelineCapsuleRect {
    pub index: usize,
    pub rect: D2D_RECT_F,
    pub left_handle: D2D_RECT_F,
    pub right_handle: D2D_RECT_F,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TimelineHitLayout {
    pub panel_rect: D2D_RECT_F,
    pub toolbar_rect: D2D_RECT_F,
    pub ruler_rect: D2D_RECT_F,
    pub lanes_rect: D2D_RECT_F,
    pub track_v1_rect: D2D_RECT_F,
    pub track_z1_rect: D2D_RECT_F,
    pub track_a1_rect: D2D_RECT_F,
    pub btn_add_mark: D2D_RECT_F,
    pub btn_add_zoom: D2D_RECT_F,
    pub btn_split: D2D_RECT_F,
    pub btn_delete: D2D_RECT_F,
    pub btn_clip_speed: D2D_RECT_F,
    pub btn_undo: D2D_RECT_F,
    pub btn_redo: D2D_RECT_F,
    pub btn_jump_start: D2D_RECT_F,
    pub btn_step_back: D2D_RECT_F,
    pub btn_play_pause: D2D_RECT_F,
    pub btn_step_fwd: D2D_RECT_F,
    pub btn_speed: D2D_RECT_F,
    pub btn_loop: D2D_RECT_F,
    pub timecode_rect: D2D_RECT_F,
    pub btn_zoom_fit: D2D_RECT_F,
    pub btn_zoom_out: D2D_RECT_F,
    pub zoom_slider_rect: D2D_RECT_F,
    pub btn_zoom_in: D2D_RECT_F,
    pub btn_av_mute: D2D_RECT_F,
    pub av_volume_slider: D2D_RECT_F,
    pub clip_rects: Vec<TimelineCapsuleRect>,
    pub zoom_rects: Vec<TimelineCapsuleRect>,
    pub annot_rects: Vec<TimelineCapsuleRect>,
    pub playhead_x: f32,
}

pub(crate) fn compute_timeline_layout(
    panel_rect: D2D_RECT_F,
    duration_sec: f64,
    playhead_sec: f64,
    timeline_zoom: f32,
    timeline_scroll_px: f32,
    timeline: &t3k_capture_record::StudioTimelineData,
    video_clips: &[StudioVideoClip],
) -> TimelineHitLayout {
    let mut lo = TimelineHitLayout {
        panel_rect,
        ..Default::default()
    };
    let w = (panel_rect.right - panel_rect.left).max(320.0);
    let x0 = panel_rect.left;
    let y0 = panel_rect.top;

    lo.toolbar_rect = rect_xywh(x0, y0, w, TOOLBAR_H);
    let cy = y0 + 5.0;
    let btn_h = 26.0;
    let compact = w < 900.0;
    let gap = if compact { 4.0 } else { 6.0 };

    let mut lx = x0 + 10.0;
    let mark_w = if compact { 50.0 } else { 58.0 };
    let zoom_w = if compact { 50.0 } else { 58.0 };
    let split_w = if compact { 48.0 } else { 54.0 };
    let del_w = if compact { 40.0 } else { 46.0 };
    let cspd_w = if compact { 40.0 } else { 46.0 };
    lo.btn_add_mark = rect_xywh(lx, cy, mark_w, btn_h);
    lx += mark_w + gap;
    lo.btn_add_zoom = rect_xywh(lx, cy, zoom_w, btn_h);
    lx += zoom_w + gap;
    lo.btn_split = rect_xywh(lx, cy, split_w, btn_h);
    lx += split_w + gap;
    lo.btn_delete = rect_xywh(lx, cy, del_w, btn_h);
    lx += del_w + gap;
    lo.btn_clip_speed = rect_xywh(lx, cy, cspd_w, btn_h);
    lx += cspd_w + gap;
    lo.btn_undo = rect_xywh(lx, cy, 26.0, btn_h);
    lx += 26.0 + 3.0;
    lo.btn_redo = rect_xywh(lx, cy, 26.0, btn_h);

    let mut rx = panel_rect.right - 10.0;
    lo.btn_zoom_in = rect_xywh(rx - 22.0, cy, 22.0, btn_h);
    rx -= 25.0;
    let zsl_w = if compact { 52.0 } else { 72.0 };
    lo.zoom_slider_rect = rect_xywh(rx - zsl_w, cy + 4.0, zsl_w, 18.0);
    rx -= zsl_w + 4.0;
    lo.btn_zoom_out = rect_xywh(rx - 22.0, cy, 22.0, btn_h);
    rx -= 25.0;
    lo.btn_zoom_fit = rect_xywh(rx - 36.0, cy, 36.0, btn_h);

    let tc_w = if compact { 108.0 } else { 130.0 };
    let cluster_w = 26.0 + 4.0 + 26.0 + 4.0 + 30.0 + 4.0 + 26.0 + 4.0 + 40.0 + 4.0 + 26.0 + 6.0 + tc_w;
    let avail_left = lo.btn_redo.right + 8.0;
    let avail_right = (lo.btn_zoom_fit.left - 8.0).max(avail_left);
    let ideal_cx = x0 + (w - cluster_w) * 0.5;
    let cx = ideal_cx.max(avail_left).min((avail_right - cluster_w).max(avail_left));
    let mut tx = cx;
    lo.btn_jump_start = rect_xywh(tx, cy, 26.0, btn_h);
    tx += 30.0;
    lo.btn_step_back = rect_xywh(tx, cy, 26.0, btn_h);
    tx += 30.0;
    lo.btn_play_pause = rect_xywh(tx, cy - 1.0, 30.0, btn_h + 2.0);
    tx += 34.0;
    lo.btn_step_fwd = rect_xywh(tx, cy, 26.0, btn_h);
    tx += 30.0;
    lo.btn_speed = rect_xywh(tx, cy, 40.0, btn_h);
    tx += 44.0;
    lo.btn_loop = rect_xywh(tx, cy, 26.0, btn_h);
    tx += 32.0;
    lo.timecode_rect = rect_xywh(tx, cy, (avail_right - tx).clamp(0.0, tc_w), btn_h);

    let lanes_x = x0 + GUTTER_W;
    let lanes_w = (panel_rect.right - TRACK_PAD_R - lanes_x).max(160.0);
    let ruler_y = y0 + TOOLBAR_H;
    lo.ruler_rect = rect_xywh(lanes_x, ruler_y, lanes_w, RULER_H);

    let track_top = ruler_y + RULER_H + 2.0;
    let v1_h = 68.0;
    let z1_h = 30.0;
    let a1_h = 28.0;
    lo.track_v1_rect = rect_xywh(lanes_x, track_top, lanes_w, v1_h);
    lo.track_z1_rect = rect_xywh(lanes_x, track_top + v1_h + 5.0, lanes_w, z1_h);
    lo.track_a1_rect = rect_xywh(lanes_x, track_top + v1_h + 5.0 + z1_h + 5.0, lanes_w, a1_h);
    lo.lanes_rect = rect_xywh(
        lanes_x,
        ruler_y,
        lanes_w,
        (lo.track_a1_rect.bottom - ruler_y).max(100.0),
    );

    lo.btn_av_mute = rect_xywh(x0 + 10.0, track_top + 40.0, 24.0, 22.0);
    lo.av_volume_slider = rect_xywh(x0 + 38.0, track_top + 43.0, 42.0, 16.0);

    let total_sec = if video_clips.is_empty() {
        duration_sec.max(0.2)
    } else {
        (StudioTimelineAnalyzer::total_kept_duration_ms(video_clips) as f64 / 1000.0).max(0.2)
    };
    let z = safe_clamp_f32(timeline_zoom, 1.0, 8.0);
    let content_w = lanes_w * z;
    let max_scroll = (content_w - lanes_w).max(0.0);
    let scroll = safe_clamp_f32(timeline_scroll_px, 0.0, max_scroll);

    let sec_to_x = |sec: f64| -> f32 {
        let ratio = safe_clamp_f64(sec / total_sec, 0.0, 1.0) as f32;
        lanes_x + ratio * content_w - scroll
    };

    lo.playhead_x = sec_to_x(playhead_sec);

    if video_clips.is_empty() {
        let x1 = sec_to_x(0.0).max(lanes_x);
        let x2 = sec_to_x(total_sec).min(lanes_x + lanes_w);
        if x2 > x1 + 4.0 {
            let r = rect_xywh(x1, track_top + 2.0, x2 - x1, v1_h - 4.0);
            lo.clip_rects.push(TimelineCapsuleRect {
                index: 0,
                rect: r,
                left_handle: rect_xywh(r.left, r.top, 7.0, v1_h - 4.0),
                right_handle: rect_xywh(r.right - 7.0, r.top, 7.0, v1_h - 4.0),
            });
        }
    } else {
        // 全栈 kept-time 有效时长布局：删除片段后其余片段首尾无缝贴合，0 黑洞缺口
        let mut acc_kept_ms = 0i64;
        for (idx, clip) in video_clips.iter().enumerate() {
            let kept_dur = clip.kept_duration_ms();
            let s0 = acc_kept_ms as f64 / 1000.0;
            let s1 = (acc_kept_ms + kept_dur) as f64 / 1000.0;
            acc_kept_ms += kept_dur;
            let x1 = sec_to_x(s0);
            let x2 = sec_to_x(s1);
            if x2 < lanes_x || x1 > lanes_x + lanes_w {
                continue;
            }
            let cx1 = x1.max(lanes_x);
            let cx2 = x2.min(lanes_x + lanes_w);
            if cx2 > cx1 + 2.0 {
                let r = rect_xywh(cx1, track_top + 2.0, cx2 - cx1, v1_h - 4.0);
                lo.clip_rects.push(TimelineCapsuleRect {
                    index: idx,
                    rect: r,
                    left_handle: rect_xywh(r.left, r.top, 7.0, v1_h - 4.0),
                    right_handle: rect_xywh((r.right - 7.0).max(r.left), r.top, 7.0, v1_h - 4.0),
                });
            }
        }
    }

    let map_src_range_to_kept_sec = |start_ms: i64, end_ms: i64| -> Option<(f64, f64)> {
        if video_clips.is_empty() {
            return Some((start_ms as f64 / 1000.0, end_ms as f64 / 1000.0));
        }
        let mut k0: Option<i64> = None;
        let mut k1: Option<i64> = None;
        let mut acc = 0i64;
        for clip in video_clips {
            let ov_s = start_ms.max(clip.src_start_ms);
            let ov_e = end_ms.min(clip.src_end_ms);
            if ov_e > ov_s {
                let spd = safe_clamp_f32(clip.speed, 0.25, 8.0) as f64;
                let lk0 = acc + (((ov_s - clip.src_start_ms) as f64) / spd).round() as i64;
                let lk1 = acc + (((ov_e - clip.src_start_ms) as f64) / spd).round() as i64;
                k0 = Some(k0.map_or(lk0, |cur| cur.min(lk0)));
                k1 = Some(k1.map_or(lk1, |cur| cur.max(lk1)));
            }
            acc += clip.kept_duration_ms();
        }
        match (k0, k1) {
            (Some(a), Some(b)) if b > a => Some((a as f64 / 1000.0, b as f64 / 1000.0)),
            _ => None,
        }
    };

    for (idx, seg) in timeline.zoom_segments.iter().enumerate() {
        let Some((s0, s1)) = map_src_range_to_kept_sec(seg.start_ms, seg.end_ms) else {
            continue;
        };
        let x1 = sec_to_x(s0);
        let x2 = sec_to_x(s1);
        if x2 < lanes_x || x1 > lanes_x + lanes_w {
            continue;
        }
        let cx1 = x1.max(lanes_x);
        let cx2 = x2.min(lanes_x + lanes_w).max(cx1 + 10.0);
        let r = rect_xywh(cx1, lo.track_z1_rect.top + 3.0, cx2 - cx1, z1_h - 6.0);
        lo.zoom_rects.push(TimelineCapsuleRect {
            index: idx,
            rect: r,
            left_handle: rect_xywh(r.left, r.top, 7.0, r.bottom - r.top),
            right_handle: rect_xywh((r.right - 7.0).max(r.left), r.top, 7.0, r.bottom - r.top),
        });
    }

    for (idx, ann) in timeline.annotations.iter().enumerate() {
        let Some((s0, s1)) = map_src_range_to_kept_sec(ann.start_ms, ann.end_ms) else {
            continue;
        };
        let x1 = sec_to_x(s0);
        let x2 = sec_to_x(s1);
        if x2 < lanes_x || x1 > lanes_x + lanes_w {
            continue;
        }
        let cx1 = x1.max(lanes_x);
        let cx2 = x2.min(lanes_x + lanes_w).max(cx1 + 10.0);
        let r = rect_xywh(cx1, lo.track_a1_rect.top + 3.0, cx2 - cx1, a1_h - 6.0);
        lo.annot_rects.push(TimelineCapsuleRect {
            index: idx,
            rect: r,
            left_handle: rect_xywh(r.left, r.top, 6.0, r.bottom - r.top),
            right_handle: rect_xywh((r.right - 6.0).max(r.left), r.top, 6.0, r.bottom - r.top),
        });
    }

    lo
}

pub(crate) fn x_to_timeline_sec(
    x: f32,
    lanes_rect: D2D_RECT_F,
    duration_sec: f64,
    timeline_zoom: f32,
    timeline_scroll_px: f32,
) -> f64 {
    let lanes_w = (lanes_rect.right - lanes_rect.left).max(1.0);
    let z = safe_clamp_f32(timeline_zoom, 1.0, 8.0);
    let content_w = lanes_w * z;
    let max_scroll = (content_w - lanes_w).max(0.0);
    let scroll = safe_clamp_f32(timeline_scroll_px, 0.0, max_scroll);
    let ratio = ((x - lanes_rect.left + scroll) / content_w) as f64;
    safe_clamp_f64(ratio * duration_sec.max(0.2), 0.0, duration_sec.max(0.2))
}

pub(crate) fn format_timecode(sec: f64) -> String {
    let s = if sec.is_finite() && sec >= 0.0 { sec } else { 0.0 };
    let total_tenths = (s * 10.0).round() as u64;
    let tenths = total_tenths % 10;
    let total_secs = total_tenths / 10;
    let secs = total_secs % 60;
    let mins = total_secs / 60;
    format!("{mins:02}:{secs:02}.{tenths}")
}

pub(crate) fn hit_rect(r: D2D_RECT_F,
    x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

pub(crate) fn hit_test_timeline(lo: &TimelineHitLayout, x: f32, y: f32) -> Option<HoverPart> {
    if !hit_rect(lo.panel_rect, x, y) {
        return None;
    }
    if hit_rect(lo.btn_add_mark, x, y) {
        return Some(HoverPart::TimelineAddMark);
    }
    if hit_rect(lo.btn_add_zoom, x, y) {
        return Some(HoverPart::TimelineAddZoom);
    }
    if hit_rect(lo.btn_split, x, y) {
        return Some(HoverPart::TimelineSplit);
    }
    if hit_rect(lo.btn_delete, x, y) {
        return Some(HoverPart::TimelineDelete);
    }
    if hit_rect(lo.btn_clip_speed, x, y) {
        return Some(HoverPart::TimelineClipSpeed);
    }
    if hit_rect(lo.btn_undo, x, y) {
        return Some(HoverPart::TimelineUndo);
    }
    if hit_rect(lo.btn_redo, x, y) {
        return Some(HoverPart::TimelineRedo);
    }
    if hit_rect(lo.btn_jump_start, x, y) {
        return Some(HoverPart::TimelineJumpStart);
    }
    if hit_rect(lo.btn_step_back, x, y) {
        return Some(HoverPart::TimelineStepBack);
    }
    if hit_rect(lo.btn_play_pause, x, y) {
        return Some(HoverPart::TimelinePlayPause);
    }
    if hit_rect(lo.btn_step_fwd, x, y) {
        return Some(HoverPart::TimelineStepFwd);
    }
    if hit_rect(lo.btn_speed, x, y) {
        return Some(HoverPart::TimelineSpeed);
    }
    if hit_rect(lo.btn_loop, x, y) {
        return Some(HoverPart::TimelineLoop);
    }
    if hit_rect(lo.btn_zoom_fit, x, y) {
        return Some(HoverPart::TimelineZoomFit);
    }
    if hit_rect(lo.btn_zoom_out, x, y) {
        return Some(HoverPart::TimelineZoomOut);
    }
    if hit_rect(lo.zoom_slider_rect, x, y) {
        return Some(HoverPart::TimelineZoomSlider);
    }
    if hit_rect(lo.btn_zoom_in, x, y) {
        return Some(HoverPart::TimelineZoomIn);
    }
    if hit_rect(lo.btn_av_mute, x, y) {
        return Some(HoverPart::TimelineAvMute);
    }
    if hit_rect(lo.av_volume_slider, x, y) {
        return Some(HoverPart::TimelineAvVolume);
    }
    for zr in &lo.zoom_rects {
        if hit_rect(zr.left_handle, x, y) {
            return Some(HoverPart::TimelineZoomHandleL(zr.index));
        }
        if hit_rect(zr.right_handle, x, y) {
            return Some(HoverPart::TimelineZoomHandleR(zr.index));
        }
        if hit_rect(zr.rect, x, y) {
            return Some(HoverPart::TimelineZoomSeg(zr.index));
        }
    }
    for ar in &lo.annot_rects {
        if hit_rect(ar.left_handle, x, y) {
            return Some(HoverPart::TimelineAnnotHandleL(ar.index));
        }
        if hit_rect(ar.right_handle, x, y) {
            return Some(HoverPart::TimelineAnnotHandleR(ar.index));
        }
        if hit_rect(ar.rect, x, y) {
            return Some(HoverPart::TimelineAnnotSeg(ar.index));
        }
    }
    for cr in &lo.clip_rects {
        if hit_rect(cr.left_handle, x, y) {
            return Some(HoverPart::TimelineClipHandleL(cr.index));
        }
        if hit_rect(cr.right_handle, x, y) {
            return Some(HoverPart::TimelineClipHandleR(cr.index));
        }
        if hit_rect(cr.rect, x, y) {
            return Some(HoverPart::TimelineClip(cr.index));
        }
    }
    if hit_rect(lo.lanes_rect, x, y) {
        return Some(HoverPart::TimelineScrub);
    }
    None
}

// ── 时间轴非破坏性编辑操作（带撤销栈） ─────────────────────────────────────────

impl StudioPreviewWindow {
    pub(crate) fn kept_duration_sec(&self) -> f64 {
        if self.video_clips.is_empty() {
            self.decoder.duration_sec.max(0.5)
        } else {
            (StudioTimelineAnalyzer::total_kept_duration_ms(&self.video_clips) as f64 / 1000.0)
                .max(0.2)
        }
    }

    pub(crate) fn kept_to_source_sec(&self, kept_sec: f64) -> f64 {
        let kept_ms = (kept_sec.max(0.0) * 1000.0).round() as i64;
        let src_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&self.video_clips, kept_ms);
        (src_ms as f64 / 1000.0).clamp(0.0, self.decoder.duration_sec.max(0.5))
    }

    pub(crate) fn active_clip_speed_at_playhead(&self) -> f32 {
        let kept_ms = (self.playhead_sec.max(0.0) * 1000.0).round() as i64;
        StudioTimelineAnalyzer::active_clip_speed_at_kept_ms(&self.video_clips, kept_ms)
    }

    /// 收集当前有效时间轴上的全部磁性吸附锚点（毫秒：首尾、片段边界、缩放起止、标注起止、播放头）。
    pub(crate) fn collect_kept_snap_anchors_ms(&self, include_playhead: bool) -> Vec<i64> {
        let total_kept_ms = StudioTimelineAnalyzer::total_kept_duration_ms(&self.video_clips);
        let mut anchors = vec![0i64, total_kept_ms];
        if include_playhead {
            anchors.push((self.playhead_sec.max(0.0) * 1000.0).round() as i64);
        }
        let mut acc = 0i64;
        for c in &self.video_clips {
            anchors.push(acc);
            acc += c.kept_duration_ms();
            anchors.push(acc);
        }
        for z in &self.timeline.zoom_segments {
            if let Some(k0) = StudioTimelineAnalyzer::map_source_to_kept_ms(&self.video_clips, z.start_ms) {
                anchors.push(k0);
            }
            if let Some(k1) = StudioTimelineAnalyzer::map_source_to_kept_ms(&self.video_clips, z.end_ms) {
                anchors.push(k1);
            }
        }
        for a in &self.timeline.annotations {
            if let Some(k0) = StudioTimelineAnalyzer::map_source_to_kept_ms(&self.video_clips, a.start_ms) {
                anchors.push(k0);
            }
            if let Some(k1) = StudioTimelineAnalyzer::map_source_to_kept_ms(&self.video_clips, a.end_ms) {
                anchors.push(k1);
            }
        }
        anchors.sort_unstable();
        anchors.dedup();
        anchors
    }

    pub(crate) fn sync_cut_segments_from_video_clips(&mut self) {
        let total_ms = self
            .timeline
            .duration_ms
            .max((self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64);
        self.timeline.duration_ms = total_ms;
        self.timeline.cut_segments =
            compute_cut_segments_from_clips(&self.video_clips, total_ms);
        let max_kept = self.kept_duration_sec();
        if self.playhead_sec > max_kept {
            self.playhead_sec = max_kept;
        }
    }

    pub(crate) fn push_undo_snapshot(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(TimelineUndoState {
            timeline: self.timeline.clone(),
            video_clips: self.video_clips.clone(),
            selected_clip_idx: self.selected_clip_idx,
            selected_zoom_idx: self.selected_zoom_idx,
            selected_annot_idx: self.selected_annot_idx,
        });
        self.redo_stack.clear();
        self.mark_dirty_for_autosave();
    }

    pub(crate) fn undo_timeline(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(TimelineUndoState {
            timeline: self.timeline.clone(),
            video_clips: self.video_clips.clone(),
            selected_clip_idx: self.selected_clip_idx,
            selected_zoom_idx: self.selected_zoom_idx,
            selected_annot_idx: self.selected_annot_idx,
        });
        self.timeline = prev.timeline;
        self.video_clips = prev.video_clips;
        self.selected_clip_idx = prev.selected_clip_idx;
        self.selected_zoom_idx = prev.selected_zoom_idx;
        self.selected_annot_idx = prev.selected_annot_idx;
        StudioTimelineAnalyzer::resequence_auto_step_badges(&mut self.timeline.annotations);
        self.sync_cut_segments_from_video_clips();
        self.mark_dirty_for_autosave();
        true
    }

    pub(crate) fn redo_timeline(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(TimelineUndoState {
            timeline: self.timeline.clone(),
            video_clips: self.video_clips.clone(),
            selected_clip_idx: self.selected_clip_idx,
            selected_zoom_idx: self.selected_zoom_idx,
            selected_annot_idx: self.selected_annot_idx,
        });
        self.timeline = next.timeline;
        self.video_clips = next.video_clips;
        self.selected_clip_idx = next.selected_clip_idx;
        self.selected_zoom_idx = next.selected_zoom_idx;
        self.selected_annot_idx = next.selected_annot_idx;
        StudioTimelineAnalyzer::resequence_auto_step_badges(&mut self.timeline.annotations);
        self.sync_cut_segments_from_video_clips();
        self.mark_dirty_for_autosave();
        true
    }

    pub(crate) fn ensure_default_clip(&mut self) {
        let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
        self.timeline.duration_ms = dur_ms;
        if self.timeline.fps == 0 {
            self.timeline.fps = 30;
        }
        if self.video_clips.is_empty() {
            self.video_clips.push(StudioVideoClip {
                src_start_ms: 0,
                src_end_ms: dur_ms,
                speed: 1.0,
            });
            self.selected_clip_idx = Some(0);
        }
        self.sync_cut_segments_from_video_clips();
    }

    pub(crate) fn split_at_playhead(&mut self) -> bool {
        self.ensure_default_clip();
        let kept_ms = (self.playhead_sec * 1000.0).round().max(0.0) as i64;
        let split_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&self.video_clips, kept_ms);
        let min_clip_ms = 180i64;

        let mut target_clip = None;
        for (i, c) in self.video_clips.iter().enumerate() {
            if split_ms > c.src_start_ms + min_clip_ms && split_ms + min_clip_ms < c.src_end_ms {
                target_clip = Some(i);
                break;
            }
        }
        if target_clip.is_none()
            && let Some((i, c)) = self
                .video_clips
                .iter()
                .enumerate()
                .find(|(_, c)| (c.src_end_ms - c.src_start_ms) > min_clip_ms * 2 + 40)
        {
            let clamped = split_ms.clamp(c.src_start_ms + min_clip_ms, c.src_end_ms - min_clip_ms);
            return self.split_clip_at_ms(i, clamped);
        }

        if let Some(idx) = target_clip {
            return self.split_clip_at_ms(idx, split_ms);
        }
        false
    }

    fn split_clip_at_ms(&mut self, idx: usize, split_ms: i64) -> bool {
        if idx >= self.video_clips.len() {
            return false;
        }
        self.push_undo_snapshot();
        let orig = self.video_clips[idx];
        self.video_clips[idx].src_end_ms = split_ms;
        self.video_clips.insert(
            idx + 1,
            StudioVideoClip {
                src_start_ms: split_ms,
                src_end_ms: orig.src_end_ms,
                speed: orig.speed,
            },
        );
        self.selected_clip_idx = Some(idx + 1);
        self.sync_cut_segments_from_video_clips();

        if let Some(zi) = self
            .timeline
            .zoom_segments
            .iter()
            .position(|z| split_ms > z.start_ms + 200 && split_ms + 200 < z.end_ms)
        {
            let z_orig = self.timeline.zoom_segments[zi];
            self.timeline.zoom_segments[zi].end_ms = split_ms;
            self.timeline.zoom_segments.insert(
                zi + 1,
                StudioZoomSegment {
                    start_ms: split_ms,
                    end_ms: z_orig.end_ms,
                    focus_x: z_orig.focus_x,
                    focus_y: z_orig.focus_y,
                    target_zoom: z_orig.target_zoom,
                    enabled: z_orig.enabled,
                    manual_inserted: true,
                },
            );
        }
        true
    }

    pub(crate) fn delete_selected_item(&mut self) -> bool {
        if let Some(zi) = self.selected_zoom_idx
            && zi < self.timeline.zoom_segments.len()
        {
            self.push_undo_snapshot();
            self.timeline.zoom_segments.remove(zi);
            self.selected_zoom_idx = None;
            return true;
        }
        if let Some(ai) = self.selected_annot_idx
            && ai < self.timeline.annotations.len()
        {
            self.push_undo_snapshot();
            self.timeline.annotations.remove(ai);
            self.selected_annot_idx = None;
            self.inline_edit.cancel();
            StudioTimelineAnalyzer::resequence_auto_step_badges(&mut self.timeline.annotations);
            return true;
        }
        if let Some(ci) = self.selected_clip_idx
            && self.video_clips.len() > 1
            && ci < self.video_clips.len()
        {
            self.push_undo_snapshot();
            self.video_clips.remove(ci);
            self.selected_clip_idx = Some(ci.min(self.video_clips.len() - 1));
            self.sync_cut_segments_from_video_clips();
            self.sync_preview_media_at_playhead(true);
            return true;
        }
        false
    }

    pub(crate) fn add_zoom_at_playhead(&mut self, focus_norm_x: f32, focus_norm_y: f32) {
        self.push_undo_snapshot();
        let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
        let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
            &self.video_clips,
            (self.playhead_sec * 1000.0).round().max(0.0) as i64,
        );
        let seg_len = 1500i64.min(dur_ms.max(400));
        let start_ms = cur_ms.min((dur_ms - seg_len).max(0));
        let end_ms = (start_ms + seg_len).min(dur_ms);
        let zf = safe_clamp_f32(self.render_config.default_zoom_factor, 1.25, 3.0);
        let sw = self.source_width.max(16) as f32;
        let sh = self.source_height.max(16) as f32;
        self.timeline.zoom_segments.push(StudioZoomSegment {
            start_ms,
            end_ms,
            focus_x: safe_clamp_f32(focus_norm_x, 0.05, 0.95) * sw,
            focus_y: safe_clamp_f32(focus_norm_y, 0.05, 0.95) * sh,
            target_zoom: zf,
            enabled: true,
            manual_inserted: true,
        });
        self.selected_zoom_idx = Some(self.timeline.zoom_segments.len() - 1);
        self.selected_annot_idx = None;
    }

    pub(crate) fn add_annotation_at_playhead(
        &mut self,
        kind: StudioAnnotationKind,
        x_norm: f32,
        y_norm: f32,
        w_norm: f32,
        h_norm: f32,
    ) {
        self.push_undo_snapshot();
        let dur_ms = (self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64;
        let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(
            &self.video_clips,
            (self.playhead_sec * 1000.0).round().max(0.0) as i64,
        );
        let seg_len = 2500i64.min(dur_ms.max(400));
        let start_ms = cur_ms.min((dur_ms - seg_len).max(0));
        let end_ms = (start_ms + seg_len).min(dur_ms);
        let default_text = match kind {
            StudioAnnotationKind::Text
            | StudioAnnotationKind::TextPlain
            | StudioAnnotationKind::TextBubble => {
                OverlayI18n::global().tr("双击或右侧编辑文本", "Edit text here")
            }
            StudioAnnotationKind::StepBadge => "1".to_string(),
            _ => String::new(),
        };
        let x0 = safe_clamp_f32(x_norm, 0.02, 0.92);
        let y0 = safe_clamp_f32(y_norm, 0.02, 0.92);
        let x1 = safe_clamp_f32(x0 + w_norm, x0 + 0.04, 0.98);
        let y1 = safe_clamp_f32(y0 + h_norm, y0 + 0.04, 0.98);
        let item = StudioAnnotationItem {
            kind,
            start_ms,
            end_ms,
            x0,
            y0,
            x1,
            y1,
            color_hex: hex_from_argb(self.active_annot_color),
            text: default_text,
            stroke_width: 3.0,
            enabled: true,
            // 自动步骤徽章默认随出场时间自动重排 `1, 2, 3...`；用户手工编辑文案后再锁为自定义
            custom_step_text: false,
        };
        self.timeline.annotations.push(item);
        StudioTimelineAnalyzer::resequence_auto_step_badges(&mut self.timeline.annotations);
        self.selected_annot_idx = Some(self.timeline.annotations.len() - 1);
        self.selected_zoom_idx = None;
    }

    pub(crate) fn cycle_selected_clip_speed(&mut self) {
        self.ensure_default_clip();
        let idx = self
            .selected_clip_idx
            .unwrap_or(0)
            .min(self.video_clips.len().saturating_sub(1));
        self.push_undo_snapshot();
        let cur = self.video_clips[idx].speed;
        let next = if cur < 0.75 {
            1.0
        } else if cur < 1.15 {
            1.25
        } else if cur < 1.4 {
            1.5
        } else if cur < 1.8 {
            2.0
        } else {
            0.5
        };
        self.video_clips[idx].speed = next;
        self.sync_cut_segments_from_video_clips();
    }

    pub(crate) fn cycle_playback_speed(&mut self) {
        let next = if self.playback_speed < 0.65 {
            0.75
        } else if self.playback_speed < 0.9 {
            1.0
        } else if self.playback_speed < 1.15 {
            1.25
        } else if self.playback_speed < 1.4 {
            1.5
        } else if self.playback_speed < 1.8 {
            2.0
        } else {
            0.5
        };
        self.playback_speed = next;
        self.sync_preview_media_at_playhead(false);
    }

    pub(crate) fn adjust_zoom_factor_delta(&mut self, delta: f32) {
        if let Some(zi) = self.selected_zoom_idx
            && zi < self.timeline.zoom_segments.len()
        {
            self.push_undo_snapshot();
            let cur = self.timeline.zoom_segments[zi].target_zoom;
            self.timeline.zoom_segments[zi].target_zoom = safe_clamp_f32(cur + delta, 1.25, 3.0);
        } else {
            self.render_config.default_zoom_factor =
                safe_clamp_f32(self.render_config.default_zoom_factor + delta, 1.25, 3.0);
            self.mark_dirty_for_autosave();
        }
    }

    pub(crate) fn step_frame(&mut self, delta_frames: i32) {
        self.playing = false;
        let dur = self.kept_duration_sec();
        let fps = self.timeline.fps.max(1) as f64;
        let next = safe_clamp_f64(self.playhead_sec + (delta_frames as f64) / fps, 0.0, dur);
        self.playhead_sec = next;
        self.sync_preview_media_at_playhead(true);
    }

    pub(crate) fn jump_to_keyframe(&mut self, forward: bool) {
        let dur = self.kept_duration_sec();
        let marks: Vec<f64> = self
            .collect_kept_snap_anchors_ms(false)
            .into_iter()
            .map(|ms| (ms as f64) / 1000.0)
            .collect();

        let target = if forward {
            marks
                .into_iter()
                .find(|&t| t > self.playhead_sec + 0.04)
                .unwrap_or(dur)
        } else {
            marks
                .into_iter()
                .rev()
                .find(|&t| t < self.playhead_sec - 0.04)
                .unwrap_or(0.0)
        };
        self.playhead_sec = safe_clamp_f64(target, 0.0, dur);
        self.sync_preview_media_at_playhead(true);
    }
}

// ── 时间轴 D2D 绘制 ───────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_timeline(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    lo: &TimelineHitLayout,
    thumb_bitmaps: &[(f64, ID2D1Bitmap)],
    hovered: &HoverPart,
    selected_clip_idx: Option<usize>,
    selected_zoom_idx: Option<usize>,
    selected_annot_idx: Option<usize>,
    hover_sec: Option<f64>,
    can_undo: bool,
    can_redo: bool,
) {
    let i18n = OverlayI18n::global();

    fill_pill(rt, brush, lo.panel_rect, 0.0, pal.panel_bg);
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(
            pt(lo.panel_rect.left, lo.panel_rect.top),
            pt(lo.panel_rect.right, lo.panel_rect.top),
            brush,
            1.0,
            None,
        );
    }

    fill_pill(rt, brush, lo.toolbar_rect, 0.0, pal.card_bg);

    let draw_tool_btn = |r: D2D_RECT_F,
    label: &str,
                         icon: Option<StudioIcon>,
                         active: bool,
                         enabled: bool,
                         part: HoverPart| {
        let is_hover = *hovered == part && enabled;
        let bg = if active {
            pal.accent_soft
        } else if is_hover {
            pal.hover_bg
        } else {
            pal.control_bg
        };
        let bd = if active { pal.accent } else { pal.border };
        fill_stroke_pill(rt, brush, r, 6.0, bg, bd, 1.0);
        let fg = if !enabled {
            pal.text_muted
        } else if active {
            pal.accent_text
        } else {
            pal.text_primary
        };
        if let Some(ic) = icon {
            if label.is_empty() {
                draw_studio_icon(gfx, rt, brush, ic, r, 14.0, fg);
            } else {
                let ir = rect_xywh(r.left + 4.0, r.top, 18.0, r.bottom - r.top);
                draw_studio_icon(gfx, rt, brush, ic, ir, 13.0, fg);
                let tr = rect_xywh(
                    r.left + 20.0,
                    r.top,
                    (r.right - r.left - 22.0).max(8.0),
                    r.bottom - r.top,
                );
                draw_studio_text(
                    gfx,
                    rt,
                    label,
                    tr,
                    12.0,
                    fg,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::SemiBold,
                    false,
                );
            }
        } else {
            draw_studio_text(
                gfx,
                rt,
                label,
                r,
                12.0,
                fg,
                TextAlign::Center,
                TextParaAlign::Center,
                TextWeight::SemiBold,
                false,
            );
        }
    };

    draw_tool_btn(
        lo.btn_add_mark,
        &i18n.tr("+标注", "+Mark"),
        None,
        false,
        true,
        HoverPart::TimelineAddMark,
    );
    draw_tool_btn(
        lo.btn_add_zoom,
        &i18n.tr("+运镜", "+Zoom"),
        None,
        false,
        true,
        HoverPart::TimelineAddZoom,
    );
    draw_tool_btn(
        lo.btn_split,
        &i18n.tr("拆分", "Split"),
        Some(StudioIcon::Split),
        false,
        true,
        HoverPart::TimelineSplit,
    );
    draw_tool_btn(
        lo.btn_delete,
        &i18n.tr("删除", "Del"),
        None,
        false,
        selected_zoom_idx.is_some()
            || selected_annot_idx.is_some()
            || snap.video_clips.len() > 1,
        HoverPart::TimelineDelete,
    );
    let clip_spd = selected_clip_idx
        .and_then(|i| snap.video_clips.get(i))
        .map(|c| c.speed)
        .unwrap_or(1.0);
    draw_tool_btn(
        lo.btn_clip_speed,
        &format!("{clip_spd:.2}x").replace(".00x", ".0x"),
        None,
        (clip_spd - 1.0).abs() > 0.05,
        true,
        HoverPart::TimelineClipSpeed,
    );
    draw_tool_btn(lo.btn_undo, "", Some(StudioIcon::Undo), false, can_undo, HoverPart::TimelineUndo);
    draw_tool_btn(lo.btn_redo, "", Some(StudioIcon::Redo), false, can_redo, HoverPart::TimelineRedo);

    draw_tool_btn(lo.btn_jump_start, "|<", None, false, true, HoverPart::TimelineJumpStart);
    draw_tool_btn(lo.btn_step_back, "", Some(StudioIcon::StepBack), false, true, HoverPart::TimelineStepBack);
    fill_stroke_pill(
        rt,
        brush,
        lo.btn_play_pause,
        8.0,
        if *hovered == HoverPart::TimelinePlayPause {
            pal.accent_hover
        } else {
            pal.accent
        },
        pal.accent,
        1.0,
    );
    draw_studio_icon(
        gfx,
        rt,
        brush,
        if snap.playing { StudioIcon::Pause } else { StudioIcon::Play },
        lo.btn_play_pause,
        14.0,
        pal.on_accent,
    );
    draw_tool_btn(lo.btn_step_fwd, "", Some(StudioIcon::StepFwd), false, true, HoverPart::TimelineStepFwd);
    draw_tool_btn(
        lo.btn_speed,
        &format!("{:.2}x", snap.playback_speed).replace(".00x", ".0x"),
        None,
        (snap.playback_speed - 1.0).abs() > 0.05,
        true,
        HoverPart::TimelineSpeed,
    );
    draw_tool_btn(lo.btn_loop, "LP", None, snap.loop_playback, true, HoverPart::TimelineLoop);

    let tc = format!(
        "{} / {}",
        format_timecode(snap.playhead_sec),
        format_timecode(snap.duration_sec)
    );
    draw_studio_text(
        gfx,
        rt,
        &tc,
        lo.timecode_rect,
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        true,
    );

    draw_tool_btn(
        lo.btn_zoom_fit,
        &i18n.tr("适配", "Fit"),
        None,
        (snap.timeline_zoom - 1.0).abs() < 0.05,
        true,
        HoverPart::TimelineZoomFit,
    );
    draw_tool_btn(lo.btn_zoom_out, "-", None, false, snap.timeline_zoom > 1.05, HoverPart::TimelineZoomOut);
    draw_tool_btn(lo.btn_zoom_in, "+", None, false, snap.timeline_zoom < 7.9, HoverPart::TimelineZoomIn);
    draw_mini_slider(
        rt,
        brush,
        pal,
        lo.zoom_slider_rect,
        safe_clamp_f32((snap.timeline_zoom - 1.0) / 5.0, 0.0, 1.0),
        *hovered == HoverPart::TimelineZoomSlider,
    );

    draw_ruler(
        gfx,
        rt,
        brush,
        pal,
        lo,
        snap.duration_sec,
        snap.timeline_zoom,
        snap.timeline_scroll_px,
    );

    let x0 = lo.panel_rect.left;
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("画面 / 音频", "V1 / Audio"),
        rect_xywh(x0 + 10.0, lo.track_v1_rect.top + 8.0, GUTTER_W - 14.0, 24.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    draw_tool_btn(
        lo.btn_av_mute,
        "",
        Some(if snap.preview_muted || !snap.has_audio {
            StudioIcon::AudioMuted
        } else {
            StudioIcon::Audio
        }),
        snap.preview_muted,
        snap.has_audio,
        HoverPart::TimelineAvMute,
    );
    draw_mini_slider(
        rt,
        brush,
        pal,
        lo.av_volume_slider,
        if snap.preview_muted { 0.0 } else { snap.preview_volume },
        *hovered == HoverPart::TimelineAvVolume,
    );

    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("运镜镜头", "Camera"),
        rect_xywh(x0 + 10.0, lo.track_z1_rect.top, GUTTER_W - 14.0, 30.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("标注轨", "Marks"),
        rect_xywh(x0 + 10.0, lo.track_a1_rect.top, GUTTER_W - 14.0, 28.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );

    fill_pill(rt, brush, lo.track_v1_rect, 8.0, pal.track_bg);
    fill_pill(rt, brush, lo.track_z1_rect, 7.0, pal.track_bg);
    fill_pill(rt, brush, lo.track_a1_rect, 7.0, pal.track_bg);

    unsafe { rt.PushAxisAlignedClip(&lo.track_v1_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    for cr in &lo.clip_rects {
        let is_sel = selected_clip_idx == Some(cr.index);
        let bd = if is_sel { pal.accent } else { pal.border };
        fill_stroke_pill(rt, brush, cr.rect, 7.0, pal.card_bg, bd, if is_sel { 1.6 } else { 1.0 });

        let strip_h = (cr.rect.bottom - cr.rect.top - 24.0).max(20.0);
        let strip_r = rect_xywh(
            cr.rect.left + 3.0,
            cr.rect.top + 3.0,
            (cr.rect.right - cr.rect.left - 6.0).max(4.0),
            strip_h,
        );
        if !thumb_bitmaps.is_empty() {
            let cell_w = 68.0f32;
            let count = ((strip_r.right - strip_r.left) / cell_w).ceil().max(1.0) as usize;
            unsafe { rt.PushAxisAlignedClip(&strip_r, D2D1_ANTIALIAS_MODE_ALIASED) };
            for i in 0..count {
                let cx = strip_r.left + (i as f32) * cell_w;
                let dst = rect_xywh(cx, strip_r.top, cell_w - 1.5, strip_h);
                let idx = (i * thumb_bitmaps.len()) / count.max(1);
                let bmp = &thumb_bitmaps[idx.min(thumb_bitmaps.len() - 1)].1;
                unsafe {
                    rt.DrawBitmap(
                        bmp,
                        Some(&dst),
                        0.94,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            }
            unsafe { rt.PopAxisAlignedClip() };
        } else {
            fill_pill(rt, brush, strip_r, 5.0, pal.accent_soft);
        }

        if let Some(clip) = snap.video_clips.get(cr.index)
            && (clip.speed - 1.0).abs() > 0.05
            && cr.rect.right - cr.rect.left > 48.0
        {
            let tag_r = rect_xywh(cr.rect.left + 8.0, cr.rect.top + 6.0, 42.0, 18.0);
            fill_pill(rt, brush, tag_r, 4.0, pal.badge_bg);
            draw_studio_text(
                gfx,
                rt,
                &format!("{:.2}x", clip.speed).replace(".00x", ".0x"),
                tag_r,
                11.8,
                pal.text_primary,
                TextAlign::Center,
                TextParaAlign::Center,
                TextWeight::Bold,
                true,
            );
        }

        fill_pill(rt, brush, rect_xywh(cr.left_handle.left + 2.0, cr.rect.top + 14.0, 3.0, 26.0), 1.5, pal.text_secondary);
        fill_pill(rt, brush, rect_xywh(cr.right_handle.right - 5.0, cr.rect.top + 14.0, 3.0, 26.0), 1.5, pal.text_secondary);
    }

    let wave_top = lo.track_v1_rect.bottom - 22.0;
    let wave_h = 18.0;
    let peaks = &snap.waveform_peaks;
    let lanes_w = (lo.track_v1_rect.right - lo.track_v1_rect.left).max(1.0);
    let content_w = lanes_w * safe_clamp_f32(snap.timeline_zoom, 1.0, 8.0);
    let bar_n = if peaks.is_empty() { 72 } else { peaks.len() };
    let bar_step = (content_w / bar_n.max(1) as f32).max(2.5);
    let bar_w = safe_clamp_f32(bar_step * 0.64, 1.6, 5.0);
    let wave_color = if snap.preview_muted || !snap.has_audio {
        pal.text_muted
    } else {
        pal.waveform_fill
    };
    unsafe { brush.SetColor(&wave_color) };
    for i in 0..bar_n {
        let amp = if peaks.is_empty() {
            0.12
        } else {
            peaks[i] * snap.preview_volume.max(0.1)
        };
        let bx = lo.track_v1_rect.left + (i as f32) * bar_step - snap.timeline_scroll_px;
        if bx + bar_w < lo.track_v1_rect.left || bx > lo.track_v1_rect.right {
            continue;
        }
        let bh = (safe_clamp_f32(amp, 0.06, 1.0) * wave_h).max(2.0);
        let br = rect_xywh(bx, wave_top + (wave_h - bh), bar_w, bh);
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(br, bar_w * 0.5), brush);
        }
    }
    unsafe { rt.PopAxisAlignedClip() };

    unsafe { rt.PushAxisAlignedClip(&lo.track_z1_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    for zr in &lo.zoom_rects {
        let is_sel = selected_zoom_idx == Some(zr.index);
        let bg = if is_sel { pal.accent } else { pal.accent_soft };
        let bd = if is_sel { pal.text_primary } else { pal.accent };
        fill_stroke_pill(rt, brush, zr.rect, 6.0, bg, bd, if is_sel { 1.6 } else { 1.0 });
        if let Some(seg) = snap.timeline.zoom_segments.get(zr.index) {
            let fg = if is_sel { pal.on_accent } else { pal.accent_text };
            draw_studio_text(
                gfx,
                rt,
                &format!("{:.2}x", seg.target_zoom),
                zr.rect,
                11.8,
                fg,
                TextAlign::Center,
                TextParaAlign::Center,
                TextWeight::Bold,
                true,
            );
        }
    }
    unsafe { rt.PopAxisAlignedClip() };

    unsafe { rt.PushAxisAlignedClip(&lo.track_a1_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    for ar in &lo.annot_rects {
        let is_sel = selected_annot_idx == Some(ar.index);
        fill_stroke_pill(
            rt,
            brush,
            ar.rect,
            5.0,
            if is_sel { pal.accent_soft } else { pal.control_bg },
            if is_sel { pal.accent } else { pal.border },
            if is_sel { 1.5 } else { 1.0 },
        );
        if let Some(item) = snap.timeline.annotations.get(ar.index) {
            let label = annotation_capsule_label(item);
            draw_studio_text(
                gfx,
                rt,
                &label,
                rect_xywh(
                    ar.rect.left + 6.0,
                    ar.rect.top,
                    (ar.rect.right - ar.rect.left - 8.0).max(6.0),
                    ar.rect.bottom - ar.rect.top,
                ),
                11.8,
                pal.text_primary,
                TextAlign::Leading,
                TextParaAlign::Center,
                TextWeight::Medium,
                false,
            );
        }
    }
    unsafe { rt.PopAxisAlignedClip() };

    if let Some(hs) = hover_sec {
        let hx = lo.lanes_rect.left
            + (safe_clamp_f64(hs / snap.duration_sec.max(0.2), 0.0, 1.0) as f32) * content_w
            - snap.timeline_scroll_px;
        if hx >= lo.lanes_rect.left && hx <= lo.lanes_rect.right {
            unsafe {
                brush.SetColor(&pal.text_muted);
                rt.DrawLine(
                    pt(hx, lo.ruler_rect.top),
                    pt(hx, lo.track_a1_rect.bottom),
                    brush,
                    1.0,
                    None,
                );
            }
        }
    }

    // 磁性吸附竖直引导线（拖拽吸附命中时高亮展示，Alt 禁用吸附时不显示）
    if let Some(snap_sec) = snap.snap_guide_kept_sec {
        let sx = lo.lanes_rect.left
            + (safe_clamp_f64(snap_sec / snap.duration_sec.max(0.2), 0.0, 1.0) as f32) * content_w
            - snap.timeline_scroll_px;
        if sx >= lo.lanes_rect.left && sx <= lo.lanes_rect.right {
            unsafe {
                brush.SetColor(&pal.emerald);
                rt.DrawLine(
                    pt(sx, lo.ruler_rect.top),
                    pt(sx, lo.track_a1_rect.bottom + 2.0),
                    brush,
                    1.6,
                    None,
                );
                let badge = rect_xywh(sx - 4.0, lo.ruler_rect.top + 2.0, 8.0, 8.0);
                rt.FillRoundedRectangle(&rounded_rect(badge, 4.0), brush);
            }
        }
    }

    let px = lo.playhead_x;
    if px >= lo.lanes_rect.left - 4.0 && px <= lo.lanes_rect.right + 4.0 {
        unsafe {
            brush.SetColor(&pal.coral);
            rt.DrawLine(
                pt(px, lo.ruler_rect.top + 4.0),
                pt(px, lo.track_a1_rect.bottom + 2.0),
                brush,
                2.0,
                None,
            );
            let cap = rect_xywh(px - 5.5, lo.ruler_rect.top + 1.0, 11.0, 11.0);
            rt.FillRoundedRectangle(&rounded_rect(cap, 3.0), brush);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ruler(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    lo: &TimelineHitLayout,
    duration_sec: f64,
    zoom: f32,
    scroll_px: f32,
) {
    let dur = duration_sec.max(0.2);
    let lanes_w = (lo.ruler_rect.right - lo.ruler_rect.left).max(1.0);
    let content_w = lanes_w * safe_clamp_f32(zoom, 1.0, 8.0);
    let px_per_sec = content_w / dur as f32;
    let step_sec = if px_per_sec >= 90.0 {
        1.0
    } else if px_per_sec >= 35.0 {
        2.0
    } else if px_per_sec >= 14.0 {
        5.0
    } else {
        10.0
    };

    unsafe { rt.PushAxisAlignedClip(&lo.ruler_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    let mut t = 0.0f64;
    while t <= dur + 0.001 {
        let x = lo.ruler_rect.left + (t as f32) * px_per_sec - scroll_px;
        if x >= lo.ruler_rect.left - 24.0 && x <= lo.ruler_rect.right + 24.0 {
            unsafe {
                brush.SetColor(&pal.border);
                rt.DrawLine(
                    pt(x, lo.ruler_rect.bottom - 7.0),
                    pt(x, lo.ruler_rect.bottom),
                    brush,
                    1.0,
                    None,
                );
            }
            let mins = (t as u64) / 60;
            let secs = (t as u64) % 60;
            draw_studio_text(
                gfx,
                rt,
                &format!("{mins:02}:{secs:02}"),
                rect_xywh(x + 3.0, lo.ruler_rect.top, 46.0, 16.0),
                11.8,
                pal.text_muted,
                TextAlign::Leading,
                TextParaAlign::Center,
                TextWeight::Medium,
                true,
            );
        }
        t += step_sec;
    }
    unsafe { rt.PopAxisAlignedClip() };
}

pub(crate) fn draw_mini_slider(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    t01: f32,
    hovered: bool,
) {
    let t = safe_clamp_f32(t01, 0.0, 1.0);
    let cy = (r.top + r.bottom) * 0.5;
    let w = (r.right - r.left).max(16.0);
    let track = rect_xywh(r.left, cy - 2.0, w, 4.0);
    fill_pill(rt, brush, track, 2.0, pal.border);
    let fill_w = (w * t).max(3.0);
    fill_pill(rt, brush, rect_xywh(r.left, cy - 2.0, fill_w, 4.0), 2.0, pal.accent);
    let thumb_r = if hovered { 6.5 } else { 5.5 };
    let tx = r.left + w * t;
    fill_stroke_pill(
        rt,
        brush,
        rect_xywh(tx - thumb_r, cy - thumb_r, thumb_r * 2.0, thumb_r * 2.0),
        thumb_r,
        pal.on_accent,
        pal.accent,
        1.5,
    );
}

/// 将界面非破坏性 `video_clips` 同步转换为 `StudioTimelineAnalyzer` 消费的 `cut_segments`。
pub(crate) fn compute_cut_segments_from_clips(
    clips: &[StudioVideoClip],
    total_duration_ms: i64,
) -> Vec<StudioCutSegment> {
    let total = total_duration_ms.max(1);
    if clips.is_empty() {
        return Vec::new();
    }
    let mut sorted = clips.to_vec();
    sorted.sort_by_key(|c| c.src_start_ms);

    let mut cuts = Vec::new();
    let mut cursor = 0i64;
    for clip in sorted {
        let s = clip.src_start_ms.clamp(0, total);
        let e = clip.src_end_ms.clamp(s, total);
        if s > cursor {
            cuts.push(StudioCutSegment {
                start_ms: cursor,
                end_ms: s,
                speed_factor: 0.0,
                enabled: true,
            });
        }
        if e > s && (clip.speed - 1.0).abs() > 0.05 {
            cuts.push(StudioCutSegment {
                start_ms: s,
                end_ms: e,
                speed_factor: safe_clamp_f32(clip.speed, 0.25, 8.0),
                enabled: true,
            });
        }
        cursor = cursor.max(e);
    }
    if cursor < total {
        cuts.push(StudioCutSegment {
            start_ms: cursor,
            end_ms: total,
            speed_factor: 0.0,
            enabled: true,
        });
    }
    cuts
}

fn annotation_capsule_label(item: &StudioAnnotationItem) -> String {
    let i18n = OverlayI18n::global();
    if !item.text.trim().is_empty() {
        return item.text.chars().take(12).collect();
    }
    match item.kind {
        StudioAnnotationKind::Rectangle | StudioAnnotationKind::RoundedBox => i18n.tr("方框", "Rect"),
        StudioAnnotationKind::CircleRing | StudioAnnotationKind::SketchCircle => i18n.tr("椭圆", "Oval"),
        StudioAnnotationKind::Arrow | StudioAnnotationKind::BoldArrow => i18n.tr("箭头", "Arrow"),
        StudioAnnotationKind::Text
        | StudioAnnotationKind::TextPlain
        | StudioAnnotationKind::TextBubble
        | StudioAnnotationKind::TextDashed
        | StudioAnnotationKind::TextNeon => i18n.tr("文本", "Text"),
        StudioAnnotationKind::BlurMask => i18n.tr("马赛克", "Blur"),
        StudioAnnotationKind::StepBadge => i18n.tr("步骤", "Step"),
        StudioAnnotationKind::Spotlight => i18n.tr("聚光", "Spot"),
        _ => i18n.tr("高亮", "High"),
    }
}
