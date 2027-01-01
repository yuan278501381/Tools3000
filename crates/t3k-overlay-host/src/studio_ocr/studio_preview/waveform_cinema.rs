//! 演播室广播级时间轴引擎：瑞士腕表三级游标卡尺、电影胶片 + 3 层雕刻声学山峦波形、
//! 智能静音气口胶囊、徕卡珊瑚红钻石冠播放头与 7 幕 60FPS 动态微缩教学引导卡。
//!
//! 1:1 复刻并超越 `v1.7.25` 正式版 `StudioPreviewWindowTimeline.cpp` 全部美学与工程精度。

use t3k_capture_record::{
    StudioTimelineAnalyzer, StudioVideoClip, StudioWaveformEnvelopeConfig, safe_clamp_f32,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows_numerics::Vector2;

use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

use super::luxury_primitives::{fill_linear_vgrad_rounded, with_alpha};
use super::render::{
    StudioPreviewSnapshot, StudioUiPalette, draw_studio_text, fill_pill, fill_stroke_pill, pt,
    rect_xywh,
};
use super::timeline::{TimelineCapsuleRect, TimelineHitLayout};
use super::HoverPart;

/// 瑞士腕表级三级精密游标卡尺（长主刻度 + 中半刻度 + 短细分刻度，最右端时间码智能防裁切）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_broadcast_vernier_time_ruler(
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

    // 选择瑞士标尺主步长，确保任意两个时间码标签至少间隔 74px，零挤叠
    let major_step: f64 = if px_per_sec >= 150.0 {
        0.5
    } else if px_per_sec >= 72.0 {
        1.0
    } else if px_per_sec >= 36.0 {
        2.0
    } else if px_per_sec >= 15.0 {
        5.0
    } else if px_per_sec >= 7.5 {
        10.0
    } else if px_per_sec >= 3.5 {
        20.0
    } else {
        30.0
    };
    let sub_divs: u32 = if px_per_sec * (major_step as f32) >= 96.0 {
        10
    } else {
        4
    };
    let sub_step = major_step / (sub_divs as f64);

    // 底部发丝分界线
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(
            pt(lo.ruler_rect.left, lo.ruler_rect.bottom - 0.5),
            pt(lo.ruler_rect.right, lo.ruler_rect.bottom - 0.5),
            brush,
            0.85,
            None,
        );
    }

    let major_col = if pal.is_dark {
        D2D1_COLOR_F {
            r: 0.80,
            g: 0.86,
            b: 0.94,
            a: 0.34,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.15,
            g: 0.22,
            b: 0.34,
            a: 0.34,
        }
    };
    let mid_col = with_alpha(major_col, 0.22);
    let minor_col = with_alpha(major_col, 0.13);

    unsafe { rt.PushAxisAlignedClip(&lo.ruler_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };

    let max_idx = ((dur / sub_step).ceil() as u64).min(4000);
    let mut last_lbl_right = f32::NEG_INFINITY;
    for idx in 0..=max_idx {
        let t = (idx as f64) * sub_step;
        if t > dur + 0.002 {
            break;
        }
        let x = lo.ruler_rect.left + (t as f32) * px_per_sec - scroll_px;
        if x < lo.ruler_rect.left - 44.0 || x > lo.ruler_rect.right + 10.0 {
            continue;
        }
        let rem = (idx % (sub_divs as u64)) as u32;
        let is_major = rem == 0;
        let is_mid = !is_major && sub_divs.is_multiple_of(2) && rem == sub_divs / 2;
        let tick_h = if is_major {
            9.0
        } else if is_mid {
            5.5
        } else {
            3.0
        };
        if x >= lo.ruler_rect.left - 1.0 && x <= lo.ruler_rect.right + 1.0 {
            unsafe {
                brush.SetColor(if is_major {
                    &major_col
                } else if is_mid {
                    &mid_col
                } else {
                    &minor_col
                });
                rt.DrawLine(
                    pt(x, lo.ruler_rect.bottom - tick_h),
                    pt(x, lo.ruler_rect.bottom - 0.5),
                    brush,
                    if is_major { 1.1 } else { 0.85 },
                    None,
                );
            }
        }

        if is_major {
            let label = if major_step < 1.0 {
                let mins = (t as u64) / 60;
                let secs = t % 60.0;
                format!("{mins:02}:{secs:04.1}")
            } else {
                let rounded = t.round() as u64;
                format!("{:02}:{:02}", rounded / 60, rounded % 60)
            };
            let lbl_w = 42.0;
            // 右边界智能夹紧 + 前驱防碰撞间距：杜绝 `00:1:` 裁切且杜绝 `00:11 00:12` 贴叠！
            let (tx, align) = if x + lbl_w + 2.0 > lo.ruler_rect.right {
                ((x - lbl_w - 3.0).max(lo.ruler_rect.left), TextAlign::Trailing)
            } else {
                (x + 3.5, TextAlign::Leading)
            };
            if tx >= last_lbl_right + 10.0 {
                draw_studio_text(
                    gfx,
                    rt,
                    &label,
                    rect_xywh(tx, lo.ruler_rect.top, lbl_w, 15.0),
                    11.8,
                    pal.text_muted,
                    align,
                    TextParaAlign::Center,
                    TextWeight::Medium,
                    true,
                );
                last_lbl_right = tx + lbl_w;
            }
        }
    }

    unsafe { rt.PopAxisAlignedClip() };
}

