//! 按键回显纯 D2D 手绘矢量图标与四窗格 Windows 徽标 (`overlays/keycast_glyphs.rs`)。
//!
//! 1:1 复刻原正式版 `main:KeycastOverlay.cpp` 全部 12 种纯 D2D 矢量键帽图标 + 倾斜四窗格 Windows 徽标，
//! 0 位图、0 Emoji，任意 DPI 与高对比度下像素级锐利。

use t3k_graphics::{ColorF, PointF, RectF, Vector2Ext};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1Brush, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1StrokeStyle,
};
use windows::core::Interface;

use crate::overlays::shared_ui::{create_solid_brush, fill_rounded_rect};
use crate::render::d2d::SharedGraphics;

/// 12 种纯 D2D 手绘键帽矢量图标枚举（1:1 对齐 `main:KeycastOverlay.cpp`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycastGlyphKind {
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Backspace,
    MediaPrev,
    MediaNext,
    MediaPlayPause,
    MediaStop,
    VolumeMute,
    VolumeDown,
    VolumeUp,
}

/// 解析键帽令牌对应的纯 D2D 矢量图标（12 种全覆盖）。
#[inline]
pub fn resolve_keycast_glyph_kind(tok: &str) -> Option<KeycastGlyphKind> {
    match tok {
        "Up" | "ArrowUp" => Some(KeycastGlyphKind::ArrowUp),
        "Down" | "ArrowDown" => Some(KeycastGlyphKind::ArrowDown),
        "Left" | "ArrowLeft" => Some(KeycastGlyphKind::ArrowLeft),
        "Right" | "ArrowRight" => Some(KeycastGlyphKind::ArrowRight),
        "Backspace" | "BackSpace" | "Bksp" => Some(KeycastGlyphKind::Backspace),
        "MediaPrev" | "MediaPrevTrack" => Some(KeycastGlyphKind::MediaPrev),
        "MediaNext" | "MediaNextTrack" => Some(KeycastGlyphKind::MediaNext),
        "MediaPlayPause" | "PlayPause" => Some(KeycastGlyphKind::MediaPlayPause),
        "MediaStop" => Some(KeycastGlyphKind::MediaStop),
        "VolumeMute" => Some(KeycastGlyphKind::VolumeMute),
        "VolumeDown" => Some(KeycastGlyphKind::VolumeDown),
        "VolumeUp" => Some(KeycastGlyphKind::VolumeUp),
        _ => None,
    }
}

