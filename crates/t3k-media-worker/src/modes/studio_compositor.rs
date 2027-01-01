//! 演播室导出所见即所得高质量合成管线。
//!
//! 1:1 对齐正式版 `main:StudioVideoCompositor.cpp`：
//! 1. 背景全面复用 `t3k_capture_record::studio_backdrop_catalog` 全部 49 款官方预设
//!    （21 款壁纸自动定位 `resources/wallpapers/<file>` 并经 WIC/PNG/WebP 全格式解码，
//!    28 款同源调用 `render_studio_mesh_backdrop_bgra`），自定义背景支持 PNG/JPG/BMP/WebP；
//! 2. 支持 `background_blur` 景深背景模糊、抗锯齿圆角 SDF 裁切、多层柔和外阴影与内描边；
//! 3. 缩小时采用面积平均（Box/Area downsampling）、放大/近 1:1 采用亚像素双线性插值，彻底消灭最近邻锯齿；
//! 4. 支持 `StudioZoomMode::Motion3D` 3D 透视单应投影与 `motion_blur_enabled` 定向动态模糊残影；
//! 5. 高精度 4 形态矢量光标（Arrow/IBeam/Hand/Cross）+ 光晕环 + 4 款解析式 SDF 点击特效；
//! 6. 委托 `studio_annotations_draw` 渲染全部 18 种标注（真实模糊/聚光/矢量箭头/步骤数字/中英文文本等）。

use std::path::{Path, PathBuf};

use image_webp::WebPDecoder;
use t3k_capture_markup::{
    WatermarkConfig, WatermarkContext, WatermarkMode, WatermarkRenderer, decode_png_bytes_to_bgra,
};
use t3k_capture_record::{
    StudioAnnotationItem, StudioAnnotationKind, StudioCameraFrameState, StudioClickEffectStyle,
    StudioClickEvent, StudioCursorKind, StudioEvaluatedFrame, StudioFrameShellLayout,
    StudioRenderConfig, StudioZoomMode, render_studio_mesh_backdrop_bgra,
    resolve_safe_frame_shell_layout, resolve_safe_studio_crop_rect, resolve_studio_backdrop_preset,
    safe_clamp_f32,
};
use t3k_graphics::gpu_ops::{GpuFrameComposeRequest, GpuFrameCompositor};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::modes::studio_annotations_draw::{
    blend_px_bgra, box_blur_region_in_place, draw_segment_aa, draw_studio_annotation,
    parse_hex_bgra, rounded_rect_sdf,
};

/// 跨帧运动模糊与可复用硬件 GPU 帧合成状态。
///
/// 在连续导出的数百至数千帧期间复用单个 `GpuFrameCompositor`（背景纹理 1 次上传缓存 + 源帧原地更新），
/// WARP 或无独显环境自动无感回退至已 SIMD 并行化的 CPU 管线。
#[derive(Default)]
pub(crate) struct StudioCompositorMotionState {
    prev_pts_ms: Option<i64>,
    prev_center_x: f32,
    prev_center_y: f32,
    prev_zoom: f32,
    prev_inner: Option<ImageBuf>,
    gpu_compositor: Option<GpuFrameCompositor>,
    gpu_init_attempted: bool,
}

impl StudioCompositorMotionState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn ensure_gpu_compositor(&mut self) -> Option<&mut GpuFrameCompositor> {
        if !self.gpu_init_attempted {
            self.gpu_init_attempted = true;
            self.gpu_compositor = GpuFrameCompositor::try_new();
        }
        self.gpu_compositor.as_mut()
    }
}

// ── 全格式图片解码（PNG / JPG / BMP / WebP，零冷启开销，按需 WIC） ────────────

/// 将内存图像字节解码为 `ImageBuf(Bgra8Straight)`，完整支持 PNG / JPG / BMP / WebP。
pub(crate) fn decode_image_bytes_to_bgra(bytes: &[u8]) -> Option<ImageBuf> {
    if bytes.len() < 12 {
        return None;
    }
    // 1. WebP（内置纯 Rust image-webp 解码，不依赖系统 WebP 扩展）
    if &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WEBP"
        && let Some(img) = decode_webp_bytes_to_bgra(bytes)
    {
        return Some(img);
    }
    // 2. PNG（极速纯 Rust 解码）
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && let Ok(img) = decode_png_bytes_to_bgra(bytes)
    {
        return Some(img);
    }
    // 3. JPG / BMP / TIFF / GIF / 其余 WIC 支持格式
    decode_via_wic_to_bgra(bytes)
}

fn decode_webp_bytes_to_bgra(bytes: &[u8]) -> Option<ImageBuf> {
    let mut decoder = WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
        return None;
    }
    let ch = if decoder.has_alpha() { 4usize } else { 3usize };
    let mut raw = vec![0u8; (w as usize) * (h as usize) * ch];
    if decoder.is_animated() {
        decoder.read_frame(&mut raw).ok()?;
    } else {
        decoder.read_image(&mut raw).ok()?;
    }
    let mut bgra = vec![255u8; (w as usize) * (h as usize) * 4];
    for (i, dst) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let s = i * ch;
        dst[0] = raw[s + 2];
        dst[1] = raw[s + 1];
        dst[2] = raw[s];
        dst[3] = if ch == 4 { raw[s + 3] } else { 255 };
    }
    ImageBuf::from_vec(w, h, (w as usize) * 4, PixelFormat::Bgra8Straight, bgra)
}

#[cfg(windows)]
fn decode_via_wic_to_bgra(bytes: &[u8]) -> Option<ImageBuf> {
    use windows::Win32::Foundation::{GlobalFree, RPC_E_CHANGED_MODE};
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource,
        IWICFormatConverter, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
    };
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::core::Interface;

    struct ScopedCom(bool);
    impl Drop for ScopedCom {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _com = if hr.is_ok() {
        ScopedCom(true)
    } else if hr == RPC_E_CHANGED_MODE {
        ScopedCom(false)
    } else {
        return None;
    };

    let decoded = (|| -> Option<ImageBuf> {
        let factory: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .ok()?;

        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.ok()?;
        let dst_ptr = unsafe { GlobalLock(hglobal) } as *mut u8;
        if dst_ptr.is_null() {
            unsafe {
                let _ = GlobalFree(Some(hglobal));
            }
            return None;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst_ptr, bytes.len());
            let _ = GlobalUnlock(hglobal);
        }

        let stream = match unsafe { CreateStreamOnHGlobal(hglobal, true) } {
            Ok(s) => s,
            Err(_) => {
                unsafe {
                    let _ = GlobalFree(Some(hglobal));
                }
                return None;
            }
        };

        let decoder = unsafe {
            factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
        }
        .ok()?;
        let frame = unsafe { decoder.GetFrame(0) }.ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        unsafe { frame.GetSize(&mut w, &mut h) }.ok()?;
        if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
            return None;
        }

        let converter: IWICFormatConverter = unsafe { factory.CreateFormatConverter() }.ok()?;
        let src: IWICBitmapSource = frame.cast().ok()?;
        unsafe {
            converter.Initialize(
                &src,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
        }
        .ok()?;

        let stride = (w as usize).checked_mul(4)?;
        let total = stride.checked_mul(h as usize)?;
        let mut buf = vec![0u8; total];
        unsafe { converter.CopyPixels(std::ptr::null(), stride as u32, &mut buf) }.ok()?;
        ImageBuf::from_vec(w, h, stride, PixelFormat::Bgra8Straight, buf)
    })();
    drop(_com);
    decoded
}

