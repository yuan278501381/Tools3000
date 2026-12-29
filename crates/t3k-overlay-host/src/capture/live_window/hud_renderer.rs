//! 截图主场景、暗色蒙层开孔、8 向调节手柄、1:1 像素网格放大镜 HUD 与宽高尺寸徽章 (`hud_renderer.rs`)。
//!
//! 1:1 对照 `CaptureRenderer.cpp`、`CaptureRendererHud.cpp` 与 `CaptureRendererSizeHud.cpp`：
//! - 物理画布与选区矩形保持 1:1 物理像素坐标，而放大镜 HUD、尺寸徽章与调节手柄按当前锚点所在监视器的
//!   `effectiveUiScale` 动态缩放并安全钳制至目标监视器工作区；
//! - `27 × 13` 像素网格、`zoom = 8.0` 最近邻放大 + 细腻网格线 + 中心像素框 + 8 色彩格式
//!   (`HEX` / `RGB` / `RGBA` / `HEX_0x` / `HSL` / `HSV` / `CMYK` / `DEC`) + `C` 复制薄荷绿提示 +
//!   `CaptureHudRimTokens::for_loupe()` + `HudAvoidanceEngine::compute_selection_loupe_rect` 多屏自动翻转；
//! - `W × H` 宽高尺寸徽章支持 `px`/`dp`、可选 `(x, y)` 坐标、右侧比例微胶囊与 `SizeMenuPopup`/`AspectRatioPopup` 命中框输出。

use t3k_capture_grab::selection::aspect_ratio_short_label_localized;
use t3k_capture_grab::{AspectRatioPreset, HitArea};
use t3k_capture_markup::expand_canvas::build_default_checkerboard_preview;
use t3k_capture_markup::{
    BeautyShellOptions, MarkupElement, PointI, WatermarkConfig, WatermarkContext,
};
use t3k_graphics::{
    CaptureHudPalette, CaptureHudRimTokens, ColorF, HudAvoidanceEngine, HudObstacle,
    HudObstacleType, HudPlacementConfig, ImageBuf, MonitorWorkArea, PixelFormat, RectF, RectI,
    ThemePalette, VectorIconId, draw_all_weather_white_rim,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_ROUNDED_RECT, ID2D1Bitmap, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;

use crate::capture::capture_overlay::InlineTextEditState;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, TextReplaceSessionState, TranslateSessionState,
};
use crate::capture::markup_d2d::{
    draw_active_inline_text_editor_d2d, draw_beauty_shell_preview_d2d, draw_markup_elements_d2d,
    draw_text_replace_overlay_d2d, draw_watermark_preview_d2d,
};
use crate::native_win::{
    color_to_d2d, draw_image_buf_d2d, draw_themed_text_with_options_d2d, now_epoch_ms,
    rect_f_to_d2d, render_vector_icon_d2d, TextDrawOptions,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

pub const LOUPE_GRID_X: i32 = 27;
pub const LOUPE_GRID_Y: i32 = 13;
pub const LOUPE_ZOOM: f32 = 8.0;
#[allow(dead_code)]
pub const LOUPE_BASE_W: f32 = 216.0;
#[allow(dead_code)]
pub const LOUPE_BASE_H: f32 = 186.0;
pub const LOUPE_FORMAT_COUNT: usize = 8;

/// 尺寸 HUD 徽章与可点击命中区快照（物理虚拟画布坐标系）。
#[derive(Debug, Clone, Copy, Default)]
pub struct SizeHudLayout {
    pub outer_rect: RectF,
    pub body_hit_rect: RectF,
    pub aspect_chip_rect: RectF,
    #[allow(dead_code)]
    pub ui_scale: f32,
}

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

        // 8 向圆润微晶手柄（按选区所属监视器 `effectiveUiScale` 自适应缩放）
        draw_8_selection_handles(
            rt,
            lx,
            ty,
            rx,
            by,
            sel_scale,
            input.hovered_handle,
            palette.accent,
        );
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
    hovered_handle: HitArea,
    accent: ColorF,
) {
    let mx = (lx + rx) * 0.5;
    let my = (ty + by) * 0.5;
    let handles = [
        (HitArea::LT, lx, ty),
        (HitArea::T, mx, ty),
        (HitArea::RT, rx, ty),
        (HitArea::R, rx, my),
        (HitArea::RB, rx, by),
        (HitArea::B, mx, by),
        (HitArea::LB, lx, by),
        (HitArea::L, lx, my),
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
        rt.CreateSolidColorBrush(
            &color_to_d2d(accent.with_alpha(0.96)),
            None,
        )
    }) else {
        return;
    };

    for (area, hx, hy) in handles {
        let is_hovered = hovered_handle == area;
        let half = (if is_hovered { 4.8 } else { 3.8 }) * scale;
        let sh_rc = rounded_rect(
            rect_f(hx - half - 0.8, hy - half + 0.6, hx + half + 0.8, hy + half + 1.6),
            2.4 * scale,
        );
        let rc = rounded_rect(
            rect_f(hx - half, hy - half, hx + half, hy + half),
            2.2 * scale,
        );
        unsafe {
            rt.FillRoundedRectangle(&sh_rc, &shadow_br);
            rt.FillRoundedRectangle(&rc, &fill_br);
            rt.DrawRoundedRectangle(
                &rc,
                if is_hovered { &hover_br } else { &border_br },
                (if is_hovered { 1.8 } else { 1.1 }) * scale,
                None,
            );
        }
    }
}

