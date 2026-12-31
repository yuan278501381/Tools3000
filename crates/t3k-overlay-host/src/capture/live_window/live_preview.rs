//! 截图拖拽期实时草稿图元预览与原生系统调色对话框 (`live_preview.rs`)。
//!
//! 职责：
//! 1. 在 `drawing_markup == true` 或多点折线绘制期间，根据当前活动工具、起点、终点、自由手绘点集
//!    与 `MarkupPreferences` 实时合成草稿 `MarkupElement`，让所有 20 种标注工具拖拽时 60fps 所见即所得；
//! 2. 封装原生 Win32 `ChooseColorW` 系统取色器（带 16 槽自定义色记忆与模态保护标志，防止 `WM_ACTIVATE` 抢焦）。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_capture_markup::{
    MAGNIFIER_MAX_RADIUS, MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_RADIUS, MAGNIFIER_MIN_SCALE,
    MarkupColor, MarkupElement, MarkupTool, PointI,
};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{s, w};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::CaptureInteractionState;

static MODAL_COLOR_DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);

/// 当前是否正有原生系统对话框（如 `ChooseColorW` / `GetSaveFileNameW`）打开，用于抑制 `WM_ACTIVATE` 抢焦。
#[inline]
pub fn is_modal_system_dialog_active() -> bool {
    MODAL_COLOR_DIALOG_ACTIVE.load(Ordering::Acquire)
}

/// 标记模态系统对话框激活态（返回 RAII 守卫自动清零）。
pub struct ModalSystemDialogGuard;

impl ModalSystemDialogGuard {
    pub fn enter() -> Self {
        MODAL_COLOR_DIALOG_ACTIVE.store(true, Ordering::Release);
        Self
    }
}

impl Drop for ModalSystemDialogGuard {
    fn drop(&mut self) {
        MODAL_COLOR_DIALOG_ACTIVE.store(false, Ordering::Release);
    }
}

fn custom_color_slots() -> &'static Mutex<[COLORREF; 16]> {
    static SLOTS: OnceLock<Mutex<[COLORREF; 16]>> = OnceLock::new();
    SLOTS.get_or_init(|| {
        Mutex::new([
            COLORREF(0x0044_44EF),
            COLORREF(0x0016_73F9),
            COLORREF(0x000B_9EF5),
            COLORREF(0x005E_C522),
            COLORREF(0x00F6_823B),
            COLORREF(0x00F6_5C8B),
            COLORREF(0x0099_48EC),
            COLORREF(0x00D4_B606),
            COLORREF(0x00FF_FFFF),
            COLORREF(0x00E2_E8F0),
            COLORREF(0x0094_A3B8),
            COLORREF(0x0047_5569),
            COLORREF(0x001E_293B),
            COLORREF(0x000F_172A),
            COLORREF(0x0000_0000),
            COLORREF(0x003B_82F6),
        ])
    })
}

#[repr(C)]
struct ChooseColorWAbi {
    l_struct_size: u32,
    hwnd_owner: *mut c_void,
    h_instance: *mut c_void,
    rgb_result: u32,
    lp_cust_colors: *mut u32,
    flags: u32,
    l_cust_data: isize,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
}

const CC_RGBINIT_FLAG: u32 = 0x0000_0001;
const CC_FULLOPEN_FLAG: u32 = 0x0000_0002;