#[cfg(not(windows))]
fn decode_via_wic_to_bgra(_bytes: &[u8]) -> Option<ImageBuf> {
    None
}

/// 尝试从 `config.custom_background_path` 加载自定义背景图（完整支持 PNG/JPG/BMP/WebP）。
pub(crate) fn try_load_custom_background(path_str: &str) -> Option<ImageBuf> {
    let p = path_str.trim();
    if p.is_empty() {
        return None;
    }
    let bytes = std::fs::read(Path::new(p)).ok()?;
    decode_image_bytes_to_bgra(&bytes)
}

/// 查找官方 21 张壁纸物理路径（按 `<exe_dir>/resources/wallpapers/` -> 祖先目录 -> 仓库 `resources/wallpapers/`）。
pub(crate) fn resolve_studio_wallpaper_path(filename: &str) -> Option<PathBuf> {
    let name = filename.trim();
    if name.is_empty() {
        return None;
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir_opt = exe.parent();
        for _ in 0..6 {
            let Some(dir) = dir_opt else {
                break;
            };
            let cand = dir.join("resources").join("wallpapers").join(name);
            if cand.is_file() {
                return Some(cand);
            }
            dir_opt = dir.parent();
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cand = cwd.join("resources").join("wallpapers").join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let manifest_cand = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("resources")
        .join("wallpapers")
        .join(name);
    if manifest_cand.is_file() {
        return Some(manifest_cand);
    }
    None
}

// ── 高质量图像重采样（统一收口至 t3k_graphics::ops SIMD 零拷贝裁剪缩放） ────────

/// 从 `src` 的浮点裁剪矩形 `[crop_x, crop_y, crop_w, crop_h]` 高质量重采样至 `dst_w x dst_h` BGRA8。
///
/// 内部直通 `t3k_graphics::ops::resize_crop_region_simd`（AVX2/NEON `fast_image_resize` 零拷贝 ROI 裁剪缩放）。
pub(crate) fn resample_crop_region_high_quality(
    src: &ImageBuf,
    crop_x: f32,
    crop_y: f32,
    crop_w: f32,
    crop_h: f32,
    dst_w: u32,
    dst_h: u32,
) -> Option<ImageBuf> {
    t3k_graphics::ops::resize_crop_region_simd(src, crop_x, crop_y, crop_w, crop_h, dst_w, dst_h)
}

/// Cover 居中无变形铺满缩放（用于 21 款高清壁纸与自定义背景图）。
fn scale_cover_bgra(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    if sw <= 0.0 || sh <= 0.0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let src_ar = sw / sh;
    let dst_ar = (dst_w as f32) / (dst_h as f32);
    let (crop_x, crop_y, crop_w, crop_h) = if src_ar > dst_ar {
        let cw = sh * dst_ar;
        ((sw - cw) * 0.5, 0.0, cw, sh)
    } else {
        let ch = sw / dst_ar;
        (0.0, (sh - ch) * 0.5, sw, ch)
    };
    resample_crop_region_high_quality(src, crop_x, crop_y, crop_w, crop_h, dst_w, dst_h)
}

/// 生成演播室背景画布（复用 49 款官方 SSOT 目录 + 21 张壁纸按需解码 + 28 款同源渐变 + 背景模糊）。
pub(crate) fn build_studio_background_canvas(
    canvas_w: u32,
    canvas_h: u32,
    config: &StudioRenderConfig,
    custom_bg: Option<&ImageBuf>,
) -> Option<ImageBuf> {
    let mut canvas = if let Some(bg) = custom_bg
        && bg.width() > 0
        && bg.height() > 0
    {
        scale_cover_bgra(bg, canvas_w, canvas_h)?
    } else {
        let raw_key = config.background_preset_key.trim();
        if raw_key.starts_with('#') {
            let solid = parse_hex_bgra(raw_key, [42, 46, 58, 255]);
            ImageBuf::filled_bgra(canvas_w, canvas_h, PixelFormat::Bgra8Straight, solid)?
        } else {
            let preset = resolve_studio_backdrop_preset(raw_key);
            let wallpaper_img = if !preset.wallpaper_filename.is_empty() {
                resolve_studio_wallpaper_path(preset.wallpaper_filename)
                    .and_then(|p| std::fs::read(&p).ok())
                    .and_then(|bytes| decode_image_bytes_to_bgra(&bytes))
            } else {
                None
            };
            if let Some(wp) = wallpaper_img {
                scale_cover_bgra(&wp, canvas_w, canvas_h)?
            } else {
                render_studio_mesh_backdrop_bgra(&preset.mesh_spec, canvas_w, canvas_h)?
            }
        }
    };

    // 景深背景模糊（快速 3-pass 可分离盒式近似高斯模糊）
    let blur = safe_clamp_f32(config.background_blur, 0.0, 60.0);
    if blur > 0.1 && canvas_w >= 4 && canvas_h >= 4 {
        let radius = ((blur * (canvas_h as f32 / 480.0)).round() as u32).clamp(1, 48);
        box_blur_region_in_place(&mut canvas, 0, 0, canvas_w - 1, canvas_h - 1, radius, 3);
    }

    Some(canvas)
}

// ── 镜头定向运动模糊与 3D 透视单应投影 ────────────────────────────────────────

/// 对内嵌帧施加沿 `(vx, vy)` 方向的电影级定向运动模糊（统一委派至 `t3k_graphics::ops` 定点条带并行引擎 + 轻度前帧残影融合）。
fn apply_directional_motion_blur(
    inner: &mut ImageBuf,
    vx_px: f32,
    vy_px: f32,
    prev_inner: Option<&ImageBuf>,
) {
    let speed = vx_px.hypot(vy_px);
    if speed < 5.0 {
        return;
    }
    t3k_graphics::ops::apply_directional_motion_blur_fast(inner, vx_px, vy_px, 0.85);
    if let Some(prev) = prev_inner
        && prev.width() == inner.width()
        && prev.height() == inner.height()
    {
        let trail_q = (((speed / 95.0).clamp(0.06, 0.22)) * 256.0).round() as u32;
        let inv_q = 256u32.saturating_sub(trail_q);
        for y in 0..inner.height() {
            let drow = inner.row_mut(y);
            let prow = prev.row(y);
            for (dpx, ppx) in drow.as_chunks_mut::<4>().0.iter_mut().zip(prow.as_chunks::<4>().0) {
                dpx[0] = ((u32::from(dpx[0]) * inv_q + u32::from(ppx[0]) * trail_q + 128) >> 8) as u8;
                dpx[1] = ((u32::from(dpx[1]) * inv_q + u32::from(ppx[1]) * trail_q + 128) >> 8) as u8;
                dpx[2] = ((u32::from(dpx[2]) * inv_q + u32::from(ppx[2]) * trail_q + 128) >> 8) as u8;
                dpx[3] = 255;
            }
        }
    }
}

/// 求解从四边形 `from[4]` 到 `to[4]` 的 3x3 透视单应矩阵（行主序 `[h0..h8]`，`h8=1`）。
fn solve_homography(from: [(f32, f32); 4], to: [(f32, f32); 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0_f64; 9]; 8];
    for i in 0..4 {
        let x = from[i].0 as f64;
        let y = from[i].1 as f64;
        let u = to[i].0 as f64;
        let v = to[i].1 as f64;
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -x * u, -y * u, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -x * v, -y * v, v];
    }

    // 列主元高斯消元
    for col in 0..8 {
        let mut pivot = col;
        let mut max_val = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            if row[col].abs() > max_val {
                max_val = row[col].abs();
                pivot = r;
            }
        }
        if max_val < 1e-12 {
            return None;
        }
        if pivot != col {
            a.swap(col, pivot);
        }
        let diag = a[col][col];
        for v in a[col].iter_mut().skip(col) {
            *v /= diag;
        }
        for r in 0..8 {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor.abs() > 1e-15 {
                for c in col..9 {
                    a[r][c] -= factor * a[col][c];
                }
            }
        }
    }

    Some([
        a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
    ])
}

