//! 截图主场景、暗色蒙层开孔、8 向调节手柄、1:1 像素网格放大镜 HUD 与宽高尺寸徽章 (`hud_renderer.rs`)。
//!
//! 1:1 对照 `CaptureRenderer.cpp`、`CaptureRendererHud.cpp` 与 `CaptureRendererSizeHud.cpp`：
//! - 物理画布与选区矩形保持 1:1 物理像素坐标，而放大镜 HUD、尺寸徽章与调节手柄按当前锚点所在监视器的
//!   `effectiveUiScale` 动态缩放并安全钳制至目标监视器工作区；
//! - `27 × 13` 像素网格、`zoom = 8.0` 最近邻放大 + 细腻网格线 + 中心像素框 + 8 色彩格式
//!   (`HEX` / `RGB` / `RGBA` / `HEX_0x` / `HSL` / `HSV` / `CMYK` / `DEC`) + `C` 复制薄荷绿提示 +
//!   `CaptureHudRimTokens::for_loupe()` + `HudAvoidanceEngine::compute_selection_loupe_rect` 多屏自动翻转；
//! - `W × H` 宽高尺寸徽章支持 `px`/`dp`、可选 `(x, y)` 坐标、右侧比例微胶囊与 `SizeMenuPopup`/`AspectRatioPopup` 命中框输出。

use t3k_capture_grab::{AspectRatioPreset, HitArea};
use t3k_capture_markup::expand_canvas::build_default_checkerboard_preview;
use t3k_capture_markup::{
    BeautyShellOptions, MarkupElement, PointI, WatermarkConfig, WatermarkContext,
};
use t3k_graphics::{
    CaptureHudPalette, CaptureHudRimTokens, ColorF, HudAvoidanceEngine, ImageBuf, MonitorWorkArea,
    PixelFormat, RectF, RectI, ThemePalette, draw_all_weather_white_rim,
};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_BITMAP_PROPERTIES, D2D1_ELLIPSE, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    ID2D1Bitmap, ID2D1Geometry, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::capture::capture_overlay::InlineTextEditState;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, TextReplaceSessionState, TranslateSessionState,
};
use crate::capture::live_window::hud_size::{
    SizeHudRenderContext, draw_size_hud_ex_d2d, measure_hud_text_width,
};
pub use crate::capture::live_window::hud_size::SizeHudLayout;
use crate::capture::live_window::hud_transient::strip_machine_status_prefix;
use crate::capture::markup_d2d::{
    draw_active_inline_text_editor_d2d, draw_beauty_shell_preview_d2d, draw_markup_elements_d2d,
    draw_text_replace_overlay_d2d, draw_watermark_preview_d2d,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_image_buf_d2d, draw_themed_text_with_options_d2d,
    now_epoch_ms, rect_f_to_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

pub const LOUPE_GRID_X: i32 = 27;
pub const LOUPE_GRID_Y: i32 = 13;
pub const LOUPE_ZOOM: f32 = 8.0;
#[allow(dead_code)]
pub const LOUPE_BASE_W: f32 = 216.0;
#[allow(dead_code)]
pub const LOUPE_BASE_H: f32 = 186.0;
pub const LOUPE_FORMAT_COUNT: usize = 8;

/// 场景渲染输入快照（解耦锁定与 D2D 绘制）。
#[allow(dead_code)]
pub struct CaptureSceneRenderInput<'a> {
    pub bounds: RectI,
    pub sel: Option<RectI>,
    pub snap_rect: Option<RectI>,
    pub hovered_handle: HitArea,
    pub corner_radius: f32,
    pub beauty_shell: &'a BeautyShellOptions,
    pub watermark_enabled: bool,
    pub watermark_config: &'a WatermarkConfig,
    pub watermark_context: &'a WatermarkContext,
    pub frozen: Option<&'a ImageBuf>,
    pub elements: &'a [MarkupElement],
    pub selected_element_id: Option<u64>,
    pub inline_text_edit: Option<&'a InlineTextEditState>,
    pub translate_session: Option<&'a TranslateSessionState>,
    pub text_replace_session: Option<&'a TextReplaceSessionState>,
    pub cursor_pos: (i32, i32),
    pub is_rec: bool,
    pub modeless: bool,
    pub modeless_base_rect: Option<RectI>,
    pub dragging_sel: bool,
    pub is_markup_active: bool,
    pub aspect_ratio: AspectRatioPreset,
    pub size_unit_dp: bool,
    pub show_pos_in_hud: bool,
    pub show_unit_in_hud: bool,
    pub loupe_color_format: usize,
    pub loupe_toast_text: &'a str,
    pub loupe_toast_until_ms: u64,
    pub primary_toolbar_rect: RectF,
    pub secondary_toolbar_rect: RectF,
    pub cursor_monitor: MonitorWorkArea,
    pub sel_monitor: MonitorWorkArea,
}

