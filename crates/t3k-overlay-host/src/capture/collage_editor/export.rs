//! `collage_editor/export` — 拼图对齐合成、多屏安全视口、多格式编码 (`PNG/JPG/WebP`)、
//! `CF_HDROP` 多图剪贴板导入与动态 `comdlg32.dll` `GetSaveFileNameW` 另存为。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use t3k_capture_scroll::{
    CollageBackgroundStyle, CollageLayoutEngine, CollageStyleOptions, CollageTileItem,
    resize_image_high_quality,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI, gaussian_blur_separable};
use windows::Win32::Foundation::{HGLOBAL, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use windows::core::{GUID, s, w};

use crate::native_win::query_primary_work_area;

use super::decode_image_file_wic;

const CF_HDROP_FMT: u32 = 15;

/// Windows WIC WebP 容器 GUID (`E094B0E2-67F2-45B3-B0EA-115337CA7CF3`)。
const GUID_CONTAINER_FORMAT_WEBP: GUID = GUID::from_u128(0xe094_b0e2_67f2_45b3_b0ea_1153_37ca_7cf3);

/// 拼图 3 款渐变背景唯一真源 RGB 起止色（严格对齐实时预览与 `main:CollageEditorWindow.cpp:808-820`）。
///
/// 梯度方向统一为画布左上角 `(0, 0)` 到右下角 `(W, H)` 的线性对角投影。
pub const fn collage_gradient_stops_rgb(bg: CollageBackgroundStyle) -> Option<([u8; 3], [u8; 3])> {
    match bg {
        CollageBackgroundStyle::GradientSky => Some(([224, 236, 255], [243, 232, 255])),
        CollageBackgroundStyle::GradientSunset => Some(([255, 234, 224], [252, 224, 244])),
        CollageBackgroundStyle::GradientEmerald => Some(([220, 252, 240], [224, 242, 254])),
        _ => None,
    }
}

/// 深色画布唯一真源 RGB（对齐 `main:CollageEditorWindow.cpp:802` `rgb(26, 30, 38)`）。
pub const fn collage_dark_bg_rgb() -> [u8; 3] {
    [26, 30, 38]
}

/// 查询窗口或参考矩形所在的真实显示器工作区（副屏全链路兼容）。
pub fn query_work_area_for_hwnd_or_rect(hwnd_raw: usize, fallback_rect: RectI) -> RectI {
    if cfg!(test) {
        return query_primary_work_area();
    }
    unsafe {
        let mon = if hwnd_raw != 0 {
            let h = HWND(hwnd_raw as *mut c_void);
            if IsWindow(Some(h)).as_bool() {
                MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
            } else {
                let r = RECT {
                    left: fallback_rect.left,
                    top: fallback_rect.top,
                    right: fallback_rect.right,
                    bottom: fallback_rect.bottom,
                };
                MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)
            }
        } else {
            let r = RECT {
                left: fallback_rect.left,
                top: fallback_rect.top,
                right: fallback_rect.right,
                bottom: fallback_rect.bottom,
            };
            MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)
        };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool()
            && mi.rcWork.right > mi.rcWork.left
            && mi.rcWork.bottom > mi.rcWork.top
        {
            return RectI::new(
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            );
        }
    }
    query_primary_work_area()
}

/// 计算标注编辑/贴图在当前显示器工作区内的居中合理视口矩形：
/// - 若图片在工作区安全留白内则 1:1 原尺寸居中；
/// - 若图片超宽或超高（例如超长拼接图），严格按原图宽高比等比缩放，严禁拉伸变形或越界出屏。
pub fn compute_centered_markup_rect(img_w: i32, img_h: i32, work: RectI) -> RectI {
    let w = img_w.max(1);
    let h = img_h.max(1);
    let work_w = work.width().max(64);
    let work_h = work.height().max(64);
    let margin_x = (work_w / 14).clamp(16, 48);
    let margin_y = (work_h / 14).clamp(16, 48);
    let max_w = (work_w - margin_x * 2).max(48);
    let max_h = (work_h - margin_y * 2).max(48);

    let (fit_w, fit_h) = if w <= max_w && h <= max_h {
        (w, h)
    } else {
        let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
        let fw = ((w as f64 * scale).round() as i32).clamp(1, max_w);
        let fh = ((h as f64 * scale).round() as i32).clamp(1, max_h);
        (fw, fh)
    };

    let left = (work.left + (work_w - fit_w) / 2)
        .clamp(work.left, (work.right - fit_w).max(work.left));
    let top = (work.top + (work_h - fit_h) / 2)
        .clamp(work.top, (work.bottom - fit_h).max(work.top));
    RectI::from_xywh(left, top, fit_w, fit_h)
}