/// 将 `inner`（连同圆角 SDF 蒙版）按 3D Yaw/Pitch 透视投影合成至 `canvas`。
#[allow(clippy::too_many_arguments)]
fn composite_inner_3d_perspective(
    canvas: &mut ImageBuf,
    inner: &ImageBuf,
    layout: &StudioFrameShellLayout,
    yaw_deg: f32,
    pitch_deg: f32,
) -> bool {
    let iw = inner.width() as f32;
    let ih = inner.height() as f32;
    let cw = canvas.width() as f32;
    let ch = canvas.height() as f32;
    let yaw = yaw_deg.clamp(-14.0, 14.0) * (std::f32::consts::PI / 180.0);
    let pitch = pitch_deg.clamp(-12.0, 12.0) * (std::f32::consts::PI / 180.0);
    let (cy, sy) = (yaw.cos(), yaw.sin());
    let (cp, sp) = (pitch.cos(), pitch.sin());

    let focal = 1.68 * cw.max(ch).max(16.0);
    let half_w = iw * 0.5;
    let half_h = ih * 0.5;
    let center_x = (layout.pad_x as f32) + half_w;
    let center_y = (layout.pad_y as f32) + half_h;

    let project = |lx: f32, ly: f32| -> (f32, f32) {
        let y1 = ly * cp;
        let z1 = ly * sp;
        let x2 = lx * cy + z1 * sy;
        let z2 = -lx * sy + z1 * cy;
        let persp = focal / (focal + z2).max(focal * 0.35);
        (center_x + x2 * persp, center_y + y1 * persp)
    };

    let src_quad = [(0.0, 0.0), (iw, 0.0), (iw, ih), (0.0, ih)];
    let dst_quad = [
        project(-half_w, -half_h),
        project(half_w, -half_h),
        project(half_w, half_h),
        project(-half_w, half_h),
    ];

    // 逆单应矩阵：目标画布像素 (cx, cy) -> 源内嵌平面 (ux, uy)
    let Some(h_inv) = solve_homography(dst_quad, src_quad) else {
        return false;
    };

    let min_x = dst_quad
        .iter()
        .map(|p| p.0)
        .fold(f32::INFINITY, f32::min)
        .floor()
        .clamp(0.0, cw - 1.0) as u32;
    let max_x = dst_quad
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .clamp(0.0, cw - 1.0) as u32;
    let min_y = dst_quad
        .iter()
        .map(|p| p.1)
        .fold(f32::INFINITY, f32::min)
        .floor()
        .clamp(0.0, ch - 1.0) as u32;
    let max_y = dst_quad
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .clamp(0.0, ch - 1.0) as u32;

    let radius = layout.safe_corner_radius;
    t3k_graphics::ops::composite_perspective_quad_bgra(
        canvas,
        inner,
        h_inv,
        min_x,
        max_x,
        min_y,
        max_y,
        radius,
        0.0,
        [0, 0, 0, 0],
    );
    true
}

// ── 4 款解析式 SDF 点击特效 + 高精度 4 形态矢量光标 + 光晕环 ─────────────────