/// 将屏幕像素转换为 8 种专业色值格式化标签 (`HEX` / `RGB` / `RGBA` / `HEX_0x` / `HSL` / `HSV` / `CMYK` / `DEC`)。
pub fn format_loupe_color_entry(bgra: [u8; 4], format_idx: usize) -> (&'static str, String) {
    let b = bgra[0];
    let g = bgra[1];
    let r = bgra[2];
    let a = bgra[3];
    let idx = format_idx % LOUPE_FORMAT_COUNT;
    match idx {
        0 => ("HEX", format!("#{:02X}{:02X}{:02X}", r, g, b)),
        1 => ("RGB", format!("{}, {}, {}", r, g, b)),
        2 => (
            "RGBA",
            format!("{}, {}, {}, {:.2}", r, g, b, (a as f32) / 255.0),
        ),
        3 => ("0xHEX", format!("0x{:02X}{:02X}{:02X}", r, g, b)),
        4 => {
            let (h, s, l) = rgb_to_hsl(r, g, b);
            ("HSL", format!("{}°, {}%, {}%", h, s, l))
        }
        5 => {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            ("HSV", format!("{}°, {}%, {}%", h, s, v))
        }
        6 => {
            let (c, m, y, k) = rgb_to_cmyk(r, g, b);
            ("CMYK", format!("{}%,{}%,{}%,{}%", c, m, y, k))
        }
        _ => {
            let dec = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            ("DEC", dec.to_string())
        }
    }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0, 0, (l * 100.0).round() as i32);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rf).abs() < 1e-5 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-5 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    (
        (h * 360.0).round() as i32 % 360,
        (s * 100.0).round() as i32,
        (l * 100.0).round() as i32,
    )
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let s = if max < 1e-5 { 0.0 } else { d / max };
    if d < 1e-5 {
        return (0, 0, (max * 100.0).round() as i32);
    }
    let mut h = if (max - rf).abs() < 1e-5 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-5 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    (
        (h * 360.0).round() as i32 % 360,
        (s * 100.0).round() as i32,
        (max * 100.0).round() as i32,
    )
}

fn rgb_to_cmyk(r: u8, g: u8, b: u8) -> (i32, i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let k = 1.0 - rf.max(gf).max(bf);
    if k >= 0.9999 {
        return (0, 0, 0, 100);
    }
    let denom = 1.0 - k;
    let c = ((1.0 - rf - k) / denom * 100.0).round() as i32;
    let m = ((1.0 - gf - k) / denom * 100.0).round() as i32;
    let y = ((1.0 - bf - k) / denom * 100.0).round() as i32;
    (c.clamp(0, 100), m.clamp(0, 100), y.clamp(0, 100), (k * 100.0).round() as i32)
}

/// 从冻屏底图采样物理像素坐标处的 BGRA8 像素值。
pub fn sample_frozen_pixel_bgra(frozen: Option<&ImageBuf>, bounds: RectI, pt: (i32, i32)) -> [u8; 4] {
    let Some(img) = frozen else {
        return [32, 36, 44, 255];
    };
    let lx = pt.0 - bounds.left;
    let ly = pt.1 - bounds.top;
    if lx < 0 || ly < 0 || lx >= img.width() as i32 || ly >= img.height() as i32 {
        return [32, 36, 44, 255];
    }
    let row = img.row(ly as u32);
    let off = (lx as usize) * 4;
    if off + 4 <= row.len() {
        [row[off], row[off + 1], row[off + 2], row[off + 3]]
    } else {
        [32, 36, 44, 255]
    }
}