/// 1:1 像素网格取色放大镜 HUD（`27 × 13` 像素网格、`zoom = 8.0` 最近邻放大、8 色制切换与 `C` 复制提示）。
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

    let loupe_local = HudAvoidanceEngine::compute_selection_loupe_rect(cur_fx, cur_fy, host_local, scale);
    let loupe_w = loupe_local.width();
    let grid_h = (LOUPE_GRID_Y as f32) * LOUPE_ZOOM * scale;
    let outer_r = 12.0 * scale;

    // 1. 柔和外投影
    if let Ok(sh_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.32)), None)
    } {
        let sh = rounded_rect(
            rect_f(
                loupe_local.left - 2.0 * scale,
                loupe_local.top + 2.0 * scale,
                loupe_local.right + 2.0 * scale,
                loupe_local.bottom + 6.0 * scale,
            ),
            outer_r + 2.0 * scale,
        );
        unsafe {
            rt.FillRoundedRectangle(&sh, &sh_br);
        }
    }

    // 2. 顶部 `27 × 13` 最近邻像素放大区域
    let grid_rect = RectF::new(
        loupe_local.left,
        loupe_local.top,
        loupe_local.right,
        loupe_local.top + grid_h,
    );
    if let Some(patch) = build_loupe_patch_bgra(input.frozen, input.bounds, input.cursor_pos) {
        draw_image_nearest_d2d(rt, &patch, grid_rect);
    } else if let Ok(fallback_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.11, 0.13, 0.17, 0.96)), None)
    } {
        unsafe {
            rt.FillRectangle(&rect_f_to_d2d(grid_rect), &fallback_br);
        }
    }

    // 3. 像素网格线 + 中心像素高亮十字框 (`LOUPE_CROSSHAIR_BAND`)
    let cell_w = loupe_w / (LOUPE_GRID_X as f32);
    let cell_h = grid_h / (LOUPE_GRID_Y as f32);
    if let Ok(grid_br) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.14)), None)
    } {
        for gx in 1..LOUPE_GRID_X {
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
        for gy in 1..LOUPE_GRID_Y {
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
            // 十字半透明导光带（四段避开中心像素本体）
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
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.05, 0.08, 0.14, 0.92)), None)
    } && let Ok(light_rim) =
        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::WHITE), None) }
    {
        let center_rc = rect_f(center_x, center_y, center_x + cell_w, center_y + cell_h);
        unsafe {
            rt.DrawRectangle(&center_rc, &dark_rim, 2.0, None);
            rt.DrawRectangle(&center_rc, &light_rim, 1.0, None);
        }
    }

    // 4. 底部深色信息栏 (`LOUPE_INFO_BG`)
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

    let pad_x = 10.0 * scale;
    let inner_l = info_rect.left + pad_x;
    let inner_r = info_rect.right - pad_x;
    let sampled_px = sample_frozen_pixel_bgra(input.frozen, input.bounds, input.cursor_pos);
    let (fmt_tag, fmt_val) = format_loupe_color_entry(sampled_px, input.loupe_color_format);
    let i18n = OverlayI18n::global();
    let is_rtl = i18n.is_rtl();

    // Row 1: 色块 + 色值文本 + 格式胶囊（RTL 镜像）
    let row1_top = info_rect.top + 8.0 * scale;
    let row1_h = 20.0 * scale;
    let swatch_sz = 14.0 * scale;
    let tag_w = if fmt_tag.len() >= 4 { 44.0 } else { 34.0 } * scale;
    let tag_h = 17.0 * scale;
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
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.55)), None)
        }
    {
        let rr = rounded_rect(swatch_rc, 3.5 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &sw_br);
            rt.DrawRoundedRectangle(&rr, &sw_bd, 0.9 * scale, None);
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
    } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(tag_rc), 4.0 * scale), &tag_bg);
        }
    }
    let text_opts = TextDrawOptions {
        font_family: Some("Consolas"),
        allow_rtl: false,
        respect_text_scale: false,
        wrap: false,
        ellipsis: true,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        fmt_tag,
        tag_rc,
        CaptureHudPalette::LOUPE_SECONDARY_TEXT,
        11.8,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &text_opts,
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
        if fmt_val.len() > 13 { 11.8 } else { 12.2 },
        TextWeight::SemiBold,
        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        &text_opts,
    );

    // Row 2: 坐标行
    let row2_top = row1_top + row1_h + 2.0 * scale;
    let row2_h = 18.0 * scale;
    let coord_str = format!("X: {}   Y: {}", input.cursor_pos.0, input.cursor_pos.1);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &coord_str,
        RectF::new(inner_l, row2_top, inner_r, row2_top + row2_h),
        CaptureHudPalette::LOUPE_SECONDARY_TEXT,
        11.8,
        TextWeight::Medium,
        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        &text_opts,
    );

    // Row 3: Mint Toast 复制反馈 或 [C] 复制 / [Shift] 切换格式
    let row3_top = row2_top + row2_h + 4.0 * scale;
    let footer_rc = RectF::new(inner_l, row3_top, inner_r, info_rect.bottom - 7.0 * scale);
    let now = now_epoch_ms();
    if now < input.loupe_toast_until_ms && !input.loupe_toast_text.is_empty() {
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
            input.loupe_toast_text,
            footer_rc,
            CaptureHudPalette::MINT_TOAST_TEXT,
            11.8,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ..Default::default()
            },
        );
    } else {
        let copy_lbl = i18n.tr("取色", "Color");
        let fmt_lbl = i18n.tr("切换格式", "Fmt");
        if is_rtl {
            draw_loupe_keycap_pair(
                gfx,
                rt,
                "C",
                &copy_lbl,
                RectF::new(footer_rc.right - 86.0 * scale, footer_rc.top, footer_rc.right, footer_rc.bottom),
                scale,
                true,
            );
            draw_loupe_keycap_pair(
                gfx,
                rt,
                "Shift",
                &fmt_lbl,
                RectF::new(footer_rc.left, footer_rc.top, footer_rc.right - 90.0 * scale, footer_rc.bottom),
                scale,
                true,
            );
        } else {
            draw_loupe_keycap_pair(
                gfx,
                rt,
                "C",
                &copy_lbl,
                RectF::new(footer_rc.left, footer_rc.top, footer_rc.left + 86.0 * scale, footer_rc.bottom),
                scale,
                false,
            );
            draw_loupe_keycap_pair(
                gfx,
                rt,
                "Shift",
                &fmt_lbl,
                RectF::new(footer_rc.left + 90.0 * scale, footer_rc.top, footer_rc.right, footer_rc.bottom),
                scale,
                false,
            );
        }
    }

    // 5. 全天候双层微晶外框 (`CaptureHudRimTokens::for_loupe`)
    draw_all_weather_white_rim(rt, loupe_local, outer_r, scale, &CaptureHudRimTokens::for_loupe(), 1.0);

    RectF::new(
        loupe_local.left + input.bounds.left as f32,
        loupe_local.top + input.bounds.top as f32,
        loupe_local.right + input.bounds.left as f32,
        loupe_local.bottom + input.bounds.top as f32,
    )
}