/// 1:1 对齐 `main:StudioVideoCompositor::drawClickRippleEffect` 的 4 款解析式 SDF 点击特效。
fn draw_click_effect_sdf(
    canvas: &mut ImageBuf,
    x: f32,
    y: f32,
    scale: f32,
    progress01: f32,
    is_right: bool,
    style: StudioClickEffectStyle,
) {
    if style == StudioClickEffectStyle::TactileOnly || !(0.0..=1.0).contains(&progress01) {
        return;
    }
    let s = scale.clamp(0.75, 2.4);
    let p = progress01.clamp(0.0, 1.0);
    let inv_p = 1.0 - p;

    // 左键晶蓝 / 右键珊瑚粉
    let (acc_b, acc_g, acc_r): (f32, f32, f32) = if is_right {
        (133.0, 113.0, 251.0)
    } else {
        (246.0, 165.0, 56.0)
    };

    let eval_asym_wave = |dist: f32, wave_p: f32, r_min: f32, r_span: f32| -> (f32, f32) {
        if wave_p <= 0.0 || wave_p >= 1.0 {
            return (0.0, 0.0);
        }
        let inv = 1.0 - wave_p;
        let ease4 = 1.0 - inv * inv * inv * inv;
        let radius = (r_min + r_span * ease4) * s;
        let outer_sigma = (1.15 + 0.55 * inv) * s;
        let inner_tail = (4.2 + 3.0 * inv) * s;
        let delta = dist - radius;
        let spatial = if delta >= 0.0 {
            let u = delta / outer_sigma;
            (-u * u * 1.4).exp()
        } else {
            let u = (-delta) / inner_tail;
            (-u * 1.85).exp() * (1.0 - 0.35 * u.min(1.0))
        };
        let env = inv.powf(1.35) * (wave_p / 0.08).min(1.0);
        let crest = (-(delta / (outer_sigma * 0.9)).powi(2)).exp();
        (spatial * env, crest)
    };

    let max_bound = (if style == StudioClickEffectStyle::DualRipple {
        34.0
    } else {
        29.0
    }) * s
        + 4.0;
    let r_int = max_bound.ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let rx0 = (x.floor() as i32 - r_int).max(0);
    let ry0 = (y.floor() as i32 - r_int).max(0);
    let rx1 = (x.ceil() as i32 + r_int).min(w);
    let ry1 = (y.ceil() as i32 + r_int).min(h);
    if rx1 <= rx0 || ry1 <= ry0 {
        return;
    }

    let soft_radius = (6.0 + 17.5 * (1.0 - inv_p.powi(3))) * s;
    let soft_env = inv_p.powf(1.45) * (p / 0.08 + 0.35).min(1.0);
    let flash_env = if p < 0.28 {
        let t = 1.0 - p / 0.28;
        t * t
    } else {
        0.0
    };
    let flash_sigma = (4.6 * s).max(1.5);

    for py in ry0..ry1 {
        let dy = (py as f32) + 0.5 - y;
        let row = canvas.row_mut(py as u32);
        for px in rx0..rx1 {
            let dx = (px as f32) + 0.5 - x;
            let d2 = dx * dx + dy * dy;
            if d2 > max_bound * max_bound {
                continue;
            }
            let dist = d2.sqrt();
            let (alpha, white_mix) = match style {
                StudioClickEffectStyle::SoftTouch => {
                    if dist < soft_radius {
                        let u = dist / soft_radius;
                        let f = (1.0 - u * u) * (1.0 - u * u);
                        (f * soft_env * 0.48, (1.0 - u) * 0.30)
                    } else {
                        (0.0, 0.0)
                    }
                }
                StudioClickEffectStyle::DualRipple => {
                    let p1 = (p / 0.78).clamp(0.0, 1.0);
                    let p2 = ((p - 0.18) / 0.82).clamp(0.0, 1.0);
                    let (w1, c1) = eval_asym_wave(dist, p1, 3.8, 23.5);
                    let (w2, c2) = eval_asym_wave(dist, p2, 3.2, 16.5);
                    let a = (w1 * 0.54 + w2 * 0.40 * (1.0 - w1 * 0.45)).clamp(0.0, 0.75);
                    (a, (c1 * 0.32 + c2 * 0.22).clamp(0.0, 0.48))
                }
                StudioClickEffectStyle::CrystalPulse | StudioClickEffectStyle::TactileOnly => {
                    let (w1, c1) = eval_asym_wave(dist, p, 4.0, 22.0);
                    let flash = if flash_env > 0.001 {
                        (-(d2 / (2.0 * flash_sigma * flash_sigma))).exp() * flash_env * 0.42
                    } else {
                        0.0
                    };
                    let a = (w1 * 0.62 + flash).clamp(0.0, 0.82);
                    (a, (c1 * 0.38 + flash * 0.5).clamp(0.0, 0.60))
                }
            };
            if alpha <= 0.002 {
                continue;
            }
            let sb = (acc_b + (255.0 - acc_b) * white_mix).clamp(0.0, 255.0) as u8;
            let sg = (acc_g + (255.0 - acc_g) * white_mix).clamp(0.0, 255.0) as u8;
            let sr = (acc_r + (255.0 - acc_r) * white_mix).clamp(0.0, 255.0) as u8;
            let off = (px as usize) * 4;
            blend_px_bgra(&mut row[off..off + 4], sb, sg, sr, alpha);
        }
    }
}

/// 绘制柔和径向高斯衰减的光标高光光晕环 (`cursor_highlight_halo`)。
fn draw_cursor_halo(canvas: &mut ImageBuf, cx: f32, cy: f32, radius: f32) {
    let r_ceil = (radius + 2.0).ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let min_x = (cx.floor() as i32 - r_ceil).max(0);
    let max_x = (cx.ceil() as i32 + r_ceil).min(w - 1);
    let min_y = (cy.floor() as i32 - r_ceil).max(0);
    let max_y = (cy.ceil() as i32 + r_ceil).min(h - 1);
    for py in min_y..=max_y {
        let dy = (py as f32) + 0.5 - cy;
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let dx = (px as f32) + 0.5 - cx;
            let d = dx.hypot(dy);
            if d > radius {
                continue;
            }
            let u = d / radius;
            // 中心柔光 + 外缘细亮圈
            let glow = (1.0 - u * u).powi(2) * 0.24;
            let rim = (-((u - 0.84) / 0.11).powi(2)).exp() * 0.36;
            let a = (glow + rim).clamp(0.0, 0.55);
            if a > 0.002 {
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], 68, 214, 255, a);
            }
        }
    }
}

/// 2x2 超采样抗锯齿多边形填充 + 外描边（用于高精度 Arrow 与 Hand 矢量光标）。
fn draw_antialiased_polygon(
    canvas: &mut ImageBuf,
    pts: &[(f32, f32)],
    fill_bgr: [u8; 3],
    stroke_bgr: [u8; 3],
    stroke_width: f32,
) {
    if pts.len() < 3 {
        return;
    }
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let pad = (stroke_width.ceil() as i32) + 3;
    let min_x = (pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min).floor() as i32 - pad).max(0);
    let max_x = (pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max).ceil() as i32 + pad).min(w - 1);
    let min_y = (pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min).floor() as i32 - pad).max(0);
    let max_y = (pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max).ceil() as i32 + pad).min(h - 1);

    let point_in_poly = |px: f32, py: f32| -> bool {
        let mut inside = false;
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let (xi, yi) = pts[i];
            let (xj, yj) = pts[j];
            let intersects = ((yi > py) != (yj > py))
                && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi);
            if intersects {
                inside = !inside;
            }
            j = i;
        }
        inside
    };

    // 1. 柔和底投影
    const SUB: [(f32, f32); 4] = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
    for py in min_y..=max_y {
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let mut sh_hits = 0u32;
            for &(ox, oy) in &SUB {
                if point_in_poly(px as f32 + ox - 1.2, py as f32 + oy - 1.8) {
                    sh_hits += 1;
                }
            }
            if sh_hits > 0 {
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], 12, 12, 16, (sh_hits as f32) * 0.065);
            }
        }
    }

    // 2. 先沿轮廓画抗锯齿外描边
    for i in 0..pts.len() {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % pts.len()];
        draw_segment_aa(canvas, p0.0, p0.1, p1.0, p1.1, stroke_width, stroke_bgr, 0.98);
    }

    // 3. 再填充内部实心多边形
    for py in min_y..=max_y {
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let mut hits = 0u32;
            for &(ox, oy) in &SUB {
                if point_in_poly(px as f32 + ox, py as f32 + oy) {
                    hits += 1;
                }
            }
            if hits > 0 {
                let off = (px as usize) * 4;
                blend_px_bgra(
                    &mut row[off..off + 4],
                    fill_bgr[0],
                    fill_bgr[1],
                    fill_bgr[2],
                    (hits as f32) * 0.25,
                );
            }
        }
    }
}

