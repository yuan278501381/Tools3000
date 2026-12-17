// ─────────────────────────────────────────────────────────────────────────────
// gesture_studio/glyphs.rs — 纯矢量鼠标手势物理图标与多段分镜组件
//
// 单一职责：
//   - 提供全手势家族纯矢量视觉语法（经典右键 / 中键与侧键起手 / WG 轨迹末端修饰）；
//   - 0 文字缩写、0 图层遮挡，支持两段式悬停时序微动效。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::{hsla, point, px, rgb, Hsla, PathBuilder, Window};

use crate::theme_bridge::GpuiPalette;

use super::{
    fit_polyline_to_box_insets, paint_circle_fill, paint_directional_arrowhead,
    paint_polyline_round, paint_ring_smooth, sample_polyline_progress_with_tangent, stroke_round,
    with_alpha, GestureEdge, GestureSuffixKind, GestureTriggerBtn,
};

/// 轨迹类手势画布的分镜布局策略（单一事实源：彻底消灭缩写贴片遮挡与不同按键撞脸）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StrokeStageLayout {
    /// 经典右键轨迹：全画布居中纯净绘制，作为整表的安静视觉基准
    SingleStroke,
    /// 非右键起手轨迹（如中键 / 侧键 X1/X2 / 左键）：左区物理鼠标高亮起手键 + 右区完整轨迹
    LeadingTriggerAndStroke,
    /// 右键轨迹 + 末端修饰（WG 风格）：左区完整轨迹 + 中缝细 `+` + 右区物理鼠标末端动作
    StrokeAndSuffix,
    /// 非右键起手 + 轨迹 + 末端修饰：三段微缩纯矢量分镜
    LeadingTriggerStrokeAndSuffix,
}

#[inline]
pub(super) fn classify_stroke_stage_layout(
    trigger: GestureTriggerBtn,
    suffix: Option<GestureSuffixKind>,
) -> StrokeStageLayout {
    let has_special_trigger = trigger != GestureTriggerBtn::Right;
    match (has_special_trigger, suffix.is_some()) {
        (false, false) => StrokeStageLayout::SingleStroke,
        (true, false) => StrokeStageLayout::LeadingTriggerAndStroke,
        (false, true) => StrokeStageLayout::StrokeAndSuffix,
        (true, true) => StrokeStageLayout::LeadingTriggerStrokeAndSuffix,
    }
}