/// 打开原生 Win32 `ChooseColorW` 系统颜色选择器（按需延迟加载 `comdlg32.dll`，带 `CC_RGBINIT | CC_FULLOPEN` 与 16 自定义色槽记忆）。
pub fn open_native_color_dialog(owner: HWND, initial: MarkupColor) -> Option<MarkupColor> {
    type ChooseColorWFn = unsafe extern "system" fn(*mut ChooseColorWAbi) -> i32;
    let _guard = ModalSystemDialogGuard::enter();
    let hmod = unsafe { LoadLibraryW(w!("comdlg32.dll")) }.ok()?;
    let proc = unsafe { GetProcAddress(hmod, s!("ChooseColorW")) }?;
    let choose_color_w: ChooseColorWFn = unsafe { std::mem::transmute(proc) };

    let mut cust = custom_color_slots()
        .lock()
        .map(|g| *g)
        .unwrap_or([COLORREF(0x00FF_FFFF); 16]);
    let mut cust_raw = cust.map(|c| c.0);
    let init_rgb = (initial.r as u32) | ((initial.g as u32) << 8) | ((initial.b as u32) << 16);
    let mut cc = ChooseColorWAbi {
        l_struct_size: std::mem::size_of::<ChooseColorWAbi>() as u32,
        hwnd_owner: owner.0,
        h_instance: std::ptr::null_mut(),
        rgb_result: init_rgb,
        lp_cust_colors: cust_raw.as_mut_ptr(),
        flags: CC_RGBINIT_FLAG | CC_FULLOPEN_FLAG,
        l_cust_data: 0,
        lpfn_hook: std::ptr::null(),
        lp_template_name: std::ptr::null(),
    };
    let ok = unsafe { choose_color_w(&mut cc) != 0 };
    for (dst, src) in cust.iter_mut().zip(cust_raw.iter()) {
        *dst = COLORREF(*src);
    }
    if let Ok(mut g) = custom_color_slots().lock() {
        *g = cust;
    }
    if !ok {
        return None;
    }
    let raw = cc.rgb_result;
    let r = (raw & 0xFF) as u8;
    let g = ((raw >> 8) & 0xFF) as u8;
    let b = ((raw >> 16) & 0xFF) as u8;
    let keep_a = if initial.a == 0 { 255 } else { initial.a };
    Some(MarkupColor::rgba(r, g, b, keep_a))
}