/// 按与实时 Direct2D 预览 1:1 一致的背景色彩、对角线梯度方向、柔和投影与抗锯齿圆角合成最终拼图。
pub fn compose_collage_aligned(
    items: &[CollageTileItem],
    raw_opts: CollageStyleOptions,
) -> Option<ImageBuf> {
    let opts = CollageLayoutEngine::clamp_options(raw_opts);
    let layout = CollageLayoutEngine::compute_layout(items, opts);
    if layout.canvas_width <= 0 || layout.canvas_height <= 0 {
        return None;
    }
    let cw = layout.canvas_width as u32;
    let ch = layout.canvas_height as u32;
    let mut canvas = ImageBuf::new_zeroed(cw, ch, PixelFormat::Bgra8Straight)?;
    fill_aligned_background(&mut canvas, opts.background);

    let n = items.len().min(layout.tile_rects.len());
    for i in 0..n {
        let rc = layout.tile_rects[i];
        let x0 = rc.left.clamp(0, layout.canvas_width);
        let y0 = rc.top.clamp(0, layout.canvas_height);
        let x1 = rc.right.clamp(x0, layout.canvas_width);
        let y1 = rc.bottom.clamp(y0, layout.canvas_height);
        let dw = (x1 - x0) as u32;
        let dh = (y1 - y0) as u32;
        if dw == 0 || dh == 0 {
            continue;
        }

        let bgra = items[i].image.convert_to(PixelFormat::Bgra8Straight);
        let Some(rotated) = CollageLayoutEngine::rotate_image_quarter(&bgra, items[i].rotation_quarter)
        else {
            continue;
        };
        let Some(tile) = resize_image_high_quality(&rotated, dw, dh) else {
            continue;
        };

        let rad = ((opts.corner_radius_px as f64 * layout.down_scale).round() as u32)
            .min(dw.min(dh) / 2);
        let mask = build_aa_rounded_mask(dw, dh, rad as f32);

        if opts.drop_shadow && opts.background != CollageBackgroundStyle::Transparent {
            draw_aligned_drop_shadow(
                &mut canvas,
                x0 as u32,
                y0 as u32,
                dw,
                dh,
                mask.as_deref(),
                opts.background == CollageBackgroundStyle::Dark,
            );
        }
        blit_tile_with_alpha_mask(&mut canvas, &tile, mask.as_deref(), x0 as u32, y0 as u32);
    }

    Some(canvas)
}

/// 计算对角线线性渐变在 `(x, y)` 处的插值因子（与 Direct2D `LinearGradientBrush((0,0)->(W,H))` 精确一致）。
#[inline]
pub fn diagonal_gradient_t(x: u32, y: u32, w: u32, h: u32) -> f32 {
    let dx = w.saturating_sub(1).max(1) as f32;
    let dy = h.saturating_sub(1).max(1) as f32;
    let denom = dx * dx + dy * dy;
    (((x as f32) * dx + (y as f32) * dy) / denom).clamp(0.0, 1.0)
}