/// 渲染主场景（冻屏底图、暗色蒙层 4 矩形开孔、智能元素吸附、双层选区框与 8 向手柄、标注与翻译预览）。
pub fn draw_capture_backdrop_and_selection(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
) {
    let w = input.bounds.width().max(1) as f32;
    let h = input.bounds.height().max(1) as f32;
    unsafe {
        rt.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }));
    }

    if !input.modeless {
        if let Some(img) = input.frozen {
            crate::capture::live_window::popover_widgets::draw_cached_frozen_canvas_d2d(
                rt,
                img,
                RectF::new(0.0, 0.0, w, h),
            );
        }
        let dim_a = if input.is_rec { 0.24 } else { 0.46 };
        if let Ok(dim_br) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.03, 0.04, 0.07, dim_a)), None)
        } {
            if let Some(s) = input.sel {
                let lx = (s.left - input.bounds.left) as f32;
                let ty = (s.top - input.bounds.top) as f32;
                let rx = (s.right - input.bounds.left) as f32;
                let by = (s.bottom - input.bounds.top) as f32;
                unsafe {
                    rt.FillRectangle(&rect_f(0.0, 0.0, w, ty.max(0.0)), &dim_br);
                    rt.FillRectangle(&rect_f(0.0, by.min(h), w, h), &dim_br);
                    rt.FillRectangle(&rect_f(0.0, ty, lx.max(0.0), by), &dim_br);
                    rt.FillRectangle(&rect_f(rx.min(w), ty, w, by), &dim_br);
                }
            } else if let Some(sr) = input.snap_rect
                && !input.dragging_sel
            {
                // 智能窗口/元素吸附预览开孔，令用户看清所吸附的窗体/控件
                let lx = (sr.left - input.bounds.left) as f32;
                let ty = (sr.top - input.bounds.top) as f32;
                let rx = (sr.right - input.bounds.left) as f32;
                let by = (sr.bottom - input.bounds.top) as f32;
                unsafe {
                    rt.FillRectangle(&rect_f(0.0, 0.0, w, ty.max(0.0)), &dim_br);
                    rt.FillRectangle(&rect_f(0.0, by.min(h), w, h), &dim_br);
                    rt.FillRectangle(&rect_f(0.0, ty, lx.max(0.0), by), &dim_br);
                    rt.FillRectangle(&rect_f(rx.min(w), ty, w, by), &dim_br);
                }
            } else {
                unsafe {
                    rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &dim_br);
                }
            }
        }
    }

    // 悬停元素吸附高亮框（微晶蓝柔光 + 内白框）
    if input.sel.is_none()
        && !input.dragging_sel
        && let Some(sr) = input.snap_rect
    {
        let r = rect_f(
            (sr.left - input.bounds.left) as f32,
            (sr.top - input.bounds.top) as f32,
            (sr.right - input.bounds.left) as f32,
            (sr.bottom - input.bounds.top) as f32,
        );
        let snap_col = if input.is_rec {
            CaptureHudPalette::RECORD_CORAL_PRIMARY
        } else {
            palette.accent
        };
        if let Ok(halo) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(snap_col.with_alpha(0.28)), None)
        } && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(snap_col), None) }
        {
            let rr = rounded_rect(r, 4.0);
            unsafe {
                rt.DrawRoundedRectangle(&rr, &halo, 5.0, None);
                rt.DrawRoundedRectangle(&rr, &br, 2.0, None);
            }
        }
    }

    // 已锁定选区：美壳预览、原位翻译回填、全矢量标注 (`markup_d2d`)、水印与双层选区框 + 8 手柄
    if let Some(s) = input.sel {
        let lx = (s.left - input.bounds.left) as f32;
        let ty = (s.top - input.bounds.top) as f32;
        let rx = (s.right - input.bounds.left) as f32;
        let by = (s.bottom - input.bounds.top) as f32;
        let sel_local_f = RectF::new(lx, ty, rx, by);

        let mut checker_preview: Option<ImageBuf> = None;
        if input.modeless && let Some(img) = input.frozen {
            let base_rc = input.modeless_base_rect.unwrap_or(s);
            let preview_opt = if s != base_rc {
                build_default_checkerboard_preview(
                    img,
                    PointI::new(base_rc.left, base_rc.top),
                    s,
                    palette.is_dark,
                )
            } else {
                None
            };
            if let Some(prev) = preview_opt {
                draw_image_buf_d2d(rt, &prev, sel_local_f, 1.0);
                checker_preview = Some(prev);
            } else {
                draw_image_buf_d2d(rt, img, sel_local_f, 1.0);
            }
        }

        if input.beauty_shell.enabled && !input.is_rec {
            // 修复严重失真 Bug：向美化外壳预览传入裁切后的选区图而非未裁切的整屏图
            let cropped_for_beauty = input.frozen.and_then(|fc| {
                let rel = RectI::new(
                    s.left - input.bounds.left,
                    s.top - input.bounds.top,
                    s.right - input.bounds.left,
                    s.bottom - input.bounds.top,
                );
                crate::native_win::crop_image_buf(fc, rel)
            });
            draw_beauty_shell_preview_d2d(
                gfx,
                rt,
                sel_local_f,
                input.beauty_shell,
                cropped_for_beauty.as_ref(),
            );
        }

        // 原位翻译图层覆盖（Translated / Bilingual 模式）
        if let Some(tr_state) = input.translate_session {
            let overlay_img = match tr_state.mode {
                InPlaceTranslateMode::Source => None,
                InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
                InPlaceTranslateMode::Bilingual => tr_state
                    .rendered_bilingual
                    .as_ref()
                    .or(tr_state.rendered_translated.as_ref()),
            };
            if let Some(img) = overlay_img {
                draw_image_buf_d2d(rt, img, sel_local_f, 1.0);
            }
        }

        // 委托 M3 `markup_d2d` 绘制全部矢量标注图元与选中控制点（对齐 frozen_bg 局部坐标，防止 Mosaic/Blur/Inpaint 越界错位）
        let (shift_x, shift_y, elem_origin, eff_frozen_bg) = if input.modeless {
            (
                -s.left,
                -s.top,
                ((s.left - input.bounds.left) as f32, (s.top - input.bounds.top) as f32),
                checker_preview.as_ref().or(input.frozen),
            )
        } else {
            (
                -input.bounds.left,
                -input.bounds.top,
                (0.0, 0.0),
                input.frozen,
            )
        };
        let shifted_elements: Vec<MarkupElement> = input
            .elements
            .iter()
            .map(|e| {
                let mut copy = e.clone();
                copy.translate(shift_x, shift_y);
                copy
            })
            .collect();
        draw_markup_elements_d2d(
            gfx,
            rt,
            elem_origin,
            &shifted_elements,
            input.selected_element_id,
            eff_frozen_bg,
        );

        // 实时内联文本编辑框预览
        if let Some(inline) = input.inline_text_edit
            && let Some(elem) = shifted_elements.iter().find(|e| e.id == inline.element_id)
        {
            let blink_on = ((now_epoch_ms().saturating_sub(inline.blink_start_ms) / 530) % 2) == 0;
            draw_active_inline_text_editor_d2d(
                gfx,
                rt,
                elem_origin,
                elem,
                inline.caret_pos,
                inline.sel_range,
                blink_on,
            );
        }

        // 文字无痕替换叠层预览
        if let Some(tr_rep) = input.text_replace_session {
            let origin_offset = (-(input.bounds.left as f32), -(input.bounds.top as f32));
            let blink_on = (now_epoch_ms() / 530).is_multiple_of(2);
            draw_text_replace_overlay_d2d(
                gfx,
                rt,
                origin_offset,
                tr_rep,
                tr_rep.draft_text.chars().count(),
                blink_on,
            );
        }

        if input.watermark_enabled && !input.is_rec {
            draw_watermark_preview_d2d(
                gfx,
                rt,
                sel_local_f,
                input.watermark_config,
                input.watermark_context,
            );
        }

        // 选区双层微晶边界线
        let sel_scale = input.sel_monitor.dpi_scale.clamp(1.0, 5.0);
        let rad = (input.corner_radius * sel_scale).clamp(0.0, (rx - lx).min(by - ty) * 0.48);
        let box_rc = rect_f(lx, ty, rx, by);
        if input.is_rec {
            if let Ok(br) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::RECORD_CORAL_PRIMARY), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(&rounded_rect(box_rc, rad), &br, 2.2, None);
                }
            }
        } else {
            if let Ok(halo) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_SOFT_HALO), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f(lx - 1.5, ty - 1.5, rx + 1.5, by + 1.5), rad + 1.5),
                        &halo,
                        3.0,
                        None,
                    );
                }
            }
            if let Ok(outer) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_OUTER_FRAME), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f(lx - 0.5, ty - 0.5, rx + 0.5, by + 0.5), rad + 0.5),
                        &outer,
                        1.0,
                        None,
                    );
                }
            }
            if let Ok(inner) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_INNER_FRAME), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(&rounded_rect(box_rc, rad), &inner, 1.25, None);
                }
            }
        }

        // 8 向圆形珍珠白手柄（1:1 对照 main:CaptureRenderer.cpp：圆角 > 2*scale 隐 4 角点）+ 内角 Figma 圆角手柄
        let cur_local = (
            (input.cursor_pos.0 - input.bounds.left) as f32,
            (input.cursor_pos.1 - input.bounds.top) as f32,
        );
        draw_8_selection_handles(
            rt,
            lx,
            ty,
            rx,
            by,
            sel_scale,
            rad,
            input.hovered_handle,
            cur_local,
            !input.is_markup_active && !input.dragging_sel,
        );
        if !input.is_rec && !input.is_markup_active && !input.dragging_sel {
            draw_corner_radius_handle_visual(
                gfx,
                rt,
                sel_local_f,
                rad,
                input.corner_radius,
                sel_scale,
                cur_local,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_8_selection_handles(
    rt: &ID2D1RenderTarget,
    lx: f32,
    ty: f32,
    rx: f32,
    by: f32,
    scale: f32,
    effective_radius: f32,
    hovered_handle: HitArea,
    cursor_local: (f32, f32),
    allow_hover: bool,
) {
    let mx = (lx + rx) * 0.5;
    let my = (ty + by) * 0.5;
    let handles = [
        (HitArea::LT, lx, ty, true),
        (HitArea::T, mx, ty, false),
        (HitArea::RT, rx, ty, true),
        (HitArea::R, rx, my, false),
        (HitArea::RB, rx, by, true),
        (HitArea::B, mx, by, false),
        (HitArea::LB, lx, by, true),
        (HitArea::L, lx, my, false),
    ];

    let Ok(shadow_br) =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_SHADOW), None) })
    else {
        return;
    };
    let Ok(fill_br) =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_FILL), None) })
    else {
        return;
    };
    let Ok(border_br) =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_BORDER), None) })
    else {
        return;
    };
    let Ok(hover_br) = (unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_BORDER_HOVER), None)
    }) else {
        return;
    };

    let hide_corner_dots = effective_radius > 2.0 * scale;
    let base_dot_r = 3.5 * scale;
    let hover_dot_r = 4.3 * scale;
    let hover_hit_r = 9.0 * scale;

    for (area, hx, hy, is_corner) in handles {
        if hide_corner_dots && is_corner {
            continue;
        }
        let mut is_hovered = hovered_handle == area;
        if !is_hovered && allow_hover {
            let dx = cursor_local.0 - hx;
            let dy = cursor_local.1 - hy;
            if dx * dx + dy * dy <= hover_hit_r * hover_hit_r {
                is_hovered = true;
            }
        }
        let dot_r = if is_hovered { hover_dot_r } else { base_dot_r };
        let sh_el = D2D1_ELLIPSE {
            point: Vector2 {
                x: hx,
                y: hy + 0.6 * scale,
            },
            radiusX: dot_r + 0.65 * scale,
            radiusY: dot_r + 0.65 * scale,
        };
        let el = D2D1_ELLIPSE {
            point: Vector2 { x: hx, y: hy },
            radiusX: dot_r,
            radiusY: dot_r,
        };
        unsafe {
            rt.FillEllipse(&sh_el, &shadow_br);
            rt.FillEllipse(&el, &fill_br);
            rt.DrawEllipse(
                &el,
                if is_hovered { &hover_br } else { &border_br },
                (if is_hovered { 1.15 } else { 0.95 }) * scale,
                None,
            );
        }
    }
}

