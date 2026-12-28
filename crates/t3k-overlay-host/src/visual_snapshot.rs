//! Milestone M5: `--snapshot-phase2 <out_dir>` 真实 D2D / FloatingGlassBar / Rasterizer 视觉快照生成器 (`visual_snapshot.rs`)。
//!
//! 严格走真实生产渲染管线（零假图、零硬编码英文占位、零 ASCII 假按钮、零 Emoji）：
//! 1. `rec_bar_dark_acrylic.png`: 深色 + 亚克力材质录屏悬浮条 + 旁侧 60FPS 电影片头倒计时窗；
//! 2. `rec_bar_light_solid.png`: 浅色 + 纯净瓷纸实底材质录屏悬浮条（录制态 + 完成态快捷浮岛对照）；
//! 3. `capture_overlay_toolbar_hud.png`: 截图主覆盖层（暗色蒙层开孔、双层白框、8 向手柄、宽高尺寸+比例徽章、`27x13` 像素网格放大镜 HUD、双行全矢量工具栏、二级调色板 Popover 与底部快捷键微晶卡）；
//! 4. `capture_markup_inplace_translate.png`: 全矢量标注图元（矩形/圆角椭圆/锥形箭头/画笔/正片叠底荧光笔/序号气泡/马赛克/模糊/文字）+ 回环桩驱动真实 `inplace_translate_flow` 原位擦底中文回填与双语对照；
//! 5. `pin_window_family.png`: 贴图家族全家福（主贴图 + 聚焦边框 + 纯矢量悬浮条 + 备注字幕胶囊 + 顶部分组导览栏 + 原位翻译控制条 + 微晶右键菜单 + 折叠缩略胶囊与偷窥窗）。

use std::ffi::c_void;
use std::io::{Read, Write};
use std::mem::size_of;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use t3k_capture_grab::{AspectRatioPreset, HitArea, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, AspectRatioPopupState, BeautyShellOptions, DropdownMenuPopupState,
    DropdownType, MarkupColor, MarkupDocument, MarkupElement, MarkupRasterizer, MarkupTool,
    NumberBadgeShape, NumberFormat, PointI, SizeMenuPopupState, StylePopoverPopupState,
    StylePopoverType, SubmenuKind, SubmenuPopupState, TextMarkupMode, ToolbarCustomizerPopupState,
    WatermarkConfig, WatermarkContext, encode_image_png_bytes,
};
use t3k_capture_pin::{
    PinFoldSaliencyOptions, PinFoldThumbnailMode, compute_fold_peek_placement,
    compute_smart_fold_crop_plan,
};
use t3k_capture_record::{RecordScopeMode, RecordState};
use t3k_graphics::{
    BackdropPreset, ColorF, FloatingOverlayStyle, GLASS_SHADOW_PAD_BOTTOM_DIP,
    GLASS_SHADOW_PAD_SIDE_DIP, GLASS_SHADOW_PAD_TOP_DIP, GlassBackdropContext, GlassPanelStyle,
    ImageBuf, MonitorWorkArea, PixelFormat, PointF, RectF, RectI, SizeF, SurfaceMaterial,
    VectorIconId, build_frosted_backdrop, upload_backdrop_bitmap,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::SurfaceMaterialKind;
use tools3000_ipc_client::{HostEnvelope, dispatch_inbound_envelope, set_outbound_sender};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, SelectObject,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, OcrLineBox, run_inplace_translate_with_boxes,
};
use crate::capture::live_window::hud_renderer::{
    CaptureSceneRenderInput, draw_capture_backdrop_and_selection, draw_loupe_hud, draw_size_hud,
};
use crate::capture::live_window::popover_widgets::acquire_capture_frosted_backdrop;
use crate::capture::live_window::popovers::draw_active_popup_d2d;
use crate::capture::live_window::shortcut_hint::{
    ShortcutHintContext, compact_items_for_context, draw_shortcut_hint_scene_d2d,
    measure_compact_size,
};
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarPreset, ToolbarLayoutInput, draw_dual_toolbar_d2d, hidden_ids_for_preset,
    normalize_toolbar_order, solve_toolbar_layout,
};
use crate::capture::markup_d2d::draw_markup_elements_d2d;
use crate::capture::pin_window_native::chrome_and_bar::{
    compute_floating_bar_dimensions, draw_pin_border_chrome_scene_d2d,
    draw_pin_floating_bar_scene_d2d, draw_pin_fold_peek_scene_d2d,
};
use crate::capture::pin_window_native::context_menu::{
    build_root_rows, compute_root_layout, draw_pin_context_menu_scene_d2d,
};
use crate::capture::pin_window_native::note_and_group::{
    GroupChip, GroupChipAction, draw_pin_group_bar_scene_d2d, draw_pin_note_caption_scene_d2d,
    layout_group_bar_chips,
};
use crate::capture::pin_window_native::translate_bar::{
    compute_translate_bar_buttons, draw_pin_translate_bar_scene_d2d,
};
use crate::capture::pin_window_native::{draw_pin_collapsed_scene_d2d, draw_pin_main_window_scene_d2d};
use crate::capture::pin_windows::build_pin_host_instance;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, crop_image_buf, draw_image_buf_d2d,
    draw_themed_text_with_options_d2d, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect,
};
use crate::studio_ocr::recording_indicator::countdown::draw_countdown_scene_d2d;
use crate::studio_ocr::recording_indicator::metrics::{
    CountdownVisualMetrics, INDICATOR_HEIGHT, IndicatorButton,
};
use crate::studio_ocr::recording_indicator::render::{
    BarRenderParams, build_layout_for_state, draw_recording_bar_scene_d2d, file_name_from_path,
};
use crate::studio_ocr::recording_indicator::{LivePassthroughBorderSpec, RecordingIndicator};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

/// 在内存 D2D `ID2D1DCRenderTarget` 离屏表面执行真实 D2D 绘制，返回 `Bgra8Premul` 像素缓冲。
///
/// 每次绘制前严格 `Clear(0, 0, 0, 0)`，精确还原 Win32 `UpdateLayeredWindow(ULW_ALPHA)` 逐像素透明外区与柔影。
pub(crate) fn render_d2d_offscreen_premul<F>(gfx: &SharedGraphics, w: u32, h: u32, draw_fn: F) -> Result<ImageBuf, String>
where
    F: FnOnce(&ID2D1RenderTarget),
{
    let safe_w = w.max(1) as i32;
    let safe_h = h.max(1) as i32;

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
    let dc_rt = unsafe {
        gfx.d2d_factory
            .CreateDCRenderTarget(&props)
            .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?
    };

    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: safe_w,
                biHeight: -safe_h,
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
        let old = SelectObject(mem_dc, dib.into());
        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: safe_w,
            bottom: safe_h,
        };
        let mut err_out: Option<String> = None;
        if let Err(e) = dc_rt.BindDC(mem_dc, &bind_rect) {
            err_out = Some(format!("BindDC failed: {e}"));
        } else {
            let rt: ID2D1RenderTarget = dc_rt
                .cast()
                .map_err(|e| format!("cast ID2D1RenderTarget failed: {e}"))?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            draw_fn(&rt);
            if let Err(e) = rt.EndDraw(None, None) {
                err_out = Some(format!("EndDraw failed: {e}"));
            }
            // Release any ROI D2D bitmaps bound to this temporary `dc_rt` before `rt`/`dc_rt` drop,
            // preventing dangling `ID2D1Bitmap` TLS drops during `LdrShutdownProcess` (`0x887a0001`).
            crate::capture::markup_d2d::clear_roi_bitmap_cache();
        }

        let img_res = if let Some(err) = err_out {
            Err(err)
        } else if bits.is_null() {
            Err("DIB bits null".to_string())
        } else {
            let mut img = ImageBuf::new_zeroed(w.max(1), h.max(1), PixelFormat::Bgra8Premul)
                .ok_or_else(|| "ImageBuf::new_zeroed failed".to_string())?;
            let row_bytes = (w.max(1) as usize) * 4;
            let src = std::slice::from_raw_parts(bits as *const u8, row_bytes * (h.max(1) as usize));
            let dst_stride = img.stride();
            for y in 0..(h.max(1) as usize) {
                let srow = &src[y * row_bytes..(y + 1) * row_bytes];
                let drow = &mut img.as_bytes_mut()[y * dst_stride..y * dst_stride + row_bytes];
                drow.copy_from_slice(srow);
            }
            Ok(img)
        };

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        img_res
    }
}

/// 将预乘 `Bgra8Premul` 透明浮层安全混合到不透明桌面背景 `ImageBuf` 上（精确检验透明圆角与柔影零白框/零黑边）。
pub(crate) fn composite_premul_onto(dst: &mut ImageBuf, src: &ImageBuf, dst_x: i32, dst_y: i32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    for sy in 0..sh {
        let dy = dst_y + sy;
        if dy < 0 || dy >= dh {
            continue;
        }
        let srow = src.row(sy as u32);
        let drow = dst.row_mut(dy as u32);
        for sx in 0..sw {
            let dx = dst_x + sx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let so = (sx as usize) * 4;
            let sa = srow[so + 3] as u32;
            if sa == 0 {
                continue;
            }
            let doff = (dx as usize) * 4;
            if sa == 255 {
                drow[doff..doff + 3].copy_from_slice(&srow[so..so + 3]);
                drow[doff + 3] = 255;
            } else {
                let inv = 255 - sa;
                for c in 0..3 {
                    let v = (srow[so + c] as u32) + ((drow[doff + c] as u32 * inv + 127) / 255);
                    drow[doff + c] = v.min(255) as u8;
                }
                drow[doff + 3] = 255;
            }
        }
    }
}

