// ─────────────────────────────────────────────────────────────────────────────
// features/layout_editor/win_render.rs — Direct2D / DirectWrite 分层透明渲染表面与绘制逻辑
// ─────────────────────────────────────────────────────────────────────────────

use super::state::canvas_render_order;
use super::win_host::{ActiveDrag, DockButtonId, EditorSession};
use crate::core::config::ZoneLayoutType;
use crate::core::constants::{FONT_MONO_FAMILY, FONT_UI_FALLBACK, FONT_UI_FAMILY};
use crate::core::geometry::{clamp_finite_f32, RectI};
use crate::core::i18n::{UiKey, WindowKitLanguage};
use crate::core::win_utils::to_wide;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;
use windows::core::{Interface, PCWSTR};
use windows::Foundation::Numerics::Vector2 as D2D_POINT_2F;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DASH, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

#[inline]
fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

#[inline]
fn rgb_a(rgb: [f32; 3], a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a,
    }
}

#[inline]
fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

#[inline]
fn rounded_rect(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

pub(super) fn measure_dwrite_text_width(
    factory: &IDWriteFactory,
    text: &str,
    format: &IDWriteTextFormat,
) -> Option<f32> {
    if text.is_empty() {
        return Some(0.0);
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let layout = factory
            .CreateTextLayout(&wide, format, 4096.0, 256.0)
            .ok()?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics).ok()?;
        Some(metrics.widthIncludingTrailingWhitespace.max(metrics.width))
    }
}

pub(super) struct EditorGraphics {
    pub(super) d2d_factory: ID2D1Factory,
    pub(super) dwrite_factory: IDWriteFactory,
}