/// 绘制高精度 4 形态矢量光标（Arrow / IBeam / Hand / Cross），支持二阶按压缩放与微倾旋转。
fn draw_crisp_vector_cursor(
    canvas: &mut ImageBuf,
    x: f32,
    y: f32,
    kind: StudioCursorKind,
    scale: f32,
    tilt_deg: f32,
) {
    let s = scale.clamp(0.45, 3.2);
    let rad = tilt_deg.clamp(-12.0, 12.0).to_radians();
    let (cos_a, sin_a) = (rad.cos(), rad.sin());
    let pt = |dx: f32, dy: f32| -> (f32, f32) {
        let sx = dx * s;
        let sy = dy * s;
        (x + sx * cos_a - sy * sin_a, y + sx * sin_a + sy * cos_a)
    };

    match kind {
        StudioCursorKind::Hidden => {}
        StudioCursorKind::IBeam => {
            let bg_t = (3.4 * s).max(2.6);
            let fg_t = (1.5 * s).max(1.1);
            let segs = [
                (pt(-4.2, -9.2), pt(4.2, -9.2)),
                (pt(0.0, -9.2), pt(0.0, 9.2)),
                (pt(-4.2, 9.2), pt(4.2, 9.2)),
            ];
            for (a, b) in segs {
                draw_segment_aa(canvas, a.0, a.1, b.0, b.1, bg_t, [255, 255, 255], 0.96);
            }
            for (a, b) in segs {
                draw_segment_aa(canvas, a.0, a.1, b.0, b.1, fg_t, [22, 23, 30], 0.98);
            }
        }
        StudioCursorKind::Cross => {
            let bg_t = (3.2 * s).max(2.4);
            let fg_t = (1.4 * s).max(1.0);
            let segs = [
                (pt(-8.8, 0.0), pt(8.8, 0.0)),
                (pt(0.0, -8.8), pt(0.0, 8.8)),
            ];
            for (a, b) in segs {
                draw_segment_aa(canvas, a.0, a.1, b.0, b.1, bg_t, [255, 255, 255], 0.96);
            }
            for (a, b) in segs {
                draw_segment_aa(canvas, a.0, a.1, b.0, b.1, fg_t, [22, 23, 30], 0.98);
            }
        }
        StudioCursorKind::Hand => {
            // 经典点击食指小手轮廓（热点精准锚定在食指指尖 (0, 0)）
            let poly = [
                pt(0.0, 0.0),
                pt(1.8, 0.8),
                pt(2.0, 7.2),
                pt(4.2, 6.2),
                pt(5.8, 7.0),
                pt(6.2, 8.4),
                pt(8.2, 7.4),
                pt(9.6, 8.6),
                pt(9.8, 10.6),
                pt(11.4, 10.2),
                pt(12.2, 12.2),
                pt(11.4, 17.0),
                pt(8.6, 20.0),
                pt(2.4, 20.0),
                pt(-2.2, 15.8),
                pt(-4.6, 11.4),
                pt(-3.2, 9.6),
                pt(-1.0, 11.0),
                pt(-1.4, 1.4),
            ];
            draw_antialiased_polygon(canvas, &poly, [252, 252, 254], [24, 26, 34], (2.2 * s).max(1.6));
        }
        StudioCursorKind::Arrow => {
            // 经典 7 顶点精准矢量箭头（带凹口尾柄，热点在尖端 (0, 0)）
            let poly = [
                pt(0.0, 0.0),
                pt(0.0, 17.8),
                pt(4.4, 13.8),
                pt(7.2, 20.2),
                pt(10.0, 18.8),
                pt(7.1, 12.6),
                pt(12.8, 12.6),
            ];
            draw_antialiased_polygon(canvas, &poly, [22, 24, 32], [255, 255, 255], (2.4 * s).max(1.8));
        }
    }
}

/// 在目标画布上叠加点击特效、光标光晕与矢量指针。
#[allow(clippy::too_many_arguments)]
fn render_cursor_and_clicks_onto(
    target: &mut ImageBuf,
    offset_x: f32,
    offset_y: f32,
    inner_w: f32,
    inner_h: f32,
    eval: &StudioEvaluatedFrame,
    config: &StudioRenderConfig,
    safe_cam: &StudioCameraFrameState,
    click_events: &[StudioClickEvent],
    dpi_ratio: f32,
) {
    let base_scale = safe_clamp_f32(config.cursor_scale, 0.5, 3.0) * dpi_ratio;
    let mut fallback_tactile_scale = 1.0_f32;

    // 1. 点击特效独立锚定真实点击源坐标，点击后鼠标移开亦不漂移
    for clk in click_events {
        let dt = eval.pts_ms - clk.pts_ms;
        if (0..160).contains(&dt) {
            let t = (dt as f32) / 160.0;
            fallback_tactile_scale =
                fallback_tactile_scale.min(1.0 - 0.14 * (std::f32::consts::PI * t).sin());
        }
        if config.show_click_ripple && (0..460).contains(&dt) {
            let p = (dt as f32) / 460.0;
            let ku = (clk.x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0);
            let kv = (clk.y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0);
            if (-0.1..=1.1).contains(&ku) && (-0.1..=1.1).contains(&kv) {
                let rx = offset_x + ku * inner_w;
                let ry = offset_y + kv * inner_h;
                draw_click_effect_sdf(
                    target,
                    rx,
                    ry,
                    base_scale,
                    p,
                    clk.is_right,
                    config.click_effect_style,
                );
            }
        }
    }

    if eval.cursor_kind == StudioCursorKind::Hidden {
        return;
    }

    let click_tactile_scale = if eval.click_scale > 0.01 {
        eval.click_scale.clamp(0.65, 1.25)
    } else {
        fallback_tactile_scale
    };

    let cur_u = (eval.smooth_cursor_x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0);
    let cur_v = (eval.smooth_cursor_y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0);
    if (-0.05..=1.05).contains(&cur_u) && (-0.05..=1.05).contains(&cur_v) {
        let cx = offset_x + cur_u * inner_w;
        let cy = offset_y + cur_v * inner_h;
        if config.cursor_highlight_halo {
            draw_cursor_halo(target, cx, cy, 17.5 * base_scale);
        }
        draw_crisp_vector_cursor(
            target,
            cx,
            cy,
            eval.cursor_kind,
            base_scale * click_tactile_scale,
            eval.click_tilt_deg,
        );
    }
}