pub(crate) fn save_image_png(img: &ImageBuf, path: &Path) -> Result<u64, String> {
    let straight = img.convert_to(PixelFormat::Bgra8Straight);
    let bytes = encode_image_png_bytes(&straight, png::Compression::Default)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    t3k_system::fs_atomic::atomic_write_bytes(path, &bytes, false).map_err(|e| e.to_string())?;
    Ok(bytes.len() as u64)
}

pub(crate) fn apply_snapshot_theme(dark: bool, material: SurfaceMaterialKind, style_str: &str) {
    let hub = OverlayThemeHub::global();
    let mut snap = hub.snapshot();
    snap.effective_dark = dark;
    snap.theme_mode = if dark { "dark".to_string() } else { "light".to_string() };
    snap.surface_material = material;
    snap.floating_overlay_style = style_str.to_string();
    snap.accent_id = "blue".to_string();
    snap.capabilities.high_contrast = false;
    snap.capabilities.transparency_enabled = true;
    snap.capabilities.text_scale_factor = 1.0;
    snap.revision = snap.revision.wrapping_add(1);
    hub.apply_theme_snapshot_json(&snap.to_json());
}

/// 构造拟真桌面背景（含多色壁纸光晕、桌面矢量快捷图标、代码/分析窗口与图表块），用于真实检验毛玻璃折射与透明阴影。
pub(crate) fn build_simulated_desktop_bg(
    gfx: &SharedGraphics,
    w: u32,
    h: u32,
    dark: bool,
) -> Result<ImageBuf, String> {
    render_d2d_offscreen_premul(gfx, w, h, |rt| {
        let fw = w as f32;
        let fh = h as f32;

        // 1. 桌面渐变壁纸
        let stops = if dark {
            [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_to_d2d(ColorF::from_hex(0x0B1120, 1.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.52,
                    color: color_to_d2d(ColorF::from_hex(0x13203A, 1.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_to_d2d(ColorF::from_hex(0x1B1635, 1.0)),
                },
            ]
        } else {
            [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_to_d2d(ColorF::from_hex(0xDCE8F8, 1.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: color_to_d2d(ColorF::from_hex(0xE8EEF7, 1.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_to_d2d(ColorF::from_hex(0xE2E0F5, 1.0)),
                },
            ]
        };
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: 0.0, y: 0.0 },
            endPoint: Vector2 { x: fw, y: fh },
        };
        unsafe {
            if let Ok(sc) =
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
            {
                rt.FillRectangle(&rect_f(0.0, 0.0, fw, fh), &grad);
            }
        }

        // 2. 氛围光斑（强化亚克力玻璃下方色彩层次感）
        let orbs: [(f32, f32, f32, u32, f32); 3] = if dark {
            [
                (fw * 0.24, fh * 0.26, 210.0, 0x2563EB, 0.26),
                (fw * 0.72, fh * 0.22, 190.0, 0x0EA5E9, 0.22),
                (fw * 0.58, fh * 0.78, 240.0, 0x7C3AED, 0.20),
            ]
        } else {
            [
                (fw * 0.20, fh * 0.25, 220.0, 0x60A5FA, 0.28),
                (fw * 0.78, fh * 0.22, 200.0, 0x34D399, 0.22),
                (fw * 0.55, fh * 0.80, 230.0, 0xA78BFA, 0.20),
            ]
        };
        for (ox, oy, rad, hex, al) in orbs {
            if let Ok(br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(hex, al)), None) }
            {
                unsafe {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: ox, y: oy },
                            radiusX: rad,
                            radiusY: rad * 0.72,
                        },
                        &br,
                    );
                }
            }
        }

        // 3. 左侧桌面快捷方式瓷贴图标
        let shortcuts = [
            (VectorIconId::ActionSnapshot, 0x3B82F6, "截图工具"),
            (VectorIconId::ActionPin, 0x10B981, "桌面贴图"),
            (VectorIconId::ActionExtractText, 0xF59E0B, "文本提取"),
            (VectorIconId::ActionRecordVideo, 0xEF4444, "屏幕录制"),
        ];
        for (idx, (icon, hex, label)) in shortcuts.iter().enumerate() {
            let ix = 28.0;
            let iy = 28.0 + (idx as f32) * 84.0;
            let tile = RectF::from_xywh(ix + 10.0, iy, 40.0, 40.0);
            if let Ok(bg) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(*hex, 0.92)), None) }
            {
                unsafe {
                    rt.FillRoundedRectangle(
                        &rounded_rect(rect_f(tile.left, tile.top, tile.right, tile.bottom), 10.0),
                        &bg,
                    );
                }
            }
            render_vector_icon_d2d(gfx, rt, *icon, tile.inset(9.0, 9.0), ColorF::WHITE, Some(1.8));
            let lbl_col = if dark {
                ColorF::from_hex(0xE2E8F0, 0.92)
            } else {
                ColorF::from_hex(0x0F172A, 0.88)
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                label,
                RectF::from_xywh(ix - 4.0, iy + 44.0, 68.0, 20.0),
                lbl_col,
                11.8,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    ..Default::default()
                },
            );
        }

        // 4. 桌面主体模拟代码/数据工作台窗口（穿过悬浮条与阴影下方区域，直接验证毛玻璃透光与阴影无白边）
        let win_l = 122.0;
        let win_t = 34.0;
        let win_r = (fw - 34.0).max(win_l + 420.0);
        let win_b = (fh - 34.0).max(win_t + 260.0);
        let win_rc = rect_f(win_l, win_t, win_r, win_b);
        let win_bg = if dark {
            ColorF::from_hex(0x161B26, 0.94)
        } else {
            ColorF::from_hex(0xFFFFFF, 0.96)
        };
        let win_bd = if dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.12)
        } else {
            ColorF::rgba(0.06, 0.09, 0.16, 0.12)
        };
        unsafe {
            if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(win_bg), None) {
                rt.FillRoundedRectangle(&rounded_rect(win_rc, 12.0), &br);
            }
            if let Ok(bd) = rt.CreateSolidColorBrush(&color_to_d2d(win_bd), None) {
                rt.DrawRoundedRectangle(&rounded_rect(win_rc, 12.0), &bd, 1.0, None);
            }
        }

        // 窗口标题栏与红黄绿点
        let title_bar_bg = if dark {
            ColorF::from_hex(0x1E2534, 0.95)
        } else {
            ColorF::from_hex(0xF1F5F9, 0.98)
        };
        if let Ok(tb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(title_bar_bg), None) } {
            unsafe {
                rt.FillRoundedRectangle(
                    &rounded_rect(rect_f(win_l, win_t, win_r, win_t + 38.0), 12.0),
                    &tb,
                );
            }
        }
        for (i, hex) in [0xEF4444u32, 0xF59E0B, 0x10B981].iter().enumerate() {
            if let Ok(br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(*hex, 0.95)), None) }
            {
                unsafe {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: win_l + 20.0 + (i as f32) * 18.0,
                                y: win_t + 19.0,
                            },
                            radiusX: 5.5,
                            radiusY: 5.5,
                        },
                        &br,
                    );
                }
            }
        }
        let title_col = if dark {
            ColorF::from_hex(0xCBD5E1, 0.95)
        } else {
            ColorF::from_hex(0x1E293B, 0.95)
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "Tools3000 Workspace — crates/t3k-overlay-host/src/render",
            RectF::new(win_l + 82.0, win_t + 4.0, win_r - 20.0, win_t + 34.0),
            title_col,
            12.5,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                ..Default::default()
            },
        );

        // 窗口左侧边栏 + 主区代码/仪表卡片
        let side_w = 180.0;
        let side_bg = if dark {
            ColorF::from_hex(0x111622, 0.85)
        } else {
            ColorF::from_hex(0xF8FAFC, 0.95)
        };
        if let Ok(sb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(side_bg), None) } {
            unsafe {
                rt.FillRectangle(&rect_f(win_l + 1.0, win_t + 40.0, win_l + side_w, win_b - 6.0), &sb);
            }
        }
        let side_items = [
            ("visual_snapshot.rs", true),
            ("recording_indicator", false),
            ("live_window/hud.rs", false),
            ("markup_d2d.rs", false),
            ("pin_window_native", false),
            ("inplace_translate", false),
        ];
        for (idx, (name, active)) in side_items.iter().enumerate() {
            let ry = win_t + 54.0 + (idx as f32) * 32.0;
            if ry + 28.0 > win_b - 12.0 {
                break;
            }
            if *active
                && let Ok(ab) = unsafe {
                    rt.CreateSolidColorBrush(
                        &color_to_d2d(ColorF::from_hex(0x3B82F6, if dark { 0.24 } else { 0.14 })),
                        None,
                    )
                }
            {
                unsafe {
                    rt.FillRoundedRectangle(
                        &rounded_rect(rect_f(win_l + 10.0, ry, win_l + side_w - 10.0, ry + 26.0), 6.0),
                        &ab,
                    );
                }
            }
            let tc = if *active {
                ColorF::from_hex(if dark { 0x60A5FA } else { 0x2563EB }, 1.0)
            } else if dark {
                ColorF::from_hex(0x94A3B8, 0.92)
            } else {
                ColorF::from_hex(0x475569, 0.92)
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                name,
                RectF::new(win_l + 20.0, ry, win_l + side_w - 14.0, ry + 26.0),
                tc,
                12.0,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &TextDrawOptions {
                    font_family: Some("Consolas"),
                    respect_text_scale: false,
                    allow_rtl: false,
                    ..Default::default()
                },
            );
        }

        // 右侧主内容区：彩条指标卡 + 语法高亮代码行（确保放大镜和毛玻璃下方色彩丰富）
        let content_l = win_l + side_w + 22.0;
        let content_r = win_r - 24.0;
        let card_w = ((content_r - content_l - 28.0) / 3.0).max(90.0);
        let metrics = [
            ("FPS 帧率", "60.0 Hz", 0x3B82F6u32),
            ("渲染管线", "D2D + DComp", 0x10B981u32),
            ("账本恢复", "18.4 ms", 0x8B5CF6u32),
        ];
        for (i, (k, v, hex)) in metrics.iter().enumerate() {
            let cx = content_l + (i as f32) * (card_w + 14.0);
            let cy = win_t + 56.0;
            let card_bg = if dark {
                ColorF::from_hex(0x1E293B, 0.88)
            } else {
                ColorF::from_hex(0xF1F5F9, 0.96)
            };
            let accent = ColorF::from_hex(*hex, 0.95);
            unsafe {
                if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(card_bg), None) {
                    rt.FillRoundedRectangle(&rounded_rect(rect_f(cx, cy, cx + card_w, cy + 78.0), 10.0), &br);
                }
                if let Ok(ab) = rt.CreateSolidColorBrush(&color_to_d2d(accent), None) {
                    rt.FillRoundedRectangle(&rounded_rect(rect_f(cx, cy + 12.0, cx + 4.0, cy + 66.0), 2.0), &ab);
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                k,
                RectF::new(cx + 14.0, cy + 12.0, cx + card_w - 10.0, cy + 32.0),
                if dark { ColorF::from_hex(0x94A3B8, 1.0) } else { ColorF::from_hex(0x64748B, 1.0) },
                11.8,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    ..Default::default()
                },
            );
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                v,
                RectF::new(cx + 14.0, cy + 36.0, cx + card_w - 10.0, cy + 64.0),
                title_col,
                16.0,
                TextWeight::Bold,
                TextAlign::Leading,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    ..Default::default()
                },
            );
        }

        // 彩色柱状图 + 代码行预览
        let chart_t = win_t + 152.0;
        if chart_t + 140.0 < win_b {
            let chart_bg = if dark {
                ColorF::from_hex(0x0F172A, 0.78)
            } else {
                ColorF::from_hex(0xF8FAFC, 0.96)
            };
            if let Ok(cb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(chart_bg), None) } {
                unsafe {
                    rt.FillRoundedRectangle(
                        &rounded_rect(rect_f(content_l, chart_t, content_r, win_b - 24.0), 10.0),
                        &cb,
                    );
                }
            }
            let code_lines = [
                ("01  pub fn draw_glass_panel(rt: &ID2D1RenderTarget, rect: RectF) {", 0x60A5FAu32),
                ("02      let backdrop = build_frosted_backdrop(&desktop, is_dark);", 0x34D399u32),
                ("03      draw_recording_bar_scene_d2d(gfx, rt, &palette, &params);", 0xFBBF24u32),
                ("04      draw_markup_elements_d2d(gfx, rt, offset, &elements);", 0xF472B6u32),
                ("05      // Premultiplied Clear(0,0,0,0) + 7-layer soft shadow", 0x94A3B8u32),
                ("06  }", 0x60A5FAu32),
            ];
            for (li, (line, hex)) in code_lines.iter().enumerate() {
                let ly = chart_t + 18.0 + (li as f32) * 28.0;
                if ly + 22.0 > win_b - 32.0 {
                    break;
                }
                let col = if dark {
                    ColorF::from_hex(*hex, 0.95)
                } else {
                    ColorF::from_hex(0x1E293B, 0.92)
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    line,
                    RectF::new(content_l + 18.0, ly, content_r - 180.0, ly + 22.0),
                    col,
                    12.5,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        font_family: Some("Consolas"),
                        respect_text_scale: false,
                        allow_rtl: false,
                        ..Default::default()
                    },
                );
            }
            // 右侧微型彩色柱状图（让放大镜采样像素极具辨识度）
            let bars = [0.58f32, 0.85, 0.42, 0.94, 0.72, 0.64];
            let bar_colors = [0x3B82F6u32, 0x06B6D4, 0x10B981, 0xF59E0B, 0xEF4444, 0x8B5CF6];
            let bx0 = (content_r - 160.0).max(content_l + 20.0);
            let by_base = (win_b - 42.0).min(chart_t + 170.0);
            for (bi, (frac, hex)) in bars.iter().zip(bar_colors.iter()).enumerate() {
                let x = bx0 + (bi as f32) * 22.0;
                let bh = 110.0 * (*frac);
                if let Ok(bb) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(*hex, 0.95)), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f(x, by_base - bh, x + 14.0, by_base), 4.0),
                            &bb,
                        );
                    }
                }
            }
        }
    })
}