/// 1:1 复刻 `main:CaptureRenderer::drawCornerRadiusHandleVisual`：
/// Figma/PixPin 级内侧珍珠石墨圆角手柄 + 悬停 `[ R 12 ]` 雪瓷药丸读数。
fn draw_corner_radius_handle_visual(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    sel: RectF,
    actual_radius_px: f32,
    display_radius_val: f32,
    s: f32,
    cur: (f32, f32),
) {
    let sel_w = sel.width();
    let sel_h = sel.height();
    if sel_w < 64.0 * s || sel_h < 64.0 * s {
        return;
    }
    let inset = (actual_radius_px * 0.72 + 12.0 * s).clamp(14.0 * s, (sel_w.min(sel_h) * 0.25).max(14.0 * s));
    let corners = [
        (sel.left + inset, sel.top + inset),
        (sel.right - inset, sel.top + inset),
        (sel.right - inset, sel.bottom - inset),
        (sel.left + inset, sel.bottom - inset),
    ];
    let mut nearest_idx = 0usize;
    let mut min_dist = f32::MAX;
    for (i, &(cx, cy)) in corners.iter().enumerate() {
        let d = (cur.0 - cx).hypot(cur.1 - cy);
        if d < min_dist {
            min_dist = d;
            nearest_idx = i;
        }
    }
    let reveal_radius = 44.0 * s;
    if min_dist > reveal_radius {
        return;
    }
    let vis = ((reveal_radius - min_dist) / (26.0 * s)).clamp(0.0, 1.0);
    if vis <= 0.02 {
        return;
    }
    let active_focus = min_dist <= 12.0 * s;
    let (hx, hy) = corners[nearest_idx];
    let center = Vector2 { x: hx, y: hy };
    let ring_r = (if active_focus { 5.2 } else { 4.4 }) * s;

    if active_focus
        && let Ok(halo) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.24)), None)
        }
    {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: ring_r + 3.2 * s,
                    radiusY: ring_r + 3.2 * s,
                },
                &halo,
            );
        }
    }
    if let Ok(sh) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.22 * vis)),
            None,
        )
    } && let Ok(silver) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(71.0 / 255.0, 85.0 / 255.0, 105.0 / 255.0, 0.32 * vis)),
            None,
        )
    } && let Ok(pearl) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.99 * vis)), None)
    } && let Ok(iris) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(
                30.0 / 255.0,
                41.0 / 255.0,
                59.0 / 255.0,
                (if active_focus { 0.94 } else { 0.80 }) * vis,
            )),
            None,
        )
    } {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: hx, y: hy + 1.0 * s },
                    radiusX: ring_r + 1.1 * s,
                    radiusY: ring_r + 1.1 * s,
                },
                &sh,
            );
            rt.FillEllipse(
                &D2D1_ELLIPSE { point: center, radiusX: ring_r, radiusY: ring_r },
                &pearl,
            );
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: ring_r + 0.35 * s,
                    radiusY: ring_r + 0.35 * s,
                },
                &silver,
                0.7 * s,
                None,
            );
            let inner_r = (ring_r - 1.65 * s).max(1.6 * s);
            rt.DrawEllipse(
                &D2D1_ELLIPSE { point: center, radiusX: inner_r, radiusY: inner_r },
                &iris,
                1.35 * s,
                None,
            );
        }
    }

    if active_focus && sel_w >= 120.0 * s && sel_h >= 120.0 * s {
        let lbl = format!("R {}", display_radius_val.round() as i32);
        let font_px = (12.0 * s).max(11.8);
        let tw = measure_hud_text_width(gfx, &lbl, font_px, TextWeight::SemiBold, None);
        let pw = (tw + 14.0 * s).max(38.0 * s);
        let ph = 20.0 * s;
        let px = if nearest_idx == 1 || nearest_idx == 2 {
            hx - ring_r - 8.0 * s - pw
        } else {
            hx + ring_r + 8.0 * s
        };
        let py = hy - ph * 0.5;
        let pill = RectF::from_xywh(px, py, pw, ph);
        if let Ok(bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.94)), None)
        } && let Ok(bd) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.16)), None)
        } {
            let rr = rounded_rect(rect_f_to_d2d(pill), ph * 0.5);
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg);
                rt.DrawRoundedRectangle(&rr, &bd, 0.85 * s, None);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &lbl,
            pill,
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.96),
            font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                allow_rtl: false,
                ..Default::default()
            },
        );
    }
}