/// 绘制 Apple SF Symbols 级真贝塞尔光滑胶囊鼠标轮廓（支持左/右/中/侧键 X1/X2 与滚轮物理高亮）
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_sleek_mouse_glyph(
    window: &mut Window,
    ox: f32,
    oy: f32,
    scale: f32,
    trigger: GestureTriggerBtn,
    edge: GestureEdge,
    highlight_wheel: bool,
    wheel_offset_y: f32,
    primary: Hsla,
    pal: GpuiPalette,
) {
    let mw = 14.8 * scale;
    let mh = 22.8 * scale;
    let r = mw * 0.5;
    let k = r * 0.5522848;
    let cx = ox + r;
    let top_cy = oy + r;
    let bot_cy = oy + mh - r;
    let split_y = oy + mh * 0.45;

    let body_fill = if pal.dark {
        Hsla::from(rgb(0x1B2230))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };
    let body_stroke = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.36)
    } else {
        hsla(215.0 / 360.0, 0.24, 0.42, 0.48)
    };
    let seam_col = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.18)
    } else {
        hsla(215.0 / 360.0, 0.20, 0.48, 0.26)
    };

    // 1. 胶囊本体底色（上下精确真圆弧贝塞尔）
    let build_capsule = |pb: &mut PathBuilder| {
        pb.move_to(point(px(ox), px(top_cy)));
        pb.cubic_bezier_to(
            point(px(cx), px(oy)),
            point(px(ox), px(top_cy - k)),
            point(px(cx - k), px(oy)),
        );
        pb.cubic_bezier_to(
            point(px(ox + mw), px(top_cy)),
            point(px(cx + k), px(oy)),
            point(px(ox + mw), px(top_cy - k)),
        );
        pb.line_to(point(px(ox + mw), px(bot_cy)));
        pb.cubic_bezier_to(
            point(px(cx), px(oy + mh)),
            point(px(ox + mw), px(bot_cy + k)),
            point(px(cx + k), px(oy + mh)),
        );
        pb.cubic_bezier_to(
            point(px(ox), px(bot_cy)),
            point(px(cx - k), px(oy + mh)),
            point(px(ox), px(bot_cy + k)),
        );
        pb.line_to(point(px(ox), px(top_cy)));
    };

    let mut fill_pb = PathBuilder::fill();
    build_capsule(&mut fill_pb);
    fill_pb.close();
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, body_fill);
    }

    // 2. 精确贴合圆弧的按键象限柔光高亮（绝不溢出圆角轮廓外！）
    let key_tint = with_alpha(primary, if pal.dark { 0.44 } else { 0.30 });
    if trigger == GestureTriggerBtn::Right && edge == GestureEdge::None {
        let mut pb = PathBuilder::fill();
        pb.move_to(point(px(cx), px(oy)));
        pb.cubic_bezier_to(
            point(px(ox + mw), px(top_cy)),
            point(px(cx + k), px(oy)),
            point(px(ox + mw), px(top_cy - k)),
        );
        pb.line_to(point(px(ox + mw), px(split_y)));
        pb.line_to(point(px(cx), px(split_y)));
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, key_tint);
        }
    } else if trigger == GestureTriggerBtn::Left {
        let mut pb = PathBuilder::fill();
        pb.move_to(point(px(cx), px(oy)));
        pb.cubic_bezier_to(
            point(px(ox), px(top_cy)),
            point(px(cx - k), px(oy)),
            point(px(ox), px(top_cy - k)),
        );
        pb.line_to(point(px(ox), px(split_y)));
        pb.line_to(point(px(cx), px(split_y)));
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, key_tint);
        }
    }

    // 3. 精致柔和按键分隔线（横线 + 中缝）
    let mut h_seam = stroke_round((0.95 * scale).clamp(0.85, 1.3));
    h_seam.move_to(point(px(ox + 1.0 * scale), px(split_y)));
    h_seam.line_to(point(px(ox + mw - 1.0 * scale), px(split_y)));
    if let Ok(path) = h_seam.build() {
        window.paint_path(path, seam_col);
    }
    let mut v_seam = stroke_round((0.95 * scale).clamp(0.85, 1.3));
    v_seam.move_to(point(px(cx), px(oy + 1.0 * scale)));
    v_seam.line_to(point(px(cx), px(split_y)));
    if let Ok(path) = v_seam.build() {
        window.paint_path(path, seam_col);
    }

    // 4. 光滑胶囊外轮廓描边
    let mut outline_pb = stroke_round((1.25 * scale).clamp(1.1, 1.8));
    build_capsule(&mut outline_pb);
    if let Ok(path) = outline_pb.build() {
        window.paint_path(path, body_stroke);
    }

    // 5. 左侧双侧键物理凸起（仅在侧键 X1/X2 场景绘制：上侧键 X2 / 下侧键 X1，一眼区分前后）
    if matches!(trigger, GestureTriggerBtn::X1 | GestureTriggerBtn::X2) {
        let side_x = ox - 1.15 * scale;
        let x2_y1 = oy + mh * 0.40;
        let x2_y2 = oy + mh * 0.54;
        let x1_y1 = oy + mh * 0.60;
        let x1_y2 = oy + mh * 0.74;
        let draw_side = |window: &mut Window, y1: f32, y2: f32, active: bool| {
            if active {
                let mut glow = stroke_round((4.2 * scale).clamp(3.2, 6.2));
                glow.move_to(point(px(side_x), px(y1)));
                glow.line_to(point(px(side_x), px(y2)));
                if let Ok(path) = glow.build() {
                    window.paint_path(path, with_alpha(primary, 0.28));
                }
            }
            let mut key_pb = stroke_round(if active {
                (2.2 * scale).clamp(1.8, 3.2)
            } else {
                (1.15 * scale).clamp(1.0, 1.6)
            });
            key_pb.move_to(point(px(side_x), px(y1)));
            key_pb.line_to(point(px(side_x), px(y2)));
            if let Ok(path) = key_pb.build() {
                window.paint_path(path, if active { primary } else { seam_col });
            }
        };
        draw_side(window, x2_y1, x2_y2, trigger == GestureTriggerBtn::X2);
        draw_side(window, x1_y1, x1_y2, trigger == GestureTriggerBtn::X1);
    }

    // 6. 圆帽胶囊滚轮（仅在中键按下或滚轮动作时以主题色饱满亮起，其余按键态保持克制降噪）
    let roller_active = highlight_wheel || trigger == GestureTriggerBtn::Middle;
    let roller_w = if roller_active {
        (2.85 * scale).clamp(2.3, 4.4)
    } else {
        (2.05 * scale).clamp(1.7, 3.0)
    };
    let roller_len = (4.3 * scale).clamp(3.4, 6.8);
    let ry_center = oy + mh * 0.255 + wheel_offset_y;
    if roller_active {
        let mut glow = stroke_round(roller_w * 2.05);
        glow.move_to(point(px(cx), px(ry_center - roller_len * 0.5)));
        glow.line_to(point(px(cx), px(ry_center + roller_len * 0.5)));
        if let Ok(path) = glow.build() {
            window.paint_path(path, with_alpha(primary, if pal.dark { 0.34 } else { 0.24 }));
        }
    }
    let mut roller = stroke_round(roller_w);
    roller.move_to(point(px(cx), px(ry_center - roller_len * 0.5)));
    roller.line_to(point(px(cx), px(ry_center + roller_len * 0.5)));
    if let Ok(path) = roller.build() {
        window.paint_path(path, if roller_active { primary } else { body_stroke });
    }
    if trigger == GestureTriggerBtn::Middle {
        paint_circle_fill(
            window,
            cx,
            ry_center,
            (0.95 * scale).clamp(0.75, 1.5),
            with_alpha(Hsla::from(rgb(0xFFFFFF)), 0.92),
        );
    }
}