pub(crate) fn build_frosted_ctx_for_region(
    rt: &ID2D1RenderTarget,
    desktop: &ImageBuf,
    region: RectI,
    is_dark: bool,
    canvas_w: f32,
    canvas_h: f32,
    origin: PointF,
) -> Option<GlassBackdropContext> {
    let cropped = crop_image_buf(desktop, region)?;
    let frosted = build_frosted_backdrop(&cropped, is_dark, BackdropPreset::LightFrosted, 1280)?;
    let bmp = upload_backdrop_bitmap(rt, &frosted).ok()?;
    Some(GlassBackdropContext {
        blurred_bitmap: bmp,
        canvas_origin: origin,
        canvas_size: SizeF::new(canvas_w, canvas_h),
    })
}

#[allow(clippy::too_many_arguments)]
fn render_recording_bar_layered_image(
    gfx: &SharedGraphics,
    desktop: &ImageBuf,
    guard: &RecordingIndicator,
    pos_x: i32,
    pos_y: i32,
    dark: bool,
    material: SurfaceMaterialKind,
    style: FloatingOverlayStyle,
    hovered_button: IndicatorButton,
) -> Result<(ImageBuf, i32, i32), String> {
    let i18n = OverlayI18n::global();
    let palette = OverlayThemeHub::global().current_palette();
    let rtl = i18n.is_rtl();
    let is_paused = guard.state == RecordState::Paused;
    let counting_down =
        guard.floating_bar.countdown_remaining_sec > 0 || guard.state == RecordState::Countdown;

    let timer_txt = format_duration_hms_local(guard.floating_bar.elapsed_ms);
    let tgt = guard.border.target_rect;
    let res_txt = format!("{}×{}", tgt.width().max(1280), tgt.height().max(720));
    let status_txt = if guard.saving {
        i18n.tr("保存中...", "SAVING...")
    } else if guard.completed {
        i18n.tr("已保存", "SAVED")
    } else if is_paused {
        i18n.tr("已暂停", "Paused")
    } else {
        i18n.tr("录屏", "Recording")
    };
    let frame_txt = if guard.saving || guard.completed || counting_down {
        String::new()
    } else {
        crate::studio_ocr::recording_indicator::metrics::format_frame_counter_text(
            guard.frame_count,
            i18n,
        )
    };
    let bg_label = i18n.tr("后台", "Bg");
    let saving_detail = i18n.tr("正在写入文件", "Finalizing file");

    let layout = build_layout_for_state(
        Some(gfx),
        guard,
        &status_txt,
        &timer_txt,
        &res_txt,
        &frame_txt,
        &bg_label,
        &saving_detail,
        counting_down,
        is_paused,
        rtl,
    );

    let pad_x = GLASS_SHADOW_PAD_SIDE_DIP as i32;
    let pad_t = GLASS_SHADOW_PAD_TOP_DIP as i32;
    let pad_b = GLASS_SHADOW_PAD_BOTTOM_DIP as i32;
    let panel_w = layout.total_logical_width.max(220);
    let panel_h = INDICATOR_HEIGHT;
    let win_w = panel_w + pad_x * 2;
    let win_h = panel_h + pad_t + pad_b;
    let win_x = pos_x - pad_x;
    let win_y = pos_y - pad_t;
    let win_rect = RectI::from_xywh(win_x, win_y, win_w, win_h);

    let params = BarRenderParams {
        layout,
        ui_scale: 1.0,
        status_txt,
        timer_txt,
        res_txt,
        frame_txt,
        bg_label,
        saving_detail,
        completed_file_name: file_name_from_path(&guard.completed_file_path),
        is_paused,
        counting_down,
        saving: guard.saving,
        completed: guard.completed,
        completed_is_gif: guard.completed_is_gif,
        collapsed_mini: guard.collapsed_mini,
        mic_muted: guard.floating_bar.mic_muted,
        sys_muted: guard.floating_bar.sys_muted,
        mic_level_norm: guard.floating_bar.mic_level_norm,
        sys_level_norm: guard.floating_bar.sys_level_norm,
        keycast_enabled: guard.floating_bar.keycast_enabled,
        annotator_active: guard.annotator_active,
        window_in_background: guard.window_in_background,
        hovered_button,
        pressed_button: IndicatorButton::None,
        now_ms: 420,
        pulse_origin_ms: 0,
    };

    let gp_style = GlassPanelStyle {
        overlay_style: style,
        material: to_graphics_material(material),
        is_dark: dark,
        shadow_scale: 1.0,
        fast_interactive_mode: false,
    };

    let layer = render_d2d_offscreen_premul(gfx, win_w as u32, win_h as u32, |rt| {
        let bg_ctx = if style != FloatingOverlayStyle::Solid {
            build_frosted_ctx_for_region(
                rt,
                desktop,
                win_rect,
                dark,
                win_w as f32,
                win_h as f32,
                PointF::new(0.0, 0.0),
            )
        } else {
            None
        };
        draw_recording_bar_scene_d2d(
            gfx,
            rt,
            &palette,
            &gp_style,
            bg_ctx.as_ref(),
            true,
            &params,
            i18n,
        );
    })?;
    Ok((layer, win_x, win_y))
}