impl EditorGraphics {
    pub(super) fn new() -> Result<Self, String> {
        unsafe {
            let options = D2D1_FACTORY_OPTIONS::default();
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&options))
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;
            Ok(Self {
                d2d_factory,
                dwrite_factory,
            })
        }
    }

    fn create_dc_target(&self) -> Result<ID2D1DCRenderTarget, String> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: Default::default(),
        };
        unsafe {
            self.d2d_factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))
        }
    }

    fn resolve_ui_font_family_for_lang(&self, lang: WindowKitLanguage) -> &'static str {
        static CACHED: [OnceLock<&'static str>; 16] = [const { OnceLock::new() }; 16];
        let slot = lang as usize;
        CACHED[slot].get_or_init(|| {
            let preferred = lang.preferred_font_family();
            let candidates = [preferred, FONT_UI_FAMILY, "Segoe UI", FONT_UI_FALLBACK];
            if let Ok(Some(col)) = unsafe {
                let mut col = None;
                self.dwrite_factory
                    .GetSystemFontCollection(&mut col, false)
                    .map(|()| col)
            } {
                for &fam in &candidates {
                    let wide = to_wide(fam);
                    let mut idx = 0u32;
                    let mut exists = windows::core::BOOL(0);
                    if unsafe {
                        col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
                            .is_ok()
                    } && exists.as_bool()
                    {
                        return fam;
                    }
                }
            }
            preferred
        })
    }

    fn resolve_mono_font_family(&self) -> &'static str {
        static CACHED: OnceLock<&'static str> = OnceLock::new();
        CACHED.get_or_init(|| {
            let candidates = [FONT_MONO_FAMILY, "Cascadia Code", "Consolas"];
            if let Ok(Some(col)) = unsafe {
                let mut col = None;
                self.dwrite_factory
                    .GetSystemFontCollection(&mut col, false)
                    .map(|()| col)
            } {
                for &fam in &candidates {
                    let wide = to_wide(fam);
                    let mut idx = 0u32;
                    let mut exists = windows::core::BOOL(0);
                    if unsafe {
                        col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
                            .is_ok()
                    } && exists.as_bool()
                    {
                        return fam;
                    }
                }
            }
            "Consolas"
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn create_text_format_ex(
        &self,
        family: &str,
        locale_tag: &str,
        size_dip: f32,
        bold: bool,
        semi_bold: bool,
        centered: bool,
        rtl: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let fam = to_wide(family);
        let locale = to_wide(locale_tag);
        let weight = if bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else if semi_bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_MEDIUM
        };
        let safe_size = if size_dip.is_finite() {
            size_dip.max(12.0)
        } else {
            12.0
        };
        unsafe {
            let fmt = self
                .dwrite_factory
                .CreateTextFormat(
                    PCWSTR(fam.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    safe_size,
                    PCWSTR(locale.as_ptr()),
                )
                .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if rtl {
                let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            }
            let _ = fmt.SetTextAlignment(if centered {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let _ = fmt.SetParagraphAlignment(if centered {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            });
            Ok(fmt)
        }
    }

    fn ui_text_format_for_lang(
        &self,
        lang: WindowKitLanguage,
        size_dip: f32,
        bold: bool,
        centered: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let fam = self.resolve_ui_font_family_for_lang(lang);
        let locale = lang.dwrite_locale();
        let rtl = lang.is_rtl();
        self.create_text_format_ex(fam, locale, size_dip, bold, !bold, centered, rtl)
            .or_else(|_| {
                self.create_text_format_ex("Segoe UI", locale, size_dip, bold, !bold, centered, rtl)
            })
    }

    fn mono_text_format_for_lang(
        &self,
        lang: WindowKitLanguage,
        size_dip: f32,
        bold: bool,
        centered: bool,
        rtl: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let fam = self.resolve_mono_font_family();
        let locale = lang.dwrite_locale();
        self.create_text_format_ex(fam, locale, size_dip, bold, false, centered, rtl)
            .or_else(|_| {
                self.create_text_format_ex("Consolas", locale, size_dip, bold, false, centered, rtl)
            })
    }
}

pub(super) struct EditorRenderCache {
    num_fmt: Option<IDWriteTextFormat>,
    px_fmt: Option<IDWriteTextFormat>,
    slicer_pct_fmt: Option<IDWriteTextFormat>,
    slicer_sub_fmt: Option<IDWriteTextFormat>,
    pub(super) dock_fmt: Option<IDWriteTextFormat>,
    pub(super) dock_bold_fmt: Option<IDWriteTextFormat>,
    hint_fmt: Option<IDWriteTextFormat>,
    tag_fmt: Option<IDWriteTextFormat>,
    dashed_style: Option<ID2D1StrokeStyle>,
    round_cap_style: Option<ID2D1StrokeStyle>,
    b_scrim: ID2D1SolidColorBrush,
    b_cyan: ID2D1SolidColorBrush,
    b_accent_hover: ID2D1SolidColorBrush,
    b_divider_idle: ID2D1SolidColorBrush,
    b_soft_shadow: ID2D1SolidColorBrush,
    b_real_outline: ID2D1SolidColorBrush,
    b_real_tag_bg: ID2D1SolidColorBrush,
    b_idle_fill: ID2D1SolidColorBrush,
    b_sel_fill: ID2D1SolidColorBrush,
    b_grid_idle_stroke: ID2D1SolidColorBrush,
    b_idle_stroke: ID2D1SolidColorBrush,
    b_accent: ID2D1SolidColorBrush,
    b_accent_glow: ID2D1SolidColorBrush,
    b_card_bg: ID2D1SolidColorBrush,
    b_card_border: ID2D1SolidColorBrush,
    b_text: ID2D1SolidColorBrush,
    b_muted: ID2D1SolidColorBrush,
    b_white: ID2D1SolidColorBrush,
    b_dark_ink: ID2D1SolidColorBrush,
    b_dock_shadow: ID2D1SolidColorBrush,
    b_btn_hover: ID2D1SolidColorBrush,
    b_btn_active: ID2D1SolidColorBrush,
}

impl EditorRenderCache {
    pub(super) fn new(
        gfx: &EditorGraphics,
        dc_rt: &ID2D1DCRenderTarget,
        scale: f32,
        dark: bool,
        accent: [f32; 3],
        lang: WindowKitLanguage,
    ) -> Result<Self, String> {
        let rt: ID2D1RenderTarget = dc_rt
            .cast()
            .map_err(|e| format!("cast render target for cache failed: {e}"))?;
        let s = scale.max(1.0);

        let dash_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            dashStyle: D2D1_DASH_STYLE_DASH,
            ..Default::default()
        };
        let round_cap_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            ..Default::default()
        };

        let scrim = if dark {
            rgba(0.03, 0.05, 0.09, 0.14)
        } else {
            rgba(0.05, 0.08, 0.14, 0.06)
        };
        let snap_cyan = rgba(0.02, 0.78, 0.90, 0.96);
        let accent_hover = rgba(
            (accent[0] + (1.0 - accent[0]) * 0.18).min(1.0),
            (accent[1] + (1.0 - accent[1]) * 0.18).min(1.0),
            (accent[2] + (1.0 - accent[2]) * 0.18).min(1.0),
            0.98,
        );
        let divider_idle_fill = rgb_a(accent, if dark { 0.24 } else { 0.20 });
        let soft_shadow_col = rgba(0.0, 0.0, 0.0, 0.24);
        let real_win_outline = rgba(0.02, 0.78, 0.90, 0.24);
        let real_win_tag_bg = rgba(0.06, 0.09, 0.14, 0.60);
        let zone_idle_fill = if dark {
            rgba(0.08, 0.11, 0.17, 0.44)
        } else {
            rgba(0.98, 0.985, 0.995, 0.58)
        };
        let zone_sel_fill = rgb_a(accent, 0.22);
        let zone_grid_idle_stroke = rgb_a(accent, if dark { 0.44 } else { 0.38 });
        let zone_idle_stroke = rgb_a(accent, if dark { 0.72 } else { 0.66 });
        let accent_solid = rgb_a(accent, 0.95);
        let accent_glow = rgb_a(accent, 0.24);
        let card_bg = if dark {
            rgba(0.08, 0.10, 0.15, 0.92)
        } else {
            rgba(0.99, 0.99, 1.0, 0.94)
        };
        let card_border = if dark {
            rgba(1.0, 1.0, 1.0, 0.18)
        } else {
            rgba(0.08, 0.12, 0.20, 0.16)
        };
        let text_main = if dark {
            rgba(0.96, 0.98, 1.0, 0.96)
        } else {
            rgba(0.08, 0.11, 0.18, 0.95)
        };
        let text_muted = if dark {
            rgba(0.75, 0.82, 0.92, 0.88)
        } else {
            rgba(0.28, 0.35, 0.46, 0.88)
        };
        let white = rgba(1.0, 1.0, 1.0, 0.98);
        let dark_ink = rgba(0.03, 0.06, 0.10, 0.98);
        let dock_shadow = rgba(0.0, 0.0, 0.0, 0.28);
        let btn_hover_bg = if dark {
            rgba(1.0, 1.0, 1.0, 0.12)
        } else {
            rgba(0.08, 0.12, 0.20, 0.08)
        };
        let btn_active_bg = rgb_a(accent, 0.22);

        unsafe {
            let brush = |c| {
                rt.CreateSolidColorBrush(&c, None)
                    .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))
            };
            Ok(Self {
                num_fmt: gfx.ui_text_format_for_lang(lang, 20.0 * s, true, true).ok(),
                px_fmt: gfx
                    .mono_text_format_for_lang(lang, 12.5 * s, false, true, false)
                    .ok(),
                slicer_pct_fmt: gfx
                    .mono_text_format_for_lang(lang, 12.5 * s, true, true, false)
                    .ok(),
                slicer_sub_fmt: gfx
                    .mono_text_format_for_lang(lang, 12.0 * s, false, true, false)
                    .ok(),
                dock_fmt: gfx.ui_text_format_for_lang(lang, 12.5 * s, false, true).ok(),
                dock_bold_fmt: gfx.ui_text_format_for_lang(lang, 12.5 * s, true, true).ok(),
                hint_fmt: gfx.ui_text_format_for_lang(lang, 12.0 * s, false, true).ok(),
                tag_fmt: gfx
                    .mono_text_format_for_lang(lang, 12.0 * s, false, false, lang.is_rtl())
                    .ok(),
                dashed_style: gfx.d2d_factory.CreateStrokeStyle(&dash_props, None).ok(),
                round_cap_style: gfx.d2d_factory.CreateStrokeStyle(&round_cap_props, None).ok(),
                b_scrim: brush(scrim)?,
                b_cyan: brush(snap_cyan)?,
                b_accent_hover: brush(accent_hover)?,
                b_divider_idle: brush(divider_idle_fill)?,
                b_soft_shadow: brush(soft_shadow_col)?,
                b_real_outline: brush(real_win_outline)?,
                b_real_tag_bg: brush(real_win_tag_bg)?,
                b_idle_fill: brush(zone_idle_fill)?,
                b_sel_fill: brush(zone_sel_fill)?,
                b_grid_idle_stroke: brush(zone_grid_idle_stroke)?,
                b_idle_stroke: brush(zone_idle_stroke)?,
                b_accent: brush(accent_solid)?,
                b_accent_glow: brush(accent_glow)?,
                b_card_bg: brush(card_bg)?,
                b_card_border: brush(card_border)?,
                b_text: brush(text_main)?,
                b_muted: brush(text_muted)?,
                b_white: brush(white)?,
                b_dark_ink: brush(dark_ink)?,
                b_dock_shadow: brush(dock_shadow)?,
                b_btn_hover: brush(btn_hover_bg)?,
                b_btn_active: brush(btn_active_bg)?,
            })
        }
    }
}