/// 演播室单帧完整合成（兼容无运动模糊状态快捷入口）。
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn compose_studio_export_frame(
    raw_frame: &ImageBuf,
    eval: &StudioEvaluatedFrame,
    config: &StudioRenderConfig,
    target_w: u32,
    target_h: u32,
    annotations: &[StudioAnnotationItem],
    click_events: &[StudioClickEvent],
    cached_bg: Option<&ImageBuf>,
    progress01: Option<f64>,
) -> Option<ImageBuf> {
    compose_studio_export_frame_with_motion(
        raw_frame,
        eval,
        config,
        target_w,
        target_h,
        annotations,
        click_events,
        cached_bg,
        progress01,
        None,
    )
}

/// 演播室单帧完整合成（支持跨帧 `motion_blur_enabled` 状态传递）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn compose_studio_export_frame_with_motion(
    raw_frame: &ImageBuf,
    eval: &StudioEvaluatedFrame,
    config: &StudioRenderConfig,
    target_w: u32,
    target_h: u32,
    annotations: &[StudioAnnotationItem],
    click_events: &[StudioClickEvent],
    cached_bg: Option<&ImageBuf>,
    progress01: Option<f64>,
    mut motion_state: Option<&mut StudioCompositorMotionState>,
) -> Option<ImageBuf> {
    let layout = resolve_safe_frame_shell_layout(target_w.max(2), target_h.max(2), config);
    let bg_owned: Option<ImageBuf> = if let Some(bg) = cached_bg
        && bg.width() == layout.canvas_w
        && bg.height() == layout.canvas_h
    {
        None
    } else {
        Some(build_studio_background_canvas(
            layout.canvas_w,
            layout.canvas_h,
            config,
            cached_bg,
        )?)
    };
    let bg_ref: &ImageBuf = bg_owned.as_ref().or(cached_bg)?;

    let iw = layout.inner_w as f32;
    let ih = layout.inner_h as f32;
    let radius = layout.safe_corner_radius;
    let border_w = if config.auto_frame_enabled {
        safe_clamp_f32(config.inset_border_width, 0.0, (iw.min(ih) * 0.12).max(0.0))
    } else {
        0.0
    };
    let border_bgra = parse_hex_bgra(&config.inset_border_color_hex, [255, 255, 255, 255]);

    let shadow_alpha = if config.auto_frame_enabled && layout.pad_x > 2 && layout.pad_y > 2 {
        safe_clamp_f32(config.shadow_intensity, 0.0, 1.0)
    } else {
        0.0
    };
    let is_light_bg = config.custom_background_path.trim().is_empty()
        && resolve_studio_backdrop_preset(&config.background_preset_key).is_light_theme;
    let shadow_master_scale = if is_light_bg { 0.34 } else { 0.56 } * shadow_alpha;
    let shadow_spread = ((layout.pad_x.min(layout.pad_y) as f32) * 0.85).clamp(5.0, 38.0);
    let shadow_y_off = (shadow_spread * 0.30).round() as i32;

    let sw = raw_frame.width();
    let sh = raw_frame.height();
    let bpp = raw_frame.format().bytes_per_pixel();
    if sw == 0 || sh == 0 || (bpp != 3 && bpp != 4) {
        return Some(bg_ref.clone());
    }
    let mut safe_cam = resolve_safe_studio_crop_rect(
        sw,
        sh,
        eval.camera.center_x,
        eval.camera.center_y,
        eval.camera.zoom.max(1.0),
    );
    safe_cam.tilt_yaw_deg = eval.camera.tilt_yaw_deg;
    safe_cam.tilt_pitch_deg = eval.camera.tilt_pitch_deg;
    if config.zoom_mode == StudioZoomMode::Motion3D
        && safe_cam.zoom > 1.02
        && safe_cam.tilt_yaw_deg.abs() < 0.01
        && safe_cam.tilt_pitch_deg.abs() < 0.01
    {
        let sw_f = sw as f32;
        let sh_f = sh as f32;
        let norm_dx = safe_clamp_f32((safe_cam.center_x - sw_f * 0.5) / (sw_f * 0.45).max(1.0), -1.0, 1.0);
        let norm_dy = safe_clamp_f32((safe_cam.center_y - sh_f * 0.5) / (sh_f * 0.45).max(1.0), -1.0, 1.0);
        if norm_dx.abs() < 0.14 && norm_dy.abs() < 0.14 {
            safe_cam.tilt_yaw_deg = 3.4;
            safe_cam.tilt_pitch_deg = -1.6;
        } else {
            safe_cam.tilt_yaw_deg = safe_clamp_f32(-norm_dx * 6.0, -8.0, 8.0);
            safe_cam.tilt_pitch_deg = safe_clamp_f32(norm_dy * 4.0, -6.0, 6.0);
        }
    }

    let spot_dim = safe_clamp_f32(eval.spotlight_alpha, 0.0, 0.65);
    let dpi_ratio = ((layout.canvas_h as f32) / 900.0).clamp(0.55, 2.2);
    let has_3d = config.zoom_mode == StudioZoomMode::Motion3D
        && (safe_cam.tilt_yaw_deg.abs() > 0.05 || safe_cam.tilt_pitch_deg.abs() > 0.05);

    // 计算当前帧镜头运动矢量（用于 GPU/CPU 统一的定向运动模糊参数）
    let (eff_vx, eff_vy) = if let Some(mstate) = motion_state.as_deref()
        && config.motion_blur_enabled
        && let Some(prev_pts) = mstate.prev_pts_ms
        && (eval.pts_ms - prev_pts).abs() <= 250
    {
        let dx_src = safe_cam.center_x - mstate.prev_center_x;
        let dy_src = safe_cam.center_y - mstate.prev_center_y;
        let dz = (safe_cam.zoom - mstate.prev_zoom).abs();
        let vx_px = dx_src * (iw / safe_cam.crop_w.max(1.0));
        let vy_px = dy_src * (ih / safe_cam.crop_h.max(1.0));
        let zoom_boost = dz * iw.min(ih) * 0.25;
        let total_speed = vx_px.hypot(vy_px) + zoom_boost;
        if total_speed > 5.0 {
            if vx_px.hypot(vy_px) > 1.0 {
                (vx_px, vy_px)
            } else {
                (zoom_boost, 0.0)
            }
        } else {
            (0.0, 0.0)
        }
    } else {
        (0.0, 0.0)
    };

    // ── GPU 硬件快路径：常规 2D 模式（无聚光压暗与 3D 透视），单趟显存完成背景+投影+裁剪缩放+圆角+运动模糊+内描边 ──
    let mut canvas_opt: Option<ImageBuf> = None;
    if !has_3d
        && spot_dim <= 0.01
        && let Some(mstate) = motion_state.as_deref_mut()
        && let Some(gpu_comp) = mstate.ensure_gpu_compositor()
    {
        let req = GpuFrameComposeRequest {
            canvas_w: layout.canvas_w,
            canvas_h: layout.canvas_h,
            inner_x: layout.pad_x as f32,
            inner_y: layout.pad_y as f32,
            inner_w: iw,
            inner_h: ih,
            crop_x: safe_cam.crop_x,
            crop_y: safe_cam.crop_y,
            crop_w: safe_cam.crop_w,
            crop_h: safe_cam.crop_h,
            corner_radius: radius,
            border_width: if border_w > 0.4 { border_w } else { 0.0 },
            border_bgra: [border_bgra[0], border_bgra[1], border_bgra[2], 224],
            shadow_spread: if shadow_alpha > 0.02 { shadow_spread } else { 0.0 },
            shadow_y_off: shadow_y_off as f32,
            shadow_alpha: if shadow_alpha > 0.02 { shadow_master_scale } else { 0.0 },
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            motion_blur_vx: eff_vx,
            motion_blur_vy: eff_vy,
            motion_blur_strength: if eff_vx.hypot(eff_vy) > 5.0 { 1.0 } else { 0.0 },
        };
        if let Some(mut gpu_out) =
            ImageBuf::new_zeroed(layout.canvas_w, layout.canvas_h, PixelFormat::Bgra8Straight)
            && gpu_comp.compose_to_image(bg_ref, raw_frame, &req, &mut gpu_out)
        {
            mstate.prev_pts_ms = Some(eval.pts_ms);
            mstate.prev_center_x = safe_cam.center_x;
            mstate.prev_center_y = safe_cam.center_y;
            mstate.prev_zoom = safe_cam.zoom;
            mstate.prev_inner = None;
            canvas_opt = Some(gpu_out);
        }
    }

    let mut canvas = if let Some(mut gpu_canvas) = canvas_opt {
        let mut step_counter = 0usize;
        for ann in annotations {
            if ann.enabled && ann.kind == StudioAnnotationKind::StepBadge {
                step_counter += 1;
            }
            draw_studio_annotation(
                &mut gpu_canvas,
                ann,
                step_counter,
                eval.pts_ms,
                &layout,
                &safe_cam,
                sw,
                sh,
            );
        }
        render_cursor_and_clicks_onto(
            &mut gpu_canvas,
            layout.pad_x as f32,
            layout.pad_y as f32,
            iw,
            ih,
            eval,
            config,
            &safe_cam,
            click_events,
            dpi_ratio,
        );
        gpu_canvas
    } else {
        // ── SIMD + 条带并行 CPU 路径（覆盖 3D 透视 / 聚光压暗 / WARP / 无独显全场景） ──
        let mut canvas = bg_ref.clone();

        // 1. 4-薄边带柔和投影（跳过内部 ~90% 被遮盖区域）
        if shadow_alpha > 0.02 {
            t3k_graphics::ops::render_rounded_rect_shadow_bgra(
                &mut canvas,
                layout.pad_x,
                layout.pad_y,
                layout.inner_w,
                layout.inner_h,
                radius,
                shadow_spread,
                shadow_y_off,
                shadow_master_scale,
            );
        }

        // 2. SIMD 零拷贝裁剪重采样
        let mut inner_img = resample_crop_region_high_quality(
            raw_frame,
            safe_cam.crop_x,
            safe_cam.crop_y,
            safe_cam.crop_w,
            safe_cam.crop_h,
            layout.inner_w,
            layout.inner_h,
        )?;

        // 2.1 镜头快速移动时的定向运动模糊与柔和残影混合
        if let Some(mstate) = motion_state {
            if eff_vx.hypot(eff_vy) > 5.0 {
                apply_directional_motion_blur(
                    &mut inner_img,
                    eff_vx,
                    eff_vy,
                    mstate.prev_inner.as_ref(),
                );
            }
            mstate.prev_pts_ms = Some(eval.pts_ms);
            mstate.prev_center_x = safe_cam.center_x;
            mstate.prev_center_y = safe_cam.center_y;
            mstate.prev_zoom = safe_cam.zoom;
            mstate.prev_inner = Some(inner_img.clone());
        }

        // 2.2 聚光压暗（消费预烘焙精确聚光亮窗 spotlight_center_* / spotlight_half_*）与内描边应用至内嵌帧
        let use_baked_spotlight = eval.spotlight_half_w > 1.0 && eval.spotlight_half_h > 1.0;
        let spot_cx_px = if use_baked_spotlight {
            ((eval.spotlight_center_x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0)) * iw
        } else {
            ((eval.smooth_cursor_x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0)).clamp(0.0, 1.0) * iw
        };
        let spot_cy_px = if use_baked_spotlight {
            ((eval.spotlight_center_y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0)) * ih
        } else {
            ((eval.smooth_cursor_y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0)).clamp(0.0, 1.0) * ih
        };
        let spot_hw_px = if use_baked_spotlight {
            (eval.spotlight_half_w / safe_cam.crop_w.max(1.0)) * iw
        } else {
            0.24 * iw.min(ih)
        }
        .max(2.0);
        let spot_hh_px = if use_baked_spotlight {
            (eval.spotlight_half_h / safe_cam.crop_h.max(1.0)) * ih
        } else {
            0.24 * iw.min(ih)
        }
        .max(2.0);
        let spot_corner = (spot_hw_px.min(spot_hh_px) * 0.28).min(24.0 * dpi_ratio);
        let spot_feather = (28.0 * dpi_ratio).max(6.0);

        if spot_dim > 0.01 || border_w > 0.4 {
            for dy in 0..layout.inner_h {
                let fy = (dy as f32) + 0.5;
                let row = inner_img.row_mut(dy);
                for dx in 0..layout.inner_w {
                    let fx = (dx as f32) + 0.5;
                    let off = (dx as usize) * 4;
                    if spot_dim > 0.01 {
                        let dim_t = if use_baked_spotlight {
                            let lx = (fx - spot_cx_px).abs() - (spot_hw_px - spot_corner);
                            let ly = (fy - spot_cy_px).abs() - (spot_hh_px - spot_corner);
                            let dist = lx.max(0.0).hypot(ly.max(0.0)) + lx.max(ly).min(0.0) - spot_corner;
                            if dist > 0.0 {
                                let u = (dist / spot_feather).clamp(0.0, 1.0);
                                let smooth = u * u * (3.0 - 2.0 * u);
                                smooth * spot_dim
                            } else {
                                0.0
                            }
                        } else {
                            let dist = ((fx - spot_cx_px) / iw).hypot((fy - spot_cy_px) / ih);
                            if dist > 0.24 {
                                ((dist - 0.24) / 0.48).clamp(0.0, 1.0) * spot_dim
                            } else {
                                0.0
                            }
                        };
                        if dim_t > 0.002 {
                            let keep = 1.0 - dim_t;
                            row[off] = ((row[off] as f32) * keep).round() as u8;
                            row[off + 1] = ((row[off + 1] as f32) * keep).round() as u8;
                            row[off + 2] = ((row[off + 2] as f32) * keep).round() as u8;
                        }
                    }
                    if border_w > 0.4 {
                        let sdf = rounded_rect_sdf(fx, fy, iw, ih, radius);
                        if sdf > -border_w && sdf < 0.75 {
                            let b_cov = ((sdf + border_w).min(1.0)).clamp(0.0, 1.0) * 0.88;
                            blend_px_bgra(
                                &mut row[off..off + 4],
                                border_bgra[0],
                                border_bgra[1],
                                border_bgra[2],
                                b_cov,
                            );
                        }
                    }
                }
            }
        }

        if has_3d {
            // 3D 模式：标注与光标先绘在内嵌平面内，再整体执行 3D 透视投影合成
            let local_layout = StudioFrameShellLayout {
                canvas_w: layout.inner_w,
                canvas_h: layout.inner_h,
                pad_x: 0,
                pad_y: 0,
                inner_w: layout.inner_w,
                inner_h: layout.inner_h,
                safe_corner_radius: layout.safe_corner_radius,
            };
            let mut step_counter = 0usize;
            for ann in annotations {
                if ann.enabled && ann.kind == StudioAnnotationKind::StepBadge {
                    step_counter += 1;
                }
                draw_studio_annotation(
                    &mut inner_img,
                    ann,
                    step_counter,
                    eval.pts_ms,
                    &local_layout,
                    &safe_cam,
                    sw,
                    sh,
                );
            }
            render_cursor_and_clicks_onto(
                &mut inner_img,
                0.0,
                0.0,
                iw,
                ih,
                eval,
                config,
                &safe_cam,
                click_events,
                dpi_ratio,
            );
            if !composite_inner_3d_perspective(
                &mut canvas,
                &inner_img,
                &layout,
                safe_cam.tilt_yaw_deg,
                safe_cam.tilt_pitch_deg,
            ) {
                blit_inner_rounded_2d(&mut canvas, &inner_img, &layout);
            }
        } else {
            // 2D 模式：抗锯齿圆角裁切合成到画布，随后在顶层绘制标注与光标避免被边缘裁断
            blit_inner_rounded_2d(&mut canvas, &inner_img, &layout);

            let mut step_counter = 0usize;
            for ann in annotations {
                if ann.enabled && ann.kind == StudioAnnotationKind::StepBadge {
                    step_counter += 1;
                }
                draw_studio_annotation(
                    &mut canvas,
                    ann,
                    step_counter,
                    eval.pts_ms,
                    &layout,
                    &safe_cam,
                    sw,
                    sh,
                );
            }
            render_cursor_and_clicks_onto(
                &mut canvas,
                layout.pad_x as f32,
                layout.pad_y as f32,
                iw,
                ih,
                eval,
                config,
                &safe_cam,
                click_events,
                dpi_ratio,
            );
        }

        canvas
    };

    // 5. 水印合成（若启用）
    if config.watermark.enabled {
        let mode = match config.watermark.mode {
            0 => WatermarkMode::ImageLogo,
            1 => WatermarkMode::CornerText,
            _ => WatermarkMode::TiledTraceability,
        };
        let wm_cfg = WatermarkConfig {
            enabled: true,
            mode,
            image_path: config.watermark.image_path_utf8.clone(),
            text_template: config.watermark.text_template.clone(),
            scale: config.watermark.scale,
            opacity: config.watermark.opacity,
            margin_ratio: config.watermark.margin_ratio,
            ..WatermarkConfig::default()
        };
        let wm_ctx = WatermarkContext::default();
        let resolved = WatermarkRenderer::resolve_dynamic_text(&wm_cfg.text_template, &wm_ctx);
        let logo_img = try_load_custom_background(&wm_cfg.image_path);
        WatermarkRenderer::apply_in_place(&mut canvas, &wm_cfg, &resolved, logo_img.as_ref());
    }

    // 6. 可选 GIF 底部进度条
    if let Some(p01) = progress01 {
        let bar_h = (layout.canvas_h / 96).clamp(2, 5);
        let fill_w = ((layout.canvas_w as f64) * p01.clamp(0.0, 1.0)).round() as u32;
        for y in (layout.canvas_h - bar_h)..layout.canvas_h {
            let row = canvas.row_mut(y);
            for x in 0..fill_w.min(layout.canvas_w) {
                let off = (x as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], 246, 130, 59, 0.88);
            }
        }
    }

    Some(canvas)
}