/// 1:1 复刻 `main:CaptureRendererHud.cpp::drawSelectionLoupe` 像素网格取色放大镜 HUD。
pub fn draw_loupe_hud(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
) -> RectF {
    let cur_fx = (input.cursor_pos.0 - input.bounds.left) as f32;
    let cur_fy = (input.cursor_pos.1 - input.bounds.top) as f32;
    let host_mon = input.cursor_monitor;
    let scale = host_mon.dpi_scale.clamp(0.85, 6.0);
    let host_local = RectF::new(
        host_mon.bounds.left - input.bounds.left as f32,
        host_mon.bounds.top - input.bounds.top as f32,
        host_mon.bounds.right - input.bounds.left as f32,
        host_mon.bounds.bottom - input.bounds.top as f32,
    );

    let loupe_local =
        HudAvoidanceEngine::compute_selection_loupe_rect(cur_fx, cur_fy, host_local, scale);
    let loupe_w = loupe_local.width();
    let grid_h = (LOUPE_GRID_Y as f32) * LOUPE_ZOOM * scale;
    let outer_r = 12.0 * scale;

    // 0. 双层轻盈自然微投影（1:1 对齐 CaptureRendererMultiMonitor.cpp:133-134）
    if let Ok(sh_outer) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.08)), None)
    } {
        let s1 = rounded_rect(
            rect_f(
                loupe_local.left - 1.2 * scale,
                loupe_local.top + 3.0 * scale,
                loupe_local.right + 1.2 * scale,
                loupe_local.bottom + 6.0 * scale,
            ),
            outer_r + 1.2 * scale,
        );
        unsafe {
            rt.FillRoundedRectangle(&s1, &sh_outer);
        }
    }
    if let Ok(sh_inner) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.14)), None)
    } {
        let s2 = rounded_rect(
            rect_f(
                loupe_local.left,
                loupe_local.top + 1.5 * scale,
                loupe_local.right,
                loupe_local.bottom + 3.0 * scale,
            ),
            outer_r,
        );
        unsafe {
            rt.FillRoundedRectangle(&s2, &sh_inner);
        }
    }

    // 圆角几何裁剪层（确保顶部最近邻网格与底部信息舱完美圆角贴合）
    let mut pushed_clip = false;
    if let Ok(geo) = unsafe {
        gfx.d2d_factory
            .CreateRoundedRectangleGeometry(&rounded_rect(rect_f_to_d2d(loupe_local), outer_r))
    } && let Ok(geo_base) = geo.cast::<ID2D1Geometry>()
        && let Ok(layer) = unsafe { rt.CreateLayer(None) }
    {
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: rect_f_to_d2d(loupe_local),
            geometricMask: std::mem::ManuallyDrop::new(Some(geo_base)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        unsafe {
            rt.PushLayer(&params, &layer);
        }
        pushed_clip = true;
    }

    // 1. 顶部 `27 × 13` 最近邻像素放大区域（纯黑底防边界透空）
    let grid_rect = RectF::new(
        loupe_local.left,
        loupe_local.top,
        loupe_local.right,
        loupe_local.top + grid_h,
    );
    if let Ok(black_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 1.0)), None)
    } {
        unsafe {
            rt.FillRectangle(&rect_f_to_d2d(grid_rect), &black_br);
        }
    }
    if let Some(patch) = build_loupe_patch_bgra(input.frozen, input.bounds, input.cursor_pos) {
        draw_image_nearest_d2d(rt, &patch, grid_rect);
    }

    // 2. 细腻半透明像素网格线 (0.76, 0.80, 0.86, 0.24) + 中心紫晶导光带 + 双层中心框 (2.2 / 1.25)
    let cell_w = loupe_w / (LOUPE_GRID_X as f32);
    let cell_h = grid_h / (LOUPE_GRID_Y as f32);
    if let Ok(grid_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.76, 0.80, 0.86, 0.24)), None)
    } {
        for gx in 0..=LOUPE_GRID_X {
            let x = grid_rect.left + (gx as f32) * cell_w;
            unsafe {
                rt.DrawLine(
                    Vector2 { x, y: grid_rect.top },
                    Vector2 { x, y: grid_rect.bottom },
                    &grid_br,
                    0.75,
                    None,
                );
            }
        }
        for gy in 0..=LOUPE_GRID_Y {
            let y = grid_rect.top + (gy as f32) * cell_h;
            unsafe {
                rt.DrawLine(
                    Vector2 { x: grid_rect.left, y },
                    Vector2 { x: grid_rect.right, y },
                    &grid_br,
                    0.75,
                    None,
                );
            }
        }
    }

    let cx_idx = (LOUPE_GRID_X / 2) as f32;
    let cy_idx = (LOUPE_GRID_Y / 2) as f32;
    let center_x = grid_rect.left + cx_idx * cell_w;
    let center_y = grid_rect.top + cy_idx * cell_h;
    if let Ok(band_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::LOUPE_CROSSHAIR_BAND), None)
    } {
        unsafe {
            rt.FillRectangle(
                &rect_f(grid_rect.left, center_y, center_x, center_y + cell_h),
                &band_br,
            );
            rt.FillRectangle(
                &rect_f(center_x + cell_w, center_y, grid_rect.right, center_y + cell_h),
                &band_br,
            );
            rt.FillRectangle(
                &rect_f(center_x, grid_rect.top, center_x + cell_w, center_y),
                &band_br,
            );
            rt.FillRectangle(
                &rect_f(center_x, center_y + cell_h, center_x + cell_w, grid_rect.bottom),
                &band_br,
            );
        }
    }
    if let Ok(dark_rim) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 1.0)), None)
    } && let Ok(light_rim) =
        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::WHITE), None) }
    {
        let center_rc = rect_f(center_x, center_y, center_x + cell_w, center_y + cell_h);
        unsafe {
            rt.DrawRectangle(&center_rc, &dark_rim, 2.2, None);
            rt.DrawRectangle(&center_rc, &light_rim, 1.25, None);
        }
    }

    // 3. 底部曜石纯黑信息舱 + 上下半区 1px 微晶白缝 (`rgba(1,1,1,0.16)`)
    let info_rect = RectF::new(
        loupe_local.left,
        grid_rect.bottom,
        loupe_local.right,
        loupe_local.bottom,
    );
    if let Ok(info_bg) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::LOUPE_INFO_BG), None)
    } {
        unsafe {
            rt.FillRectangle(&rect_f_to_d2d(info_rect), &info_bg);
        }
    }
    if let Ok(seam_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.16)), None)
    } {
        unsafe {
            rt.DrawLine(
                Vector2 { x: grid_rect.left, y: grid_rect.bottom },
                Vector2 { x: grid_rect.right, y: grid_rect.bottom },
                &seam_br,
                1.0 * scale,
                None,
            );
        }
    }

    let pad_x = 10.0 * scale;
    let inner_l = info_rect.left + pad_x;
    let inner_r = info_rect.right - pad_x;
    let sampled_px = sample_frozen_pixel_bgra(input.frozen, input.bounds, input.cursor_pos);
    let (fmt_tag, fmt_val) = format_loupe_color_entry(sampled_px, input.loupe_color_format);
    let i18n = OverlayI18n::global();
    let is_rtl = i18n.is_rtl();

    // Row 1: 16*s 采样色块 + 14*s/12*s 纯白色值 + 42/34*s 格式微晶胶囊
    let row1_top = info_rect.top + 7.0 * scale;
    let row1_h = 23.0 * scale;
    let swatch_sz = 16.0 * scale;
    let tag_w = if fmt_tag.len() >= 4 { 42.0 } else { 34.0 } * scale;
    let tag_h = 18.0 * scale;
    let swatch_rc = if is_rtl {
        rect_f(
            inner_r - swatch_sz,
            row1_top + (row1_h - swatch_sz) * 0.5,
            inner_r,
            row1_top + (row1_h + swatch_sz) * 0.5,
        )
    } else {
        rect_f(
            inner_l,
            row1_top + (row1_h - swatch_sz) * 0.5,
            inner_l + swatch_sz,
            row1_top + (row1_h + swatch_sz) * 0.5,
        )
    };
    let swatch_col = ColorF::rgb_u8(sampled_px[2], sampled_px[1], sampled_px[0], 1.0);
    if let Ok(sw_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(swatch_col), None) }
        && let Ok(sw_bd) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.42)), None)
        }
    {
        let rr = rounded_rect(swatch_rc, 4.5 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &sw_br);
            rt.DrawRoundedRectangle(&rr, &sw_bd, 1.0 * scale, None);
        }
    }

    let tag_rc = if is_rtl {
        RectF::new(
            inner_l,
            row1_top + (row1_h - tag_h) * 0.5,
            inner_l + tag_w,
            row1_top + (row1_h + tag_h) * 0.5,
        )
    } else {
        RectF::new(
            inner_r - tag_w,
            row1_top + (row1_h - tag_h) * 0.5,
            inner_r,
            row1_top + (row1_h + tag_h) * 0.5,
        )
    };
    if let Ok(tag_bg) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.14)), None)
    } && let Ok(tag_bd) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.28)), None)
    } {
        let rr = rounded_rect(rect_f_to_d2d(tag_rc), 4.5 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &tag_bg);
            rt.DrawRoundedRectangle(&rr, &tag_bd, 0.9 * scale, None);
        }
    }
    let badge_font_px = (12.0 * scale).max(11.8);
    let primary_font_px = (14.0 * scale).max(11.8);
    let mono_opts = TextDrawOptions {
        font_family: Some("Consolas"),
        allow_rtl: false,
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        fmt_tag,
        tag_rc,
        CaptureHudPalette::LOUPE_PRIMARY_TEXT,
        badge_font_px,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &mono_opts,
    );
    let val_rc = if is_rtl {
        RectF::new(
            tag_rc.right + 4.0 * scale,
            row1_top,
            (swatch_rc.left - 7.0 * scale).max(tag_rc.right + 10.0),
            row1_top + row1_h,
        )
    } else {
        RectF::new(
            swatch_rc.right + 7.0 * scale,
            row1_top,
            (tag_rc.left - 4.0 * scale).max(swatch_rc.right + 10.0),
            row1_top + row1_h,
        )
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &fmt_val,
        val_rc,
        CaptureHudPalette::LOUPE_PRIMARY_TEXT,
        if fmt_val.len() > 14 { badge_font_px } else { primary_font_px },
        TextWeight::SemiBold,
        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        &mono_opts,
    );

    // Row 2: 居中精准像素坐标 (px, py)
    let row2_top = row1_top + row1_h + 2.0 * scale;
    let row2_h = 19.0 * scale;
    let coord_str = format!("({}, {})", input.cursor_pos.0, input.cursor_pos.1);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &coord_str,
        RectF::new(inner_l, row2_top, inner_r, row2_top + row2_h),
        CaptureHudPalette::LOUPE_SECONDARY_TEXT,
        badge_font_px,
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        &mono_opts,
    );

    // Row 3: 居中 `[Shift] 切换格式   [C] 复制色值` 或翡翠绿 Mint Toast（自动剥离机器状态前缀）
    let row3_top = row2_top + row2_h + 3.0 * scale;
    let row3_h = 22.0 * scale;
    let footer_rc = RectF::new(
        loupe_local.left + 7.0 * scale,
        row3_top,
        loupe_local.right - 7.0 * scale,
        row3_top + row3_h,
    );
    let now = now_epoch_ms();
    let ui_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        ..Default::default()
    };
    if now < input.loupe_toast_until_ms && !input.loupe_toast_text.is_empty() {
        let cleaned = strip_machine_status_prefix(input.loupe_toast_text);
        let fallback_ok = i18n.tr("已复制到剪贴板", "Copied to clipboard");
        let toast_display = if cleaned.is_empty() {
            fallback_ok.as_str()
        } else {
            cleaned
        };
        if let Ok(bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::MINT_TOAST_BG), None)
        } && let Ok(bd) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::MINT_TOAST_BORDER), None)
        } {
            let rr = rounded_rect(rect_f_to_d2d(footer_rc), 5.0 * scale);
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg);
                rt.DrawRoundedRectangle(&rr, &bd, 0.9 * scale, None);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            toast_display,
            RectF::new(
                footer_rc.left + 4.0 * scale,
                footer_rc.top,
                (footer_rc.right - 4.0 * scale).max(footer_rc.left + 8.0),
                footer_rc.bottom,
            ),
            CaptureHudPalette::MINT_TOAST_TEXT,
            badge_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &ui_opts,
        );
    } else {
        let d1 = i18n.tr("切换格式", "Fmt");
        let d2 = i18n.tr("复制色值", "Copy");
        let k1_meas = measure_hud_text_width(gfx, "Shift", badge_font_px, TextWeight::SemiBold, None);
        let k2_meas = measure_hud_text_width(gfx, "C", badge_font_px, TextWeight::SemiBold, None);
        let k1_w = (34.0 * scale).max(k1_meas + 6.0 * scale);
        let k2_w = (16.0 * scale).max(k2_meas + 4.0 * scale);
        let cap_h = 16.5 * scale;
        let cap_y = row3_top + (row3_h - cap_h) * 0.5;
        let d1_w = measure_hud_text_width(gfx, &d1, badge_font_px, TextWeight::Medium, None);
        let d2_w = measure_hud_text_width(gfx, &d2, badge_font_px, TextWeight::Medium, None);
        let gap_in = 4.5 * scale;
        let gap_group = 10.0 * scale;
        let total_w = k1_w + gap_in + d1_w + gap_group + k2_w + gap_in + d2_w;
        let mut cur_x = loupe_local.left + (loupe_w - total_w) * 0.5;

        let draw_pair = |x_cursor: &mut f32, k_txt: &str, kw: f32, desc: &str, dw: f32| {
            let cap_rc = RectF::from_xywh(*x_cursor, cap_y, kw, cap_h);
            if let Ok(bg) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::LOUPE_KEYCAP_BG), None)
            } {
                unsafe {
                    rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(cap_rc), 3.8 * scale), &bg);
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                k_txt,
                cap_rc,
                CaptureHudPalette::LOUPE_KEYCAP_TEXT,
                badge_font_px,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    wrap: false,
                    allow_rtl: false,
                    ..Default::default()
                },
            );
            *x_cursor += kw + gap_in;
            let desc_rc = RectF::from_xywh(*x_cursor, row3_top, dw + 2.0 * scale, row3_h);
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                desc,
                desc_rc,
                CaptureHudPalette::LOUPE_PRIMARY_TEXT,
                badge_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &ui_opts,
            );
            *x_cursor += dw;
        };
        draw_pair(&mut cur_x, "Shift", k1_w, &d1, d1_w);
        cur_x += gap_group;
        draw_pair(&mut cur_x, "C", k2_w, &d2, d2_w);
    }

    if pushed_clip {
        unsafe {
            rt.PopLayer();
        }
    }

    // 4. 全天候双层微晶外框 (`CaptureHudRimTokens::for_loupe`)
    draw_all_weather_white_rim(
        rt,
        loupe_local,
        outer_r,
        scale,
        &CaptureHudRimTokens::for_loupe(),
        1.0,
    );

    RectF::new(
        loupe_local.left + input.bounds.left as f32,
        loupe_local.top + input.bounds.top as f32,
        loupe_local.right + input.bounds.left as f32,
        loupe_local.bottom + input.bounds.top as f32,
    )
}