/// 按当前工具、起止点与用户偏好构造完整标注图元（用于拖拽期实时预览和松手最终落笔，100% SSOT）。
pub fn build_element_from_drag(
    ov: &CaptureOverlayMultiMonitor,
    tool: MarkupTool,
    start_pt: (i32, i32),
    end_pt: (i32, i32),
    pen_points: &[PointI],
    shift_constrain: bool,
    is_preview: bool,
) -> Option<MarkupElement> {
    let mut end = PointI::new(end_pt.0, end_pt.1);
    let start = PointI::new(start_pt.0, start_pt.1);

    // Shift 约束：全 9 类框图锁 1:1 正方形；直线/箭头锁 45° 步进（[4.13] 补全 Mosaic/Blur/Inpaint/Highlight/Watermark）
    if shift_constrain {
        match tool {
            MarkupTool::Rectangle
            | MarkupTool::RoundedRectangle
            | MarkupTool::Ellipse
            | MarkupTool::Spotlight
            | MarkupTool::Mosaic
            | MarkupTool::Blur
            | MarkupTool::Inpaint
            | MarkupTool::Watermark
            | MarkupTool::Highlight => {
                let is_box = tool != MarkupTool::Highlight
                    || ov.preferences.current_text_markup_mode
                        == t3k_capture_markup::TextMarkupMode::RectRegion;
                if is_box {
                    let dx = end.x - start.x;
                    let dy = end.y - start.y;
                    let side = dx.abs().max(dy.abs());
                    end.x = start.x + if dx >= 0 { side } else { -side };
                    end.y = start.y + if dy >= 0 { side } else { -side };
                }
            }
            MarkupTool::Line
            | MarkupTool::DashedLine
            | MarkupTool::Arrow
            | MarkupTool::CurvedArrow => {
                let dx = (end.x - start.x) as f32;
                let dy = (end.y - start.y) as f32;
                let len = dx.hypot(dy);
                if len > 1.0 {
                    let angle = dy.atan2(dx);
                    let snapped = (angle / std::f32::consts::FRAC_PI_4).round()
                        * std::f32::consts::FRAC_PI_4;
                    end.x = start.x + (len * snapped.cos()).round() as i32;
                    end.y = start.y + (len * snapped.sin()).round() as i32;
                }
            }
            _ => {}
        }
    }

    let p = &ov.preferences;
    // D-07：严格读取目标工具独立 Profile 的平滑/曲线开关，彻底杜绝 Pen 平滑把 Arrow 变 CurvedArrow
    let arrow_curve_mode = p.profile_for(MarkupTool::Arrow).smooth_curve;
    let rect_corner_r = p.profile_for(MarkupTool::Rectangle).corner_radius;
    let eff_tool = match tool {
        MarkupTool::Rectangle if rect_corner_r > 0.5 => MarkupTool::RoundedRectangle,
        MarkupTool::Arrow if arrow_curve_mode => MarkupTool::CurvedArrow,
        MarkupTool::Text if p.current_curved_text_mode => MarkupTool::CurvedText,
        other => other,
    };

    let mut elem = MarkupElement::new(if is_preview { u64::MAX } else { 0 }, eff_tool);
    elem.start_pt = start;
    elem.end_pt = end;
    elem.color = if tool == MarkupTool::Magnifier {
        p.current_magnifier_color
    } else {
        p.current_color
    };
    let is_shape = matches!(
        eff_tool,
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse
    );
    // D-06：矩形/椭圆边框宽度与线条粗细严格双向同源，绝不落回陈旧 border_width
    let shape_bw = if p.current_shape_border_width > 0 {
        p.current_shape_border_width.clamp(1, 12) as f32
    } else {
        p.current_stroke_width.clamp(1, 12) as f32
    };
    elem.thickness = if is_shape {
        shape_bw
    } else {
        p.current_stroke_width.max(1) as f32
    };
    elem.line_style = p.current_line_style;
    elem.fill = p.current_fill_mode;
    elem.corner_radius = match eff_tool {
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle => rect_corner_r,
        MarkupTool::Spotlight => p.profile_for(MarkupTool::Spotlight).corner_radius,
        _ => p.current_element_corner_radius,
    };
    elem.smooth_curve = match eff_tool {
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            eff_tool == MarkupTool::CurvedArrow || arrow_curve_mode
        }
        MarkupTool::Pen => p.profile_for(MarkupTool::Pen).smooth_curve,
        MarkupTool::Line | MarkupTool::DashedLine => p.profile_for(MarkupTool::Line).smooth_curve,
        _ => false,
    };
    elem.shape_border_enabled = p.current_shape_border_enabled;
    elem.shape_fill_color = p.current_shape_fill_color;
    elem.shape_border_width = shape_bw;
    elem.shape_border_color = p.current_shape_border_color;
    elem.arrow_style = p.current_arrow_style;
    elem.arrow_shadow = matches!(eff_tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
        && p.current_arrow_shadow;
    elem.arrow_outline_width = p.current_arrow_outline_width as f32;
    elem.arrow_outline_color = p.current_arrow_outline_color;
    // 普通直线受 has_custom_caps 门控（杜绝普通直线默认强带燕尾箭头，[4.3]）
    if matches!(eff_tool, MarkupTool::Line | MarkupTool::DashedLine) {
        let custom_caps = p.current_line_arrow_enabled
            || p.current_start_cap != t3k_capture_markup::LineCapStyle::None;
        elem.has_custom_caps = custom_caps;
        elem.start_cap = p.current_start_cap;
        elem.end_cap = if custom_caps {
            p.current_end_cap
        } else {
            t3k_capture_markup::LineCapStyle::None
        };
    } else {
        elem.start_cap = p.current_start_cap;
        elem.end_cap = p.current_end_cap;
        elem.has_custom_caps = p.current_start_cap != t3k_capture_markup::LineCapStyle::None
            || p.current_end_cap != t3k_capture_markup::LineCapStyle::None;
    }
    elem.outline_thickness = p.current_outline_width as f32;
    // 仅文字与曲线文字继承 text_shadow，彻底根治矩形/椭圆/箭头强带假阴影（[4.8]）
    elem.text_shadow = matches!(eff_tool, MarkupTool::Text | MarkupTool::CurvedText)
        && p.current_text_shadow;
    elem.text_outline = p.current_text_outline;
    elem.text_outline_color = p.current_text_outline_color;
    elem.effect_freehand_mode = p.effect_freehand_mode
        && matches!(
            tool,
            MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint
        );
    elem.effect_brush_width = p.effect_brush_width.clamp(8, 64);
    elem.text_markup_mode = p.current_text_markup_mode;
    // 标注放大镜严格使用 current_magnifier_shape，告别方镜失效（[1.6]）
    elem.number_shape = if tool == MarkupTool::Magnifier {
        p.current_magnifier_shape
    } else {
        p.current_number_shape
    };
    elem.number_format = p.current_number_format;
    elem.hide_number_label = p.current_number_hide_label;
    elem.number_size_scale = p.current_number_size_scale;
    elem.spotlight_dim_alpha = p.current_spotlight_dim_alpha;
    elem.spotlight_ellipse = p.current_spotlight_ellipse;
    elem.spotlight_border = p.current_spotlight_border;
    elem.dpi_scale = ov.scene.dpi_scale.clamp(1.0, 4.0);

    match tool {
        MarkupTool::Pen | MarkupTool::Highlight => {
            if tool == MarkupTool::Highlight
                && p.current_text_markup_mode == t3k_capture_markup::TextMarkupMode::RectRegion
            {
                elem.pen_points.clear();
            } else if !pen_points.is_empty() {
                elem.pen_points = pen_points.to_vec();
            } else {
                elem.pen_points = vec![start, end];
            }
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            if eff_tool == MarkupTool::CurvedArrow
                || elem.arrow_style == t3k_capture_markup::ArrowStyle::SweepFade
            {
                let [p0, ctrl, p2] = t3k_capture_markup::resolve_sweep_fade_points(&elem);
                elem.pen_points = vec![
                    PointI::new(p0.0.round() as i32, p0.1.round() as i32),
                    PointI::new(ctrl.0.round() as i32, ctrl.1.round() as i32),
                    PointI::new(p2.0.round() as i32, p2.1.round() as i32),
                ];
            } else if elem.arrow_style == t3k_capture_markup::ArrowStyle::CubicRibbon {
                let [p0, c1, c2, p3] = t3k_capture_markup::resolve_cubic_ribbon_points(&elem);
                elem.pen_points = vec![
                    PointI::new(p0.0.round() as i32, p0.1.round() as i32),
                    PointI::new(c1.0.round() as i32, c1.1.round() as i32),
                    PointI::new(c2.0.round() as i32, c2.1.round() as i32),
                    PointI::new(p3.0.round() as i32, p3.1.round() as i32),
                ];
            }
        }
        MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => {
            if tool == MarkupTool::Mosaic {
                elem.mosaic_block_size = (p.current_stroke_width * 2).max(4);
            } else if tool == MarkupTool::Blur {
                elem.blur_radius = (p.current_stroke_width.clamp(2, 40)) as f32;
            } else {
                elem.inpaint_strength = p.current_stroke_width.clamp(2, 32);
            }
            if elem.effect_freehand_mode {
                elem.thickness = p.effect_brush_width.clamp(8, 64) as f32;
                elem.pen_points = if pen_points.is_empty() {
                    vec![start, end]
                } else {
                    pen_points.to_vec()
                };
            }
        }
        MarkupTool::Number => {
            elem.number_value = if is_preview {
                ov.document.peek_next_number_for(p.current_number_format)
            } else {
                0
            };
            let dist = ((end.x - start.x) as f32).hypot((end.y - start.y) as f32);
            elem.has_leader_arrow = dist >= 18.0;
        }
        MarkupTool::Magnifier => {
            // Shift+拖拽切原位同心模式（1:1 对齐 9eec225:CaptureRendererMarkup.cpp:2595）
            let dpi = ov.scene.dpi_scale.clamp(1.0, 4.0);
            let drag_dist = ((end.x - start.x) as f32).hypot((end.y - start.y) as f32);
            let offset_threshold = 10.0 * dpi;
            let want_callout = p.magnifier_callout_mode && !shift_constrain;
            elem.magnifier_callout_style = p.current_magnifier_callout_style;
            elem.magnifier_show_badge = p.magnifier_show_badge;
            elem.magnifier_scale = p
                .dynamic_magnifier_scale
                .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
            elem.number_shape = p.current_magnifier_shape;

            if want_callout {
                elem.magnifier_radius = p
                    .dynamic_magnifier_radius
                    .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                if drag_dist >= offset_threshold {
                    elem.magnifier_callout_mode = true;
                    // 引出态将大镜面中心安全钳制在选区内部，避免拉出选区半截截断
                    if let Some(sel_b) =
                        crate::capture::live_window::input_handler::current_selection_rect(ov)
                    {
                        let r_px = (elem.magnifier_radius as f32 * dpi).round() as i32;
                        let pad = (4.0 * dpi).round() as i32;
                        let min_x = sel_b.left + r_px + pad;
                        let max_x = sel_b.right - r_px - pad;
                        let min_y = sel_b.top + r_px + pad;
                        let max_y = sel_b.bottom - r_px - pad;
                        elem.end_pt = PointI::new(
                            if min_x <= max_x {
                                end.x.clamp(min_x, max_x)
                            } else {
                                (sel_b.left + sel_b.right) / 2
                            },
                            if min_y <= max_y {
                                end.y.clamp(min_y, max_y)
                            } else {
                                (sel_b.top + sel_b.bottom) / 2
                            },
                        );
                    }
                } else if is_preview {
                    // 拖拽预览刚起手 (<10*dpi) 保持原位同心，绝不提前瞬移甩出源框
                    elem.magnifier_callout_mode = false;
                    elem.end_pt = start;
                } else {
                    // 仅原地单击松手落盘时触发 8 向净空智能引出
                    elem.magnifier_callout_mode = true;
                    let sel_b =
                        crate::capture::live_window::input_handler::current_selection_rect(ov)
                            .unwrap_or(ov.virtual_bounds);
                    let local_src = PointI::new(start.x - sel_b.left, start.y - sel_b.top);
                    let local_center = t3k_capture_markup::compute_smart_magnifier_callout_center(
                        local_src,
                        elem.magnifier_radius,
                        elem.magnifier_scale,
                        sel_b.width().max(64),
                        sel_b.height().max(64),
                        dpi,
                    );
                    elem.end_pt = PointI::new(
                        sel_b.left + local_center.x,
                        sel_b.top + local_center.y,
                    );
                }
            } else {
                elem.magnifier_callout_mode = false;
                let rad = if drag_dist >= 16.0 {
                    ((drag_dist / dpi).round() as i32)
                        .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS)
                } else {
                    p.dynamic_magnifier_radius
                        .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS)
                };
                elem.magnifier_radius = rad;
                elem.end_pt = start;
            }
        }
        MarkupTool::Line | MarkupTool::DashedLine => {
            if pen_points.len() >= 2 {
                elem.pen_points = pen_points.to_vec();
                elem.is_multi_point = pen_points.len() >= 3;
            }
        }
        MarkupTool::CurvedText => {
            elem.is_curved_text = true;
            elem.curved_text_show_path = p.current_curved_text_show_path;
            elem.curved_text_show_end_dots = p.current_curved_text_show_end_dots;
            elem.curved_text_path_style = p.current_curved_text_path_style;
            let pts = t3k_capture_markup::build_default_curved_text_points(
                (start.x as f32, start.y as f32),
                (end.x as f32, end.y as f32),
                180.0 * ov.scene.dpi_scale.clamp(1.0, 4.0),
            );
            elem.pen_points = pts
                .into_iter()
                .map(|(x, y)| PointI::new(x.round() as i32, y.round() as i32))
                .collect();
        }
        MarkupTool::Eraser => {
            // 橡皮擦不生成落笔图元（渲染时可画实时擦除圆环）
            return None;
        }
        _ => {}
    }

    Some(elem)
}

