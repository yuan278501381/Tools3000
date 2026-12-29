//! `collage_editor/export` — 拼图颜色/合成 SSOT 转发、统一导出配置、命名模板、
//! 多格式编码 (`PNG/JPG/WebP/BMP` + 质量参数)、完成 Toast 与 `CF_HDROP` 多图剪贴板导入。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use t3k_capture_grab::{
    CaptureFilenameTemplate, DEFAULT_CAPTURE_FILENAME_TEMPLATE, FilenameLocalTime,
    FilenameTemplateContext,
};
pub use t3k_capture_scroll::{
    CollageLayoutEngine, CollageStyleOptions, CollageTileItem, collage_dark_bg_rgb,
    collage_gradient_stops_rgb,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use windows::Win32::Foundation::{HGLOBAL, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PROPBAG2};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use windows::core::{GUID, PWSTR};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    load_sandbox_config, query_primary_work_area, resolve_capture_save_dir, to_wide_null,
};

use super::decode_image_file_wic;

const CF_HDROP_FMT: u32 = 15;

/// Windows WIC WebP 容器 GUID (`E094B0E2-67F2-45B3-B0EA-115337CA7CF3`)。
const GUID_CONTAINER_FORMAT_WEBP: GUID = GUID::from_u128(0xe094_b0e2_67f2_45b3_b0ea_1153_37ca_7cf3);

/// 长截图 / 拼图工作台 / 多区拼图捕获统一导出配置（1:1 对齐 `main:ScreenCapture.cpp:96-112`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureExportConfig {
    /// 真实配置键 `/capture/format`（回退 `imageFormat`/`defaultFormat`），规范为 `png`/`jpg`/`webp`/`bmp`。
    pub format: String,
    /// 真实配置键 `/capture/quality`（1..=100，默认 90）。
    pub quality: u8,
    /// 真实配置键 `/capture/filenameTemplate`（默认 `Tools3000_{datetime}`）。
    pub filename_template: String,
    /// 另存为模板 `/capture/saveAsFilenameTemplate`（空时回退 `filename_template`）。
    pub save_as_filename_template: String,
    /// 保存目录 `/capture/saveDirectory`（回退 `/capture/savePath` -> 系统截图目录）。
    pub save_dir: PathBuf,
    /// 自动落盘开关 `/capture/saveToFile`（默认 `true`）。
    pub save_to_file: bool,
    /// 自动复制剪贴板开关 `/capture/copyToClipboard`（默认 `true`）。
    pub copy_to_clipboard: bool,
    /// 无损矢量 Sidecar 开关 `/capture/keepEditableLayers`（默认 `true`）。
    pub keep_editable_layers: bool,
    /// 贴图自适应屏幕缩放 `/capture/pinAutoFit`（默认 `true`）。
    pub pin_auto_fit: bool,
    /// 长截图是否进入自动滚动 `/capture/scrollAutoStart`（默认 `false`）。
    pub scroll_auto_start: bool,
    /// 长截图确认后是否进精修窗 `/capture/scrollShowEditorOnFinish`（默认 `false`）。
    pub scroll_show_editor_on_finish: bool,
}

impl Default for CaptureExportConfig {
    fn default() -> Self {
        Self {
            format: "png".to_string(),
            quality: 90,
            filename_template: DEFAULT_CAPTURE_FILENAME_TEMPLATE.to_string(),
            save_as_filename_template: DEFAULT_CAPTURE_FILENAME_TEMPLATE.to_string(),
            save_dir: resolve_capture_save_dir(),
            save_to_file: true,
            copy_to_clipboard: true,
            keep_editable_layers: true,
            pin_auto_fit: true,
            scroll_auto_start: false,
            scroll_show_editor_on_finish: false,
        }
    }
}

/// 规范化配置图像格式字符串（支持 `png`/`jpg`/`jpeg`/`webp`/`bmp`，未知值安全回退 `png`）。
pub fn normalize_capture_format(raw: &str) -> String {
    match raw.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "jpg".to_string(),
        "webp" => "webp".to_string(),
        "bmp" => "bmp".to_string(),
        _ => "png".to_string(),
    }
}