/// 1:1 `v1.7.25` 电影胶片上舱 (45%) + 雕刻声学山峦波形下舱 (55%) 双舱渲染。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_cinema_filmstrip_and_mountain_waveform_clip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    cr: &TimelineCapsuleRect,
    clip: Option<&StudioVideoClip>,
    thumb_bitmaps: &[(f64, ID2D1Bitmap)],
    waveform_profile: &StudioWaveformEnvelopeConfig,
    playhead_x: f32,
    is_selected: bool,
    is_hovered: bool,
) {
    let i18n = OverlayI18n::global();
    let r = cr.rect;
    let cw = (r.right - r.left).max(1.0);
    let ch = (r.bottom - r.top).max(1.0);

    let card_bg = if pal.is_dark {
        D2D1_COLOR_F {
            r: 0.085,
            g: 0.105,
            b: 0.150,
            a: 1.0,
        }
    } else {
        D2D1_COLOR_F {
            r: 0.96,
            g: 0.97,
            b: 0.985,
            a: 1.0,
        }
    };
    fill_pill(rt, brush, r, 7.0, card_bg);

    let total_src_ms = snap
        .timeline
        .duration_ms
        .max((snap.duration_sec * 1000.0).round() as i64)
        .max(200);
    let src_start_ms = clip.map(|c| c.src_start_ms).unwrap_or(0);
    let src_end_ms = clip
        .map(|c| c.src_end_ms)
        .unwrap_or(total_src_ms)
        .max(src_start_ms + 50);
    let clip_speed = clip.map(|c| c.speed).unwrap_or(1.0);
    let kept_sec = clip
        .map(|c| c.kept_duration_ms() as f64 / 1000.0)
        .unwrap_or(snap.duration_sec.max(0.2));

    // 上下双舱精确切分：上 45% Cover 胶片画廊，下 55% 雕刻声学山峦波形
    let film_h = (ch * 0.45).clamp(18.0, ch - 20.0);
    let wave_top = r.top + film_h + 1.0;
    let wave_h = (r.bottom - wave_top).max(14.0);
    let film_rc = rect_xywh(r.left + 1.0, r.top + 1.0, (cw - 2.0).max(2.0), film_h - 1.0);
    let wave_rc = rect_xywh(r.left + 1.0, wave_top, (cw - 2.0).max(2.0), (wave_h - 1.0).max(4.0));

    // 1) 上舱：按源时间 Cover 裁剪平铺胶片缩略图画廊
    unsafe { rt.PushAxisAlignedClip(&film_rc, D2D1_ANTIALIAS_MODE_ALIASED) };
    if !thumb_bitmaps.is_empty() {
        let cell_w = ((film_rc.bottom - film_rc.top) * 1.72).clamp(44.0, 74.0);
        let count = ((film_rc.right - film_rc.left) / cell_w).ceil().max(1.0) as usize;
        let src_span_s = ((src_end_ms - src_start_ms) as f64) / 1000.0;
        for i in 0..count {
            let cx = film_rc.left + (i as f32) * cell_w;
            let dst = rect_xywh(cx, film_rc.top, cell_w - 0.8, film_rc.bottom - film_rc.top);
            let t_sec = (src_start_ms as f64) / 1000.0
                + ((i as f64 + 0.5) / (count as f64)) * src_span_s;
            let bmp = find_nearest_thumb(thumb_bitmaps, t_sec);
            // Cover 居中裁剪防拉伸变形
            let sz = unsafe { bmp.GetSize() };
            let src_crop = compute_cover_src_rect(sz.width, sz.height, dst.right - dst.left, dst.bottom - dst.top);
            unsafe {
                rt.DrawBitmap(
                    bmp,
                    Some(&dst),
                    0.96,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    src_crop.as_ref().map(|sr| sr as *const D2D_RECT_F),
                );
            }
        }
        // 胶片底部微暗影渐变，增强标签可读性与双舱纵深感
        fill_linear_vgrad_rounded(
            rt,
            rect_xywh(film_rc.left, film_rc.bottom - 10.0, film_rc.right - film_rc.left, 10.0),
            0.0,
            D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
            D2D1_COLOR_F { r: 0.02, g: 0.03, b: 0.06, a: 0.42 },
        );
    } else {
        fill_linear_vgrad_rounded(
            rt,
            film_rc,
            0.0,
            if pal.is_dark {
                D2D1_COLOR_F { r: 0.14, g: 0.17, b: 0.24, a: 1.0 }
            } else {
                D2D1_COLOR_F { r: 0.87, g: 0.90, b: 0.95, a: 1.0 }
            },
            if pal.is_dark {
                D2D1_COLOR_F { r: 0.10, g: 0.13, b: 0.19, a: 1.0 }
            } else {
                D2D1_COLOR_F { r: 0.81, g: 0.85, b: 0.91, a: 1.0 }
            },
        );
    }
    unsafe { rt.PopAxisAlignedClip() };

    // 1px 发丝中缝
    unsafe {
        brush.SetColor(&D2D1_COLOR_F {
            r: if pal.is_dark { 1.0 } else { 0.06 },
            g: if pal.is_dark { 1.0 } else { 0.09 },
            b: if pal.is_dark { 1.0 } else { 0.16 },
            a: if pal.is_dark { 0.095 } else { 0.12 },
        });
        rt.DrawLine(
            pt(r.left + 1.0, wave_top - 0.5),
            pt(r.right - 1.0, wave_top - 0.5),
            brush,
            0.9,
            None,
        );
    }

    // 2) 下舱：线性渐变声学底槽 + 3 层 Sculpted Acoustic Mountain Waveform
    let well_top = if pal.is_dark {
        D2D1_COLOR_F { r: 0.062, g: 0.078, b: 0.114, a: 1.0 }
    } else {
        D2D1_COLOR_F { r: 0.935, g: 0.952, b: 0.975, a: 1.0 }
    };
    let well_bot = if pal.is_dark {
        D2D1_COLOR_F { r: 0.048, g: 0.062, b: 0.094, a: 1.0 }
    } else {
        D2D1_COLOR_F { r: 0.895, g: 0.922, b: 0.958, a: 1.0 }
    };
    fill_linear_vgrad_rounded(rt, wave_rc, 0.0, well_top, well_bot);

    render_sculpted_mountain_waveform_in_well(
        gfx,
        rt,
        brush,
        pal,
        snap,
        wave_rc,
        src_start_ms,
        src_end_ms,
        total_src_ms,
        waveform_profile,
        playhead_x,
    );

    // 3) 吸左黑曜石毛玻璃片段胶囊 (`片段 N · X.Xs`) + 右上倍速微标
    if cw >= 74.0 {
        let clip_lbl = format!(
            "{} {} · {:.1}s",
            i18n.tr("片段", "Clip"),
            cr.index + 1,
            kept_sec
        );
        let tag_w = ((clip_lbl.chars().count() as f32) * 7.2 + 16.0).clamp(58.0, (cw - 16.0).min(132.0));
        let tag_rc = rect_xywh(r.left + 7.0, r.top + 4.5, tag_w, 18.0);
        fill_stroke_pill(
            rt,
            brush,
            tag_rc,
            4.5,
            D2D1_COLOR_F { r: 0.055, g: 0.070, b: 0.105, a: 0.78 },
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.14 },
            0.75,
        );
        draw_studio_text(
            gfx,
            rt,
            &clip_lbl,
            tag_rc,
            11.8,
            D2D1_COLOR_F { r: 0.95, g: 0.97, b: 1.0, a: 0.96 },
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            true,
        );
    }
    if (clip_speed - 1.0).abs() > 0.05 && cw >= 62.0 {
        let spd_txt = format!("{clip_speed:.2}x").replace(".00x", ".0x");
        let spd_rc = rect_xywh(r.right - 46.0, r.top + 4.5, 39.0, 18.0);
        fill_stroke_pill(
            rt,
            brush,
            spd_rc,
            4.5,
            D2D1_COLOR_F { r: 0.96, g: 0.62, b: 0.05, a: 0.88 },
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.25 },
            0.75,
        );
        draw_studio_text(
            gfx,
            rt,
            &spd_txt,
            spd_rc,
            11.8,
            D2D1_COLOR_F { r: 0.08, g: 0.06, b: 0.02, a: 0.98 },
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::Bold,
            true,
        );
    }

    // 4) 外框 CNC 精雕边框 + 左右微修剪柄
    let bd_col = if is_selected {
        if pal.is_dark {
            D2D1_COLOR_F { r: 0.88, g: 0.93, b: 1.0, a: 0.72 }
        } else {
            pal.primary_btn_bg
        }
    } else if is_hovered {
        pal.border
    } else {
        pal.hairline
    };
    unsafe {
        brush.SetColor(&bd_col);
        rt.DrawRoundedRectangle(&rounded_rect(r, 7.0), brush, if is_selected { 1.45 } else { 0.95 }, None);
    }

    if cw >= 28.0 {
        let handle_col = if is_selected || is_hovered {
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.85 }
        } else {
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.36 }
        };
        let hh = (ch * 0.38).clamp(14.0, 24.0);
        let hy = r.top + (ch - hh) * 0.5;
        fill_pill(rt, brush, rect_xywh(r.left + 2.5, hy, 2.5, hh), 1.25, handle_col);
        fill_pill(rt, brush, rect_xywh(r.right - 5.0, hy, 2.5, hh), 1.25, handle_col);
    }
}