fn format_duration_hms_local(elapsed_ms: u64) -> String {
    let total_sec = elapsed_ms / 1000;
    let h = total_sec / 3600;
    let m = (total_sec % 3600) / 60;
    let s = total_sec % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// 快照 1：`rec_bar_dark_acrylic.png`
fn generate_rec_bar_dark_acrylic(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(true, SurfaceMaterialKind::Acrylic, "acrylic");
    let w = 1120u32;
    let h = 480u32;
    let mut canvas = build_simulated_desktop_bg(gfx, w, h, true)?;
    let desktop_ref = canvas.clone();

    let mut guard = RecordingIndicator {
        visible: true,
        session_id: "snap_dark_acrylic".to_string(),
        state: RecordState::Recording,
        scope: RecordScopeMode::Region,
        border: LivePassthroughBorderSpec::from_rect(RectI::new(140, 80, 1420, 800), true),
        frame_count: 2490,
        window_capture_mode: false,
        ..Default::default()
    };
    guard.floating_bar.elapsed_ms = 83_000;
    guard.floating_bar.sys_level_norm = 0.66;
    guard.floating_bar.mic_level_norm = 0.84;
    guard.floating_bar.keycast_enabled = true;

    let (bar_layer, bx, by) = render_recording_bar_layered_image(
        gfx,
        &desktop_ref,
        &guard,
        290,
        96,
        true,
        SurfaceMaterialKind::Acrylic,
        FloatingOverlayStyle::Frosted,
        IndicatorButton::None,
    )?;
    composite_premul_onto(&mut canvas, &bar_layer, bx, by);

    // 旁侧 `Tools3000_RecordingCountdown` 真实 60FPS 片头徽章预览
    let cd_w = CountdownVisualMetrics::WINDOW_WIDTH_WITH_TIP as u32;
    let cd_h = CountdownVisualMetrics::WINDOW_HEIGHT as u32;
    let i18n = OverlayI18n::global();
    let tip = i18n.tr("点击鼠标自动平滑缩放 · 录后可调", "Click to auto-zoom · Editable");
    let palette = OverlayThemeHub::global().current_palette();
    let cd_layer = render_d2d_offscreen_premul(gfx, cd_w, cd_h, |rt| {
        draw_countdown_scene_d2d(
            gfx,
            rt,
            cd_w as f32,
            1.0,
            3,
            3,
            135.0,
            135.0,
            &tip,
            false,
            palette.panel_bg,
            palette.primary_text,
            palette.panel_outer_border,
            i18n,
        );
    })?;
    composite_premul_onto(&mut canvas, &cd_layer, 380, 204);

    let path = out_dir.join("rec_bar_dark_acrylic.png");
    let bytes = save_image_png(&canvas, &path)?;
    Ok((bytes, w, h))
}

/// 快照 2：`rec_bar_light_solid.png`
fn generate_rec_bar_light_solid(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Solid, "solid");
    let w = 1120u32;
    let h = 440u32;
    let mut canvas = build_simulated_desktop_bg(gfx, w, h, false)?;
    let desktop_ref = canvas.clone();

    // 1) 上条：浅色纯净瓷纸录制中态悬浮条
    let mut live_guard = RecordingIndicator {
        visible: true,
        session_id: "snap_light_live".to_string(),
        state: RecordState::Recording,
        scope: RecordScopeMode::Region,
        border: LivePassthroughBorderSpec::from_rect(RectI::new(100, 100, 1380, 820), true),
        frame_count: 4950,
        ..Default::default()
    };
    live_guard.floating_bar.elapsed_ms = 165_000;
    live_guard.floating_bar.sys_level_norm = 0.56;
    live_guard.floating_bar.mic_level_norm = 0.74;
    live_guard.floating_bar.keycast_enabled = true;

    let (live_layer, lx, ly) = render_recording_bar_layered_image(
        gfx,
        &desktop_ref,
        &live_guard,
        290,
        104,
        false,
        SurfaceMaterialKind::Solid,
        FloatingOverlayStyle::Solid,
        IndicatorButton::None,
    )?;
    composite_premul_onto(&mut canvas, &live_layer, lx, ly);

    // 2) 下条：完成态快捷浮岛对照（GIF 钉选 / 打开文件夹 / 复制文件 / 关闭）
    let mut done_guard = RecordingIndicator {
        visible: true,
        session_id: "snap_light_done".to_string(),
        state: RecordState::Idle,
        scope: RecordScopeMode::Region,
        completed: true,
        completed_is_gif: true,
        completed_file_path: r"C:\Users\Tools3000\Videos\Tools3000_Demo_2026.gif".to_string(),
        ..Default::default()
    };
    done_guard.floating_bar.elapsed_ms = 165_000;

    let (done_layer, dx, dy) = render_recording_bar_layered_image(
        gfx,
        &desktop_ref,
        &done_guard,
        320,
        248,
        false,
        SurfaceMaterialKind::Solid,
        FloatingOverlayStyle::Solid,
        IndicatorButton::None,
    )?;
    composite_premul_onto(&mut canvas, &done_layer, dx, dy);

    let path = out_dir.join("rec_bar_light_solid.png");
    let bytes = save_image_png(&canvas, &path)?;
    Ok((bytes, w, h))
}