fn draw_loupe_keycap_pair(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    key: &str,
    label: &str,
    rect: RectF,
    scale: f32,
    is_rtl: bool,
) {
    let key_w = ((key.len() as f32) * 7.2 + 10.0).max(20.0) * scale;
    let key_rc = if is_rtl {
        RectF::new(rect.right - key_w, rect.top + 1.0, rect.right, rect.bottom - 1.0)
    } else {
        RectF::new(rect.left, rect.top + 1.0, rect.left + key_w, rect.bottom - 1.0)
    };
    if let Ok(bg) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::LOUPE_KEYCAP_BG), None)
    } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(key_rc), 4.0 * scale), &bg);
        }
    }
    let opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        allow_rtl: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        key,
        key_rc,
        CaptureHudPalette::LOUPE_KEYCAP_TEXT,
        11.8,
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        &opts,
    );
    let lbl_rc = if is_rtl {
        RectF::new(rect.left, rect.top, key_rc.left - 4.0 * scale, rect.bottom)
    } else {
        RectF::new(key_rc.right + 4.0 * scale, rect.top, rect.right, rect.bottom)
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        label,
        lbl_rc,
        CaptureHudPalette::LOUPE_SECONDARY_TEXT,
        11.8,
        TextWeight::Medium,
        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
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

/// 绘制选区实时宽高尺寸徽章（兼容 `visual_snapshot.rs` 签名）。
pub fn draw_size_hud(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
) -> SizeHudLayout {
    draw_size_hud_with_inline_edit(gfx, rt, input, palette, None)
}

/// 绘制选区实时宽高尺寸徽章（支持 `SizeInlineEditState` 原地精确尺寸输入态高亮渲染）。
pub fn draw_size_hud_with_inline_edit(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
    inline_edit: Option<&crate::capture::capture_overlay::SizeInlineEditState>,
) -> SizeHudLayout {
    let target_rect = input.sel.or(input.snap_rect);
    let Some(rect_screen) = target_rect else {
        return SizeHudLayout::default();
    };
    if rect_screen.width() < 4 || rect_screen.height() < 4 {
        return SizeHudLayout::default();
    }

    let mon = input.sel_monitor;
    let scale = mon.dpi_scale.clamp(0.85, 6.0);
    let i18n = OverlayI18n::global();
    let is_rtl = i18n.is_rtl();

    let raw_w = rect_screen.width();
    let raw_h = rect_screen.height();
    let (disp_w, disp_h) = if input.size_unit_dp {
        (
            ((raw_w as f32) / scale).round() as i32,
            ((raw_h as f32) / scale).round() as i32,
        )
    } else {
        (raw_w, raw_h)
    };
    let is_inline_editing = inline_edit.is_some_and(|e| e.active);
    let size_text = if let Some(ed) = inline_edit.filter(|e| e.active) {
        let w_disp = if ed.width_buf.is_empty() { "_" } else { ed.width_buf.as_str() };
        let h_disp = if ed.height_buf.is_empty() { "_" } else { ed.height_buf.as_str() };
        if ed.editing_height {
            format!("{w_disp} × [{h_disp}]")
        } else {
            format!("[{w_disp}] × {h_disp}")
        }
    } else {
        format!("{} × {}", disp_w, disp_h)
    };
    let unit_text = if input.show_unit_in_hud {
        if input.size_unit_dp { "dp" } else { "px" }
    } else {
        ""
    };
    let pos_text = if input.show_pos_in_hud {
        format!("{}, {}", rect_screen.left, rect_screen.top)
    } else {
        String::new()
    };

    let ratio_label = if input.aspect_ratio != AspectRatioPreset::Free {
        aspect_ratio_short_label_localized(input.aspect_ratio, &i18n.tr("自由比例", "Free"))
    } else {
        i18n.tr("比例", "Ratio")
    };

    let pad_x = 10.0 * scale;
    let icon_sz = 14.0 * scale;
    let pos_w = if pos_text.is_empty() {
        0.0
    } else {
        (pos_text.len() as f32 * 6.8 + 14.0) * scale
    };
    let main_w = (size_text.chars().count() as f32 * 8.2 + 8.0) * scale;
    let unit_w = if unit_text.is_empty() {
        0.0
    } else {
        22.0 * scale
    };
    let chip_w = (ratio_label.chars().count() as f32 * 9.5 + 24.0).max(52.0) * scale;
    let extra_w = (if input.corner_radius > 0.5 { 44.0 * scale } else { 0.0 })
        + (if input.beauty_shell.enabled { 44.0 * scale } else { 0.0 });
    let hud_w = (pad_x * 2.0 + icon_sz + 8.0 * scale + pos_w + main_w + unit_w + chip_w + extra_w + 10.0 * scale)
        .max(140.0 * scale);
    let hud_h = 34.0 * scale;

    let mut obstacles = Vec::new();
    if input.primary_toolbar_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            input.primary_toolbar_rect,
            HudObstacleType::PrimaryToolbar,
        ));
    }
    if input.secondary_toolbar_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            input.secondary_toolbar_rect,
            HudObstacleType::SecondaryToolbar,
        ));
    }
    let placed = HudAvoidanceEngine::solve_placement(
        rect_screen.to_rect_f(),
        hud_w,
        hud_h,
        mon.bounds,
        &obstacles,
        &HudPlacementConfig::default(),
        scale,
        None,
    );

    let outer_screen = placed.rect;
    let local = RectF::new(
        outer_screen.left - input.bounds.left as f32,
        outer_screen.top - input.bounds.top as f32,
        outer_screen.right - input.bounds.left as f32,
        outer_screen.bottom - input.bounds.top as f32,
    );
    let r = 10.0 * scale;
    let bg_col = if palette.is_dark {
        palette.panel_bg
    } else {
        CaptureHudPalette::SIZE_HUD_BG
    };
    let bd_col = if is_inline_editing {
        palette.accent
    } else if palette.is_dark {
        palette.panel_border
    } else {
        CaptureHudPalette::SIZE_HUD_BORDER
    };
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) }
        && let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bd_col), None) }
    {
        let rr = D2D1_ROUNDED_RECT {
            rect: rect_f_to_d2d(local),
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, if is_inline_editing { 1.6 } else { 1.0 }, None);
        }
    }

    let cy = (local.top + local.bottom) * 0.5;
    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        allow_rtl: false,
        ..Default::default()
    };
    let chip_local = if is_rtl {
        let mut cur_r = local.right - pad_x;
        let slot_sz = icon_sz / t3k_graphics::ICON_OPTICAL_VIEWPORT_RATIO;
        let icx = cur_r - icon_sz * 0.5;
        render_vector_icon_d2d(
            gfx,
            rt,
            VectorIconId::PropAspectRatio,
            RectF::from_xywh(icx - slot_sz * 0.5, cy - slot_sz * 0.5, slot_sz, slot_sz),
            palette.accent,
            None,
        );
        cur_r -= icon_sz + 6.0 * scale;
        if !pos_text.is_empty() {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &pos_text,
                RectF::new(cur_r - pos_w + 6.0 * scale, local.top, cur_r, local.bottom),
                palette.secondary_text,
                11.8,
                TextWeight::Medium,
                TextAlign::Trailing,
                TextParaAlign::Center,
                &text_opts,
            );
            cur_r -= pos_w;
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &size_text,
            RectF::new(cur_r - main_w, local.top, cur_r, local.bottom),
            palette.primary_text,
            12.5,
            TextWeight::SemiBold,
            TextAlign::Trailing,
            TextParaAlign::Center,
            &text_opts,
        );
        cur_r -= main_w;
        if !unit_text.is_empty() {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                unit_text,
                RectF::new(cur_r - unit_w, local.top, cur_r, local.bottom),
                palette.accent_text,
                11.8,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &text_opts,
            );
        }
        RectF::new(
            local.left + pad_x,
            local.top + 5.0 * scale,
            local.left + pad_x + chip_w,
            local.bottom - 5.0 * scale,
        )
    } else {
        let mut cur_x = local.left + pad_x;
        let slot_sz = icon_sz / t3k_graphics::ICON_OPTICAL_VIEWPORT_RATIO;
        let icx = cur_x + icon_sz * 0.5;
        render_vector_icon_d2d(
            gfx,
            rt,
            VectorIconId::PropAspectRatio,
            RectF::from_xywh(icx - slot_sz * 0.5, cy - slot_sz * 0.5, slot_sz, slot_sz),
            palette.accent,
            None,
        );
        cur_x += icon_sz + 6.0 * scale;
        if !pos_text.is_empty() {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &pos_text,
                RectF::new(cur_x, local.top, cur_x + pos_w - 6.0 * scale, local.bottom),
                palette.secondary_text,
                11.8,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &text_opts,
            );
            cur_x += pos_w;
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &size_text,
            RectF::new(cur_x, local.top, cur_x + main_w, local.bottom),
            palette.primary_text,
            12.5,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        cur_x += main_w;
        if !unit_text.is_empty() {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                unit_text,
                RectF::new(cur_x, local.top, cur_x + unit_w, local.bottom),
                palette.accent_text,
                11.8,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &text_opts,
            );
        }
        RectF::new(
            local.right - pad_x - chip_w,
            local.top + 5.0 * scale,
            local.right - pad_x,
            local.bottom - 5.0 * scale,
        )
    };
    let chip_bg = if input.aspect_ratio != AspectRatioPreset::Free {
        palette.accent_soft_bg
    } else {
        palette.chip_bg
    };
    let chip_bd = if input.aspect_ratio != AspectRatioPreset::Free {
        palette.accent_border
    } else {
        palette.chip_border
    };
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(chip_bg), None) }
        && let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(chip_bd), None) }
    {
        let rr = rounded_rect(rect_f_to_d2d(chip_local), 6.0 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, 0.9, None);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &ratio_label,
        chip_local,
        if input.aspect_ratio != AspectRatioPreset::Free {
            palette.accent_text
        } else {
            palette.chip_text
        },
        11.8,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );

    let chip_screen = RectF::new(
        chip_local.left + input.bounds.left as f32,
        chip_local.top + input.bounds.top as f32,
        chip_local.right + input.bounds.left as f32,
        chip_local.bottom + input.bounds.top as f32,
    );
    let body_screen = if is_rtl {
        RectF::new(
            chip_screen.right + 2.0,
            outer_screen.top,
            outer_screen.right,
            outer_screen.bottom,
        )
    } else {
        RectF::new(
            outer_screen.left,
            outer_screen.top,
            chip_screen.left - 2.0,
            outer_screen.bottom,
        )
    };

    SizeHudLayout {
        outer_rect: outer_screen,
        body_hit_rect: body_screen,
        aspect_chip_rect: chip_screen,
        ui_scale: scale,
    }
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
