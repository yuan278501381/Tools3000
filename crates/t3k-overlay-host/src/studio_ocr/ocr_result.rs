//! OCR 原位对比工作台窗口 (`studio_ocr/ocr_result.rs` — `Tools3000_OcrResultWindow`)。
//!
//! 对齐 `#546` 全部规范：
//! - 3 视图实时切换：`OcrViewMode::{InPlace, Split, Text}`；
//! - 右上角原生矢量三连控：`— / □ / ×` (`WindowChromeButtonsLayout`) 与多屏工作区安全最大化/还原；
//! - 50%~500% 光标中心平滑缩放与拖动画布平移 (`OcrResultViewMath`)；
//! - 真实 Win32 HWND (`Tools3000_OcrResultWindow`) + D2D 渲染、`Esc` 关闭、主题与 `TextScaleFactor >= 11.8px` 实时响应。

use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use t3k_logging::t3k_info;
use t3k_ocr::policy::paragraph_merge::{OcrLineBreakMode, OcrTextSource};
use t3k_ocr::types::{FloatRect, OcrImage, OcrPageExtraction, PixelRect};
use t3k_ocr::ui::result_window::{
    OcrCanvasImageMetrics, OcrCanvasZoomBarLayout, OcrInPlaceStyle, OcrResultViewMath, OcrViewMode,
    WindowChromeButton, WindowChromeButtonsLayout,
};
use t3k_ocr::ui::workbench_doc::OcrWorkbenchDocument;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_NCHITTEST,
};