/// 复用组件：圆帽双雪弗龙（用于纯滚轮、边缘滚轮与轨迹末端滚轮，视觉 100% 同源）
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_chevron_pair(
    window: &mut Window,
    ax: f32,
    cy: f32,
    up: bool,
    scale: f32,
    animate: bool,
    phase: f32,
    alpha_mul: f32,
    primary: Hsla,
) {
    let dir_sign = if up { -1.0f32 } else { 1.0f32 };
    let arm = 4.5 * scale;
    let sw = (2.0 * scale).clamp(1.55, 3.0);
    let draw_chev = |window: &mut Window, y_mid: f32, alpha: f32, width_mul: f32| {
        let final_a = alpha * alpha_mul;
        if final_a <= 0.01 {
            return;
        }
        let mut pb = stroke_round(sw * width_mul);
        let tip_off = if up { -arm * 0.56 } else { arm * 0.56 };
        pb.move_to(point(px(ax - arm), px(y_mid - tip_off)));
        pb.line_to(point(px(ax), px(y_mid + tip_off)));
        pb.line_to(point(px(ax + arm), px(y_mid - tip_off)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, with_alpha(primary, final_a));
        }
    };

    if !animate {
        let gap = 3.1 * scale;
        draw_chev(window, cy + gap * dir_sign, 0.94, 1.0);
        draw_chev(window, cy - gap * dir_sign, 0.42, 0.88);
    } else {
        let travel = 5.8 * scale;
        for wave in 0..2 {
            let p = (phase + wave as f32 * 0.5) % 1.0;
            let y_mid = cy + (p * 2.0 - 1.0) * travel * dir_sign;
            let env = (p * std::f32::consts::PI).sin().powf(0.85);
            draw_chev(window, y_mid, 0.96 * env, 0.92 + 0.12 * env);
        }
    }
}