/// 3 层 `ID2D1PathGeometry` 雕刻声学山峦波形（背山 + 渐变山峦主体 + 亮脊线）+ 播放头双色分段 + 智能静音气口。
#[allow(clippy::too_many_arguments)]
fn render_sculpted_mountain_waveform_in_well(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    wave_rc: D2D_RECT_F,
    src_start_ms: i64,
    src_end_ms: i64,
    total_src_ms: i64,
    profile: &StudioWaveformEnvelopeConfig,
    playhead_x: f32,
) {
    let w = (wave_rc.right - wave_rc.left).max(1.0);
    let h = (wave_rc.bottom - wave_rc.top).max(4.0);
    let base_y = wave_rc.bottom - 2.0;
    let max_amp_h = (h - 5.0).max(4.0);

    unsafe { rt.PushAxisAlignedClip(&wave_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };

    let has_usable = profile.has_audio && !snap.waveform_peaks.is_empty() && snap.has_audio;
    if !has_usable {
        // 无音轨或纯静音：优雅极细虚线基线 + 克制提示，绝不伪造波形锯齿
        unsafe {
            brush.SetColor(&with_alpha(pal.text_muted, 0.25));
            rt.DrawLine(pt(wave_rc.left + 8.0, base_y - 3.0), pt(wave_rc.right - 8.0, base_y - 3.0), brush, 1.0, None);
        }
        if w >= 120.0 {
            draw_studio_text(
                gfx,
                rt,
                &OverlayI18n::global().tr("无声音轨道", "No Audio Track"),
                wave_rc,
                11.8,
                with_alpha(pal.text_muted, 0.65),
                TextAlign::Center,
                TextParaAlign::Center,
                TextWeight::Medium,
                false,
            );
        }
        unsafe { rt.PopAxisAlignedClip() };
        return;
    }

    // 1. 每 2px 步进精准映射源时间区间采样 (body, peak)
    let step_px = 2.0f32;
    let cols = ((w / step_px).ceil() as usize).clamp(4, 1600);
    let span_ms = (src_end_ms - src_start_ms).max(1) as f64;
    let vol_scale = if snap.preview_muted {
        0.24
    } else {
        safe_clamp_f32(snap.preview_volume * snap.audio_gain, 0.15, 1.25)
    };

    let mut xs = Vec::with_capacity(cols + 1);
    let mut raw_body = Vec::with_capacity(cols + 1);
    let mut raw_peak = Vec::with_capacity(cols + 1);
    for c in 0..=cols {
        let u0 = (c as f64) / (cols as f64);
        let u1 = ((c + 1).min(cols) as f64) / (cols as f64);
        let s_ms = src_start_ms + (u0 * span_ms).round() as i64;
        let e_ms = (src_start_ms + (u1 * span_ms).round() as i64).max(s_ms + 1);
        let (b, p) = StudioTimelineAnalyzer::sample_sculpted_waveform_column(
            &snap.waveform_peaks,
            total_src_ms,
            s_ms,
            e_ms,
            profile,
        );
        xs.push(wave_rc.left + (u0 as f32) * w);
        raw_body.push((b * vol_scale).clamp(0.0, 1.0));
        raw_peak.push((p * vol_scale).clamp(0.0, 1.0));
    }

    // 2. 3-Tap 高斯包络平滑 [0.20, 0.60, 0.20]（雕塑级顺滑山脊，消除毛刺锯齿）
    let n = xs.len();
    let mut sm_body = vec![0.0f32; n];
    let mut sm_peak = vec![0.0f32; n];
    for i in 0..n {
        let prev = i.saturating_sub(1);
        let next = (i + 1).min(n - 1);
        sm_body[i] = raw_body[prev] * 0.20 + raw_body[i] * 0.60 + raw_body[next] * 0.20;
        sm_peak[i] = (raw_peak[prev] * 0.20 + raw_peak[i] * 0.60 + raw_peak[next] * 0.20).max(sm_body[i]);
    }

    // 3. 构建 3 层 Direct2D PathGeometry（背山、山峦主体、顶部亮脊轮廓线）
    let build_area_geo = |vals: &[f32]| -> Option<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry> {
        unsafe {
            let pg = gfx.d2d_factory.CreatePathGeometry().ok()?;
            let sink = pg.Open().ok()?;
            sink.BeginFigure(pt(xs[0], base_y), D2D1_FIGURE_BEGIN_FILLED);
            for i in 0..n {
                let y = base_y - vals[i] * max_amp_h;
                sink.AddLine(pt(xs[i], y));
            }
            sink.AddLine(pt(xs[n - 1], base_y));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().ok()?;
            Some(pg)
        }
    };
    let build_ridge_geo = |vals: &[f32]| -> Option<windows::Win32::Graphics::Direct2D::ID2D1PathGeometry> {
        unsafe {
            let pg = gfx.d2d_factory.CreatePathGeometry().ok()?;
            let sink = pg.Open().ok()?;
            sink.BeginFigure(pt(xs[0], base_y - vals[0] * max_amp_h), D2D1_FIGURE_BEGIN_HOLLOW);
            for i in 1..n {
                let y = base_y - vals[i] * max_amp_h;
                sink.AddLine(pt(xs[i], y));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close().ok()?;
            Some(pg)
        }
    };

    let crest_geo = build_area_geo(&sm_peak);
    let body_geo = build_area_geo(&sm_body);
    let ridge_geo = build_ridge_geo(&sm_body);

    // 4. 定义已播(播放头左) / 未播(播放头右) 双色山峦配色（静音态自动降为冷灰）
    let muted = snap.preview_muted;
    let (played_top, played_bot, played_crest, played_ridge) = if muted {
        (
            D2D1_COLOR_F { r: 0.45, g: 0.50, b: 0.58, a: 0.42 },
            D2D1_COLOR_F { r: 0.45, g: 0.50, b: 0.58, a: 0.12 },
            D2D1_COLOR_F { r: 0.45, g: 0.50, b: 0.58, a: 0.20 },
            D2D1_COLOR_F { r: 0.55, g: 0.60, b: 0.68, a: 0.55 },
        )
    } else if pal.is_dark {
        (
            D2D1_COLOR_F { r: 0.18, g: 0.80, b: 0.68, a: 0.72 },
            D2D1_COLOR_F { r: 0.10, g: 0.56, b: 0.54, a: 0.16 },
            D2D1_COLOR_F { r: 0.24, g: 0.85, b: 0.74, a: 0.26 },
            D2D1_COLOR_F { r: 0.44, g: 0.95, b: 0.84, a: 0.92 },
        )
    } else {
        (
            D2D1_COLOR_F { r: 0.06, g: 0.64, b: 0.52, a: 0.64 },
            D2D1_COLOR_F { r: 0.06, g: 0.54, b: 0.46, a: 0.14 },
            D2D1_COLOR_F { r: 0.08, g: 0.68, b: 0.56, a: 0.22 },
            D2D1_COLOR_F { r: 0.04, g: 0.52, b: 0.42, a: 0.90 },
        )
    };
    let (unplayed_top, unplayed_bot, unplayed_crest, unplayed_ridge) = if muted {
        (
            D2D1_COLOR_F { r: 0.42, g: 0.46, b: 0.54, a: 0.30 },
            D2D1_COLOR_F { r: 0.42, g: 0.46, b: 0.54, a: 0.08 },
            D2D1_COLOR_F { r: 0.42, g: 0.46, b: 0.54, a: 0.14 },
            D2D1_COLOR_F { r: 0.50, g: 0.55, b: 0.62, a: 0.40 },
        )
    } else if pal.is_dark {
        (
            D2D1_COLOR_F { r: 0.36, g: 0.58, b: 0.84, a: 0.62 },
            D2D1_COLOR_F { r: 0.22, g: 0.38, b: 0.62, a: 0.14 },
            D2D1_COLOR_F { r: 0.42, g: 0.65, b: 0.92, a: 0.22 },
            D2D1_COLOR_F { r: 0.58, g: 0.78, b: 0.98, a: 0.84 },
        )
    } else {
        (
            D2D1_COLOR_F { r: 0.26, g: 0.42, b: 0.64, a: 0.54 },
            D2D1_COLOR_F { r: 0.24, g: 0.38, b: 0.58, a: 0.12 },
            D2D1_COLOR_F { r: 0.30, g: 0.48, b: 0.72, a: 0.20 },
            D2D1_COLOR_F { r: 0.18, g: 0.32, b: 0.52, a: 0.82 },
        )
    };

    let paint_half = |clip_box: D2D_RECT_F,
                      top_c: D2D1_COLOR_F,
                      bot_c: D2D1_COLOR_F,
                      crest_c: D2D1_COLOR_F,
                      ridge_c: D2D1_COLOR_F| {
        if clip_box.right <= clip_box.left + 0.5 {
            return;
        }
        unsafe {
            rt.PushAxisAlignedClip(&clip_box, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            if let Some(ref cg) = crest_geo {
                brush.SetColor(&crest_c);
                rt.FillGeometry(cg, brush, None);
            }
            if let Some(ref bg) = body_geo {
                let stops = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: top_c },
                    D2D1_GRADIENT_STOP { position: 1.0, color: bot_c },
                ];
                if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    && let Ok(gb) = rt.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: Vector2 { x: wave_rc.left, y: wave_rc.top },
                            endPoint: Vector2 { x: wave_rc.left, y: base_y },
                        },
                        None,
                        &sc,
                    )
                {
                    rt.FillGeometry(bg, &gb, None);
                } else {
                    brush.SetColor(&top_c);
                    rt.FillGeometry(bg, brush, None);
                }
            }
            if let Some(ref rg) = ridge_geo {
                brush.SetColor(&ridge_c);
                rt.DrawGeometry(rg, brush, 1.25, None);
            }
            rt.PopAxisAlignedClip();
        }
    };

    let split_x = safe_clamp_f32(playhead_x, wave_rc.left, wave_rc.right);
    paint_half(
        D2D_RECT_F { left: wave_rc.left, top: wave_rc.top, right: split_x, bottom: wave_rc.bottom },
        played_top,
        played_bot,
        played_crest,
        played_ridge,
    );
    paint_half(
        D2D_RECT_F { left: split_x, top: wave_rc.top, right: wave_rc.right, bottom: wave_rc.bottom },
        unplayed_top,
        unplayed_bot,
        unplayed_crest,
        unplayed_ridge,
    );

    // 5. 智能静音气口识别：连续静音 >= 0.45s 且像素宽度 >= 68px 时绘制精致虚线基线 + 「静音 X.Xs」微晶胶囊
    let dash_style = unsafe {
        gfx.d2d_factory
            .CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 2.0,
                    dashStyle: D2D1_DASH_STYLE_DASH,
                    dashOffset: 0.0,
                },
                None,
            )
            .ok()
    };
    let mut run_start: Option<usize> = None;
    for i in 0..=n {
        let is_quiet = i < n && sm_peak[i] < 0.035;
        if is_quiet {
            if run_start.is_none() {
                run_start = Some(i);
            }
        } else if let Some(st) = run_start.take() {
            let en = i.saturating_sub(1);
            if en > st {
                let x0 = xs[st];
                let x1 = xs[en];
                let gw = x1 - x0;
                let gap_sec = ((en - st) as f64 / (cols as f64)) * (span_ms / 1000.0);
                if gap_sec >= 0.45 && gw >= 68.0 {
                    let mid_y = wave_rc.top + h * 0.56;
                    unsafe {
                        brush.SetColor(&with_alpha(pal.text_muted, 0.34));
                        rt.DrawLine(pt(x0 + 6.0, mid_y), pt(x1 - 6.0, mid_y), brush, 1.0, dash_style.as_ref());
                    }
                    let lbl = format!("{} {gap_sec:.1}s", OverlayI18n::global().tr("静音", "Quiet"));
                    let pill_w = ((lbl.chars().count() as f32) * 6.8 + 14.0).clamp(52.0, gw - 12.0);
                    let pill_rc = rect_xywh(
                        x0 + (gw - pill_w) * 0.5,
                        wave_rc.top + (h - 16.0) * 0.5,
                        pill_w,
                        16.0,
                    );
                    fill_stroke_pill(
                        rt,
                        brush,
                        pill_rc,
                        8.0,
                        if pal.is_dark {
                            D2D1_COLOR_F { r: 0.095, g: 0.120, b: 0.175, a: 0.94 }
                        } else {
                            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.94 }
                        },
                        pal.border,
                        0.75,
                    );
                    draw_studio_text(
                        gfx,
                        rt,
                        &lbl,
                        pill_rc,
                        11.8,
                        with_alpha(pal.text_secondary, 0.90),
                        TextAlign::Center,
                        TextParaAlign::Center,
                        TextWeight::Medium,
                        true,
                    );
                }
            }
        }
    }

    unsafe { rt.PopAxisAlignedClip() };
}