pub(super) struct EditorSurface {
    width: i32,
    height: i32,
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    dc_rt: ID2D1DCRenderTarget,
    pub(super) dwrite_factory: IDWriteFactory,
    pub(super) cache: EditorRenderCache,
}

impl EditorSurface {
    pub(super) fn new(
        gfx: &EditorGraphics,
        width: i32,
        height: i32,
        scale: f32,
        dark: bool,
        accent: [f32; 3],
        lang: WindowKitLanguage,
    ) -> Result<Self, String> {
        if width <= 0 || height <= 0 {
            return Err("invalid surface dimensions".to_string());
        }
        let dc_rt = gfx.create_dc_target()?;
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err("CreateCompatibleDC failed".to_string());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = match CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) => bmp,
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    return Err(format!("CreateDIBSection failed: {e}"));
                }
            };
            let old_obj = SelectObject(mem_dc, dib.into());
            let bind_rc = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            if let Err(e) = dc_rt.BindDC(mem_dc, &bind_rc) {
                SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(dib.into());
                let _ = DeleteDC(mem_dc);
                return Err(format!("BindDC failed: {e}"));
            }
            let cache = match EditorRenderCache::new(gfx, &dc_rt, scale, dark, accent, lang) {
                Ok(c) => c,
                Err(e) => {
                    SelectObject(mem_dc, old_obj);
                    let _ = DeleteObject(dib.into());
                    let _ = DeleteDC(mem_dc);
                    return Err(e);
                }
            };
            Ok(Self {
                width,
                height,
                mem_dc,
                dib,
                old_obj,
                dc_rt,
                dwrite_factory: gfx.dwrite_factory.clone(),
                cache,
            })
        }
    }

    pub(super) fn render<F>(&self, hwnd: HWND, screen_x: i32, screen_y: i32, draw_fn: F) -> Result<(), String>
    where
        F: FnOnce(&ID2D1RenderTarget, &EditorRenderCache),
    {
        unsafe {
            let rt: ID2D1RenderTarget = self
                .dc_rt
                .cast()
                .map_err(|e| format!("cast render target failed: {e}"))?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            draw_fn(&rt, &self.cache);
            rt.EndDraw(None, None)
                .map_err(|e| format!("EndDraw failed: {e}"))?;

            let dst_pt = POINT {
                x: screen_x,
                y: screen_y,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&sz),
                Some(self.mem_dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow failed: {e}"))
        }
    }
}

impl Drop for EditorSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                let _ = DeleteObject(self.dib.into());
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. 纯数据布局编辑模型、智能磁吸引擎与「一键捕获当前窗口」算法（100% 可单测）
// ─────────────────────────────────────────────────────────────────────────────