/// 2D 模式将内嵌画面按抗锯齿圆角 SDF 蒙版混合至画布。
fn blit_inner_rounded_2d(
    canvas: &mut ImageBuf,
    inner: &ImageBuf,
    layout: &StudioFrameShellLayout,
) {
    let iw = layout.inner_w as f32;
    let ih = layout.inner_h as f32;
    let radius = layout.safe_corner_radius;
    for dy in 0..layout.inner_h {
        let src_row = inner.row(dy);
        let dst_row = canvas.row_mut(layout.pad_y + dy);
        let fy = (dy as f32) + 0.5;
        let near_v_edge = radius > 0.5 && (fy <= radius + 2.0 || fy >= ih - radius - 2.0);
        for dx in 0..layout.inner_w {
            let s_off = (dx as usize) * 4;
            let d_off = ((layout.pad_x + dx) as usize) * 4;
            if !near_v_edge {
                dst_row[d_off..d_off + 4].copy_from_slice(&src_row[s_off..s_off + 4]);
                continue;
            }
            let fx = (dx as f32) + 0.5;
            if fx > radius + 2.0 && fx < iw - radius - 2.0 {
                dst_row[d_off..d_off + 4].copy_from_slice(&src_row[s_off..s_off + 4]);
                continue;
            }
            let sdf = rounded_rect_sdf(fx, fy, iw, ih, radius);
            if sdf >= 0.75 {
                continue;
            }
            let cov = (0.75 - sdf).clamp(0.0, 1.0);
            if cov >= 0.998 {
                dst_row[d_off..d_off + 4].copy_from_slice(&src_row[s_off..s_off + 4]);
            } else {
                blend_px_bgra(
                    &mut dst_row[d_off..d_off + 4],
                    src_row[s_off],
                    src_row[s_off + 1],
                    src_row[s_off + 2],
                    cov,
                );
            }
        }
    }
}