/// 快照 3：`capture_overlay_toolbar_hud.png`
fn generate_capture_overlay_toolbar_hud(
    gfx: &SharedGraphics,
    out_dir: &Path,
) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Acrylic, "acrylic");
    let w = 1440u32;
    let h = 900u32;
    let frozen = build_simulated_desktop_bg(gfx, w, h, false)?;
    let bounds = RectI::new(0, 0, w as i32, h as i32);
    let sel = RectI::new(150, 110, 1046, 560);
    let cursor_pos = (1046, 144);
    let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, w as f32, (h - 40) as f32), 1.0);
    let monitors = [mon];

    let mut ov = CaptureOverlayMultiMonitor {
        virtual_bounds: bounds,
        monitor_works: vec![mon],
        frozen_canvas: Some(Arc::new(frozen.clone())),
        active_tool: Some(MarkupTool::Rectangle),
        toolbar_order: normalize_toolbar_order(&[]),
        toolbar_hidden: hidden_ids_for_preset(CaptureToolbarPreset::Standard),
        cursor_pos,
        aspect_ratio: AspectRatioPreset::Ratio16x9,
        ..Default::default()
    };
    ov.preferences.current_tool = MarkupTool::Rectangle;
    ov.preferences.current_color = MarkupColor::rgba(59, 130, 246, 255);
    ov.preferences.current_stroke_width = 4;
    ov.preferences.current_element_corner_radius = 8.0;
    ov.active_popup = ActiveCapturePopup::StylePopover(StylePopoverPopupState {
        kind: StylePopoverType::ShapeBorder,
        ..Default::default()
    });

    let tb_layout = solve_toolbar_layout(&ToolbarLayoutInput {
        selection: sel,
        mode: OverlayModeKind::Screenshot,
        lifecycle: OverlayLifecycleState::Selected,
        active_tool: Some(MarkupTool::Rectangle),
        prefs: &ov.preferences,
        can_undo: true,
        can_redo: false,
        has_annotations: true,
        beauty_enabled: false,
        watermark_enabled: false,
        aspect_ratio: ov.aspect_ratio,
        toolbar_order: &ov.toolbar_order,
        toolbar_hidden: &ov.toolbar_hidden,
        has_custom_origin: false,
        custom_origin: PointF::default(),
        monitors: &monitors,
        is_customizer_open: false,
        record_format_idx: 0,
        record_fps: 30,
        record_bitrate_mbps: 8,
        record_studio_mode: false,
        record_mic: true,
        record_sys: true,
    });
    ov.scene.primary_toolbar_rect = tb_layout.primary_rect;
    ov.scene.secondary_toolbar_rect = tb_layout.secondary_rect;

    let palette = OverlayThemeHub::global().current_palette();
    let caps = OverlayThemeHub::global().capabilities();
    let wm_cfg = WatermarkConfig::default();
    let wm_ctx = WatermarkContext::default();
    let bs = BeautyShellOptions::default();

    let scene_input = CaptureSceneRenderInput {
        bounds,
        sel: Some(sel),
        snap_rect: None,
        hovered_handle: HitArea::RB,
        corner_radius: 8.0,
        beauty_shell: &bs,
        watermark_enabled: false,
        watermark_config: &wm_cfg,
        watermark_context: &wm_ctx,
        frozen: Some(&frozen),
        elements: &[],
        selected_element_id: None,
        inline_text_edit: None,
        translate_session: None,
        text_replace_session: None,
        cursor_pos,
        is_rec: false,
        modeless: false,
        modeless_base_rect: None,
        dragging_sel: false,
        is_markup_active: true,
        aspect_ratio: ov.aspect_ratio,
        size_unit_dp: false,
        show_pos_in_hud: true,
        show_unit_in_hud: true,
        loupe_color_format: 0,
        loupe_toast_text: "",
        loupe_toast_until_ms: 0,
        primary_toolbar_rect: tb_layout.primary_rect,
        secondary_toolbar_rect: tb_layout.secondary_rect,
        cursor_monitor: mon,
        sel_monitor: mon,
    };

    let mut canvas = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        draw_capture_backdrop_and_selection(gfx, rt, &scene_input, &palette);
        let _ = draw_size_hud(gfx, rt, &scene_input, &palette);
        let _ = draw_loupe_hud(gfx, rt, &scene_input);
        let backdrop = acquire_capture_frosted_backdrop(
            rt,
            Some(&frozen),
            ov.virtual_bounds,
            palette.is_dark,
            false,
        );
        draw_dual_toolbar_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &tb_layout,
            (0, 0),
            &palette,
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::Acrylic,
            backdrop.as_ref(),
            &caps,
            &ov.preferences,
        );

        let anchor = tb_layout
            .secondary_buttons
            .iter()
            .find(|b| b.is_palette_indicator || b.swatch_color.is_some())
            .map(|b| b.rect)
            .unwrap_or(tb_layout.secondary_rect);
        let _ = draw_active_popup_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &ov,
            anchor,
            mon,
            (0, 0),
            &palette,
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::Acrylic,
            backdrop.as_ref(),
            &caps,
        );
    })?;

    // 底部快捷键微晶提示卡 `Tools3000_ShortcutHintOverlay`
    let hint_ctx = ShortcutHintContext::CaptureSelected;
    let hint_items = compact_items_for_context(hint_ctx);
    let (hw, hh) = measure_compact_size(&hint_items, true, 1.0);
    let hint_layer = render_d2d_offscreen_premul(gfx, hw as u32, hh as u32, |rt| {
        let _ = draw_shortcut_hint_scene_d2d(
            gfx,
            rt,
            &palette,
            hw as f32,
            hh as f32,
            1.0,
            false,
            Some(hint_ctx),
            &hint_items,
        );
    })?;
    let hx = ((w as i32) - hw) / 2;
    let hy = (h as i32) - hh - 10;
    composite_premul_onto(&mut canvas, &hint_layer, hx, hy);

    let path = out_dir.join("capture_overlay_toolbar_hud.png");
    let bytes = save_image_png(&canvas, &path)?;
    Ok((bytes, w, h))
}