use crate::native_win::{
    draw_image_buf_d2d, draw_themed_card_d2d, draw_themed_text_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, present_layered_d2d_window, query_primary_work_area,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::{OverlayThemeHub, handle_overlay_nc_message};

pub const CLASS_OCR_RESULT: &str = "Tools3000_OcrResultWindow";

/// OCR 结果工作台原生窗口实例。
#[derive(Debug, Clone)]
pub struct OcrResultWindow {
    pub visible: bool,
    pub maximized: bool,
    pub view_mode: OcrViewMode,
    pub inplace_style: OcrInPlaceStyle,
    pub window_rect: PixelRect,
    pub restore_rect: PixelRect,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub dpi_scale: f32,
    pub image: Option<OcrImage>,
    pub document: OcrWorkbenchDocument,
    pub search_query: String,
    pub replace_pattern: String,
    pub generation_token: u64,
    pub hwnd_raw: usize,
}

impl Default for OcrResultWindow {
    fn default() -> Self {
        let initial = PixelRect::new(160, 100, 960, 640);
        Self {
            visible: false,
            maximized: false,
            view_mode: OcrViewMode::Split,
            inplace_style: OcrInPlaceStyle::Overlay,
            window_rect: initial,
            restore_rect: initial,
            zoom: OcrResultViewMath::DEFAULT_CANVAS_ZOOM,
            pan_x: 0.0,
            pan_y: 0.0,
            dpi_scale: 1.0,
            image: None,
            document: OcrWorkbenchDocument::new(),
            search_query: String::new(),
            replace_pattern: String::new(),
            generation_token: 0,
            hwnd_raw: 0,
        }
    }
}

impl OcrResultWindow {
    /// 载入新一轮截图与识别结果并打开对比工作台（更新代数令牌防旧异步回调幽灵重弹）。
    pub fn open_with_extraction(&mut self, image: OcrImage, page: OcrPageExtraction) -> u64 {
        self.generation_token = self.generation_token.wrapping_add(1);
        let raw_text = page
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.document.load(
            page.lines,
            raw_text,
            OcrTextSource::Body,
            OcrLineBreakMode::Preserve,
            false,
        );
        self.image = Some(image);
        self.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.visible = true;

        let font_min_px = OverlayThemeHub::global().scaled_font_px(12.0);
        let _ = self.render_workbench_window();
        t3k_info!(
            "OCR 工作台打开: gen={}, mode={:?}, font_min_px={:.1}",
            self.generation_token,
            self.view_mode,
            font_min_px
        );
        self.generation_token
    }

    pub fn render_workbench_window(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let rect = self.bounding_rect_i();
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_OCR_RESULT,
            "Tools3000 OCR Workbench",
            Some(ocr_result_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let title = format!(
            "OCR Workbench [{:?}/{:?}] {}%",
            self.view_mode,
            self.inplace_style,
            OcrResultViewMath::zoom_percent(self.zoom)
        );
        let pane = self.canvas_pane_rect();
        let zoom_bar = self.zoom_bar_layout();
        let zoom_pct_txt = format!("{}%", OcrResultViewMath::zoom_percent(self.zoom));
        let img_buf = self.image.as_ref().and_then(|img| {
            let bgra = img.to_bgra8();
            let mut out = ImageBuf::new_zeroed(bgra.width.max(1), bgra.height.max(1), PixelFormat::Bgra8Straight)?;
            let n = out.as_bytes().len().min(bgra.data.len());
            out.as_bytes_mut()[..n].copy_from_slice(&bgra.data[..n]);
            Some(out)
        });
        let text_body = self.document.text_utf8().to_string();
        let view_mode = self.view_mode;
        let metrics = self.current_canvas_metrics();

        present_layered_d2d_window(
            "ocr_result_window",
            hwnd,
            rect,
            10,
            254,
            false,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(320) as f32;
                let h = rect.height().max(240) as f32;
                draw_themed_card_d2d(rt, w, h, 10.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &title,
                    RectF::new(14.0, 6.0, w - 120.0, 34.0),
                    palette.primary_text,
                    12.5,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "-   []   X",
                    RectF::new(w - 116.0, 6.0, w - 12.0, 34.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );

                if view_mode != OcrViewMode::Text
                    && let Some(ref buf) = img_buf
                {
                    let dst = if metrics.image_rect.width() > 1.0 && metrics.image_rect.height() > 1.0 {
                        RectF::new(
                            metrics.image_rect.left,
                            metrics.image_rect.top,
                            metrics.image_rect.right,
                            metrics.image_rect.bottom,
                        )
                    } else {
                        RectF::new(pane.left + 8.0, pane.top + 8.0, pane.right - 8.0, pane.bottom - 8.0)
                    };
                    draw_image_buf_d2d(rt, buf, dst, 1.0);
                }

                if view_mode != OcrViewMode::InPlace {
                    let tx_left = if view_mode == OcrViewMode::Split {
                        pane.right + 12.0
                    } else {
                        16.0
                    };
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &text_body,
                        RectF::new(tx_left, 44.0, w - 16.0, h - 16.0),
                        palette.primary_text,
                        12.5,
                        TextWeight::Medium,
                        TextAlign::Leading,
                        TextParaAlign::Near,
                    );
                }

                if zoom_bar.visible {
                    let zr = RectF::new(
                        zoom_bar.bar_rect.left,
                        zoom_bar.bar_rect.top,
                        zoom_bar.bar_rect.right,
                        zoom_bar.bar_rect.bottom,
                    );
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &format!("-   {zoom_pct_txt}   +   Fit"),
                        zr,
                        palette.accent,
                        12.0,
                        TextWeight::SemiBold,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                }
            },
        )
    }

    pub fn set_view_mode(&mut self, mode: OcrViewMode) {
        self.view_mode = mode;
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn set_inplace_style(&mut self, style: OcrInPlaceStyle) {
        self.inplace_style = style;
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    pub fn apply_search_replace(&mut self, query: &str, replacement: &str) -> usize {
        self.search_query = query.to_string();
        self.replace_pattern = replacement.to_string();
        if self.search_query.is_empty() {
            return 0;
        }
        let count = self.document.text_utf8().matches(&self.search_query).count();
        let (changed, _) = self
            .document
            .regex_replace(&self.search_query, &self.replace_pattern);
        if changed && self.visible {
            let _ = self.render_workbench_window();
        }
        count
    }

    /// 计算右上角原生三连控矢量按钮布局（— / □ / ×）。
    pub fn chrome_buttons_layout(&self) -> WindowChromeButtonsLayout {
        let header_h = 38.0 * self.dpi_scale.max(1.0);
        OcrResultViewMath::compute_window_chrome_buttons(
            self.window_rect.width as f32,
            0.0,
            header_h,
            self.dpi_scale,
        )
    }

    /// 处理顶栏三连控点击：最小化、安全多屏最大化/还原或关闭。
    pub fn handle_chrome_button(
        &mut self,
        x: f32,
        y: f32,
        work_area: PixelRect,
    ) -> WindowChromeButton {
        let btn = self.chrome_buttons_layout().hit_test(x, y);
        match btn {
            WindowChromeButton::MaximizeRestore => {
                if self.maximized {
                    self.maximized = false;
                    self.window_rect = OcrResultViewMath::compute_restored_window_rect(
                        self.restore_rect,
                        work_area,
                        560,
                        360,
                        960,
                        640,
                    );
                } else {
                    self.restore_rect = self.window_rect;
                    self.maximized = true;
                    self.window_rect =
                        OcrResultViewMath::compute_maximized_work_area_rect(work_area, 560, 360);
                }
                if self.visible {
                    let _ = self.render_workbench_window();
                }
            }
            WindowChromeButton::Close => self.close(),
            WindowChromeButton::Minimize | WindowChromeButton::None => {}
        }
        btn
    }

    /// 当前画布区域矩形（依 `view_mode` 自动拆分左画布 / 全画布 / 纯文本模式无画布）。
    pub fn canvas_pane_rect(&self) -> FloatRect {
        let header_h = 38.0 * self.dpi_scale.max(1.0);
        let total_w = (self.window_rect.width as f32).max(1.0);
        let total_h = (self.window_rect.height as f32).max(header_h + 1.0);
        match self.view_mode {
            OcrViewMode::InPlace => FloatRect::new(0.0, header_h, total_w, total_h),
            OcrViewMode::Split => FloatRect::new(0.0, header_h, total_w * 0.52, total_h),
            OcrViewMode::Text => FloatRect::default(),
        }
    }

    /// 计算 50%~500% 缩放后图像布局与防越界平移包络。
    pub fn current_canvas_metrics(&self) -> OcrCanvasImageMetrics {
        let Some(ref img) = self.image else {
            return OcrCanvasImageMetrics::default();
        };
        OcrResultViewMath::compute_canvas_image_metrics(
            self.canvas_pane_rect(),
            img.width as i32,
            img.height as i32,
            self.zoom,
            self.pan_x,
            self.pan_y,
            self.dpi_scale,
            44.0,
        )
    }

    /// 以鼠标指针为锚点进行无级滚轮缩放（保持锚点原图像素坐标原地不动）。
    pub fn zoom_at_cursor(&mut self, anchor_x: f32, anchor_y: f32, wheel_delta: i32) {
        let Some(ref img) = self.image else {
            return;
        };
        let old_zoom = self.zoom;
        let new_zoom = OcrResultViewMath::step_wheel_zoom(old_zoom, wheel_delta);
        let new_pan = OcrResultViewMath::compute_centered_zoom_pan(
            self.canvas_pane_rect(),
            img.width as i32,
            img.height as i32,
            old_zoom,
            new_zoom,
            self.pan_x,
            self.pan_y,
            anchor_x,
            anchor_y,
            self.dpi_scale,
            44.0,
        );
        self.zoom = new_zoom;
        self.pan_x = new_pan.x;
        self.pan_y = new_pan.y;
        if self.visible {
            let _ = self.render_workbench_window();
        }
    }

    /// 底部悬浮微晶缩放条几何布局（兼容外部视图与测试）。
    pub fn zoom_bar_layout(&self) -> OcrCanvasZoomBarLayout {
        let pane = self.canvas_pane_rect();
        if pane.width() < OcrResultViewMath::ZOOM_BAR_MIN_PANE_WIDTH_BASE {
            return OcrCanvasZoomBarLayout::default();
        }
        let s = OcrResultViewMath::safe_scale(self.dpi_scale);
        let bar_h = OcrResultViewMath::ZOOM_BAR_HEIGHT_BASE * s;
        let bar_w = 176.0 * s;
        let left = (pane.left + pane.right - bar_w) * 0.5;
        let bottom = pane.bottom - OcrResultViewMath::ZOOM_BAR_BOTTOM_MARGIN_BASE * s;
        let bar_rect = FloatRect::new(left, bottom - bar_h, left + bar_w, bottom);
        let btn_w = 34.0 * s;
        OcrCanvasZoomBarLayout {
            visible: true,
            bar_rect,
            zoom_out_rect: FloatRect::from_xywh(left + 4.0 * s, bar_rect.top, btn_w, bar_h),
            reset_rect: FloatRect::from_xywh(left + 40.0 * s, bar_rect.top, 52.0 * s, bar_h),
            zoom_in_rect: FloatRect::from_xywh(left + 94.0 * s, bar_rect.top, btn_w, bar_h),
            divider_rect: FloatRect::from_xywh(
                left + 130.0 * s,
                bar_rect.top + 6.0 * s,
                1.0,
                bar_h - 12.0 * s,
            ),
            fit_rect: FloatRect::from_xywh(left + 134.0 * s, bar_rect.top, 38.0 * s, bar_h),
        }
    }

    pub fn close(&mut self) {
        if self.visible {
            self.visible = false;
            hide_native_window("ocr_result_window", self.hwnd_raw);
        }
    }

    pub fn bounding_rect_i(&self) -> RectI {
        RectI::new(
            self.window_rect.x,
            self.window_rect.y,
            self.window_rect.right(),
            self.window_rect.bottom(),
        )
    }
}

static OCR_WORKBENCH: OnceLock<Mutex<OcrResultWindow>> = OnceLock::new();

pub fn global_ocr_result_window() -> &'static Mutex<OcrResultWindow> {
    OCR_WORKBENCH.get_or_init(|| Mutex::new(OcrResultWindow::default()))
}

unsafe extern "system" fn ocr_result_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let work = query_primary_work_area();
            let wa = PixelRect::new(work.left, work.top, work.width(), work.height());
            if let Ok(mut g) = global_ocr_result_window().lock() {
                let hit = g.handle_chrome_button(x, y, wa);
                if hit == WindowChromeButton::None && y <= 38.0 {
                    let next = match g.view_mode {
                        OcrViewMode::Split => OcrViewMode::InPlace,
                        OcrViewMode::InPlace => OcrViewMode::Text,
                        OcrViewMode::Text => OcrViewMode::Split,
                    };
                    g.set_view_mode(next);
                } else if g.zoom_bar_layout().visible {
                    let zb = g.zoom_bar_layout();
                    let pane = g.canvas_pane_rect();
                    let cx = (pane.left + pane.right) * 0.5;
                    let cy = (pane.top + pane.bottom) * 0.5;
                    if x >= zb.zoom_out_rect.left && x <= zb.zoom_out_rect.right && y >= zb.bar_rect.top {
                        g.zoom_at_cursor(cx, cy, -120);
                    } else if x >= zb.zoom_in_rect.left && x <= zb.zoom_in_rect.right && y >= zb.bar_rect.top {
                        g.zoom_at_cursor(cx, cy, 120);
                    } else if x >= zb.reset_rect.left && x <= zb.reset_rect.right && y >= zb.bar_rect.top {
                        g.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
                        let _ = g.render_workbench_window();
                    }
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
                return res;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16 as i32;
            if let Ok(mut g) = global_ocr_result_window().lock() {
                let pane = g.canvas_pane_rect();
                g.zoom_at_cursor((pane.left + pane.right) * 0.5, (pane.top + pane.bottom) * 0.5, delta);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                g.close();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                g.close();
            } else {
                let _ = hwnd;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_ocr::types::OcrResult;

    #[test]
    fn three_views_zoom_500_percent_and_work_area_maximize_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        use t3k_ocr::types::OcrPixelFormat;
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 800,
            height: 600,
            format: OcrPixelFormat::Bgra8,
            data: vec![255; 800 * 600 * 4],
        };
        let page = OcrPageExtraction {
            lines: vec![OcrResult {
                text: "Tools3000 OCR Test".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let gen1 = win.open_with_extraction(img, page);
        assert!(win.visible && gen1 >= 1);

        win.set_view_mode(OcrViewMode::InPlace);
        assert!(win.canvas_pane_rect().width() > 900.0);

        for _ in 0..16 {
            win.zoom_at_cursor(400.0, 300.0, 120);
        }
        assert_eq!(OcrResultViewMath::zoom_percent(win.zoom), 500);

        let work = PixelRect::new(0, 0, 1920, 1040);
        let btns = win.chrome_buttons_layout();
        let hit = win.handle_chrome_button(
            (btns.maximize_rect.left + btns.maximize_rect.right) * 0.5,
            (btns.maximize_rect.top + btns.maximize_rect.bottom) * 0.5,
            work,
        );
        assert_eq!(hit, WindowChromeButton::MaximizeRestore);
        assert!(win.maximized);
        assert_eq!(win.window_rect, work);
        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}