/// 复用组件：在物理鼠标对应按键正上方叠加点击锚点与脉冲涟漪环
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_mouse_button_tap_ripple(
    window: &mut Window,
    ox: f32,
    oy: f32,
    scale: f32,
    btn: GestureTriggerBtn,
    animate: bool,
    phase: f32,
    alpha_mul: f32,
    primary: Hsla,
    anchor_core_bg: Hsla,
) {
    let mw = 14.8 * scale;
    let mh = 22.8 * scale;
    let (tx, ty) = match btn {
        GestureTriggerBtn::Left => (ox + mw * 0.25, oy + mh * 0.25),
        GestureTriggerBtn::Right => (ox + mw * 0.75, oy + mh * 0.25),
        GestureTriggerBtn::Middle => (ox + mw * 0.50, oy + mh * 0.255),
        GestureTriggerBtn::X2 => (ox - 1.15 * scale, oy + mh * 0.47),
        GestureTriggerBtn::X1 => (ox - 1.15 * scale, oy + mh * 0.67),
    };
    let ring_w = (1.25 * scale).clamp(1.0, 2.0);
    if !animate {
        paint_ring_smooth(
            window,
            tx,
            ty,
            3.35 * scale,
            ring_w,
            with_alpha(primary, 0.78 * alpha_mul),
        );
        paint_circle_fill(window, tx, ty, 1.8 * scale, anchor_core_bg);
        paint_circle_fill(window, tx, ty, 1.35 * scale, with_alpha(primary, 0.96 * alpha_mul));
    } else if phase > 0.01 {
        let r = (1.8 + ease_out_cubic(phase) * 4.8) * scale;
        let a = (phase * std::f32::consts::PI).sin() * 0.92 * alpha_mul;
        paint_ring_smooth(window, tx, ty, r, ring_w, with_alpha(primary, a));
        paint_circle_fill(window, tx, ty, 1.9 * scale, anchor_core_bg);
        paint_circle_fill(window, tx, ty, 1.45 * scale, with_alpha(primary, 0.98 * alpha_mul));
    } else {
        paint_circle_fill(window, tx, ty, 1.2 * scale, with_alpha(primary, 0.65 * alpha_mul));
    }
}

/// 极克制的低对比圆帽 `+` 连接符（连接左侧轨迹与右侧末端鼠标动作）
pub(super) fn paint_mini_plus_connector(
    window: &mut Window,
    cx: f32,
    cy: f32,
    scale: f32,
    pal: GpuiPalette,
) {
    let arm = (2.35 * scale).clamp(2.0, 4.4);
    let sw = (1.15 * scale).clamp(1.0, 1.8);
    let col = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.34)
    } else {
        hsla(215.0 / 360.0, 0.18, 0.42, 0.40)
    };
    let mut h_pb = stroke_round(sw);
    h_pb.move_to(point(px(cx - arm), px(cy)));
    h_pb.line_to(point(px(cx + arm), px(cy)));
    if let Ok(path) = h_pb.build() {
        window.paint_path(path, col);
    }
    let mut v_pb = stroke_round(sw);
    v_pb.move_to(point(px(cx), px(cy - arm)));
    v_pb.line_to(point(px(cx), px(cy + arm)));
    if let Ok(path) = v_pb.build() {
        window.paint_path(path, col);
    }
}

/// 极克制的居中微点分隔符（连接起手物理鼠标与右侧滑动轨迹，区分“按住起手”与“末端叠加”）
pub(super) fn paint_mini_dot_connector(
    window: &mut Window,
    cx: f32,
    cy: f32,
    scale: f32,
    pal: GpuiPalette,
) {
    let col = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.28)
    } else {
        hsla(215.0 / 360.0, 0.18, 0.44, 0.34)
    };
    paint_circle_fill(window, cx, cy, (1.25 * scale).clamp(1.05, 2.2), col);
}