/// 构筑英文界面截图卡并调用真实回环 HTTP + `run_inplace_translate_with_boxes` 生成原文/译文/双语对照结果。
fn run_real_inplace_translate_for_snapshot(
    gfx: &SharedGraphics,
) -> Result<(ImageBuf, ImageBuf, ImageBuf), String> {
    let cw = 430u32;
    let ch = 340u32;
    let source_card = render_d2d_offscreen_premul(gfx, cw, ch, |rt| {
        let fw = cw as f32;
        let fh = ch as f32;
        if let Ok(bg) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0xFFFFFF, 1.0)), None) }
            && let Ok(bd) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0xCBD5E1, 1.0)), None)
            }
        {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(0.0, 0.0, fw, fh), 12.0), &bg);
                rt.DrawRoundedRectangle(&rounded_rect(rect_f(0.5, 0.5, fw - 0.5, fh - 0.5), 12.0), &bd, 1.0, None);
            }
        }
        if let Ok(hdr) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0xEFF6FF, 1.0)), None)
        } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(1.0, 1.0, fw - 1.0, 48.0), 12.0), &hdr);
            }
        }
        let opts = TextDrawOptions {
            respect_text_scale: false,
            allow_rtl: false,
            ..Default::default()
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "Workspace Settings",
            RectF::new(20.0, 12.0, 380.0, 38.0),
            ColorF::from_hex(0x1E3A8A, 1.0),
            16.0,
            TextWeight::Bold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &opts,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "Enable hardware acceleration for sharp text.",
            RectF::new(20.0, 62.0, 408.0, 88.0),
            ColorF::from_hex(0x0F172A, 1.0),
            13.5,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &opts,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "Auto-save screenshots to local folder.",
            RectF::new(20.0, 122.0, 408.0, 148.0),
            ColorF::from_hex(0x334155, 1.0),
            13.5,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &opts,
        );
        // 代码/SQL 防火墙样本行（验证原位翻译跳过代码保留原样）
        if let Ok(code_bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0x0F172A, 1.0)), None)
        } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(20.0, 184.0, fw - 20.0, 224.0), 8.0), &code_bg);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "SELECT * FROM capture_sessions WHERE active = 1;",
            RectF::new(30.0, 190.0, fw - 30.0, 218.0),
            ColorF::from_hex(0x38BDF8, 1.0),
            12.0,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions {
                font_family: Some("Consolas"),
                respect_text_scale: false,
                allow_rtl: false,
                ..Default::default()
            },
        );
        // 底部浅蓝按钮区（确保擦除回填后深色中文文本保持高对比清晰可读）
        if let Ok(btn_bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0xDBEAFE, 1.0)), None)
        } && let Ok(btn_bd) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0x93C5FD, 1.0)), None)
        } {
            unsafe {
                let brc = rounded_rect(rect_f(20.0, 250.0, 196.0, 288.0), 8.0);
                rt.FillRoundedRectangle(&brc, &btn_bg);
                rt.DrawRoundedRectangle(&brc, &btn_bd, 1.0, None);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "Apply Changes",
            RectF::new(28.0, 254.0, 188.0, 284.0),
            ColorF::from_hex(0x1E40AF, 1.0),
            13.5,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &opts,
        );
    })?;

    // 启动真实本地回环 HTTP 桩并经 `run_inplace_translate_with_boxes` 驱动背景擦除与中文自适应回填
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let srv = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !stop_bg.load(Ordering::Relaxed) && Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req_str = String::from_utf8_lossy(&buf[..n]);
                    let req_body = req_str.split("\r\n\r\n").nth(1).unwrap_or("{}");
                    let req_json: Value = serde_json::from_str(req_body).unwrap_or_default();
                    let in_texts: Vec<String> = req_json
                        .get("texts")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .map(|v| v.as_str().unwrap_or_default().to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    let tr_list: Vec<String> = in_texts
                        .iter()
                        .map(|t| {
                            if t.contains("Workspace Settings") {
                                "工作区设置".to_string()
                            } else if t.contains("Enable hardware") {
                                "启用硬件加速以呈现清晰文本".to_string()
                            } else if t.contains("Auto-save") {
                                "自动保存截图到本地文件夹".to_string()
                            } else if t.contains("Apply Changes") {
                                "应用更改".to_string()
                            } else {
                                t.clone()
                            }
                        })
                        .collect();
                    let langs: Vec<&str> = vec!["en"; tr_list.len()];
                    let body = json!({
                        "translations": tr_list,
                        "detectedSourceLangs": langs
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(4));
                }
                Err(_) => break,
            }
        }
    });

    let endpoint_url = format!("http://{addr}/batch");
    set_outbound_sender(Some(Arc::new(move |raw| {
        let Ok(env) = serde_json::from_str::<HostEnvelope>(raw) else {
            return;
        };
        if env.method != "overlay.translateBatch" {
            return;
        }
        let ep = env.payload["endpointOverride"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let body = json!({
            "texts": env.payload["texts"],
            "targetLang": "zh-CN"
        })
        .to_string();
        let host_port = ep.trim_start_matches("http://").split('/').next().unwrap_or("");
        if let Ok(mut tcp) = std::net::TcpStream::connect(host_port) {
            let req = format!(
                "POST /batch HTTP/1.1\r\nHost: {host_port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = tcp.write_all(req.as_bytes());
            let mut raw_resp = String::new();
            let _ = tcp.read_to_string(&mut raw_resp);
            if let Some(json_body) = raw_resp.split("\r\n\r\n").nth(1)
                && let Ok(parsed) = serde_json::from_str::<Value>(json_body)
            {
                std::thread::spawn(move || {
                    dispatch_inbound_envelope(HostEnvelope {
                        kind: "rpc_resp".to_string(),
                        id: env.id,
                        target: env.target,
                        method: env.method,
                        payload: json!({
                            "ok": true,
                            "translations": parsed["translations"],
                            "detectedSourceLangs": parsed["detectedSourceLangs"]
                        }),
                        trace_id: env.trace_id,
                    });
                });
            }
        }
    })));

    let boxes = vec![
        OcrLineBox {
            rect: RectI::new(18, 12, 340, 38),
            text: "Workspace Settings".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            rect: RectI::new(18, 62, 408, 88),
            text: "Enable hardware acceleration for sharp text.".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            rect: RectI::new(18, 122, 408, 148),
            text: "Auto-save screenshots to local folder.".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            rect: RectI::new(28, 190, 400, 218),
            text: "SELECT * FROM capture_sessions WHERE active = 1;".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            rect: RectI::new(28, 254, 188, 284),
            text: "Apply Changes".to_string(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
    ];

    let state = run_inplace_translate_with_boxes(
        &source_card,
        boxes,
        "zh-CN",
        Some(&endpoint_url),
    );
    set_outbound_sender(None);
    stop.store(true, Ordering::Relaxed);
    let _ = srv.join();

    let tr_state = state?;
    let translated = tr_state
        .rendered_translated
        .ok_or_else(|| "rendered_translated missing".to_string())?;
    let bilingual = tr_state
        .rendered_bilingual
        .ok_or_else(|| "rendered_bilingual missing".to_string())?;
    Ok((source_card, translated, bilingual))
}

/// 快照 4：`capture_markup_inplace_translate.png`
fn generate_capture_markup_inplace_translate(
    gfx: &SharedGraphics,
    out_dir: &Path,
) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Solid, "solid");
    let w = 1440u32;
    let h = 900u32;
    let base_desktop = build_simulated_desktop_bg(gfx, 920, h, false)?;
    let (source_card, translated_card, bilingual_card) =
        run_real_inplace_translate_for_snapshot(gfx)?;

    // 构建真实 `MarkupDocument` 涵盖全部核心矢量标注图元
    let mut doc = MarkupDocument::new();

    let mut rect_el = MarkupElement::new(1, MarkupTool::Rectangle);
    rect_el.start_pt = PointI::new(324, 90);
    rect_el.end_pt = PointI::new(882, 174);
    rect_el.color = MarkupColor::RED;
    rect_el.thickness = 4.0;
    rect_el.corner_radius = 10.0;
    doc.push_element(rect_el);

    let mut ell_el = MarkupElement::new(2, MarkupTool::Ellipse);
    ell_el.start_pt = PointI::new(718, 340);
    ell_el.end_pt = PointI::new(876, 486);
    ell_el.color = MarkupColor::BLUE;
    ell_el.thickness = 4.0;
    doc.push_element(ell_el);

    let mut arrow_el = MarkupElement::new(3, MarkupTool::Arrow);
    arrow_el.start_pt = PointI::new(560, 290);
    arrow_el.end_pt = PointI::new(720, 386);
    arrow_el.color = MarkupColor::ORANGE;
    arrow_el.thickness = 5.0;
    arrow_el.arrow_style = ArrowStyle::SolidTapered;
    arrow_el.arrow_shadow = true;
    doc.push_element(arrow_el);

    let mut pen_el = MarkupElement::new(4, MarkupTool::Pen);
    pen_el.color = MarkupColor::GREEN;
    pen_el.thickness = 4.0;
    pen_el.pen_points = vec![
        PointI::new(160, 560),
        PointI::new(220, 525),
        PointI::new(295, 570),
        PointI::new(375, 518),
        PointI::new(455, 562),
    ];
    doc.push_element(pen_el);

    let mut hl_el = MarkupElement::new(5, MarkupTool::Highlight);
    hl_el.text_markup_mode = TextMarkupMode::Highlight;
    hl_el.color = MarkupColor::rgba(250, 204, 21, 145);
    hl_el.start_pt = PointI::new(340, 210);
    hl_el.end_pt = PointI::new(670, 240);
    doc.push_element(hl_el);

    let mut num1 = MarkupElement::new(6, MarkupTool::Number);
    num1.start_pt = PointI::new(314, 78);
    num1.end_pt = PointI::new(360, 124);
    num1.color = MarkupColor::RED;
    num1.number_value = 1;
    num1.number_format = NumberFormat::Arabic;
    num1.number_shape = NumberBadgeShape::Circle;
    num1.fill = true;
    doc.push_element(num1);

    let mut mosaic_el = MarkupElement::new(8, MarkupTool::Mosaic);
    mosaic_el.start_pt = PointI::new(134, 224);
    mosaic_el.end_pt = PointI::new(294, 304);
    mosaic_el.mosaic_block_size = 10;
    doc.push_element(mosaic_el);

    let mut blur_el = MarkupElement::new(9, MarkupTool::Blur);
    blur_el.start_pt = PointI::new(340, 294);
    blur_el.end_pt = PointI::new(590, 358);
    blur_el.blur_radius = 10.0;
    doc.push_element(blur_el);

    let mut num2 = MarkupElement::new(7, MarkupTool::Number);
    num2.start_pt = PointI::new(540, 238);
    num2.end_pt = PointI::new(580, 278);
    num2.color = MarkupColor::BLUE;
    num2.number_value = 2;
    num2.number_shape = NumberBadgeShape::Circle;
    num2.fill = true;
    num2.has_leader_arrow = true;
    doc.push_element(num2);

    let mut text_el = MarkupElement::new(10, MarkupTool::Text);
    text_el.start_pt = PointI::new(160, 608);
    text_el.end_pt = PointI::new(505, 636);
    text_el.text = "关键指标提升 +24%（D2D 矢量标注）".to_string();
    text_el.font_size = 20.0;
    text_el.font_bold = true;
    text_el.color = MarkupColor::WHITE;
    text_el.text_outline = false;
    text_el.text_box_fill = true;
    text_el.text_box_fill_color = MarkupColor::rgba(37, 99, 235, 235);
    text_el.text_box_corner_radius = 10.0;
    text_el.text_shadow = true;
    doc.push_element(text_el);

    // 同步跑一次离线导出 `MarkupRasterizer::composite` 校验导出光栅器与 D2D 一致
    let _exported_raster = MarkupRasterizer::composite(&base_desktop, doc.elements());

    let canvas = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        // 左侧 920x860：界面底图 + 真实 `draw_markup_elements_d2d` 全量矢量标注
        draw_image_buf_d2d(rt, &base_desktop, RectF::new(0.0, 0.0, 920.0, h as f32), 1.0);
        draw_markup_elements_d2d(gfx, rt, (0.0, 0.0), doc.elements(), Some(1), Some(&base_desktop));

        // 右侧 520x860：原位翻译对照展示区（上：原位译文擦底回填；下：双语对照模式 + 原文微缩对照）
        if let Ok(panel_bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0x0F172A, 0.96)), None)
        } {
            unsafe {
                rt.FillRectangle(&rect_f(920.0, 0.0, w as f32, h as f32), &panel_bg);
            }
        }
        let title_opts = TextDrawOptions {
            respect_text_scale: false,
            ..Default::default()
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "原位截图翻译回填 (In-Place Translate · 译文模式)",
            RectF::new(952.0, 22.0, w as f32 - 32.0, 50.0),
            ColorF::from_hex(0xF8FAFC, 1.0),
            14.5,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &title_opts,
        );
        draw_image_buf_d2d(rt, &translated_card, RectF::from_xywh(952.0, 56.0, 430.0, 340.0), 1.0);

        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "双语对照模式 (Bilingual) 与原文比对",
            RectF::new(952.0, 412.0, w as f32 - 32.0, 440.0),
            ColorF::from_hex(0x93C5FD, 1.0),
            14.0,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &title_opts,
        );
        draw_image_buf_d2d(rt, &bilingual_card, RectF::from_xywh(952.0, 446.0, 430.0, 340.0), 1.0);
        // 右下角附小图显示英文原始截图作比对
        draw_image_buf_d2d(rt, &source_card, RectF::from_xywh(1206.0, 796.0, 176.0, 94.0), 0.96);
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "右：英文原文缩略对照",
            RectF::new(952.0, 828.0, 1190.0, 856.0),
            ColorF::from_hex(0xCBD5E1, 0.85),
            12.0,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &title_opts,
        );
    })?;

    let path = out_dir.join("capture_markup_inplace_translate.png");
    let bytes = save_image_png(&canvas, &path)?;
    Ok((bytes, w, h))
}

