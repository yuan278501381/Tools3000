// ─────────────────────────────────────────────────────────────────────────────
// capture/collage_editor.rs — 拼图编辑器原生窗口 (`Tools3000_CollageEditorWindow`)
//
// 集成 `t3k_capture_scroll::{CollageLayoutEngine, CollageLayoutMode, CollageStyleOptions}`
// 与真实 Win32 HWND + D2D 五档材质绘制、模式切换及 `Esc` 洁净退出。
// ─────────────────────────────────────────────────────────────────────────────

use crate::native_win::{
    color_to_d2d, draw_image_buf_d2d, draw_themed_card_d2d, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;
use std::sync::{Mutex, OnceLock};
use t3k_capture_scroll::{
    CollageBackgroundStyle, CollageLayoutEngine, CollageLayoutMode, CollageLayoutResult,
    CollageStyleOptions, CollageTileItem,
};
use t3k_graphics::{ImageBuf, RectF, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP,
};

pub const CLASS_COLLAGE_EDITOR: &str = "Tools3000_CollageEditorWindow";

pub struct CollageEditorWindow {
    pub hwnd_raw: usize,
    pub visible: bool,
    pub window_rect: RectI,
    pub tiles: Vec<CollageTileItem>,
    pub options: CollageStyleOptions,
    pub last_layout: Option<CollageLayoutResult>,
}

impl Default for CollageEditorWindow {
    fn default() -> Self {
        Self {
            hwnd_raw: 0,
            visible: false,
            window_rect: RectI::new(120, 80, 1080, 760),
            tiles: Vec::new(),
            options: CollageStyleOptions::default(),
            last_layout: None,
        }
    }
}

impl CollageEditorWindow {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<CollageEditorWindow>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(CollageEditorWindow::default()))
    }

    pub fn open_with_tiles(&mut self, images: Vec<ImageBuf>, mode: CollageLayoutMode) {
        self.tiles = images.into_iter().map(CollageTileItem::new).collect();
        self.options.mode = mode;
        self.visible = true;
        self.recompute_layout();
        let _ = self.render_window();
    }

    pub fn set_background(&mut self, bg: CollageBackgroundStyle) {
        self.options.background = bg;
        self.recompute_layout();
        if self.visible {
            let _ = self.render_window();
        }
    }

    pub fn set_mode(&mut self, mode: CollageLayoutMode) {
        self.options.mode = mode;
        self.recompute_layout();
        if self.visible {
            let _ = self.render_window();
        }
    }

    pub fn recompute_layout(&mut self) {
        if self.tiles.is_empty() {
            self.last_layout = None;
            return;
        }
        self.last_layout = Some(CollageLayoutEngine::compute_layout(&self.tiles, self.options));
    }

    pub fn render_window(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let rect = self.window_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_COLLAGE_EDITOR,
            "Tools3000 Collage Editor",
            Some(collage_editor_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let tiles_count = self.tiles.len();
        let tile_images: Vec<ImageBuf> = self.tiles.iter().map(|t| t.image.clone()).collect();
        let layout_opt = self.last_layout.clone();

        present_layered_d2d_window(
            "collage_editor",
            hwnd,
            rect,
            10,
            252,
            false,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(320) as f32;
                let h = rect.height().max(240) as f32;
                draw_themed_card_d2d(rt, w, h, 10.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &format!("Collage Editor ({tiles_count} tiles) | Esc close"),
                    RectF::new(16.0, 10.0, w - 90.0, 40.0),
                    palette.primary_text,
                    13.5,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "Close",
                    RectF::new(w - 84.0, 10.0, w - 16.0, 40.0),
                    palette.accent,
                    12.5,
                    TextWeight::SemiBold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );

                if let Some(ref lay) = layout_opt {
                    let canvas_w = (lay.canvas_width.max(1) as f32).max(1.0);
                    let canvas_h = (lay.canvas_height.max(1) as f32).max(1.0);
                    let avail_w = (w - 48.0).max(100.0);
                    let avail_h = (h - 72.0).max(100.0);
                    let scale = (avail_w / canvas_w).min(avail_h / canvas_h);
                    let ox = (w - canvas_w * scale) * 0.5;
                    let oy = 52.0 + (avail_h - canvas_h * scale) * 0.5;

                    for (i, placed) in lay.tile_rects.iter().enumerate() {
                        let dx = ox + (placed.left as f32) * scale;
                        let dy = oy + (placed.top as f32) * scale;
                        let dr = ox + (placed.right as f32) * scale;
                        let db = oy + (placed.bottom as f32) * scale;
                        if let Some(img) = tile_images.get(i) {
                            draw_image_buf_d2d(rt, img, RectF::new(dx, dy, dr, db), 1.0);
                        } else if let Ok(br) =
                            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                        {
                            unsafe {
                                rt.DrawRectangle(&rect_f(dx, dy, dr, db), &br, 1.5, None);
                            }
                        }
                    }
                }
            },
        )
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.tiles.clear();
        self.last_layout = None;
        hide_native_window("collage_editor", self.hwnd_raw);
    }
}

unsafe extern "system" fn collage_editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = CollageEditorWindow::global().lock() {
                g.close();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Ok(mut g) = CollageEditorWindow::global().lock() {
                if y <= 44 && x >= g.window_rect.width() - 92 {
                    g.close();
                } else {
                    let next_bg = match g.options.background {
                        CollageBackgroundStyle::Transparent => CollageBackgroundStyle::White,
                        CollageBackgroundStyle::White => CollageBackgroundStyle::Dark,
                        _ => CollageBackgroundStyle::Transparent,
                    };
                    g.set_background(next_bg);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = CollageEditorWindow::global().lock() {
                g.close();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