/// 徕卡珊瑚绯红钻石冠五边形播放头指针（1:1 复刻 `v1.7.25`）。
pub(crate) fn render_playhead_diamond_pin(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    lo: &TimelineHitLayout,
) {
    let px = lo.playhead_x;
    if px < lo.lanes_rect.left - 4.0 || px > lo.lanes_rect.right + 4.0 {
        return;
    }
    let coral = D2D1_COLOR_F {
        r: 0.902,
        g: 0.220,
        b: 0.314,
        a: 0.98,
    };
    let top_y = lo.ruler_rect.top + 1.0;
    let tip_y = lo.ruler_rect.bottom + 1.5;
    let bottom_y = lo.track_a1_rect.bottom + 3.0;

    unsafe {
        // 极细柔和垂直晕光
        brush.SetColor(&with_alpha(coral, if pal.is_dark { 0.22 } else { 0.15 }));
        rt.DrawLine(pt(px, tip_y), pt(px, bottom_y), brush, 5.0, None);
        // 1.75px 锐利徕卡珊瑚红指针
        brush.SetColor(&coral);
        rt.DrawLine(pt(px, tip_y - 1.0), pt(px, bottom_y), brush, 1.75, None);

        // 五边形钻石冠（宽 12px，上平底尖）
        if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = pg.Open()
        {
            sink.BeginFigure(pt(px - 6.0, top_y + 2.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&[
                pt(px - 4.2, top_y),
                pt(px + 4.2, top_y),
                pt(px + 6.0, top_y + 2.0),
                pt(px + 6.0, top_y + 8.0),
                pt(px, tip_y + 1.0),
                pt(px - 6.0, top_y + 8.0),
            ]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                brush.SetColor(&coral);
                rt.FillGeometry(&pg, brush, None);
                brush.SetColor(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.45 });
                rt.DrawGeometry(&pg, brush, 0.85, None);
            }
        }
    }
}