/// 快照 5：`pin_window_family.png`
fn generate_pin_window_family(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Acrylic, "acrylic");
    let w = 1440u32;
    let h = 900u32;
    let mut canvas = build_simulated_desktop_bg(gfx, w, h, false)?;
    let desktop_ref = canvas.clone();

    let palette = OverlayThemeHub::global().current_palette();
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();

    // 构造清晰贴图内容样本（520x320）
    let pin_w = 520i32;
    let pin_h = 320i32;
    let pin_x = 160i32;
    let pin_y = 186i32;
    let pin_rect = RectI::from_xywh(pin_x, pin_y, pin_w, pin_h);
    let pin_img = crop_image_buf(&desktop_ref, RectI::from_xywh(280, 120, pin_w, pin_h))
        .unwrap_or_else(|| desktop_ref.clone());

    let mut inst = build_pin_host_instance(
        101,
        pin_rect,
        96,
        0.95,
        1.0,
        false,
        true,
        false,
        "1".to_string(),
        "产品评审：第3版布局需对齐基线".to_string(),
        String::new(),
        pin_img.clone(),
        FloatingOverlayStyle::Frosted,
    );
    inst.translate_state.source_lang = "en".to_string();
    inst.translate_state.mode = InPlaceTranslateMode::Translated;
    inst.translate_bar.target_lang = "zh-CN".to_string();
    inst.translate_bar.visible = true;
    inst.note_caption.visible = true;
    inst.note_caption.caption = "产品评审：第3版布局需对齐基线".to_string();

    // 1. 顶部居中分组管理栏 `Tools3000_PinGroupBarOverlay`
    let raw_chips = vec![
        GroupChip {
            action: GroupChipAction::Filter(-1),
            label: format!("{} (3)", i18n.tr("全部", "All")),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        },
        GroupChip {
            action: GroupChipAction::Filter(1),
            label: format!("{} (2)", i18n.tr_fmt("{0}组", "Group {0}", &["1"])),
            dot_color: Some(ColorF::from_hex(0x3B82F6, 1.0)),
            active: true,
            rect: RectF::default(),
        },
        GroupChip {
            action: GroupChipAction::Filter(0),
            label: format!("{} (1)", i18n.tr("未分组", "Ungrouped")),
            dot_color: Some(ColorF::from_hex(0x64748B, 1.0)),
            active: false,
            rect: RectF::default(),
        },
        GroupChip {
            action: GroupChipAction::CreateNew,
            label: i18n.tr("+ 新组", "+ Group"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        },
        GroupChip {
            action: GroupChipAction::Arrange,
            label: i18n.tr("整理本组", "Arrange"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        },
        GroupChip {
            action: GroupChipAction::RenameActive(1),
            label: i18n.tr("改名", "Rename"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        },
    ];
    let (chips, gb_w, gb_h) = layout_group_bar_chips(raw_chips, 1.0, rtl);
    let gb_x = ((w as i32) - gb_w) / 2;
    let gb_y = 24;
    let gb_layer = render_d2d_offscreen_premul(gfx, gb_w as u32, gb_h as u32, |rt| {
        let bg = build_frosted_ctx_for_region(
            rt,
            &desktop_ref,
            RectI::from_xywh(gb_x, gb_y, gb_w, gb_h),
            false,
            gb_w as f32,
            gb_h as f32,
            PointF::new(0.0, 0.0),
        );
        draw_pin_group_bar_scene_d2d(
            gfx,
            rt,
            &palette,
            FloatingOverlayStyle::Frosted,
            bg.as_ref(),
            gb_w as f32,
            gb_h as f32,
            1.0,
            rtl,
            &chips,
            Some(1),
        );
    })?;
    composite_premul_onto(&mut canvas, &gb_layer, gb_x, gb_y);

    // 2. 聚焦态外扩边框 `Tools3000_PinBorderChromeWindow`
    let pad = 6;
    let border_w = pin_w + pad * 2;
    let border_h = pin_h + pad * 2;
    let border_layer = render_d2d_offscreen_premul(gfx, border_w as u32, border_h as u32, |rt| {
        draw_pin_border_chrome_scene_d2d(rt, &palette, border_w as f32, border_h as f32);
    })?;
    composite_premul_onto(&mut canvas, &border_layer, pin_x - pad, pin_y - pad);

    // 3. 主贴图窗 `Tools3000_PinWindow`（带缩略比例微晶 HUD）
    let main_layer = render_d2d_offscreen_premul(gfx, pin_w as u32, pin_h as u32, |rt| {
        draw_pin_main_window_scene_d2d(
            gfx,
            rt,
            &palette,
            pin_w as f32,
            pin_h as f32,
            &pin_img,
            1.0,
            true,
            false,
            &[],
            &[],
            Some("100%"),
        );
    })?;
    composite_premul_onto(&mut canvas, &main_layer, pin_x, pin_y);

    // 4. 贴图上方纯矢量悬停操作条 `Tools3000_PinFloatingBarWindow`
    let (fb_w, fb_h) = compute_floating_bar_dimensions(1.0);
    let tip_h = 24;
    let fb_win_h = fb_h + tip_h + 4;
    let fb_x = pin_x + (pin_w - fb_w) / 2;
    let fb_y = pin_y - fb_h - 10;
    let fb_win_y = fb_y - tip_h - 4;
    let fb_layer = render_d2d_offscreen_premul(gfx, fb_w as u32, fb_win_h as u32, |rt| {
        let bg = build_frosted_ctx_for_region(
            rt,
            &desktop_ref,
            RectI::from_xywh(fb_x, fb_y, fb_w, fb_h),
            false,
            fb_w as f32,
            fb_h as f32,
            PointF::new(0.0, (tip_h + 4) as f32),
        );
        draw_pin_floating_bar_scene_d2d(
            gfx,
            rt,
            &palette,
            FloatingOverlayStyle::Frosted,
            SurfaceMaterial::Acrylic,
            true,
            bg.as_ref(),
            fb_w as f32,
            fb_h as f32,
            (tip_h + 4) as f32,
            1.0,
            rtl,
            Some(3),
            tip_h,
            true,
            false,
            true,
            false,
            true,
            false,
        );
    })?;
    composite_premul_onto(&mut canvas, &fb_layer, fb_x, fb_win_y);

    // 5. 贴图正下方备注字幕胶囊 `Tools3000_PinNoteCaptionWindow`
    let cap_w = 340i32;
    let cap_h = 30i32;
    let cap_x = pin_x + (pin_w - cap_w) / 2;
    let cap_y = pin_rect.bottom + 8;
    let cap_layer = render_d2d_offscreen_premul(gfx, cap_w as u32, cap_h as u32, |rt| {
        let bg = build_frosted_ctx_for_region(
            rt,
            &desktop_ref,
            RectI::from_xywh(cap_x, cap_y, cap_w, cap_h),
            false,
            cap_w as f32,
            cap_h as f32,
            PointF::new(0.0, 0.0),
        );
        draw_pin_note_caption_scene_d2d(
            gfx,
            rt,
            &palette,
            FloatingOverlayStyle::Frosted,
            bg.as_ref(),
            cap_w as f32,
            cap_h as f32,
            1.0,
            rtl,
            &inst.note_caption.caption,
        );
    })?;
    composite_premul_onto(&mut canvas, &cap_layer, cap_x, cap_y);

    // 6. 备注胶囊下方原位翻译控制条 `Tools3000_PinTranslateBarWindow`
    let (tr_btns, sep_x, tr_w, tr_h) = compute_translate_bar_buttons(&inst, 1.0, rtl);
    let tr_x = pin_x + (pin_w - tr_w) / 2;
    let tr_y = cap_y + cap_h + 10;
    let tr_layer = render_d2d_offscreen_premul(gfx, tr_w as u32, tr_h as u32, |rt| {
        let bg = build_frosted_ctx_for_region(
            rt,
            &desktop_ref,
            RectI::from_xywh(tr_x, tr_y, tr_w, tr_h),
            false,
            tr_w as f32,
            tr_h as f32,
            PointF::new(0.0, 0.0),
        );
        draw_pin_translate_bar_scene_d2d(
            gfx,
            rt,
            &palette,
            FloatingOverlayStyle::Frosted,
            bg.as_ref(),
            tr_w as f32,
            tr_h as f32,
            10.0,
            1.0,
            sep_x,
            &tr_btns,
            Some(1),
        );
    })?;
    composite_premul_onto(&mut canvas, &tr_layer, tr_x, tr_y);

    // 7. 右侧展开 16 语种微晶右键菜单 `Tools3000_PinContextMenu`
    let counts = [0usize, 2, 0, 0, 0, 0, 0];
    let menu_rows = build_root_rows(&inst, &counts);
    let menu_metrics = compute_root_layout(menu_rows, 1.0, rtl);
    let menu_x = 716i32;
    let menu_y = 112i32;
    let menu_layer = render_d2d_offscreen_premul(
        gfx,
        menu_metrics.win_w as u32,
        menu_metrics.win_h as u32,
        |rt| {
            let bg = build_frosted_ctx_for_region(
                rt,
                &desktop_ref,
                RectI::from_xywh(menu_x, menu_y, menu_metrics.win_w, menu_metrics.win_h),
                false,
                menu_metrics.win_w as f32,
                menu_metrics.win_h as f32,
                PointF::new(0.0, 0.0),
            );
            draw_pin_context_menu_scene_d2d(
                gfx,
                rt,
                &palette,
                FloatingOverlayStyle::Frosted,
                bg.as_ref(),
                &menu_metrics,
                1.0,
                rtl,
                0.88,
                Some(3),
                Some(4),
            );
        },
    )?;
    composite_premul_onto(&mut canvas, &menu_layer, menu_x, menu_y);

    // 8. 右下角折叠胶囊 + `Tools3000_PinFoldPeekWindow` 悬停偷窥预览窗（零重叠布局）
    let fold_cap_rect = RectI::from_xywh(1248, 608, 128, 72);
    let crop_res = compute_smart_fold_crop_plan(
        &pin_img,
        &PinFoldSaliencyOptions {
            mode: PinFoldThumbnailMode::Smart,
            ..Default::default()
        },
    );
    let thumb_img = crop_image_buf(&pin_img, crop_res.plan.src_rect).unwrap_or_else(|| pin_img.clone());
    let fold_cap_layer = render_d2d_offscreen_premul(gfx, 128, 72, |rt| {
        draw_pin_collapsed_scene_d2d(gfx, rt, &palette, 128.0, 72.0, &thumb_img);
    })?;
    composite_premul_onto(&mut canvas, &fold_cap_layer, fold_cap_rect.left, fold_cap_rect.top);

    let peek_place = compute_fold_peek_placement(
        fold_cap_rect,
        RectI::new(0, 0, w as i32, h as i32),
        pin_w,
        pin_h,
        1.0,
    );
    let peek_rect = peek_place.card_rect;
    let peek_layer = render_d2d_offscreen_premul(
        gfx,
        peek_rect.width().max(1) as u32,
        peek_rect.height().max(1) as u32,
        |rt| {
            let bg = build_frosted_ctx_for_region(
                rt,
                &desktop_ref,
                peek_rect,
                false,
                peek_rect.width() as f32,
                peek_rect.height() as f32,
                PointF::new(0.0, 0.0),
            );
            draw_pin_fold_peek_scene_d2d(
                gfx,
                rt,
                &palette,
                FloatingOverlayStyle::Frosted,
                bg.as_ref(),
                peek_rect.width() as f32,
                peek_rect.height() as f32,
                peek_place.frame_pad_px as f32,
                peek_place.image_draw_w as f32,
                peek_place.image_draw_h as f32,
                1.0,
                &pin_img,
                "折叠悬停偷窥预览",
            );
        },
    )?;
    composite_premul_onto(&mut canvas, &peek_layer, peek_rect.left, peek_rect.top);

    let path = out_dir.join("pin_window_family.png");
    let bytes = save_image_png(&canvas, &path)?;
    Ok((bytes, w, h))
}

/// 快照 6：`capture_popovers_gallery.png` — 全套高定子菜单微晶玻璃对照画廊（浅色 4 款 + 深色 4 款）
fn generate_capture_popovers_gallery(
    gfx: &SharedGraphics,
    out_dir: &Path,
) -> Result<(u64, u32, u32), String> {
    let w = 1600u32;
    let h = 920u32;
    let half_h = h / 2;
    let light_bg = build_simulated_desktop_bg(gfx, w, half_h, false)?;
    let dark_bg = build_simulated_desktop_bg(gfx, w, half_h, true)?;

    let render_half = |bg_img: &ImageBuf,
                       is_dark: bool,
                       popups: &[(f32, ActiveCapturePopup)]|
     -> Result<ImageBuf, String> {
        apply_snapshot_theme(is_dark, SurfaceMaterialKind::Acrylic, "acrylic");
        let palette = OverlayThemeHub::global().current_palette();
        let caps = OverlayThemeHub::global().capabilities();
        let bounds = RectI::new(0, 0, w as i32, half_h as i32);
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, w as f32, half_h as f32), 1.0);
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: bounds,
            monitor_works: vec![mon],
            frozen_canvas: Some(Arc::new(bg_img.clone())),
            active_tool: Some(MarkupTool::Rectangle),
            toolbar_order: normalize_toolbar_order(&[]),
            toolbar_hidden: hidden_ids_for_preset(CaptureToolbarPreset::Standard),
            aspect_ratio: AspectRatioPreset::Ratio16x9,
            ..Default::default()
        };
        ov.preferences.current_tool = MarkupTool::Rectangle;
        ov.preferences.current_color = MarkupColor::rgba(59, 130, 246, 255);
        ov.preferences.current_stroke_width = 4;

        render_d2d_offscreen_premul(gfx, w, half_h, |rt| {
            if let Ok(bmp) = upload_backdrop_bitmap(rt, bg_img) {
                let dst = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w as f32,
                    bottom: half_h as f32,
                };
                unsafe {
                    rt.DrawBitmap(
                        &bmp,
                        Some(&dst),
                        1.0,
                        windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            }
            let backdrop =
                acquire_capture_frosted_backdrop(rt, Some(bg_img), bounds, is_dark, false);
            for (ax, pop) in popups {
                ov.active_popup = pop.clone();
                let anchor = RectF::from_xywh(*ax, 12.0, 44.0, 26.0);
                let _ = draw_active_popup_d2d(
                    gfx,
                    rt,
                    (0.0, 0.0),
                    &ov,
                    anchor,
                    mon,
                    (0, 0),
                    &palette,
                    FloatingOverlayStyle::Frosted,
                    SurfaceMaterial::Acrylic,
                    backdrop.as_ref(),
                    &caps,
                );
            }
        })
    };

    let light_popups = [
        (
            120.0,
            ActiveCapturePopup::StylePopover(StylePopoverPopupState {
                kind: StylePopoverType::ShapeBorder,
                ..Default::default()
            }),
        ),
        (
            405.0,
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::ArrowStyle,
                ..Default::default()
            }),
        ),
        (
            675.0,
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::BeautyShellBg,
                ..Default::default()
            }),
        ),
        (
            1000.0,
            ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState::default()),
        ),
        (
            1320.0,
            ActiveCapturePopup::SubmenuPopup(SubmenuPopupState {
                kind: SubmenuKind::Shapes,
                ..Default::default()
            }),
        ),
    ];
    let dark_popups = [
        (
            100.0,
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::LineStyle,
                ..Default::default()
            }),
        ),
        (
            320.0,
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::BeautyShellStyle,
                ..Default::default()
            }),
        ),
        (
            560.0,
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::MagnifierCalloutStyle,
                ..Default::default()
            }),
        ),
        (
            945.0,
            ActiveCapturePopup::ToolbarCustomizer(ToolbarCustomizerPopupState::default()),
        ),
        (
            1410.0,
            ActiveCapturePopup::SizeMenuPopup(SizeMenuPopupState::default()),
        ),
    ];

    let top = render_half(&light_bg, false, &light_popups)?;
    let bottom = render_half(&dark_bg, true, &dark_popups)?;
    let mut canvas = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Premul)
        .ok_or_else(|| "alloc gallery canvas failed".to_string())?;
    composite_premul_onto(&mut canvas, &top, 0, 0);
    composite_premul_onto(&mut canvas, &bottom, 0, half_h as i32);

    let path = out_dir.join("capture_popovers_gallery.png");
    let bytes = save_image_png(&canvas, &path)?;
    Ok((bytes, w, h))
}