/// 在指定子矩形内绘制完整圆润方向轨迹（支持全幅居中、左右分镜与两段式时序动效）
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_stroke_in_rect(
    window: &mut Window,
    raw_pts: &[(f32, f32)],
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
    pad_l: f32,
    pad_r: f32,
    pad_t: f32,
    pad_b: f32,
    stroke_w: f32,
    arrow_arm: f32,
    anchor_r: f32,
    is_large: bool,
    animate: bool,
    draw_t: f32,
    start_pulse_t: Option<f32>,
    bloom_t: Option<f32>,
    fade_out: f32,
    primary: Hsla,
    anchor_core_bg: Hsla,
    pal: GpuiPalette,
) {
    let fitted = fit_polyline_to_box_insets(raw_pts, rw, rh, pad_l, pad_r, pad_t, pad_b);
    if fitted.len() < 2 {
        return;
    }
    let start = fitted[0];
    let sx = rx + start.0;
    let sy = ry + start.1;
    let (_, end_pt, end_tan) = sample_polyline_progress_with_tangent(&fitted, 1.0);
    let ex = rx + end_pt.0;
    let ey = ry + end_pt.1;
    let ring_w = if is_large { 1.7 } else { 1.4 };

    if !animate {
        paint_polyline_round(
            window,
            rx,
            ry,
            &fitted,
            stroke_w * 2.3,
            with_alpha(primary, if pal.dark { 0.14 } else { 0.11 }),
        );
        paint_polyline_round(window, rx, ry, &fitted, stroke_w, with_alpha(primary, 0.94));
        paint_circle_fill(window, sx, sy, anchor_r, anchor_core_bg);
        paint_ring_smooth(window, sx, sy, anchor_r, ring_w, primary);
        paint_directional_arrowhead(
            window,
            ex,
            ey,
            end_tan,
            arrow_arm,
            stroke_w,
            with_alpha(primary, 0.96),
        );
        return;
    }

    paint_polyline_round(
        window,
        rx,
        ry,
        &fitted,
        stroke_w * 1.15,
        with_alpha(primary, if pal.dark { 0.22 } else { 0.17 }),
    );
    paint_directional_arrowhead(
        window,
        ex,
        ey,
        end_tan,
        arrow_arm * 0.92,
        stroke_w * 0.85,
        with_alpha(primary, if pal.dark { 0.24 } else { 0.20 }),
    );

    if let Some(pt) = start_pulse_t {
        let pr = anchor_r + ease_out_cubic(pt) * (if is_large { 7.6 } else { 4.4 });
        paint_ring_smooth(
            window,
            sx,
            sy,
            pr,
            if is_large { 1.5 } else { 1.15 },
            with_alpha(primary, (1.0 - pt) * 0.48),
        );
    }

    if draw_t > 0.005 {
        let (active_pts, tip, tan) = sample_polyline_progress_with_tangent(&fitted, draw_t);
        paint_polyline_round(
            window,
            rx,
            ry,
            &active_pts,
            stroke_w * 2.4,
            with_alpha(primary, (if pal.dark { 0.24 } else { 0.18 }) * fade_out),
        );
        paint_polyline_round(
            window,
            rx,
            ry,
            &active_pts,
            stroke_w,
            with_alpha(primary, 0.98 * fade_out),
        );

        let tx = rx + tip.0;
        let ty = ry + tip.1;
        if draw_t < 0.999 {
            let head_r = if is_large { 3.4 } else { 2.25 };
            paint_circle_fill(window, tx, ty, head_r * 2.1, with_alpha(primary, 0.22 * fade_out));
            paint_circle_fill(window, tx, ty, head_r, with_alpha(primary, 0.96 * fade_out));
            paint_circle_fill(
                window,
                tx,
                ty,
                head_r * 0.48,
                with_alpha(Hsla::from(rgb(0xFFFFFF)), 0.95 * fade_out),
            );
            if draw_t > 0.14 {
                paint_directional_arrowhead(
                    window,
                    tx,
                    ty,
                    tan,
                    arrow_arm * 0.88,
                    stroke_w * 0.92,
                    with_alpha(primary, 0.78 * fade_out),
                );
            }
        } else {
            if let Some(bt) = bloom_t {
                let bloom_r = (if is_large { 4.8 } else { 3.0 })
                    + ease_out_cubic(bt) * (if is_large { 9.0 } else { 5.0 });
                paint_ring_smooth(
                    window,
                    ex,
                    ey,
                    bloom_r,
                    if is_large { 1.45 } else { 1.15 },
                    with_alpha(primary, (1.0 - bt) * 0.52 * fade_out),
                );
            }
            paint_directional_arrowhead(
                window,
                ex,
                ey,
                end_tan,
                arrow_arm,
                stroke_w,
                with_alpha(primary, 0.98 * fade_out),
            );
        }
    }

    paint_circle_fill(window, sx, sy, anchor_r, anchor_core_bg);
    paint_ring_smooth(window, sx, sy, anchor_r, ring_w, primary);
}