fn fill_aligned_background(canvas: &mut ImageBuf, bg: CollageBackgroundStyle) {
    let w = canvas.width();
    let h = canvas.height();
    if let Some((rgb0, rgb1)) = collage_gradient_stops_rgb(bg) {
        for y in 0..h {
            let row = canvas.row_mut(y);
            for x in 0..w {
                let t = diagonal_gradient_t(x, y, w, h);
                let r = (f32::from(rgb0[0]) * (1.0 - t) + f32::from(rgb1[0]) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let g = (f32::from(rgb0[1]) * (1.0 - t) + f32::from(rgb1[1]) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let b = (f32::from(rgb0[2]) * (1.0 - t) + f32::from(rgb1[2]) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let off = (x as usize) * 4;
                row[off] = b;
                row[off + 1] = g;
                row[off + 2] = r;
                row[off + 3] = 255;
            }
        }
        return;
    }
    match bg {
        CollageBackgroundStyle::Transparent => {
            canvas.as_bytes_mut().fill(0);
        }
        CollageBackgroundStyle::White => fill_solid_bgra(canvas, [255, 255, 255, 255]),
        CollageBackgroundStyle::Dark => {
            let [r, g, b] = collage_dark_bg_rgb();
            fill_solid_bgra(canvas, [b, g, r, 255]);
        }
        _ => {}
    }
}

fn fill_solid_bgra(canvas: &mut ImageBuf, bgra: [u8; 4]) {
    for y in 0..canvas.height() {
        let row = canvas.row_mut(y);
        for px in row.as_chunks_mut::<4>().0 {
            *px = bgra;
        }
    }
}

/// 4x4 超采样抗锯齿圆角矩形 Alpha 掩膜（纯数学零外部依赖）。
fn build_aa_rounded_mask(w: u32, h: u32, radius: f32) -> Option<Vec<u8>> {
    if radius <= 0.5 || w == 0 || h == 0 {
        return None;
    }
    let rad = radius.min((w as f32) * 0.5).min((h as f32) * 0.5);
    let r_ceil = rad.ceil() as u32;
    let mut mask = vec![255u8; (w as usize) * (h as usize)];
    let wf = w as f32;
    let hf = h as f32;
    let r2 = rad * rad;

    for y in 0..h {
        let in_v_corner = y < r_ceil || y + r_ceil >= h;
        if !in_v_corner {
            continue;
        }
        let row_off = (y as usize) * (w as usize);
        for x in 0..w {
            let in_h_corner = x < r_ceil || x + r_ceil >= w;
            if !in_h_corner {
                continue;
            }
            let mut inside = 0u32;
            for sy in 0..4 {
                let py = (y as f32) + (sy as f32 + 0.5) * 0.25;
                let dy = if py < rad {
                    rad - py
                } else if py > hf - rad {
                    py - (hf - rad)
                } else {
                    0.0
                };
                for sx in 0..4 {
                    let px = (x as f32) + (sx as f32 + 0.5) * 0.25;
                    let dx = if px < rad {
                        rad - px
                    } else if px > wf - rad {
                        px - (wf - rad)
                    } else {
                        0.0
                    };
                    if dx * dx + dy * dy <= r2 {
                        inside += 1;
                    }
                }
            }
            mask[row_off + (x as usize)] = ((inside * 255 + 8) / 16) as u8;
        }
    }
    Some(mask)
}

fn draw_aligned_drop_shadow(
    canvas: &mut ImageBuf,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    mask: Option<&[u8]>,
    is_dark_bg: bool,
) {
    let pad = 12u32;
    let offset_y = 4i32;
    let sw = w + pad * 2;
    let sh = h + pad * 2;
    let Some(mut shadow_buf) = ImageBuf::new_zeroed(sw, sh, PixelFormat::Bgra8Straight) else {
        return;
    };
    let peak_alpha = if is_dark_bg { 95u8 } else { 54u8 };
    for y in 0..h {
        let drow = shadow_buf.row_mut(y + pad);
        let m_off = (y as usize) * (w as usize);
        for x in 0..w {
            let m = mask.map_or(255u8, |md| md[m_off + (x as usize)]);
            let a = ((u16::from(m) * u16::from(peak_alpha)) / 255) as u8;
            drow[((x + pad) as usize) * 4 + 3] = a;
        }
    }
    let blurred = gaussian_blur_separable(&shadow_buf, 4.2, 4.2);

    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    for sy in 0..sh {
        let cy = (y0 as i32) - (pad as i32) + (sy as i32) + offset_y;
        if cy < 0 || cy >= ch {
            continue;
        }
        let srow = blurred.row(sy);
        let drow = canvas.row_mut(cy as u32);
        for sx in 0..sw {
            let cx = (x0 as i32) - (pad as i32) + (sx as i32);
            if cx < 0 || cx >= cw {
                continue;
            }
            let sa = srow[(sx as usize) * 4 + 3];
            if sa == 0 {
                continue;
            }
            let a_f = f32::from(sa) / 255.0;
            let inv = 1.0 - a_f;
            let doff = (cx as usize) * 4;
            for c in 0..3 {
                drow[doff + c] = (f32::from(drow[doff + c]) * inv).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn blit_tile_with_alpha_mask(
    canvas: &mut ImageBuf,
    tile: &ImageBuf,
    mask: Option<&[u8]>,
    dst_x: u32,
    dst_y: u32,
) {
    let tw = tile.width();
    let th = tile.height();
    let cw = canvas.width();
    let ch = canvas.height();
    for y in 0..th {
        if dst_y + y >= ch {
            break;
        }
        let srow = tile.row(y);
        let drow = canvas.row_mut(dst_y + y);
        let m_off = (y as usize) * (tw as usize);
        for x in 0..tw {
            if dst_x + x >= cw {
                break;
            }
            let soff = (x as usize) * 4;
            let doff = ((dst_x + x) as usize) * 4;
            let ma = mask.map_or(255u8, |md| md[m_off + (x as usize)]);
            if ma == 0 {
                continue;
            }
            let src_a = ((u16::from(srow[soff + 3]) * u16::from(ma)) / 255) as u8;
            if src_a == 255 {
                drow[doff..doff + 3].copy_from_slice(&srow[soff..soff + 3]);
                drow[doff + 3] = 255;
            } else if src_a > 0 {
                let sa = f32::from(src_a) / 255.0;
                let da = f32::from(drow[doff + 3]) / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a > 1e-5 {
                    for c in 0..3 {
                        let blended = (f32::from(srow[soff + c]) * sa
                            + f32::from(drow[doff + c]) * da * (1.0 - sa))
                            / out_a;
                        drow[doff + c] = blended.round().clamp(0.0, 255.0) as u8;
                    }
                }
                drow[doff + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// 从系统剪贴板读取图片：优先批量解析 `CF_HDROP` 文件列表（受剩余容量上限保护），无文件时回退 `CF_DIB`。
///
/// 返回 `(decoded_images, skipped_invalid_files, truncated_over_limit)`。
pub fn read_clipboard_images(max_count: usize) -> (Vec<ImageBuf>, usize, usize) {
    if max_count == 0 || cfg!(test) {
        return (Vec::new(), 0, 0);
    }

    let hdrop_paths = read_clipboard_hdrop_paths();
    if !hdrop_paths.is_empty() {
        let mut decoded = Vec::new();
        let mut skipped = 0usize;
        let mut truncated = 0usize;
        for path in hdrop_paths {
            if decoded.len() >= max_count {
                truncated += 1;
                continue;
            }
            if let Some(img) = decode_image_file_wic(&path) {
                decoded.push(img);
            } else {
                skipped += 1;
            }
        }
        return (decoded, skipped, truncated);
    }

    if let Some(img) = crate::capture::pin_window_native::read_clipboard_dib_as_image_buf() {
        return (vec![img], 0, 0);
    }
    (Vec::new(), 0, 0)
}

fn read_clipboard_hdrop_paths() -> Vec<String> {
    let mut paths = Vec::new();
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_FMT).is_err() {
            return paths;
        }
        let mut opened = false;
        for _ in 0..3 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        if !opened {
            return paths;
        }
        if let Ok(handle) = GetClipboardData(CF_HDROP_FMT) {
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            for i in 0..count.min(256) {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len as usize) + 1];
                let got = DragQueryFileW(hdrop, i, Some(&mut buf));
                if got > 0 {
                    paths.push(String::from_utf16_lossy(&buf[..got as usize]));
                }
            }
        }
        let _ = CloseClipboard();
    }
    paths
}

/// 若路径缺少扩展名，按另存为过滤器序号自动补全 `.png` / `.jpg` / `.webp`。
pub fn resolve_save_path_with_extension(raw_path: &str, filter_index: u32) -> PathBuf {
    let trimmed = raw_path.trim();
    let mut path = PathBuf::from(trimmed);
    let has_known_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if !has_known_ext {
        let ext = match filter_index {
            2 => "jpg",
            3 => "webp",
            _ => "png",
        };
        let appended = format!("{trimmed}.{ext}");
        path = PathBuf::from(appended);
    }
    path
}

/// 根据目标扩展名（`.png` / `.jpg` / `.jpeg` / `.webp`）将 `ImageBuf` 编码为对应格式字节流。
pub fn encode_image_for_path(img: &ImageBuf, path: &Path) -> Result<Vec<u8>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => encode_image_wic_jpeg(img),
        "webp" => encode_image_wic_webp(img).or_else(|_| encode_image_vp8l_fallback(img)),
        _ => CollageLayoutEngine::encode_png(img),
    }
}

struct ExportComGuard {
    should_uninit: bool,
}

impl ExportComGuard {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let should_uninit = hr.is_ok() && hr != windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        Self { should_uninit }
    }
}

impl Drop for ExportComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn read_all_from_istream(stream: &IStream) -> Result<Vec<u8>, String> {
    unsafe {
        let mut stat = STATSTG::default();
        stream
            .Stat(&mut stat, STATFLAG_NONAME)
            .map_err(|e| format!("IStream::Stat failed: {e}"))?;
        let total = stat.cbSize as usize;
        if total == 0 {
            return Err("encoded stream is empty".to_string());
        }
        let mut new_pos = 0u64;
        stream
            .Seek(0, STREAM_SEEK_SET, Some(&mut new_pos))
            .map_err(|e| format!("IStream::Seek failed: {e}"))?;
        let mut out = vec![0u8; total];
        let mut read_so_far = 0usize;
        while read_so_far < total {
            let mut got = 0u32;
            let remain = (total - read_so_far).min(u32::MAX as usize) as u32;
            let hr = stream.Read(
                out[read_so_far..].as_mut_ptr().cast(),
                remain,
                Some(&mut got),
            );
            if hr.is_err() || got == 0 {
                break;
            }
            read_so_far += got as usize;
        }
        out.truncate(read_so_far);
        Ok(out)
    }
}

fn encode_image_wic_with_container(
    img: &ImageBuf,
    container_guid: &GUID,
    flatten_white_bgr24: bool,
) -> Result<Vec<u8>, String> {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight).to_tight();
    let w = bgra.width();
    let h = bgra.height();
    if w == 0 || h == 0 {
        return Err("empty image".to_string());
    }

    let _com = ExportComGuard::enter();
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC factory failed: {e}"))?;
        let mem_stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)
            .map_err(|e| format!("CreateStreamOnHGlobal failed: {e}"))?;
        let wic_stream = factory
            .CreateStream()
            .map_err(|e| format!("WIC CreateStream failed: {e}"))?;
        wic_stream
            .InitializeFromIStream(&mem_stream)
            .map_err(|e| format!("WIC InitializeFromIStream failed: {e}"))?;

        let encoder = factory
            .CreateEncoder(container_guid, null())
            .map_err(|e| format!("WIC CreateEncoder failed: {e}"))?;
        encoder
            .Initialize(&wic_stream, WICBitmapEncoderNoCache)
            .map_err(|e| format!("WIC encoder Initialize failed: {e}"))?;

        let mut frame = None;
        let mut prop_bag = None;
        encoder
            .CreateNewFrame(&mut frame, &mut prop_bag)
            .map_err(|e| format!("WIC CreateNewFrame failed: {e}"))?;
        let frame = frame.ok_or_else(|| "WIC CreateNewFrame returned null".to_string())?;
        frame
            .Initialize(prop_bag.as_ref())
            .map_err(|e| format!("WIC frame Initialize failed: {e}"))?;
        frame
            .SetSize(w, h)
            .map_err(|e| format!("WIC frame SetSize failed: {e}"))?;

        if flatten_white_bgr24 {
            let mut fmt = GUID_WICPixelFormat24bppBGR;
            frame
                .SetPixelFormat(&mut fmt)
                .map_err(|e| format!("WIC SetPixelFormat(24bppBGR) failed: {e}"))?;
            let stride = (w as usize) * 3;
            let mut bgr = vec![0u8; stride * (h as usize)];
            for y in 0..h {
                let srow = bgra.row(y);
                let drow = &mut bgr[(y as usize) * stride..(y as usize + 1) * stride];
                for x in 0..w as usize {
                    let b = u16::from(srow[x * 4]);
                    let g = u16::from(srow[x * 4 + 1]);
                    let r = u16::from(srow[x * 4 + 2]);
                    let a = u16::from(srow[x * 4 + 3]);
                    let inv = 255 - a;
                    drow[x * 3] = ((b * a + 255 * inv + 127) / 255) as u8;
                    drow[x * 3 + 1] = ((g * a + 255 * inv + 127) / 255) as u8;
                    drow[x * 3 + 2] = ((r * a + 255 * inv + 127) / 255) as u8;
                }
            }
            frame
                .WritePixels(h, stride as u32, &bgr)
                .map_err(|e| format!("WIC WritePixels(BGR) failed: {e}"))?;
        } else {
            let mut fmt = GUID_WICPixelFormat32bppBGRA;
            frame
                .SetPixelFormat(&mut fmt)
                .map_err(|e| format!("WIC SetPixelFormat(32bppBGRA) failed: {e}"))?;
            let stride = (w as usize) * 4;
            frame
                .WritePixels(h, stride as u32, bgra.as_bytes())
                .map_err(|e| format!("WIC WritePixels(BGRA) failed: {e}"))?;
        }

        frame
            .Commit()
            .map_err(|e| format!("WIC frame Commit failed: {e}"))?;
        encoder
            .Commit()
            .map_err(|e| format!("WIC encoder Commit failed: {e}"))?;
        read_all_from_istream(&mem_stream)
    }
}

pub fn encode_image_wic_jpeg(img: &ImageBuf) -> Result<Vec<u8>, String> {
    encode_image_wic_with_container(img, &GUID_ContainerFormatJpeg, true)
}

#[allow(dead_code)]
pub fn encode_image_wic_png(img: &ImageBuf) -> Result<Vec<u8>, String> {
    encode_image_wic_with_container(img, &GUID_ContainerFormatPng, false)
}

pub fn encode_image_wic_webp(img: &ImageBuf) -> Result<Vec<u8>, String> {
    encode_image_wic_with_container(img, &GUID_CONTAINER_FORMAT_WEBP, false)
}

/// 纯 Rust 无损 WebP (`RIFF` / `WEBP` / `VP8L`) 兜底编码器（当系统未安装 WIC WebP 编码器时自动启用）。
///
/// 采用标准 8-bit 满谱等长前缀码（每通道 256 个符号均为 8 bit 规范码长，无额外依赖、符合 RFC 9649）。
pub fn encode_image_vp8l_fallback(img: &ImageBuf) -> Result<Vec<u8>, String> {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight).to_tight();
    let w = bgra.width();
    let h = bgra.height();
    if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
        return Err("image dimensions out of VP8L bounds (1..=16384)".to_string());
    }

    struct BitWriter {
        buf: Vec<u8>,
        acc: u64,
        bits: u32,
    }
    impl BitWriter {
        fn new(cap: usize) -> Self {
            Self {
                buf: Vec::with_capacity(cap),
                acc: 0,
                bits: 0,
            }
        }
        #[inline]
        fn put(&mut self, val: u64, count: u32) {
            self.acc |= (val & ((1u64 << count) - 1)) << self.bits;
            self.bits += count;
            while self.bits >= 8 {
                self.buf.push((self.acc & 0xFF) as u8);
                self.acc >>= 8;
                self.bits -= 8;
            }
        }
        fn finish(mut self) -> Vec<u8> {
            if self.bits > 0 {
                self.buf.push((self.acc & 0xFF) as u8);
            }
            self.buf
        }
    }

    // 写一棵标准 256-symbol 全 8-bit 等长前缀树（符号 i -> 反转 8 bit 的 i），
    // 树头使用 code-length-code=8 (symbol 8 -> 1 bit '0') 配合符号 16 (repeat prev 3..6) 或逐项写入。
    fn write_flat_8bit_tree(bw: &mut BitWriter, alphabet_size: usize) {
        // normal code (is_simple = 0)
        bw.put(0, 1);
        // kCodeLengthCodeOrder = [17,18,0,1,2,3,4,5,16,6,7,8,9,10,11,12,13,14,15]
        // 我们需要的 code-length symbols:
        //   symbol 8 (idx 11) -> length 1 (code 0)
        //   symbol 16 (idx 8, repeat prev 3..6) -> length 1 (code 1)
        // 如果 alphabet_size > 256（如 Green=280），则尾部 24 个零长度还需要 symbol 18 (idx 1)！
        if alphabet_size == 256 {
            // num_code_lengths = 12 (idx 0..11 => count - 4 = 8)
            bw.put(8, 4);
            // idx 0..7 = 0; idx 8 (sym 16) = 1; idx 9..10 = 0; idx 11 (sym 8) = 1
            for i in 0..12 {
                let cl = if i == 8 || i == 11 { 1 } else { 0 };
                bw.put(cl, 3);
            }
            // use_max_symbol = 0
            bw.put(0, 1);
            // 符号 8 的规范码 = 0 (1 bit), 符号 16 的规范码 = 1 (1 bit)
            // 先写 1 个 sym 8 (1 次)，剩余 255 次用 sym 16 (每次最多重复 6 次: 255 = 42*6 + 3)
            bw.put(0, 1); // sym 8 -> len[0] = 8
            for _ in 0..42 {
                bw.put(1, 1); // sym 16
                bw.put(3, 2); // 3 + 3 = 6 repeats
            }
            bw.put(1, 1); // sym 16
            bw.put(0, 2); // 3 + 0 = 3 repeats => total 1 + 252 + 3 = 256
        } else {
            // alphabet_size == 280 (256 个 8 + 24 个 0)
            // 使用 use_max_symbol = 0 + symbol 18 (重复零 11..138 次) 显式闭合全部 280 个符号：
            //   symbol 8  (idx 11) -> code_len=1, canonical=0    (LSB 1 bit: 0)
            //   symbol 16 (idx 8)  -> code_len=2, canonical=0b10 (LSB 2 bits: 0b01)
            //   symbol 18 (idx 1)  -> code_len=2, canonical=0b11 (LSB 2 bits: 0b11)
            // Kraft 和 = 1/2 + 1/4 + 1/4 = 1（满树），完全遵循 RFC 9649 Section 4.2.2。
            bw.put(8, 4); // num_code_lengths = 12 (idx 0..11)
            for i in 0..12 {
                let cl = match i {
                    11 => 1,
                    1 | 8 => 2,
                    _ => 0,
                };
                bw.put(cl, 3);
            }
            bw.put(0, 1); // use_max_symbol = 0
            bw.put(0, 1); // sym 8 -> len[0] = 8
            for _ in 0..42 {
                bw.put(0b01, 2); // sym 16
                bw.put(3, 2); // 3 + 3 = 6 repeats
            }
            bw.put(0b01, 2); // sym 16
            bw.put(0, 2); // 3 + 0 = 3 repeats => 256 个 8
            bw.put(0b11, 2); // sym 18 (重复 0: 11 + 7-bit extra)
            bw.put((alphabet_size - 256 - 11) as u64, 7); // 24 个 0 => 精确 280
        }
    }

    fn write_single_zero_tree(bw: &mut BitWriter) {
        // simple code: is_simple=1, num_symbols-1=0 (1 symbol), is_first_8bits=0 (1 bit), symbol=0
        bw.put(1, 1);
        bw.put(0, 1);
        bw.put(0, 1);
        bw.put(0, 1);
    }

    let mut rev8 = [0u8; 256];
    for (i, slot) in rev8.iter_mut().enumerate() {
        *slot = (i as u8).reverse_bits();
    }

    let px_count = (w as usize) * (h as usize);
    let mut bw = BitWriter::new(px_count * 4 + 128);
    // VP8L signature 0x2F
    bw.put(0x2F, 8);
    bw.put(u64::from(w - 1), 14);
    bw.put(u64::from(h - 1), 14);
    bw.put(1, 1); // alpha_is_used = 1
    bw.put(0, 3); // version = 0

    // no transforms
    bw.put(0, 1);
    // no color cache
    bw.put(0, 1);
    // no meta prefix codes (single prefix code group)
    bw.put(0, 1);

    // 5 prefix code trees: Green (280), Red (256), Blue (256), Alpha (256), Distance (40)
    write_flat_8bit_tree(&mut bw, 280);
    write_flat_8bit_tree(&mut bw, 256);
    write_flat_8bit_tree(&mut bw, 256);
    write_flat_8bit_tree(&mut bw, 256);
    write_single_zero_tree(&mut bw);

    // Pixel stream: order is G, R, B, A (each encoded via 8-bit reversed canonical code)
    let bytes = bgra.as_bytes();
    for px in bytes.as_chunks::<4>().0 {
        let b = rev8[px[0] as usize];
        let g = rev8[px[1] as usize];
        let r = rev8[px[2] as usize];
        let a = rev8[px[3] as usize];
        bw.put(u64::from(g), 8);
        bw.put(u64::from(r), 8);
        bw.put(u64::from(b), 8);
        bw.put(u64::from(a), 8);
    }

    let vp8l = bw.finish();
    let vp8l_len = vp8l.len() as u32;
    let pad = (vp8l.len() & 1) as u32;
    let riff_size = 4 + 8 + vp8l_len + pad;

    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(b"VP8L");
    out.extend_from_slice(&vp8l_len.to_le_bytes());
    out.extend_from_slice(&vp8l);
    if pad == 1 {
        out.push(0);
    }
    Ok(out)
}