impl EditorSession {
    pub(super) fn render(&self) {
        let work = self.monitor.work_rect;
        let w = self.work_w() as f32;
        let h = self.work_h() as f32;
        let s = self.scale();
        let zones = self.resolved_zones();
        let dividers = self.compute_grid_dividers();

        let _ = self.surface.render(self.hwnd, work.left, work.top, |rt, rc| unsafe {
            let num_fmt = &rc.num_fmt;
            let px_fmt = &rc.px_fmt;
            let slicer_pct_fmt = &rc.slicer_pct_fmt;
            let slicer_sub_fmt = &rc.slicer_sub_fmt;
            let dock_fmt = &rc.dock_fmt;
            let dock_bold_fmt = &rc.dock_bold_fmt;
            let hint_fmt = &rc.hint_fmt;
            let tag_fmt = &rc.tag_fmt;
            let dashed_style = &rc.dashed_style;
            let round_cap_style = &rc.round_cap_style;

            // 1. 极轻柔全局透视幕布（复刻 FancyZones 图 6/12 通透质感，底层软件窗口保持清晰明亮）
            rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &rc.b_scrim);

            // 全部复用预构建笔刷（仅轻量 COM AddRef，单帧 0 笔刷/字体对象新建，144Hz 丝滑重绘）
            let b_cyan = rc.b_cyan.clone();
            let b_accent_hover = rc.b_accent_hover.clone();
            let b_divider_idle = rc.b_divider_idle.clone();
            let b_soft_shadow = rc.b_soft_shadow.clone();
            let b_real_outline = rc.b_real_outline.clone();
            let b_real_tag_bg = rc.b_real_tag_bg.clone();
            let b_idle_fill = rc.b_idle_fill.clone();
            let b_sel_fill = rc.b_sel_fill.clone();
            let b_grid_idle_stroke = rc.b_grid_idle_stroke.clone();
            let b_idle_stroke = rc.b_idle_stroke.clone();
            let b_accent = rc.b_accent.clone();
            let b_accent_glow = rc.b_accent_glow.clone();
            let b_card_bg = rc.b_card_bg.clone();
            let b_card_border = rc.b_card_border.clone();
            let b_text = rc.b_text.clone();
            let b_muted = rc.b_muted.clone();
            let b_white = rc.b_white.clone();
            let b_dark_ink = &rc.b_dark_ink;
            let b_dock_shadow = &rc.b_dock_shadow;
            let b_btn_hover = &rc.b_btn_hover;
            let b_btn_active = &rc.b_btn_active;

            // 2. 底层真实桌面窗口的极淡磁吸参考轮廓 + 进程水印（不挡视线，直观标明可磁吸边缘）
            for rw in self.real_windows.iter().take(8) {
                if rw.is_maximized {
                    continue;
                }
                let lr = self.local_rect(rw.rect);
                let rf = rect_f(
                    lr.left as f32 + 1.0,
                    lr.top as f32 + 1.0,
                    lr.right as f32 - 1.0,
                    lr.bottom as f32 - 1.0,
                );
                rt.DrawRectangle(&rf, &b_real_outline, 1.2 * s, dashed_style.as_ref());
                if let Some(fmt) = &tag_fmt
                    && !rw.process_name.is_empty() && lr.width() > 140 {
                        let measured_tw = measure_dwrite_text_width(
                            &self.surface.dwrite_factory,
                            &rw.process_name,
                            fmt,
                        )
                        .unwrap_or_else(|| rw.process_name.chars().count() as f32 * 7.2 * s);
                        let tw = (measured_tw + 14.0 * s)
                            .min((lr.width() as f32 - 16.0).max(40.0));
                        let th = 19.0 * s;
                        let tr = rect_f(rf.left + 6.0 * s, rf.top + 6.0 * s, rf.left + 6.0 * s + tw, rf.top + 6.0 * s + th);
                        rt.FillRoundedRectangle(&rounded_rect(tr, 4.0 * s), &b_real_tag_bg);
                        let wide = to_wide(&rw.process_name);
                        let text_box = rect_f(tr.left + 6.0 * s, tr.top + 1.0 * s, tr.right - 4.0 * s, tr.bottom);
                        rt.DrawText(
                            &wide[..wide.len().saturating_sub(1)],
                            fmt,
                            &text_box,
                            &b_white,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
            }

            // 3. 绘制所有分区（1:1 真实物理尺寸 + 中央编号 + 真实像素 W x H px 与百分比）
            // Grid 模式对齐原版 GridZone.xaml 的精致小圆角 (5*s)，与等宽实心分割线严丝合缝
            let is_grid_mode = self.state.mode == ZoneLayoutType::Grid;
            let radius = if is_grid_mode { 5.0 * s } else { 10.0 * s };
            let marquee_rect = if let Some(ActiveDrag::GridMarquee {
                start_x,
                start_y,
                cur_x,
                cur_y,
                ..
            }) = &self.drag
            {
                if (cur_x - start_x).abs().max((cur_y - start_y).abs()) >= 14 {
                    Some(RectI::new(
                        (*start_x).min(*cur_x),
                        (*start_y).min(*cur_y),
                        (*start_x).max(*cur_x),
                        (*start_y).max(*cur_y),
                    ))
                } else {
                    None
                }
            } else {
                None
            };

            let mut marquee_hit_count = 0usize;
            // Canvas 模式全画面严格单一激活焦点：拖拽锁定拖拽区，否则以当前鼠标所在区为准，
            // 仅鼠标离开全部区域时回退至键盘选中区；且将唯一激活区置顶（最后绘制），杜绝双区高亮与边框叠压！
            let active_canvas_zone = self.active_canvas_zone();
            let draw_order: Vec<usize> = if is_grid_mode {
                (0..zones.len()).collect()
            } else {
                canvas_render_order(zones.len(), active_canvas_zone)
            };

            for &zi in &draw_order {
                let z = &zones[zi];
                let lr = self.local_rect(z.rect);
                let rf = rect_f(
                    lr.left as f32 + 1.0,
                    lr.top as f32 + 1.0,
                    lr.right as f32 - 1.0,
                    lr.bottom as f32 - 1.0,
                );
                let rr = rounded_rect(rf, radius);

                let in_marquee = marquee_rect
                    .map(|mr| lr.intersect(&mr).is_some())
                    .unwrap_or(false);
                if in_marquee {
                    marquee_hit_count += 1;
                }
                // Grid 模式：仅按住左键框选合并 (in_marquee) 时高亮待合并分区；
                // Canvas 模式：全屏任意时刻至多仅 active_canvas_zone 这 1 个区域激活高亮并显示 8 向缩放手柄！
                let is_sel = if is_grid_mode {
                    in_marquee
                } else {
                    active_canvas_zone == Some(z.index)
                };

                let fill_brush = if is_sel {
                    &b_sel_fill
                } else {
                    &b_idle_fill
                };
                rt.FillRoundedRectangle(&rr, fill_brush);
                if is_sel {
                    rt.DrawRoundedRectangle(&rr, &b_accent_glow, 5.5 * s, None);
                    rt.DrawRoundedRectangle(&rr, &b_accent, 2.2 * s, None);
                } else if is_grid_mode {
                    rt.DrawRoundedRectangle(&rr, &b_grid_idle_stroke, 1.0 * s, None);
                } else {
                    rt.DrawRoundedRectangle(&rr, &b_idle_stroke, 1.4 * s, None);
                }

                // 中央编号圆形徽章 + 下方实时物理像素尺寸与百分比
                let cx = (rf.left + rf.right) * 0.5;
                let cy = (rf.top + rf.bottom) * 0.5;
                let pill_r = 20.0 * s;
                let badge_cy = cy - 12.0 * s;
                let pr = rect_f(cx - pill_r, badge_cy - pill_r, cx + pill_r, badge_cy + pill_r);
                let prr = rounded_rect(pr, pill_r);
                rt.FillRoundedRectangle(&prr, if is_sel { &b_accent } else { &b_card_bg });
                rt.DrawRoundedRectangle(&prr, if is_sel { &b_accent } else { &b_card_border }, 1.5 * s, None);

                if let Some(fmt) = &num_fmt {
                    let num_w = to_wide(&(z.index + 1).to_string());
                    rt.DrawText(
                        &num_w[..num_w.len().saturating_sub(1)],
                        fmt,
                        &pr,
                        if is_sel { &b_white } else { &b_text },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                if let Some(fmt) = &px_fmt {
                    let pct_w = ((z.rect.width() as f64 / w as f64) * 100.0).round() as i32;
                    let pct_h = ((z.rect.height() as f64 / h as f64) * 100.0).round() as i32;
                    let info_str = format!(
                        "{} x {} px  ({}% x {}%)",
                        z.rect.width(),
                        z.rect.height(),
                        pct_w,
                        pct_h
                    );
                    let iw = ((info_str.len() as f32 * 7.6 + 22.0) * s).min((rf.right - rf.left - 12.0 * s).max(80.0));
                    let ih = 24.0 * s;
                    let ir = rect_f(cx - iw * 0.5, badge_cy + pill_r + 8.0 * s, cx + iw * 0.5, badge_cy + pill_r + 8.0 * s + ih);
                    if ir.bottom < rf.bottom - 4.0 * s {
                        rt.FillRoundedRectangle(&rounded_rect(ir, 6.0 * s), &b_card_bg);
                        rt.DrawRoundedRectangle(&rounded_rect(ir, 6.0 * s), &b_card_border, 1.0 * s, None);
                        let wide = to_wide(&info_str);
                        rt.DrawText(
                            &wide[..wide.len().saturating_sub(1)],
                            fmt,
                            &ir,
                            &b_text,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }

                // Canvas 模式下：右上角快捷关闭圆钮（图 6/7）+ 仅当前唯一激活区绘制 8 向缩放控制手柄
                if self.state.mode == ZoneLayoutType::Canvas {
                    if self.state.canvas_zones.len() > 1 {
                        let btn_sz = 24.0 * s;
                        let pad = 8.0 * s;
                        if (rf.right - rf.left) >= btn_sz * 2.0 + pad && (rf.bottom - rf.top) >= btn_sz * 2.0 + pad {
                            let xr = rect_f(rf.right - pad - btn_sz, rf.top + pad, rf.right - pad, rf.top + pad + btn_sz);
                            rt.FillRoundedRectangle(&rounded_rect(xr, btn_sz * 0.5), &b_card_bg);
                            rt.DrawRoundedRectangle(&rounded_rect(xr, btn_sz * 0.5), &b_card_border, 1.0 * s, None);
                            let xcx = (xr.left + xr.right) * 0.5;
                            let xcy = (xr.top + xr.bottom) * 0.5;
                            let xs = 4.2 * s;
                            rt.DrawLine(D2D_POINT_2F { x: xcx - xs, y: xcy - xs }, D2D_POINT_2F { x: xcx + xs, y: xcy + xs }, &b_text, 1.4 * s, None);
                            rt.DrawLine(D2D_POINT_2F { x: xcx + xs, y: xcy - xs }, D2D_POINT_2F { x: xcx - xs, y: xcy + xs }, &b_text, 1.4 * s, None);
                        }
                    }
                    if is_sel {
                        let hs = 5.5 * s;
                        let handles = [
                            (rf.left, rf.top),
                            ((rf.left + rf.right) * 0.5, rf.top),
                            (rf.right, rf.top),
                            (rf.right, (rf.top + rf.bottom) * 0.5),
                            (rf.right, rf.bottom),
                            ((rf.left + rf.right) * 0.5, rf.bottom),
                            (rf.left, rf.bottom),
                            (rf.left, (rf.top + rf.bottom) * 0.5),
                        ];
                        for (hx, hy) in handles {
                            let hr = rect_f(hx - hs, hy - hs, hx + hs, hy + hs);
                            let hrr = rounded_rect(hr, 3.0 * s);
                            rt.FillRoundedRectangle(&hrr, &b_white);
                            rt.DrawRoundedRectangle(&hrr, &b_accent, 1.8 * s, None);
                        }
                    }
                }
            }

            // 4. Grid 模式：100% 统一原版 PowerToys FancyZones Fluent 风格
            // 已有分割线与新建切割线共用完全同一套实体等宽间距条（thickness = (zone_gap * s).max(4*s)）与纯净圆钮，浑然一体！
            if self.state.mode == ZoneLayoutType::Grid {
                let splitter_thickness = (self.state.zone_gap as f32 * s).max(4.0 * s);
                let splitter_half = splitter_thickness * 0.5;
                let bar_corner = (splitter_thickness * 0.25).min(2.5 * s);

                // 统一原版 Fluent 实心分割/切割色条绘制原语（已有分割线与悬停切割线 100% 同源）
                let draw_fluent_splitter_bar = |is_vertical: bool,
                                                axis_px: f32,
                                                span_a: f32,
                                                span_b: f32,
                                                brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| {
                    let bar_rc = if is_vertical {
                        rect_f(axis_px - splitter_half, span_a, axis_px + splitter_half, span_b)
                    } else {
                        rect_f(span_a, axis_px - splitter_half, span_b, axis_px + splitter_half)
                    };
                    if bar_corner >= 0.8 {
                        rt.FillRoundedRectangle(&rounded_rect(bar_rc, bar_corner), brush);
                    } else {
                        rt.FillRectangle(&bar_rc, brush);
                    }
                };

                for d in &dividers {
                    let is_active = self.hovered_divider == Some(*d)
                        || matches!(
                            self.drag,
                            Some(ActiveDrag::GridDivider { is_vertical, track_index })
                                if is_vertical == d.is_vertical && track_index == d.track_index
                        );
                    let mid = ((d.span_start_px + d.span_end_px) as f32) * 0.5;
                    let (cx, cy) = if d.is_vertical {
                        (d.local_px as f32, mid)
                    } else {
                        (mid, d.local_px as f32)
                    };

                    // 已有分割线本体：静息态即绘制与缝隙同宽的柔和 Fluent 分隔条，悬停/拖动时实心高亮，与切割线 100% 同款！
                    let span_a = d.span_start_px as f32 + 1.0;
                    let span_b = d.span_end_px as f32 - 1.0;
                    draw_fluent_splitter_bar(
                        d.is_vertical,
                        d.local_px as f32,
                        span_a,
                        span_b,
                        if is_active { &b_accent } else { &b_divider_idle },
                    );

                    // 原版 GridResizer.xaml 同款纯净主题色圆形拖动手柄：极柔投影 + 无生硬白圈 + 两条简洁白色平行短杠 (||)/(=)
                    let hr = if is_active { 16.5 * s } else { 15.0 * s };
                    let sh_r = hr + 1.2 * s;
                    let sh_box = rect_f(cx - sh_r, cy - sh_r + 1.6 * s, cx + sh_r, cy + sh_r + 1.6 * s);
                    rt.FillRoundedRectangle(&rounded_rect(sh_box, sh_r), &b_soft_shadow);
                    let hbox = rect_f(cx - hr, cy - hr, cx + hr, cy + hr);
                    rt.FillRoundedRectangle(
                        &rounded_rect(hbox, hr),
                        if is_active { &b_accent_hover } else { &b_accent },
                    );
                    let bar_off = 2.8 * s;
                    let bar_half = 6.2 * s;
                    if d.is_vertical {
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx - bar_off, y: cy - bar_half },
                            D2D_POINT_2F { x: cx - bar_off, y: cy + bar_half },
                            &b_white,
                            1.8 * s,
                            round_cap_style.as_ref(),
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx + bar_off, y: cy - bar_half },
                            D2D_POINT_2F { x: cx + bar_off, y: cy + bar_half },
                            &b_white,
                            1.8 * s,
                            round_cap_style.as_ref(),
                        );
                    } else {
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx - bar_half, y: cy - bar_off },
                            D2D_POINT_2F { x: cx + bar_half, y: cy - bar_off },
                            &b_white,
                            1.8 * s,
                            round_cap_style.as_ref(),
                        );
                        rt.DrawLine(
                            D2D_POINT_2F { x: cx - bar_half, y: cy + bar_off },
                            D2D_POINT_2F { x: cx + bar_half, y: cy + bar_off },
                            &b_white,
                            1.8 * s,
                            round_cap_style.as_ref(),
                        );
                    }
                }

                // 悬停在网格分区内部且未拖拽/未悬停分割线/未悬停控制舱时：
                // 直接复用 draw_fluent_splitter_bar 绘制与已有分割线 100% 相同 UI 风格的实体切割条（精确 1:1 预演切后间距）+ 极简比例胶囊
                if self.drag.is_none() && self.hovered_divider.is_none() && self.hovered_dock_btn.is_none()
                    && let Some(hz) = self.hovered_zone
                        && let Some(z) = zones.iter().find(|item| item.index == hz) {
                            let lr = self.local_rect(z.rect);
                            let (cx, cy) = self.cursor_local;
                            if lr.contains_point(cx, cy) {
                                let slicer = self.compute_slicer_for_zone(lr, (cx, cy), self.shift_down);
                                let cut = slicer.cut_local_px as f32;
                                let bar_brush = if slicer.snapped { &b_cyan } else { &b_accent };

                                if slicer.horizontal {
                                    draw_fluent_splitter_bar(
                                        false,
                                        cut,
                                        lr.left as f32 + 1.0,
                                        lr.right as f32 - 1.0,
                                        bar_brush,
                                    );
                                } else {
                                    draw_fluent_splitter_bar(
                                        true,
                                        cut,
                                        lr.top as f32 + 1.0,
                                        lr.bottom as f32 - 1.0,
                                        bar_brush,
                                    );
                                }

                                // 光标旁侧极简圆角磨砂微晶胶囊：实时百分比 + 像素 + Shift 切向提示
                                let top_line = if slicer.snap_from_window {
                                    if let Some(ref lbl) = slicer.snap_label {
                                        format!("{}% | {}%  ·  {}", slicer.first_pct, slicer.second_pct, lbl)
                                    } else {
                                        format!("{}% | {}%", slicer.first_pct, slicer.second_pct)
                                    }
                                } else {
                                    format!("{}% | {}%", slicer.first_pct, slicer.second_pct)
                                };
                                let shift_hint = if slicer.horizontal { "Shift ↔" } else { "Shift ↕" };
                                let sub_line = format!("{} | {}  ·  {}", slicer.first_px, slicer.second_px, shift_hint);

                                let top_w = slicer_pct_fmt
                                    .as_ref()
                                    .and_then(|fmt| {
                                        measure_dwrite_text_width(
                                            &self.surface.dwrite_factory,
                                            &top_line,
                                            fmt,
                                        )
                                    })
                                    .unwrap_or_else(|| top_line.chars().count() as f32 * 7.6 * s);
                                let sub_w = slicer_sub_fmt
                                    .as_ref()
                                    .and_then(|fmt| {
                                        measure_dwrite_text_width(
                                            &self.surface.dwrite_factory,
                                            &sub_line,
                                            fmt,
                                        )
                                    })
                                    .unwrap_or_else(|| sub_line.chars().count() as f32 * 7.6 * s);
                                let cap_w = clamp_finite_f32(
                                    top_w.max(sub_w) + 26.0 * s,
                                    146.0 * s,
                                    (w - 32.0 * s).max(260.0 * s),
                                );
                                let cap_h = 44.0 * s;
                                let gap_off = splitter_half + 12.0 * s;

                                let (raw_x, raw_y) = if slicer.horizontal {
                                    let y_below = cut + gap_off;
                                    let y_pref = if y_below + cap_h <= h - 54.0 * s {
                                        y_below
                                    } else {
                                        cut - gap_off - cap_h
                                    };
                                    (cx as f32 + 14.0 * s, y_pref)
                                } else {
                                    let x_right = cut + gap_off;
                                    let x_pref = if x_right + cap_w <= w - 12.0 * s {
                                        x_right
                                    } else {
                                        cut - gap_off - cap_w
                                    };
                                    (x_pref, cy as f32 - cap_h * 0.5)
                                };

                                let cap_x = clamp_finite_f32(raw_x, 12.0 * s, (w - cap_w - 12.0 * s).max(12.0 * s));
                                let cap_y = clamp_finite_f32(raw_y, 12.0 * s, (h - cap_h - 54.0 * s).max(12.0 * s));
                                let cap_rc = rect_f(cap_x, cap_y, cap_x + cap_w, cap_y + cap_h);
                                let cap_rr = rounded_rect(cap_rc, 9.0 * s);

                                // 胶囊柔和投影 + 磨砂卡片底 + 吸附态青蓝描边
                                let cap_sh = rect_f(
                                    cap_rc.left - 1.0,
                                    cap_rc.top + 2.5 * s,
                                    cap_rc.right + 1.0,
                                    cap_rc.bottom + 4.0 * s,
                                );
                                rt.FillRoundedRectangle(&rounded_rect(cap_sh, 10.0 * s), &b_soft_shadow);
                                rt.FillRoundedRectangle(&cap_rr, &b_card_bg);
                                rt.DrawRoundedRectangle(
                                    &cap_rr,
                                    if slicer.snapped { &b_cyan } else { &b_card_border },
                                    if slicer.snapped { 1.4 * s } else { 1.1 * s },
                                    None,
                                );

                                if let Some(fmt) = &slicer_pct_fmt {
                                    let r_top = rect_f(cap_rc.left + 6.0 * s, cap_rc.top + 4.0 * s, cap_rc.right - 6.0 * s, cap_rc.top + 22.0 * s);
                                    let wide = to_wide(&top_line);
                                    rt.DrawText(
                                        &wide[..wide.len().saturating_sub(1)],
                                        fmt,
                                        &r_top,
                                        if slicer.snapped { &b_cyan } else { &b_text },
                                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                                if let Some(fmt) = &slicer_sub_fmt {
                                    let r_sub = rect_f(cap_rc.left + 6.0 * s, cap_rc.top + 22.0 * s, cap_rc.right - 6.0 * s, cap_rc.bottom - 3.0 * s);
                                    let wide = to_wide(&sub_line);
                                    rt.DrawText(
                                        &wide[..wide.len().saturating_sub(1)],
                                        fmt,
                                        &r_sub,
                                        &b_muted,
                                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                        DWRITE_MEASURING_MODE_NATURAL,
                                    );
                                }
                            }
                        }
            }

            // 5. 框选合并矩形 + 清晰合并数量反馈胶囊
            if let Some(mr) = marquee_rect {
                let mf = rect_f(mr.left as f32, mr.top as f32, mr.right as f32, mr.bottom as f32);
                rt.FillRectangle(&mf, &b_accent_glow);
                rt.DrawRectangle(&mf, &b_accent, 2.0 * s, dashed_style.as_ref());
                if let Some(fmt) = &dock_bold_fmt {
                    let merge_txt = if marquee_hit_count >= 2 {
                        self.lang.ed_marquee_release(marquee_hit_count)
                    } else {
                        self.lang.text(UiKey::EdMarqueeDrag).to_string()
                    };
                    let measured_mw =
                        measure_dwrite_text_width(&self.surface.dwrite_factory, &merge_txt, fmt)
                            .unwrap_or_else(|| merge_txt.chars().count() as f32 * 8.4 * s);
                    let mw = clamp_finite_f32(measured_mw + 28.0 * s, 150.0 * s, (w - 32.0 * s).max(160.0 * s));
                    let mh = 28.0 * s;
                    let mx = clamp_finite_f32((mf.left + mf.right - mw) * 0.5, 12.0 * s, (w - mw - 12.0 * s).max(12.0 * s));
                    let my = clamp_finite_f32((mf.top + mf.bottom - mh) * 0.5, 12.0 * s, (h - mh - 54.0 * s).max(12.0 * s));
                    let pill = rect_f(mx, my, mx + mw, my + mh);
                    let pill_rr = rounded_rect(pill, mh * 0.5);
                    rt.FillRoundedRectangle(&pill_rr, if marquee_hit_count >= 2 { &b_accent } else { &b_card_bg });
                    rt.DrawRoundedRectangle(&pill_rr, if marquee_hit_count >= 2 { &b_white } else { &b_card_border }, 1.2 * s, None);
                    let wide = to_wide(&merge_txt);
                    rt.DrawText(
                        &wide[..wide.len().saturating_sub(1)],
                        fmt,
                        &pill,
                        if marquee_hit_count >= 2 { &b_white } else { &b_text },
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // 6. 青色智能磁吸穿透引导线 + 吸附来源小胶囊（如 Snap: Code.exe / 50%）
            for g in &self.active_guides {
                let (p0, p1) = if g.is_vertical {
                    (
                        D2D_POINT_2F { x: g.local_px as f32, y: 0.0 },
                        D2D_POINT_2F { x: g.local_px as f32, y: h },
                    )
                } else {
                    (
                        D2D_POINT_2F { x: 0.0, y: g.local_px as f32 },
                        D2D_POINT_2F { x: w, y: g.local_px as f32 },
                    )
                };
                rt.DrawLine(p0, p1, &b_cyan, 2.0 * s, dashed_style.as_ref());
                if let Some(fmt) = &tag_fmt {
                    let txt = self.lang.ed_snap_tag(&g.label);
                    let measured_tw =
                        measure_dwrite_text_width(&self.surface.dwrite_factory, &txt, fmt)
                            .unwrap_or_else(|| txt.chars().count() as f32 * 8.0 * s);
                    let tw = clamp_finite_f32(measured_tw + 18.0 * s, 68.0 * s, (w * 0.4).max(180.0 * s));
                    let th = 22.0 * s;
                    let (lx, ly) = if g.is_vertical {
                        (
                            clamp_finite_f32(g.local_px as f32 + 8.0 * s, 12.0 * s, (w - tw - 12.0 * s).max(12.0 * s)),
                            clamp_finite_f32(self.cursor_local.1 as f32 - 28.0 * s, 76.0 * s, h - 64.0 * s),
                        )
                    } else {
                        (
                            clamp_finite_f32(self.cursor_local.0 as f32 + 12.0 * s, 16.0 * s, (w - tw - 12.0 * s).max(16.0 * s)),
                            clamp_finite_f32(g.local_px as f32 - 28.0 * s, 76.0 * s, h - 64.0 * s),
                        )
                    };
                    let tr = rect_f(lx, ly, lx + tw, ly + th);
                    rt.FillRoundedRectangle(&rounded_rect(tr, 6.0 * s), &b_cyan);
                    let wide = to_wide(&txt);
                    let box_in = rect_f(tr.left + 7.0 * s, tr.top + 2.0 * s, tr.right - 4.0 * s, tr.bottom);
                    rt.DrawText(
                        &wide[..wide.len().saturating_sub(1)],
                        fmt,
                        &box_in,
                        b_dark_ink,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }

            // 7. 顶部可拖动玻璃悬浮控制舱（Floating Glass Dock）
            let dr = rect_f(
                self.dock_rect.left as f32,
                self.dock_rect.top as f32,
                self.dock_rect.right as f32,
                self.dock_rect.bottom as f32,
            );
            let drr = rounded_rect(dr, 14.0 * s);
            // 柔和外阴影环
            let sr = rect_f(dr.left - 1.0, dr.top + 3.0 * s, dr.right + 1.0, dr.bottom + 5.0 * s);
            rt.FillRoundedRectangle(&rounded_rect(sr, 15.0 * s), b_dock_shadow);
            rt.FillRoundedRectangle(&drr, &b_card_bg);
            rt.DrawRoundedRectangle(&drr, &b_card_border, 1.3 * s, None);

            // 控制舱按钮绘制
            for btn in &self.dock_buttons {
                let br = rect_f(
                    btn.rect.left as f32,
                    btn.rect.top as f32,
                    btn.rect.right as f32,
                    btn.rect.bottom as f32,
                );
                let brr = rounded_rect(br, 8.0 * s);
                let is_hov = self.hovered_dock_btn == Some(btn.id) && !btn.disabled;

                if btn.id == DockButtonId::DragGrip {
                    // 绘制 6 点矢量拖动手柄
                    let dot_r = 1.6 * s;
                    let cx0 = (br.left + br.right) * 0.5 - 3.0 * s;
                    let cx1 = cx0 + 6.0 * s;
                    let cy_mid = (br.top + br.bottom) * 0.5;
                    for dy_i in [-1, 0, 1] {
                        let cy = cy_mid + (dy_i as f32) * 5.2 * s;
                        for cx in [cx0, cx1] {
                            rt.FillRoundedRectangle(
                                &rounded_rect(rect_f(cx - dot_r, cy - dot_r, cx + dot_r, cy + dot_r), dot_r),
                                &b_muted,
                            );
                        }
                    }
                    continue;
                }

                if btn.primary {
                    rt.FillRoundedRectangle(&brr, &b_accent);
                } else if btn.active {
                    rt.FillRoundedRectangle(&brr, b_btn_active);
                    rt.DrawRoundedRectangle(&brr, &b_accent, 1.3 * s, None);
                } else if is_hov {
                    rt.FillRoundedRectangle(&brr, b_btn_hover);
                }
                if btn.accent_outline {
                    rt.DrawRoundedRectangle(&brr, &b_cyan, 1.3 * s, None);
                }

                let fmt_opt = if btn.primary || btn.active || btn.accent_outline {
                    &dock_bold_fmt
                } else {
                    &dock_fmt
                };
                if let Some(fmt) = fmt_opt {
                    let wide = to_wide(&btn.label);
                    let ink = if btn.primary {
                        &b_white
                    } else if btn.disabled {
                        &b_muted
                    } else if btn.accent_outline {
                        &b_cyan
                    } else {
                        &b_text
                    };
                    rt.DrawText(
                        &wide[..wide.len().saturating_sub(1)],
                        fmt,
                        &br,
                        ink,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                // 间距数值文本紧跟在 GapMinus 按钮右侧
                if btn.id == DockButtonId::GapMinus
                    && let Some(fmt) = &px_fmt {
                        let gap_txt = format!("{}px", self.state.zone_gap);
                        let gw = (46.0_f32 * s).round();
                        let gr = rect_f(br.right + 3.0 * s, br.top, br.right + 3.0 * s + gw, br.bottom);
                        let wide = to_wide(&gap_txt);
                        rt.DrawText(
                            &wide[..wide.len().saturating_sub(1)],
                            fmt,
                            &gr,
                            &b_text,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
            }

            // 上下文微胶囊（紧贴悬浮控制舱下方居中：显示器友好名 · 分辨率 · 虚拟桌面名）
            if let Some(fmt) = &hint_fmt {
                let ctx_text = if self.per_virtual_desktop && !self.desktop_label.is_empty() {
                    format!(
                        "{} ({}x{} · {}%)  |  {}  |  {}",
                        self.monitor.friendly_name,
                        self.monitor.physical_rect.width(),
                        self.monitor.physical_rect.height(),
                        self.monitor.scale_percent,
                        self.desktop_label,
                        self.source_display_name
                    )
                } else {
                    format!(
                        "{} ({}x{} · {}%)  |  {}",
                        self.monitor.friendly_name,
                        self.monitor.physical_rect.width(),
                        self.monitor.physical_rect.height(),
                        self.monitor.scale_percent,
                        self.source_display_name
                    )
                };
                let measured_cw =
                    measure_dwrite_text_width(&self.surface.dwrite_factory, &ctx_text, fmt)
                        .unwrap_or_else(|| ctx_text.chars().count() as f32 * 7.6 * s);
                let cw = clamp_finite_f32(measured_cw + 28.0 * s, 220.0 * s, (w - 32.0 * s).max(240.0 * s));
                let ch = 24.0 * s;
                let cx0 = clamp_finite_f32((dr.left + dr.right) * 0.5 - cw * 0.5, 12.0 * s, (w - cw - 12.0 * s).max(12.0 * s));
                let cy0 = dr.bottom + 6.0 * s;
                let cr = rect_f(cx0, cy0, cx0 + cw, cy0 + ch);
                rt.FillRoundedRectangle(&rounded_rect(cr, ch * 0.5), &b_card_bg);
                rt.DrawRoundedRectangle(&rounded_rect(cr, ch * 0.5), &b_card_border, 1.0 * s, None);
                let wide = to_wide(&ctx_text);
                rt.DrawText(
                    &wide[..wide.len().saturating_sub(1)],
                    fmt,
                    &cr,
                    &b_muted,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 8. 底部快捷键指引 / 瞬态操作状态提示条
            if let Some(fmt) = &hint_fmt {
                let toast_active = self
                    .status_toast
                    .as_ref()
                    .filter(|(_, ts)| ts.elapsed().as_millis() < 2600)
                    .map(|(m, _)| m.clone());
                let (bar_text, highlight_bar) = if let Some(msg) = toast_active {
                    (msg, true)
                } else if self.state.mode == ZoneLayoutType::Grid {
                    (self.lang.text(UiKey::EdHintGrid).to_string(), false)
                } else {
                    (self.lang.text(UiKey::EdHintCanvas).to_string(), false)
                };
                let measured_bw =
                    measure_dwrite_text_width(&self.surface.dwrite_factory, &bar_text, fmt)
                        .unwrap_or_else(|| bar_text.chars().count() as f32 * 8.2 * s);
                let bw = clamp_finite_f32(measured_bw + 36.0 * s, 320.0 * s, (w - 32.0 * s).max(320.0 * s));
                let bh = 30.0 * s;
                let bx = (w - bw) * 0.5;
                let by = h - bh - 14.0 * s;
                let br = rect_f(bx, by, bx + bw, by + bh);
                rt.FillRoundedRectangle(&rounded_rect(br, bh * 0.5), &b_card_bg);
                rt.DrawRoundedRectangle(
                    &rounded_rect(br, bh * 0.5),
                    if highlight_bar { &b_cyan } else { &b_card_border },
                    if highlight_bar { 1.5 * s } else { 1.0 * s },
                    None,
                );
                let wide = to_wide(&bar_text);
                rt.DrawText(
                    &wide[..wide.len().saturating_sub(1)],
                    fmt,
                    &br,
                    if highlight_bar { &b_cyan } else { &b_text },
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        });
    }
}