/// 在右半区纯矢量绘制轨迹末端修饰动作（物理鼠标高亮 + 滚动双雪弗龙 / 点击涟漪，0 文字缩写）
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_suffix_mouse_action(
    window: &mut Window,
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
    scale: f32,
    suffix: GestureSuffixKind,
    animate: bool,
    suffix_phase: f32,
    fade_out: f32,
    primary: Hsla,
    anchor_core_bg: Hsla,
    pal: GpuiPalette,
) {
    let mw = 14.8 * scale;
    let mh = 22.8 * scale;
    let oy = ry + (rh - mh) * 0.5;
    let is_anim_active = animate && suffix_phase > 0.001;
    let dim_wait = if animate && !is_anim_active { 0.52 } else { fade_out };
    let draw_primary = with_alpha(primary, (primary.a * dim_wait).clamp(0.18, 1.0));

    match suffix {
        GestureSuffixKind::WheelUp | GestureSuffixKind::WheelDown => {
            let up = matches!(suffix, GestureSuffixKind::WheelUp);
            let dir_sign = if up { -1.0f32 } else { 1.0f32 };
            let wheel_slide = if is_anim_active {
                (suffix_phase * std::f32::consts::TAU).sin() * 1.35 * scale * dir_sign
            } else {
                0.0
            };
            let ox = rx + rw * 0.34 - mw * 0.5;
            paint_sleek_mouse_glyph(
                window,
                ox,
                oy,
                scale,
                GestureTriggerBtn::Right,
                GestureEdge::Top, // 不额外涂蓝右键片，聚焦纯滚轮焦点
                true,
                wheel_slide,
                draw_primary,
                pal,
            );
            let ax = rx + rw * 0.78;
            let cy = ry + rh * 0.5;
            paint_chevron_pair(
                window,
                ax,
                cy,
                up,
                scale * 0.88,
                is_anim_active,
                suffix_phase,
                dim_wait,
                primary,
            );
        }
        GestureSuffixKind::LeftClick
        | GestureSuffixKind::MiddleClick
        | GestureSuffixKind::RightClick
        | GestureSuffixKind::X1Click
        | GestureSuffixKind::X2Click => {
            let btn = match suffix {
                GestureSuffixKind::LeftClick => GestureTriggerBtn::Left,
                GestureSuffixKind::MiddleClick => GestureTriggerBtn::Middle,
                GestureSuffixKind::RightClick => GestureTriggerBtn::Right,
                GestureSuffixKind::X1Click => GestureTriggerBtn::X1,
                GestureSuffixKind::X2Click => GestureTriggerBtn::X2,
                _ => GestureTriggerBtn::Left,
            };
            let shift_x = if matches!(btn, GestureTriggerBtn::X1 | GestureTriggerBtn::X2) {
                1.2 * scale
            } else {
                0.0
            };
            let ox = rx + (rw - mw) * 0.5 + shift_x;
            paint_sleek_mouse_glyph(
                window,
                ox,
                oy,
                scale,
                btn,
                GestureEdge::None,
                false,
                0.0,
                draw_primary,
                pal,
            );
            paint_mouse_button_tap_ripple(
                window,
                ox,
                oy,
                scale,
                btn,
                is_anim_active,
                suffix_phase,
                dim_wait,
                primary,
                anchor_core_bg,
            );
        }
    }
}