fn build_loupe_patch_bgra(
    frozen: Option<&ImageBuf>,
    bounds: RectI,
    cursor: (i32, i32),
) -> Option<ImageBuf> {
    let src = frozen?;
    let mut patch = ImageBuf::new_zeroed(LOUPE_GRID_X as u32, LOUPE_GRID_Y as u32, PixelFormat::Bgra8Straight)?;
    let half_x = LOUPE_GRID_X / 2;
    let half_y = LOUPE_GRID_Y / 2;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let cx = cursor.0 - bounds.left;
    let cy = cursor.1 - bounds.top;

    for dy in 0..LOUPE_GRID_Y {
        let sy = cy - half_y + dy;
        let drow = patch.row_mut(dy as u32);
        for dx in 0..LOUPE_GRID_X {
            let sx = cx - half_x + dx;
            let o = (dx as usize) * 4;
            if sx >= 0 && sy >= 0 && sx < sw && sy < sh {
                let srow = src.row(sy as u32);
                let so = (sx as usize) * 4;
                drow[o..o + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
            } else {
                drow[o..o + 4].copy_from_slice(&[28, 30, 36, 255]);
            }
        }
    }
    Some(patch)
}

fn draw_image_nearest_d2d(rt: &ID2D1RenderTarget, img: &ImageBuf, dst: RectF) {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: img.width(),
        height: img.height(),
    };
    let Ok(bmp): Result<ID2D1Bitmap, _> = (unsafe {
        rt.CreateBitmap(
            size,
            Some(img.as_bytes().as_ptr().cast()),
            img.stride() as u32,
            &props,
        )
    }) else {
        return;
    };
    unsafe {
        rt.DrawBitmap(
            &bmp,
            Some(&rect_f_to_d2d(dst)),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            None,
        );
    }
}