/// 为渲染帧生成当前正在拖拽中或多点折线中的实时预览草稿图元。
pub fn build_live_preview_element(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    shift_down: bool,
) -> Option<MarkupElement> {
    if !st.multi_point_vertices.is_empty() {
        let mut pts = st.multi_point_vertices.clone();
        pts.push(PointI::new(st.current_pt.0, st.current_pt.1));
        return build_element_from_drag(
            ov,
            MarkupTool::Line,
            (pts[0].x, pts[0].y),
            st.current_pt,
            &pts,
            shift_down,
            true,
        );
    }
    if !st.drawing_markup {
        return None;
    }
    let tool = ov.active_tool?;
    let mut elem = build_element_from_drag(
        ov,
        tool,
        st.drag_origin,
        st.current_pt,
        &st.pen_points,
        shift_down,
        true,
    )?;
    // D-14：荧光笔划词 OCR 命中文本行时，实时预览直接吸附至逐行 text_spans
    if tool == MarkupTool::Highlight && !st.highlight_text_spans.is_empty() {
        elem.text_spans = st.highlight_text_spans.clone();
        elem.pen_points.clear();
    }
    Some(elem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnifier_drag_preview_stays_concentric_before_threshold_and_only_callouts_on_commit() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: t3k_graphics::RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        ov.scene.dpi_scale = 1.0;
        crate::capture::live_window::input_handler::set_selection_rect(
            &mut ov,
            t3k_graphics::RectI::new(100, 100, 1200, 800),
        );
        ov.preferences.magnifier_callout_mode = true;
        ov.preferences.dynamic_magnifier_radius = 60;
        ov.preferences.dynamic_magnifier_scale = 2.5;

        // 起手刚拖拽 4px（< 10px 阈值）：预览必须原位同心，不得提前触发 8 向甩飞
        let preview = build_element_from_drag(
            &ov,
            MarkupTool::Magnifier,
            (500, 400),
            (504, 401),
            &[],
            false,
            true,
        )
        .expect("preview magnifier");
        assert!(!preview.magnifier_callout_mode);
        assert_eq!(preview.start_pt, PointI::new(500, 400));
        assert_eq!(preview.end_pt, PointI::new(500, 400));

        // 拖远 120px 后：预览严格跟手引出
        let dragged = build_element_from_drag(
            &ov,
            MarkupTool::Magnifier,
            (500, 400),
            (620, 400),
            &[],
            false,
            true,
        )
        .expect("dragged magnifier");
        assert!(dragged.magnifier_callout_mode);
        assert_eq!(dragged.start_pt, PointI::new(500, 400));
        assert_eq!(dragged.end_pt, PointI::new(620, 400));

        // 仅在原地单击松手落盘 (is_preview = false) 时才触发 8 向智能净空引出
        let clicked = build_element_from_drag(
            &ov,
            MarkupTool::Magnifier,
            (500, 400),
            (501, 400),
            &[],
            false,
            false,
        )
        .expect("clicked commit magnifier");
        assert!(clicked.magnifier_callout_mode);
        assert_eq!(clicked.start_pt, PointI::new(500, 400));
        assert_ne!(clicked.end_pt, PointI::new(500, 400));
    }
}