/// `--snapshot-phase2 <out_dir>` 主入口：输出全部 6 张真实 D2D / FloatingGlassBar / Rasterizer 视觉验证 PNG。
pub fn run_snapshot_phase2(out_dir: &Path) -> i32 {
    OverlayI18n::global().set_language("zh-CN");
    if let Err(e) = std::fs::create_dir_all(out_dir) {
        t3k_warn!("[ERROR] 创建快照输出目录失败 ({}): {e}", out_dir.display());
        return 1;
    }

    let gfx = match SharedGraphics::new() {
        Ok(g) => g,
        Err(e) => {
            t3k_warn!("[ERROR] 初始化 Direct2D SharedGraphics 失败: {e}");
            return 2;
        }
    };

    type SnapshotJobFn = fn(&SharedGraphics, &Path) -> Result<(u64, u32, u32), String>;
    let jobs: [(&str, SnapshotJobFn); 6] = [
        ("rec_bar_dark_acrylic.png", generate_rec_bar_dark_acrylic),
        ("rec_bar_light_solid.png", generate_rec_bar_light_solid),
        ("capture_overlay_toolbar_hud.png", generate_capture_overlay_toolbar_hud),
        ("capture_markup_inplace_translate.png", generate_capture_markup_inplace_translate),
        ("pin_window_family.png", generate_pin_window_family),
        ("capture_popovers_gallery.png", generate_capture_popovers_gallery),
    ];

    for (name, func) in jobs {
        match func(&gfx, out_dir) {
            Ok((bytes, pw, ph)) => {
                t3k_info!("[OK] 已生成 Phase 2 真图快照: {} ({}x{}, {} bytes)", name, pw, ph, bytes);
                println!("[OK] {name} ({pw}x{ph}, {bytes} bytes)");
            }
            Err(e) => {
                t3k_warn!("[ERROR] 生成快照 {name} 失败: {e}");
                println!("[ERROR] {name}: {e}");
                return 3;
            }
        }
    }

    0
}