/// 绘制选区实时宽高尺寸徽章（兼容 `visual_snapshot.rs` 签名，底层委托 1:1 `hud_size::draw_size_hud_ex_d2d`）。
pub fn draw_size_hud(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
) -> SizeHudLayout {
    draw_size_hud_with_inline_edit(gfx, rt, input, palette, None)
}

/// 绘制选区实时宽高尺寸徽章（委托 1:1 `hud_size::draw_size_hud_ex_d2d`）。
pub fn draw_size_hud_with_inline_edit(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
    inline_edit: Option<&crate::capture::capture_overlay::SizeInlineEditState>,
) -> SizeHudLayout {
    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let extra = SizeHudRenderContext {
        floating_style: hub.current_floating_style(),
        material: to_graphics_material(snap.surface_material),
        backdrop: None,
        caps: &caps,
        is_size_menu_open: false,
        is_aspect_popup_open: false,
        inline_edit,
        side_bar_rect: RectF::default(),
        active_popup_rect: RectF::default(),
        loupe_hud_rect: RectF::default(),
        shortcut_hint_rect: RectF::default(),
        last_edge: None,
    };
    let (layout, _) = draw_size_hud_ex_d2d(gfx, rt, input, palette, &extra);
    layout
}

/// 将任意 UTF-8 文本作为标准 `CF_UNICODETEXT` 写入 Windows 系统剪贴板（供放大镜 `C` 取色与二维码复制共用）。
pub fn copy_text_to_clipboard(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    if text.is_empty() {
        return false;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loupe_color_formatter_covers_all_8_formats_without_truncation() {
        let px = [246, 130, 59, 255]; // BGRA -> #3B82F6
        assert_eq!(format_loupe_color_entry(px, 0), ("HEX", "#3B82F6".to_string()));
        assert_eq!(format_loupe_color_entry(px, 1), ("RGB", "59, 130, 246".to_string()));
        assert_eq!(format_loupe_color_entry(px, 2).0, "RGBA");
        assert_eq!(format_loupe_color_entry(px, 3), ("0xHEX", "0x3B82F6".to_string()));
        assert_eq!(format_loupe_color_entry(px, 4).0, "HSL");
        assert_eq!(format_loupe_color_entry(px, 5).0, "HSV");
        assert_eq!(format_loupe_color_entry(px, 6).0, "CMYK");
        assert_eq!(format_loupe_color_entry(px, 7).0, "DEC");
    }
}
