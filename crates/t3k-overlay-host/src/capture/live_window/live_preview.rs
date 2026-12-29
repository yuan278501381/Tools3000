//! 截图拖拽期实时草稿图元预览与原生系统调色对话框 (`live_preview.rs`)。
//!
//! 职责：
//! 1. 在 `drawing_markup == true` 或多点折线绘制期间，根据当前活动工具、起点、终点、自由手绘点集
//!    与 `MarkupPreferences` 实时合成草稿 `MarkupElement`，让所有 20 种标注工具拖拽时 60fps 所见即所得；
//! 2. 封装原生 Win32 `ChooseColorW` 系统取色器（带 16 槽自定义色记忆与模态保护标志，防止 `WM_ACTIVATE` 抢焦）。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_capture_markup::{MarkupColor, MarkupElement, MarkupTool, PointI};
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

    // Shift 约束：矩形/椭圆/聚光灯锁正方形；直线/箭头锁 45° 步进
    if shift_constrain {
        match tool {
            MarkupTool::Rectangle
            | MarkupTool::RoundedRectangle
            | MarkupTool::Ellipse
            | MarkupTool::Spotlight => {
                let dx = end.x - start.x;
                let dy = end.y - start.y;
                let side = dx.abs().max(dy.abs());
                end.x = start.x + if dx >= 0 { side } else { -side };
                end.y = start.y + if dy >= 0 { side } else { -side };
            }
            MarkupTool::Line | MarkupTool::DashedLine | MarkupTool::Arrow | MarkupTool::CurvedArrow => {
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
    let eff_tool = match tool {
        MarkupTool::Rectangle if p.current_element_corner_radius > 0.5 => {
            MarkupTool::RoundedRectangle
        }
        MarkupTool::Arrow if p.current_smooth_curve => MarkupTool::CurvedArrow,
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
    elem.thickness = p.current_stroke_width.max(1) as f32;
    elem.line_style = p.current_line_style;
    elem.fill = p.current_fill_mode;
    elem.corner_radius = p.current_element_corner_radius;
    elem.smooth_curve = p.current_smooth_curve;
    elem.shape_border_enabled = p.current_shape_border_enabled;
    elem.shape_fill_color = p.current_shape_fill_color;
    elem.shape_border_width = p.current_shape_border_width as f32;
    elem.shape_border_color = p.current_shape_border_color;
    elem.arrow_style = p.current_arrow_style;
    elem.arrow_shadow = p.current_arrow_shadow;
    elem.arrow_outline_width = p.current_arrow_outline_width as f32;
    elem.arrow_outline_color = p.current_arrow_outline_color;
    elem.start_cap = p.current_start_cap;
    elem.end_cap = p.current_end_cap;
    elem.outline_thickness = p.current_outline_width as f32;
    elem.text_shadow = p.current_text_shadow;
    elem.text_outline = p.current_text_outline;
    elem.text_outline_color = p.current_text_outline_color;
    elem.effect_freehand_mode = p.effect_freehand_mode
        && matches!(
            tool,
            MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint
        );
    elem.effect_brush_width = p.effect_brush_width.clamp(8, 64);
    elem.text_markup_mode = p.current_text_markup_mode;
    elem.number_shape = p.current_number_shape;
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
                ov.document.peek_next_number()
            } else {
                0
            };
            let dist = ((end.x - start.x) as f32).hypot((end.y - start.y) as f32);
            elem.has_leader_arrow = dist >= 18.0;
        }
        MarkupTool::Magnifier => {
            elem.magnifier_callout_mode = p.magnifier_callout_mode;
            elem.magnifier_callout_style = p.current_magnifier_callout_style;
            elem.magnifier_show_badge = p.magnifier_show_badge;
            elem.magnifier_scale = p.dynamic_magnifier_scale.clamp(1.5, 6.0);
            let drag_dist = ((end.x - start.x) as f32).hypot((end.y - start.y) as f32);
            if p.magnifier_callout_mode {
                elem.magnifier_radius = p.dynamic_magnifier_radius.clamp(28, 240);
                if drag_dist < 18.0 {
                    let off = (elem.magnifier_radius + 44).max(88);
                    elem.end_pt = PointI::new(start.x + off, start.y - (off / 2));
                }
            } else {
                let rad = if drag_dist >= 16.0 {
                    (drag_dist.round() as i32).clamp(28, 240)
                } else {
                    p.dynamic_magnifier_radius.clamp(28, 240)
                };
                elem.magnifier_radius = rad;
                elem.end_pt = start;
            }
        }
        MarkupTool::Line | MarkupTool::DashedLine => {
            if pen_points.len() >= 2 {
                elem.pen_points = pen_points.to_vec();
            }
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
    build_element_from_drag(
        ov,
        tool,
        st.drag_origin,
        st.current_pt,
        &st.pen_points,
        shift_down,
        true,
    )
}