/// 7 幕 60FPS 动态微缩教学引导卡片（工具条悬停 160ms+ 触发，展示实时微缩动作动画 + 快捷键键帽）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_luxury_coach_card_scene(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    total_w: f32,
    total_h: f32,
    lo: &TimelineHitLayout,
    hovered: &HoverPart,
    anim_sec: f32,
) -> bool {
    let i18n = OverlayI18n::global();
    let (scene_id, anchor, title, hotkey, desc) = match *hovered {
        HoverPart::TimelineSplit => (
            0u8,
            lo.btn_split,
            i18n.tr("精准切分片段", "Split Clip at Playhead"),
            "S",
            i18n.tr("沿播放头位置一刀切开视频与声轨，独立修剪或删除。", "Slice video & audio cleanly at the playhead."),
        ),
        HoverPart::TimelineDelete => (
            1u8,
            lo.btn_delete,
            i18n.tr("磁性波纹删除", "Ripple Delete Selection"),
            "Del",
            i18n.tr("移除冗余停顿后，后续片段自动向左磁吸无缝衔接。", "Removes dead air and snaps following clips seamlessly."),
        ),
        HoverPart::TimelineClipSpeed => (
            2u8,
            lo.btn_clip_speed,
            i18n.tr("片段变速调节", "Clip Playback Speed"),
            "0.5x–2x",
            i18n.tr("对枯燥等待片段一键快进，或放慢关键演示操作细节。", "Speed up waits or slow down intricate steps."),
        ),
        HoverPart::TimelineUndo => (
            3u8,
            lo.btn_undo,
            i18n.tr("撤销编辑步骤", "Undo Timeline Action"),
            "Ctrl+Z",
            i18n.tr("支持 40 步无损时间轴快照回退，放心大胆剪辑。", "Step back across 40 non-destructive timeline states."),
        ),
        HoverPart::TimelineRedo => (
            4u8,
            lo.btn_redo,
            i18n.tr("重做已撤销步骤", "Redo Timeline Action"),
            "Ctrl+Y",
            i18n.tr("即时恢复刚刚撤回的切分、运镜或标注改动。", "Restore the most recently undone timeline edit."),
        ),
        HoverPart::TimelineAddMark => (
            5u8,
            lo.btn_add_mark,
            i18n.tr("叠加画面重点标注", "Add Stage Annotation"),
            "M",
            i18n.tr("18 款箭头、聚光、步骤章与打码贴纸，跟随镜头同步缩放。", "18 shapes, callouts & blur masks tracked with zoom."),
        ),
        HoverPart::TimelineAddZoom => (
            6u8,
            lo.btn_add_zoom,
            i18n.tr("插入丝滑特写镜头", "Insert Smooth Zoom"),
            "Z",
            i18n.tr("物理临界阻尼弹簧推拉镜头，可点击画布自由拖拽焦点。", "Spring-eased camera focus; click stage to aim."),
        ),
        _ => return false,
    };

    let card_w = 248.0;
    let card_h = 128.0;
    let cx = ((anchor.left + anchor.right) * 0.5 - card_w * 0.5)
        .clamp(12.0, (total_w - card_w - 12.0).max(12.0));
    let cy = (anchor.top - card_h - 10.0).clamp(52.0, (total_h - card_h - 12.0).max(52.0));
    let card = rect_xywh(cx, cy, card_w, card_h);

    // 浮空微影 + 高定微晶玻璃外壳
    fill_pill(
        rt,
        brush,
        rect_xywh(cx - 2.0, cy + 4.0, card_w + 4.0, card_h + 4.0),
        12.0,
        D2D1_COLOR_F { r: 0.01, g: 0.02, b: 0.05, a: if pal.is_dark { 0.48 } else { 0.18 } },
    );
    let bg = if pal.is_dark {
        D2D1_COLOR_F { r: 0.095, g: 0.115, b: 0.165, a: 0.97 }
    } else {
        D2D1_COLOR_F { r: 0.995, g: 0.997, b: 1.0, a: 0.98 }
    };
    fill_stroke_pill(rt, brush, card, 10.0, bg, pal.border, 1.0);

    // 顶部 60FPS 动态微缩剧场画布 (228 x 58)
    let stage = rect_xywh(cx + 10.0, cy + 10.0, card_w - 20.0, 56.0);
    fill_stroke_pill(
        rt,
        brush,
        stage,
        7.0,
        if pal.is_dark {
            D2D1_COLOR_F { r: 0.055, g: 0.070, b: 0.105, a: 1.0 }
        } else {
            D2D1_COLOR_F { r: 0.925, g: 0.942, b: 0.968, a: 1.0 }
        },
        pal.hairline,
        0.85,
    );
    let phase = (anim_sec % 2.4) / 2.4;
    let ease = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    let accent = D2D1_COLOR_F { r: 0.22, g: 0.72, b: 0.64, a: 0.95 };
    let coral = D2D1_COLOR_F { r: 0.902, g: 0.220, b: 0.314, a: 0.96 };
    let sx = stage.left;
    let sy = stage.top;
    let sw = stage.right - stage.left;
    let sh = stage.bottom - stage.top;

    match scene_id {
        0 => {
            // 幕 1：拆分 — 剪刀沿中心切开并裂出缝隙
            let gap = ease * 9.0;
            let half = sw * 0.36;
            let mid = sx + sw * 0.5;
            fill_pill(rt, brush, rect_xywh(mid - gap - half, sy + 16.0, half, 24.0), 5.0, with_alpha(accent, 0.75));
            fill_pill(rt, brush, rect_xywh(mid + gap, sy + 16.0, half, 24.0), 5.0, with_alpha(accent, 0.55));
            unsafe {
                brush.SetColor(&coral);
                rt.DrawLine(pt(mid, sy + 6.0), pt(mid, sy + sh - 6.0), brush, 1.8, None);
            }
        }
        1 => {
            // 幕 2：波纹删除 — 中间红段收缩消失，右段向左磁吸贴合
            let shrink = 1.0 - ease;
            let mid_w = 46.0 * shrink;
            fill_pill(rt, brush, rect_xywh(sx + 18.0, sy + 16.0, 58.0, 24.0), 5.0, with_alpha(accent, 0.75));
            if mid_w > 2.0 {
                fill_pill(rt, brush, rect_xywh(sx + 80.0, sy + 16.0, mid_w, 24.0), 4.0, with_alpha(coral, 0.65 * shrink));
            }
            fill_pill(rt, brush, rect_xywh(sx + 84.0 + mid_w, sy + 16.0, 62.0, 24.0), 5.0, with_alpha(accent, 0.62));
        }
        2 => {
            // 幕 3：片段变速 — 片段弹性压缩 + 速度脉冲游标
            let w_dyn = 152.0 - ease * 62.0;
            fill_pill(rt, brush, rect_xywh(sx + 20.0, sy + 16.0, w_dyn, 24.0), 5.0, with_alpha(accent, 0.72));
            let badge = rect_xywh(sx + 24.0 + w_dyn - 38.0, sy + 19.0, 34.0, 18.0);
            fill_pill(rt, brush, badge, 4.0, D2D1_COLOR_F { r: 0.96, g: 0.62, b: 0.05, a: 0.92 });
            draw_studio_text(gfx, rt, if ease > 0.5 { "2.0x" } else { "1.0x" }, badge, 11.8, D2D1_COLOR_F { r: 0.08, g: 0.06, b: 0.02, a: 1.0 }, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, true);
        }
        3 | 4 => {
            // 幕 4 & 5：撤销 / 重做 — 时间轴节点回退/前推圆环脉冲
            let dir_t = if scene_id == 3 { 1.0 - ease } else { ease };
            for i in 0..4 {
                let nx = sx + 38.0 + (i as f32) * 48.0;
                let active_dot = (dir_t * 3.0 - (i as f32)).abs() < 0.6;
                fill_pill(
                    rt,
                    brush,
                    rect_xywh(nx - 6.0, sy + 22.0, 12.0, 12.0),
                    6.0,
                    if active_dot { accent } else { pal.border },
                );
                if i < 3 {
                    unsafe {
                        brush.SetColor(&pal.hairline);
                        rt.DrawLine(pt(nx + 8.0, sy + 28.0), pt(nx + 40.0, sy + 28.0), brush, 1.5, None);
                    }
                }
            }
        }
        5 => {
            // 幕 6：标注 — 卡片框 + 箭头 + 序号圆章呼出
            let sc = 0.85 + 0.15 * ease;
            let bx = sx + 28.0;
            let bw = 82.0 * sc;
            fill_stroke_pill(rt, brush, rect_xywh(bx, sy + 14.0, bw, 28.0), 6.0, with_alpha(coral, 0.16), coral, 1.6);
            fill_pill(rt, brush, rect_xywh(sx + 144.0, sy + 17.0, 22.0, 22.0), 11.0, coral);
            draw_studio_text(gfx, rt, "1", rect_xywh(sx + 144.0, sy + 17.0, 22.0, 22.0), 11.8, D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, TextAlign::Center, TextParaAlign::Center, TextWeight::Bold, true);
        }
        _ => {
            // 幕 7：特写镜头 — 舞台框聚焦中心点放大弹簧波纹
            let z_w = 112.0 - ease * 42.0;
            let z_h = 44.0 - ease * 16.0;
            let zx = sx + (sw - z_w) * 0.5;
            let zy = sy + (sh - z_h) * 0.5;
            fill_stroke_pill(rt, brush, rect_xywh(zx, zy, z_w, z_h), 5.0, with_alpha(accent, 0.18), accent, 1.6);
            unsafe {
                brush.SetColor(&coral);
                rt.FillEllipse(&D2D1_ELLIPSE { point: pt(sx + sw * 0.5, sy + sh * 0.5), radiusX: 3.0, radiusY: 3.0 }, brush);
            }
        }
    }

    // 标题 + 快捷键键帽
    draw_studio_text(
        gfx,
        rt,
        &title,
        rect_xywh(cx + 12.0, cy + 72.0, card_w - 78.0, 18.0),
        12.4,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );
    let hk_w = ((hotkey.len() as f32) * 7.2 + 12.0).clamp(26.0, 62.0);
    let hk_rc = rect_xywh(card.right - hk_w - 10.0, cy + 72.0, hk_w, 18.0);
    fill_stroke_pill(rt, brush, hk_rc, 4.5, pal.trough_bg, pal.hairline, 0.85);
    draw_studio_text(
        gfx,
        rt,
        hotkey,
        hk_rc,
        11.8,
        pal.text_secondary,
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        true,
    );

    // 精炼单行说明
    draw_studio_text(
        gfx,
        rt,
        &desc,
        rect_xywh(cx + 12.0, cy + 94.0, card_w - 24.0, 26.0),
        11.8,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Near,
        TextWeight::Medium,
        false,
    );
    true
}