impl CaptureExportConfig {
    /// 从沙箱配置 JSON 根节点解析 `/capture/*` 全部导出参数（纯函数，支持离线单测）。
    pub fn from_json(root: &Value) -> Self {
        let cap = root.get("capture");
        let raw_fmt = cap
            .and_then(|c| {
                c.get("format")
                    .or_else(|| c.get("imageFormat"))
                    .or_else(|| c.get("defaultFormat"))
            })
            .and_then(Value::as_str)
            .unwrap_or("png");
        let format = normalize_capture_format(raw_fmt);

        let quality = cap
            .and_then(|c| c.get("quality"))
            .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
            .map(|q| q.clamp(1, 100) as u8)
            .unwrap_or(90);

        let filename_template = cap
            .and_then(|c| c.get("filenameTemplate"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_CAPTURE_FILENAME_TEMPLATE)
            .to_string();

        let save_as_filename_template = cap
            .and_then(|c| c.get("saveAsFilenameTemplate"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&filename_template)
            .to_string();

        let save_dir = cap
            .and_then(|c| c.get("saveDirectory").or_else(|| c.get("savePath")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(resolve_capture_save_dir);

        let save_to_file = cap
            .and_then(|c| c.get("saveToFile"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let copy_to_clipboard = cap
            .and_then(|c| c.get("copyToClipboard"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let keep_editable_layers = cap
            .and_then(|c| c.get("keepEditableLayers"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let pin_auto_fit = cap
            .and_then(|c| c.get("pinAutoFit"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let scroll_auto_start = cap
            .and_then(|c| c.get("scrollAutoStart"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let scroll_show_editor_on_finish = cap
            .and_then(|c| c.get("scrollShowEditorOnFinish"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        Self {
            format,
            quality,
            filename_template,
            save_as_filename_template,
            save_dir,
            save_to_file,
            copy_to_clipboard,
            keep_editable_layers,
            pin_auto_fit,
            scroll_auto_start,
            scroll_show_editor_on_finish,
        }
    }

    /// 加载当前运行期沙箱配置。
    pub fn load_current() -> Self {
        let cfg = load_sandbox_config();
        Self::from_json(&cfg)
    }
}

/// 读取当前 Windows 本地时间供 `CaptureFilenameTemplate` 使用。
pub fn current_filename_local_time() -> FilenameLocalTime {
    let st = unsafe { GetLocalTime() };
    FilenameLocalTime {
        year: i32::from(st.wYear),
        month: u32::from(st.wMonth),
        day: u32::from(st.wDay),
        hour: u32::from(st.wHour),
        minute: u32::from(st.wMinute),
        second: u32::from(st.wSecond),
    }
}

/// 按 `/capture/filenameTemplate` 与来源前缀格式化导出文件名（1:1 复刻 `CaptureFilenameTemplate` 语义）。
pub fn format_capture_export_filename(
    template: &str,
    default_prefix: &str,
    extension: &str,
    width: u32,
    height: u32,
    local_time: Option<FilenameLocalTime>,
) -> String {
    let lt = local_time.unwrap_or_else(current_filename_local_time);
    let ymd = (lt.year.max(0) as u32) * 10_000 + lt.month * 100 + lt.day;
    let seq = CaptureFilenameTemplate::next_daily_sequence_number(ymd);
    let eff_tmpl = if template.trim().is_empty() {
        DEFAULT_CAPTURE_FILENAME_TEMPLATE
    } else {
        template.trim()
    };
    // 若用户保持默认模板 `Tools3000_{datetime}` 且来源有专属前缀（如 `Tools3000_Scroll` / `Tools3000_Collage`），
    // 自动替换前缀部分以保留清晰来源辨识度；若用户自定义了模板则 100% 尊重用户模板。
    let resolved_tmpl = if eff_tmpl == DEFAULT_CAPTURE_FILENAME_TEMPLATE
        && !default_prefix.trim().is_empty()
        && default_prefix != "Tools3000"
    {
        format!("{default_prefix}_{{datetime}}")
    } else {
        eff_tmpl.to_string()
    };
    let ctx = FilenameTemplateContext {
        local_time: lt,
        app_name: "Tools3000".to_string(),
        window_title: String::new(),
        sequence_number: seq,
        default_prefix: default_prefix.to_string(),
        width,
        height,
    };
    CaptureFilenameTemplate::format_filename(&resolved_tmpl, &ctx, extension)
}

/// 在目标目录下防覆写顺延路径（同名存在时自动加 `_1` / `_2` ...）。
pub fn resolve_non_colliding_path(dir: &Path, filename: &str) -> PathBuf {
    let base = dir.join(filename);
    if !base.exists() {
        return base;
    }
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Tools3000");
    let ext = base
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("png");
    for idx in 1..=999u32 {
        let cand = dir.join(format!("{stem}_{idx}.{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    base
}

/// 按统一配置（格式/质量/命名模板/保存目录）编码并原子写入磁盘。
pub fn save_image_with_export_config(
    img: &ImageBuf,
    cfg: &CaptureExportConfig,
    default_prefix: &str,
) -> Result<PathBuf, String> {
    let _ = std::fs::create_dir_all(&cfg.save_dir);
    let ext = normalize_capture_format(&cfg.format);
    let file_name = format_capture_export_filename(
        &cfg.filename_template,
        default_prefix,
        &ext,
        img.width(),
        img.height(),
        None,
    );
    let target = resolve_non_colliding_path(&cfg.save_dir, &file_name);
    let bytes = encode_image_for_path_with_quality(img, &target, cfg.quality)?;
    t3k_system::fs_atomic::atomic_write_bytes(&target, &bytes, false)
        .map_err(|e| format!("atomic_write_bytes failed: {e}"))?;
    Ok(target)
}

/// 4 档另存为对话框过滤器（严格对齐 P4 `shell-dialog` 协议，支持 PNG/JPEG/WebP/BMP）。
pub fn save_dialog_filters_json() -> Value {
    json!([
        { "label": "PNG (*.png)", "pattern": "*.png" },
        { "label": "JPEG (*.jpg)", "pattern": "*.jpg" },
        { "label": "WebP (*.webp)", "pattern": "*.webp" },
        { "label": "BMP (*.bmp)", "pattern": "*.bmp" }
    ])
}

/// 格式字符串映射到 1-based 过滤器序号 (`png=1, jpg=2, webp=3, bmp=4`)。
pub fn filter_index_for_format(fmt: &str) -> u32 {
    match normalize_capture_format(fmt).as_str() {
        "jpg" => 2,
        "webp" => 3,
        "bmp" => 4,
        _ => 1,
    }
}

/// 若路径缺少扩展名，按另存为过滤器序号自动补全 `.png` / `.jpg` / `.webp` / `.bmp`。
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
            4 => "bmp",
            _ => "png",
        };
        let appended = format!("{trimmed}.{ext}");
        path = PathBuf::from(appended);
    }
    path
}

fn last_test_toast_slot() -> &'static Mutex<Option<String>> {
    static SLOT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// 测试期取出最近一次全局完成 Toast 文案（便于断言覆盖）。
#[cfg(test)]
pub fn take_last_test_completion_toast() -> Option<String> {
    last_test_toast_slot().lock().ok().and_then(|mut g| g.take())
}

/// 弹出全局清透毛玻璃完成 Toast（目标显示器工作区锚定，测试期记录文案不建 Win32 窗）。
pub fn emit_overlay_completion_toast(msg: &str, anchor_rect: RectI) {
    if msg.trim().is_empty() {
        return;
    }
    if cfg!(test) {
        if let Ok(mut g) = last_test_toast_slot().lock() {
            *g = Some(msg.to_string());
        }
        return;
    }
    let work = query_work_area_for_hwnd_or_rect(0, anchor_rect);
    if let Ok(mut toast) = crate::overlays::toast_and_queue::global_toast_overlay().lock() {
        let _ = toast.show(msg, work);
    }
}

/// 构造并发送 P1 剪贴板历史旁路直通事件 `capture.clipboardImageCopied`。
///
/// 防吞图铁律（对齐 `t3k-app/src/runtime_inbound/mod.rs:891-935`）：
/// - 仅当 `copied == true` 且落盘文件为真实 `.png` 时发射带完整 `path`/`sourceApp`/`sequenceNumber` 的载荷；
/// - 纯复制（无落盘）或非 PNG 格式（JPG/WebP/BMP）不发射该事件，放行 `WM_CLIPBOARDUPDATE` 自然入库。
pub fn notify_clipboard_image_copied_if_png(
    saved_path: Option<&Path>,
    copied: bool,
    source_app: &str,
) -> bool {
    if !copied {
        return false;
    }
    let Some(path) = saved_path else {
        return false;
    };
    let is_png = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !is_png {
        return false;
    }
    let path_str = path.to_string_lossy();
    if path_str.trim().is_empty() {
        return false;
    }
    let client = OverlayIpcClient::global();
    if !client.has_pipe_session() {
        return false;
    }
    let clip_seq = unsafe { GetClipboardSequenceNumber() };
    let payload = json!({
        "path": path_str,
        "sourceApp": if source_app.trim().is_empty() { "Tools3000.exe" } else { source_app },
        "sequenceNumber": clip_seq,
    });
    client.notify_host("capture.clipboardImageCopied", payload)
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

/// 统一委托底层唯一事实源 `t3k_capture_scroll::CollageLayoutEngine::compose_collage`，
/// 彻底消除预览与导出之间的颜色/渐变/圆角双源分裂。
pub fn compose_collage_aligned(
    items: &[CollageTileItem],
    raw_opts: CollageStyleOptions,
) -> Option<ImageBuf> {
    CollageLayoutEngine::compose_collage(items, raw_opts)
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

/// 根据目标扩展名（`.png` / `.jpg` / `.jpeg` / `.webp` / `.bmp`）以默认质量 90 编码图像。
pub fn encode_image_for_path(img: &ImageBuf, path: &Path) -> Result<Vec<u8>, String> {
    encode_image_for_path_with_quality(img, path, 90)
}

/// 根据目标扩展名与质量参数 (`1..=100`) 编码图像（完整支持 PNG / JPEG / WebP / BMP）。
pub fn encode_image_for_path_with_quality(
    img: &ImageBuf,
    path: &Path,
    quality: u8,
) -> Result<Vec<u8>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let q = quality.clamp(1, 100);
    match ext.as_str() {
        "jpg" | "jpeg" => encode_image_wic_jpeg_with_quality(img, q),
        "webp" => encode_image_wic_webp_with_quality(img, q)
            .or_else(|_| encode_image_vp8l_fallback(img)),
        "bmp" => encode_image_bmp_24(img),
        _ => CollageLayoutEngine::encode_png(img),
    }
}

/// 纯 Rust 零依赖 24-bit BGR BMP 编码器（透明像素白底预乘，每行 4 字节对齐，支持任意架构）。
pub fn encode_image_bmp_24(img: &ImageBuf) -> Result<Vec<u8>, String> {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight).to_tight();
    let w = bgra.width();
    let h = bgra.height();
    if w == 0 || h == 0 {
        return Err("empty image".to_string());
    }
    let row_bytes = (w as usize) * 3;
    let padded_stride = (row_bytes + 3) & !3;
    let pixel_bytes = padded_stride
        .checked_mul(h as usize)
        .ok_or_else(|| "bmp size overflow".to_string())?;
    let file_size = 54usize
        .checked_add(pixel_bytes)
        .ok_or_else(|| "bmp file size overflow".to_string())?;
    if file_size > u32::MAX as usize {
        return Err("bmp exceeds 4GiB limit".to_string());
    }

    let mut out = vec![0u8; file_size];
    // BITMAPFILEHEADER (14 bytes)
    out[0..2].copy_from_slice(b"BM");
    out[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes)
    out[14..18].copy_from_slice(&40u32.to_le_bytes());
    out[18..22].copy_from_slice(&(w as i32).to_le_bytes());
    out[22..26].copy_from_slice(&(h as i32).to_le_bytes());
    out[26..28].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    out[28..30].copy_from_slice(&24u16.to_le_bytes()); // biBitCount
    out[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());

    // 标准自底向上行序，带白底透明混合
    for y in 0..h {
        let src_y = h - 1 - y;
        let srow = bgra.row(src_y);
        let dst_off = 54 + (y as usize) * padded_stride;
        let drow = &mut out[dst_off..dst_off + row_bytes];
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
    Ok(out)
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
    image_quality: Option<u8>,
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

        if let (Some(q), Some(bag)) = (image_quality, prop_bag.as_ref()) {
            let mut prop_name = to_wide_null("ImageQuality");
            let prop = PROPBAG2 {
                pstrName: PWSTR(prop_name.as_mut_ptr()),
                ..Default::default()
            };
            let q_f32 = (f32::from(q.clamp(1, 100)) / 100.0).clamp(0.01, 1.0);
            let var = VARIANT::from(q_f32);
            let _ = bag.Write(1, &prop, &var);
        }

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

#[allow(dead_code)]
pub fn encode_image_wic_jpeg(img: &ImageBuf) -> Result<Vec<u8>, String> {
    encode_image_wic_jpeg_with_quality(img, 90)
}

pub fn encode_image_wic_jpeg_with_quality(img: &ImageBuf, quality: u8) -> Result<Vec<u8>, String> {
    encode_image_wic_with_container(img, &GUID_ContainerFormatJpeg, true, Some(quality))
}

#[allow(dead_code)]
pub fn encode_image_wic_png(img: &ImageBuf) -> Result<Vec<u8>, String> {
    encode_image_wic_with_container(img, &GUID_ContainerFormatPng, false, None)
}

pub fn encode_image_wic_webp_with_quality(img: &ImageBuf, quality: u8) -> Result<Vec<u8>, String> {
    encode_image_wic_with_container(img, &GUID_CONTAINER_FORMAT_WEBP, false, Some(quality))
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

    fn write_flat_8bit_tree(bw: &mut BitWriter, alphabet_size: usize) {
        bw.put(0, 1);
        if alphabet_size == 256 {
            bw.put(8, 4);
            for i in 0..12 {
                let cl = if i == 8 || i == 11 { 1 } else { 0 };
                bw.put(cl, 3);
            }
            bw.put(0, 1);
            bw.put(0, 1);
            for _ in 0..42 {
                bw.put(1, 1);
                bw.put(3, 2);
            }
            bw.put(1, 1);
            bw.put(0, 2);
        } else {
            bw.put(8, 4);
            for i in 0..12 {
                let cl = match i {
                    11 => 1,
                    1 | 8 => 2,
                    _ => 0,
                };
                bw.put(cl, 3);
            }
            bw.put(0, 1);
            bw.put(0, 1);
            for _ in 0..42 {
                bw.put(0b01, 2);
                bw.put(3, 2);
            }
            bw.put(0b01, 2);
            bw.put(0, 2);
            bw.put(0b11, 2);
            bw.put((alphabet_size - 256 - 11) as u64, 7);
        }
    }

    fn write_single_zero_tree(bw: &mut BitWriter) {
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
    bw.put(0x2F, 8);
    bw.put(u64::from(w - 1), 14);
    bw.put(u64::from(h - 1), 14);
    bw.put(1, 1);
    bw.put(0, 3);
    bw.put(0, 1);
    bw.put(0, 1);
    bw.put(0, 1);
    bw.put(0, 1);

    write_flat_8bit_tree(&mut bw, 280);
    write_flat_8bit_tree(&mut bw, 256);
    write_flat_8bit_tree(&mut bw, 256);
    write_flat_8bit_tree(&mut bw, 256);
    write_single_zero_tree(&mut bw);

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