/// 按需动态加载 `comdlg32.dll` 调用 `GetSaveFileNameW`（PNG / JPG / WebP 过滤器 + 自动补全扩展名）。
pub fn pick_save_file_native_comdlg(
    owner_hwnd: usize,
    initial_dir: &Path,
    default_name: &str,
    title: &str,
) -> Option<(PathBuf, u32)> {
    if cfg!(test) {
        return None;
    }

    #[repr(C)]
    struct OpenFileNameWAbi {
        l_struct_size: u32,
        hwnd_owner: *mut c_void,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: *const c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }
    type GetSaveFileNameWFn = unsafe extern "system" fn(*mut OpenFileNameWAbi) -> i32;

    const OFN_OVERWRITEPROMPT_FLAG: u32 = 0x0000_0002;
    const OFN_NOCHANGEDIR_FLAG: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST_FLAG: u32 = 0x0000_0800;

    let hmod = unsafe { LoadLibraryW(w!("comdlg32.dll")) }.ok()?;
    let proc = unsafe { GetProcAddress(hmod, s!("GetSaveFileNameW")) }?;
    let get_save_file_name_w: GetSaveFileNameWFn = unsafe { std::mem::transmute(proc) };

    let _ = std::fs::create_dir_all(initial_dir);
    let mut file_buf = vec![0u16; 1024];
    for (i, u) in default_name.encode_utf16().enumerate().take(file_buf.len() - 1) {
        file_buf[i] = u;
    }
    let init_dir_w: Vec<u16> = initial_dir
        .display()
        .to_string()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let filter_w: Vec<u16> =
        "PNG (*.png)\0*.png\0JPEG (*.jpg;*.jpeg)\0*.jpg;*.jpeg\0WebP (*.webp)\0*.webp\0\0"
            .encode_utf16()
            .collect();
    let def_ext_w: Vec<u16> = "png\0".encode_utf16().collect();

    let mut ofn = OpenFileNameWAbi {
        l_struct_size: size_of::<OpenFileNameWAbi>() as u32,
        hwnd_owner: owner_hwnd as *mut c_void,
        h_instance: null_mut(),
        lpstr_filter: filter_w.as_ptr(),
        lpstr_custom_filter: null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: init_dir_w.as_ptr(),
        lpstr_title: title_w.as_ptr(),
        flags: OFN_OVERWRITEPROMPT_FLAG | OFN_NOCHANGEDIR_FLAG | OFN_PATHMUSTEXIST_FLAG,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: def_ext_w.as_ptr(),
        l_cust_data: 0,
        lpfn_hook: null(),
        lp_template_name: null(),
        pv_reserved: null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };

    let _modal_guard = crate::capture::live_window::live_preview::ModalSystemDialogGuard::enter();
    let ok = unsafe { get_save_file_name_w(&mut ofn) };
    if ok == 0 {
        return None;
    }
    let nul_pos = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let chosen = String::from_utf16_lossy(&file_buf[..nul_pos]);
    if chosen.trim().is_empty() {
        return None;
    }
    let filter_idx = ofn.n_filter_index.clamp(1, 3);
    Some((resolve_save_path_with_extension(&chosen, filter_idx), filter_idx))
}