fn find_nearest_thumb(thumbs: &[(f64, ID2D1Bitmap)], t_sec: f64) -> &ID2D1Bitmap {
    let mut best_idx = 0usize;
    let mut best_dist = f64::INFINITY;
    for (i, (ts, _)) in thumbs.iter().enumerate() {
        let d = (*ts - t_sec).abs();
        if d < best_dist {
            best_dist = d;
            best_idx = i;
        }
    }
    &thumbs[best_idx].1
}

fn compute_cover_src_rect(src_w: f32, src_h: f32, dst_w: f32, dst_h: f32) -> Option<D2D_RECT_F> {
    if src_w < 2.0 || src_h < 2.0 || dst_w < 2.0 || dst_h < 2.0 {
        return None;
    }
    let src_ratio = src_w / src_h;
    let dst_ratio = dst_w / dst_h;
    if (src_ratio - dst_ratio).abs() < 0.02 {
        return None;
    }
    if src_ratio > dst_ratio {
        let crop_w = src_h * dst_ratio;
        let x0 = (src_w - crop_w) * 0.5;
        Some(rect_xywh(x0, 0.0, crop_w, src_h))
    } else {
        let crop_h = src_w / dst_ratio;
        let y0 = (src_h - crop_h) * 0.5;
        Some(rect_xywh(0.0, y0, src_w, crop_h))
    }
}