/// 绘制原 C++ 1:1 四窗格倾斜 Windows 徽标 (`ID2D1PathGeometry`)。
pub fn draw_windows_logo_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    center_x: f32,
    center_y: f32,
    logo_size: f32,
    color: ColorF,
) {
    if logo_size <= 2.0 || color.a <= 0.01 {
        return;
    }
    let half = logo_size * 0.5;
    let map_x = |u: f32| center_x - half + (u / 640.0) * logo_size;
    let map_y = |v: f32| center_y - half + (v / 640.0) * logo_size;

    let Ok(path): Result<ID2D1PathGeometry, _> = (unsafe { gfx.d2d_factory.CreatePathGeometry() })
    else {
        return;
    };
    let Ok(sink) = (unsafe { path.Open() }) else {
        return;
    };
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };

    unsafe {
        sink.BeginFigure(PointF::new(map_x(0.0), map_y(290.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(0.0), map_y(95.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(265.0), map_y(58.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(265.0), map_y(290.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        sink.BeginFigure(PointF::new(map_x(305.0), map_y(52.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(640.0), map_y(0.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(640.0), map_y(290.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(305.0), map_y(290.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        sink.BeginFigure(PointF::new(map_x(640.0), map_y(350.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(640.0), map_y(640.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(305.0), map_y(588.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(305.0), map_y(350.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        sink.BeginFigure(PointF::new(map_x(265.0), map_y(350.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(265.0), map_y(582.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(0.0), map_y(545.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(0.0), map_y(350.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        if sink.Close().is_ok() {
            let b: ID2D1Brush = brush.cast().unwrap();
            rt.FillGeometry(&path, &b, None);
        }
    }
}

/// 1:1 复刻 `main:KeycastOverlay.cpp` 全部 12 种纯 D2D 手绘键帽矢量图标（24x24 坐标系）。
pub fn draw_keycast_vector_glyph_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    kind: KeycastGlyphKind,
    rect: RectF,
    stroke_w: f32,
    color: ColorF,
) {
    if !rect.is_valid() || color.a <= 0.01 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    let b: ID2D1Brush = brush.cast().unwrap();
    let w = rect.width();
    let h = rect.height();
    let pt = |gx: f32, gy: f32| PointF::new(rect.left + (gx / 24.0) * w, rect.top + (gy / 24.0) * h);

    let ss_props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        dashOffset: 0.0,
    };
    let round_ss: Option<ID2D1StrokeStyle> =
        unsafe { gfx.d2d_factory.CreateStrokeStyle(&ss_props, None) }.ok();
    let ss_ref = round_ss.as_ref();

    let draw_seg = |a: PointF, c: PointF, sw: f32| unsafe {
        rt.DrawLine(a.to_vector2(), c.to_vector2(), &b, sw, ss_ref);
    };

    let fill_poly = |pts: &[(f32, f32)]| {
        if pts.len() < 3 {
            return;
        }
        let Ok(geo) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(pt(pts[0].0, pts[0].1).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
            for &(x, y) in &pts[1..] {
                sink.AddLine(pt(x, y).to_vector2());
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                rt.FillGeometry(&geo, &b, None);
            }
        }
    };

    let stroke_poly = |pts: &[(f32, f32)], closed: bool| {
        if pts.len() < 2 {
            return;
        }
        let Ok(geo) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(pt(pts[0].0, pts[0].1).to_vector2(), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(x, y) in &pts[1..] {
                sink.AddLine(pt(x, y).to_vector2());
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            if sink.Close().is_ok() {
                rt.DrawGeometry(&geo, &b, stroke_w, ss_ref);
            }
        }
    };

    match kind {
        KeycastGlyphKind::ArrowUp => {
            draw_seg(pt(12.0, 19.0), pt(12.0, 5.0), stroke_w);
            stroke_poly(&[(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)], false);
        }
        KeycastGlyphKind::ArrowDown => {
            draw_seg(pt(12.0, 5.0), pt(12.0, 19.0), stroke_w);
            stroke_poly(&[(6.0, 13.0), (12.0, 19.0), (18.0, 13.0)], false);
        }
        KeycastGlyphKind::ArrowLeft => {
            draw_seg(pt(19.0, 12.0), pt(5.0, 12.0), stroke_w);
            stroke_poly(&[(11.0, 6.0), (5.0, 12.0), (11.0, 18.0)], false);
        }
        KeycastGlyphKind::ArrowRight => {
            draw_seg(pt(5.0, 12.0), pt(19.0, 12.0), stroke_w);
            stroke_poly(&[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)], false);
        }
        KeycastGlyphKind::Backspace => {
            stroke_poly(
                &[
                    (9.5, 5.5),
                    (20.5, 5.5),
                    (20.5, 18.5),
                    (9.5, 18.5),
                    (3.5, 12.0),
                ],
                true,
            );
            draw_seg(pt(12.2, 9.5), pt(17.2, 14.5), stroke_w);
            draw_seg(pt(17.2, 9.5), pt(12.2, 14.5), stroke_w);
        }
        KeycastGlyphKind::MediaPrev => {
            draw_seg(pt(5.5, 6.0), pt(5.5, 18.0), stroke_w * 1.15);
            fill_poly(&[(18.5, 6.0), (8.5, 12.0), (18.5, 18.0)]);
        }
        KeycastGlyphKind::MediaNext => {
            fill_poly(&[(5.5, 6.0), (15.5, 12.0), (5.5, 18.0)]);
            draw_seg(pt(18.5, 6.0), pt(18.5, 18.0), stroke_w * 1.15);
        }
        KeycastGlyphKind::MediaPlayPause => {
            fill_poly(&[(4.0, 6.0), (12.5, 12.0), (4.0, 18.0)]);
            draw_seg(pt(16.0, 6.5), pt(16.0, 17.5), stroke_w * 1.15);
            draw_seg(pt(20.0, 6.5), pt(20.0, 17.5), stroke_w * 1.15);
        }
        KeycastGlyphKind::MediaStop => {
            let p0 = pt(6.0, 6.0);
            let p1 = pt(18.0, 18.0);
            fill_rounded_rect(
                rt,
                RectF::new(p0.x, p0.y, p1.x, p1.y),
                (w * 0.08).max(1.5),
                color,
            );
        }
        KeycastGlyphKind::VolumeMute => {
            fill_poly(&[
                (3.5, 9.5),
                (7.5, 9.5),
                (12.0, 5.5),
                (12.0, 18.5),
                (7.5, 14.5),
                (3.5, 14.5),
            ]);
            draw_seg(pt(15.5, 9.0), pt(21.0, 14.5), stroke_w);
            draw_seg(pt(21.0, 9.0), pt(15.5, 14.5), stroke_w);
        }
        KeycastGlyphKind::VolumeDown => {
            fill_poly(&[
                (4.5, 9.5),
                (8.5, 9.5),
                (13.0, 5.5),
                (13.0, 18.5),
                (8.5, 14.5),
                (4.5, 14.5),
            ]);
            stroke_poly(&[(16.5, 9.2), (18.0, 12.0), (16.5, 14.8)], false);
        }
        KeycastGlyphKind::VolumeUp => {
            fill_poly(&[
                (3.5, 9.5),
                (7.5, 9.5),
                (12.0, 5.5),
                (12.0, 18.5),
                (7.5, 14.5),
                (3.5, 14.5),
            ]);
            stroke_poly(&[(15.2, 9.2), (16.7, 12.0), (15.2, 14.8)], false);
            stroke_poly(&[(18.2, 6.8), (20.5, 12.0), (18.2, 17.2)], false);
        }
    }
}
