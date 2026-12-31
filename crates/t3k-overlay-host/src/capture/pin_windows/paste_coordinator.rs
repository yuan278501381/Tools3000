//! F3 剪贴板/历史贴图协调中枢与高清微晶字签/色卡签 D2D 渲染引擎 (`paste_coordinator.rs`)。
//!
//! 1:1 对标并增强 `v1.7.25:PinPasteCoordinator + ClipboardUtils` 领域架构：
//! 1. **锁内零解码多格式剪贴板探针**：40 次短重试打开系统剪贴板，按 `EnumClipboardFormats`
//!    原始格式顺序裁决文本/预览图优先级（精准解决 Word/WPS/Excel/浏览器复制文字附带预览位图误判），
//!    完整覆盖 `"PNG"` / `"image/png"` / `CF_DIBV5` / `CF_DIB` / `CF_HDROP`（含多图与动图 GIF）/
//!    `CF_UNICODETEXT` / `CF_TEXT`，所有解码均置于 `CloseClipboard()` 锁外执行；
//! 2. **高清微晶字签 & 专业色卡签 (D2D + DirectWrite)**：支持 `#RGB/#RRGGBB/#RRGGBBAA/rgb/rgba/hsl/hsla`
//!    透明棋盘格色卡，自适应紧凑字签（2×3 浅灰微晶六点抓手 + 8px 同心抗融边细轮廓 + 多脚本字体 +
//!    高混淆短码/密码斜杠零等宽 + `HitTestTextRange` 零 OCR 误差逐行逐字符 `OcrLineBox`）；
//! 3. **连续 F3 历史回溯与桌面防重复套娃**：3000ms 会话窗口融合剪贴板与 `CaptureHistory::global()`
//!    零解码元数据槽位，新鲜复制最高优先、活跃桌面 64-bit 指纹 O(1) 防重聚焦与 `Shift` 强制副本。

use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use t3k_capture_grab::history::CaptureHistory;
use t3k_capture_grab::history_codec::{
    decode_image_file_to_image_buf, decode_png_bytes_to_image_buf,
};
use t3k_capture_markup::PointI;
use t3k_capture_pin::{
    DecodedGifAnimation, ParsedPinColor, PinGifDecoder, PinPasteSessionState, PinPasteSlotMeta,
    PinSpawnCalculator, PinSpawnInput, PinSpawnOrigin, PinTextPrimaryScript,
    compute_pin_content_fingerprint, compute_pin_image_fingerprint, detect_pin_text_primary_script,
    is_arabic_char, is_hangul_char, is_high_legibility_mono_token, is_japanese_kana_char,
    is_supported_pin_drop_image_extension, is_thai_char, normalize_pin_card_display_text,
    parse_pin_color_string, should_use_monospace_for_pin_note, trim_clipboard_source_text,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{HGLOBAL, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_SLASHED_ZERO, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteFontCollection, IDWriteTextLayout,
};
use windows::Win32::Graphics::Gdi::{
    BI_BITFIELDS, BI_RGB, BITMAPINFOHEADER, BITMAPV4HEADER, BITMAPV5HEADER,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetForegroundWindow, SetWindowPos,
};
use windows::core::{BOOL, PCWSTR};
use windows_numerics::Vector2;

use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::pin_window_native::{sync_pin_border_chrome, sync_pin_main_window};
use crate::native_win::{
    compute_effective_ui_scale_for_point, now_epoch_ms, query_primary_work_area, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::SharedGraphics;
use crate::visual_snapshot::render_d2d_offscreen_premul;

use super::actions::show_pin_toast;
use super::{create_pin_internal_with_origin, pin_registry, query_work_area_for_rect};

const CF_TEXT_FMT: u32 = 1;
const CF_BITMAP_FMT: u32 = 2;
const CF_OEMTEXT_FMT: u32 = 7;
const CF_DIB_FMT: u32 = 8;
const CF_UNICODETEXT_FMT: u32 = 13;
const CF_HDROP_FMT: u32 = 15;
const CF_DIBV5_FMT: u32 = 17;

/// 单次剪贴板读取重试次数（40 * 5ms = 200ms 上限，兼顾外部应用释放剪贴板锁的瞬间竞争）。
const CLIPBOARD_OPEN_MAX_RETRIES: u32 = 40;
const CLIPBOARD_OPEN_RETRY_MS: u64 = 5;
/// 剪贴板 PNG / 拖放图片最大安全读取体积（64 MiB）。
const MAX_CLIPBOARD_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// 剪贴板多图 `CF_HDROP` 单次最多载入张数。
const MAX_CLIPBOARD_DROP_IMAGES: usize = 12;

/// 渲染后的微晶字签 / 色卡签完整结果（含零 OCR 误差逐行逐字符盒）。
#[derive(Debug, Clone)]
pub(crate) struct RenderedPinCard {
    pub image: ImageBuf,
    pub source_text: String,
    pub corner_radius_px: f32,
    pub precomputed_ocr_lines: Vec<OcrLineBox>,
}

/// 进程级连续 F3 贴图会话单源状态机。
fn paste_session_state() -> &'static Mutex<PinPasteSessionState> {
    static INST: OnceLock<Mutex<PinPasteSessionState>> = OnceLock::new();
    INST.get_or_init(|| Mutex::new(PinPasteSessionState::default()))
}

// ── 1. 锁内零解码多格式系统剪贴板探针与读取器 ────────────────────────────────

struct RawClipboardSnapshot {
    sequence_number: u32,
    prefer_text_over_image: bool,
    has_pin_meta: bool,
    text: Option<String>,
    raw_png_bytes: Option<Vec<u8>>,
    dib_image: Option<ImageBuf>,
    drop_paths: Vec<String>,
}

fn register_clip_format_w(name: &str) -> u32 {
    let wide = to_wide_null(name);
    unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
}

struct ScopedClipboardLock;
impl Drop for ScopedClipboardLock {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn open_clipboard_with_retry() -> Option<ScopedClipboardLock> {
    for attempt in 0..CLIPBOARD_OPEN_MAX_RETRIES {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Some(ScopedClipboardLock);
        }
        if attempt + 1 < CLIPBOARD_OPEN_MAX_RETRIES {
            std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_OPEN_RETRY_MS));
        }
    }
    None
}

unsafe fn copy_clipboard_raw_bytes_locked(fmt: u32, max_bytes: usize) -> Option<Vec<u8>> {
    if fmt == 0 || unsafe { IsClipboardFormatAvailable(fmt) }.is_err() {
        return None;
    }
    let handle = unsafe { GetClipboardData(fmt) }.ok()?;
    let hmem = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hmem) };
    if size == 0 || size > max_bytes {
        return None;
    }
    let ptr = unsafe { GlobalLock(hmem) } as *const u8;
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
    let _ = unsafe { GlobalUnlock(hmem) };
    Some(bytes)
}

unsafe fn read_unicode_or_ansi_text_locked() -> Option<String> {
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT_FMT) }.is_ok()
        && let Ok(handle) = unsafe { GetClipboardData(CF_UNICODETEXT_FMT) }
    {
        let hmem = HGLOBAL(handle.0);
        let size_bytes = unsafe { GlobalSize(hmem) };
        if size_bytes >= 2 {
            let ptr = unsafe { GlobalLock(hmem) } as *const u16;
            if !ptr.is_null() {
                let max_u16 = size_bytes / 2;
                let slice = unsafe { std::slice::from_raw_parts(ptr, max_u16) };
                let end = slice.iter().position(|&c| c == 0).unwrap_or(max_u16);
                let txt = String::from_utf16_lossy(&slice[..end]);
                let _ = unsafe { GlobalUnlock(hmem) };
                return Some(txt);
            }
        }
    }
    if unsafe { IsClipboardFormatAvailable(CF_TEXT_FMT) }.is_ok()
        && let Some(raw) = unsafe { copy_clipboard_raw_bytes_locked(CF_TEXT_FMT, 4 * 1024 * 1024) }
    {
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let txt = String::from_utf8_lossy(&raw[..end]).into_owned();
        if !txt.is_empty() {
            return Some(txt);
        }
    }
    None
}

unsafe fn read_drop_paths_locked() -> Vec<String> {
    let mut paths = Vec::new();
    if unsafe { IsClipboardFormatAvailable(CF_HDROP_FMT) }.is_err() {
        return paths;
    }
    let Ok(handle) = (unsafe { GetClipboardData(CF_HDROP_FMT) }) else {
        return paths;
    };
    let hdrop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let limit = (count as usize).min(64);
    for i in 0..limit {
        let len = unsafe { DragQueryFileW(hdrop, i as u32, None) } as usize;
        if len == 0 || len > 32767 {
            continue;
        }
        let mut buf = vec![0u16; len + 1];
        let written = unsafe { DragQueryFileW(hdrop, i as u32, Some(&mut buf)) } as usize;
        if written > 0 {
            paths.push(String::from_utf16_lossy(&buf[..written]));
        }
    }
    paths
}

fn decode_dib_bytes_to_image_buf(raw: &[u8]) -> Option<ImageBuf> {
    if raw.len() < std::mem::size_of::<BITMAPINFOHEADER>() {
        return None;
    }
    let hdr = unsafe { &*(raw.as_ptr() as *const BITMAPINFOHEADER) };
    let w = hdr.biWidth.unsigned_abs();
    let h_raw = hdr.biHeight;
    let top_down = h_raw < 0;
    let h = h_raw.unsigned_abs();
    let bpp = hdr.biBitCount;
    if w == 0 || h == 0 || w > 16384 || h > 16384 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let comp = hdr.biCompression;
    if comp != BI_RGB.0 && comp != BI_BITFIELDS.0 {
        return None;
    }

    let mut header_offset = (hdr.biSize as usize).max(std::mem::size_of::<BITMAPINFOHEADER>());
    if header_offset > raw.len() {
        return None;
    }
    let src_stride = ((w as usize) * (bpp as usize)).div_ceil(32) * 4;
    let pixel_bytes = src_stride.checked_mul(h as usize)?;
    if comp == BI_BITFIELDS.0
        && hdr.biSize as usize == std::mem::size_of::<BITMAPINFOHEADER>()
        && header_offset + 12 + pixel_bytes <= raw.len()
    {
        header_offset += 12;
    }
    if hdr.biClrUsed > 0 && hdr.biClrUsed <= 256 {
        let clr_bytes = (hdr.biClrUsed as usize) * 4;
        if header_offset + clr_bytes + pixel_bytes <= raw.len() {
            header_offset += clr_bytes;
        }
    }
    if header_offset + pixel_bytes > raw.len() {
        return None;
    }

    // 检查 BITMAPV4/V5 是否显式声明了 AlphaMask == 0（32bpp XRGB，需补齐 Alpha=255）
    let alpha_mask_zero = if comp == BI_BITFIELDS.0
        && hdr.biSize as usize >= std::mem::size_of::<BITMAPV4HEADER>()
        && raw.len() >= std::mem::size_of::<BITMAPV4HEADER>()
    {
        let v4 = unsafe { &*(raw.as_ptr() as *const BITMAPV4HEADER) };
        v4.bV4AlphaMask == 0
    } else if comp == BI_BITFIELDS.0
        && hdr.biSize as usize >= std::mem::size_of::<BITMAPV5HEADER>()
        && raw.len() >= std::mem::size_of::<BITMAPV5HEADER>()
    {
        let v5 = unsafe { &*(raw.as_ptr() as *const BITMAPV5HEADER) };
        v5.bV5AlphaMask == 0
    } else {
        false
    };

    let px_base = &raw[header_offset..header_offset + pixel_bytes];
    let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    let dst_stride = out.stride();
    let dst_bytes = out.as_bytes_mut();
    let mut any_non_zero_alpha = false;

    for y in 0..(h as usize) {
        let src_y = if top_down { y } else { (h as usize) - 1 - y };
        let srow = &px_base[src_y * src_stride..src_y * src_stride + src_stride];
        let drow = &mut dst_bytes[y * dst_stride..y * dst_stride + (w as usize) * 4];
        if bpp == 32 {
            drow.copy_from_slice(&srow[..(w as usize) * 4]);
            if !alpha_mask_zero && !any_non_zero_alpha {
                any_non_zero_alpha = drow.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            }
        } else {
            for x in 0..(w as usize) {
                drow[x * 4] = srow[x * 3];
                drow[x * 4 + 1] = srow[x * 3 + 1];
                drow[x * 4 + 2] = srow[x * 3 + 2];
                drow[x * 4 + 3] = 255;
            }
            any_non_zero_alpha = true;
        }
    }

    if bpp == 32 && (alpha_mask_zero || !any_non_zero_alpha) {
        for y in 0..(h as usize) {
            let drow = &mut dst_bytes[y * dst_stride..y * dst_stride + (w as usize) * 4];
            for p in drow.as_chunks_mut::<4>().0 {
                p[3] = 255;
            }
        }
    }
    Some(out)
}

/// 锁内零解码抓拍系统剪贴板格式顺序、PNG/DIB 原始内存、文件路径与纯文本，解码全部延后至锁外。
fn snapshot_system_clipboard_for_pin() -> RawClipboardSnapshot {
    let seq = unsafe { GetClipboardSequenceNumber() };
    let fmt_pin_meta = register_clip_format_w("Tools3000_PinMetadata");
    let fmt_png = register_clip_format_w("PNG");
    let fmt_image_png = register_clip_format_w("image/png");

    let mut snap = RawClipboardSnapshot {
        sequence_number: seq,
        prefer_text_over_image: false,
        has_pin_meta: false,
        text: None,
        raw_png_bytes: None,
        dib_image: None,
        drop_paths: Vec::new(),
    };

    let Some(_guard) = open_clipboard_with_retry() else {
        t3k_warn!(
            "pin paste_coordinator: failed to open clipboard after {} retries",
            CLIPBOARD_OPEN_MAX_RETRIES
        );
        return snap;
    };

    let has_pin_meta =
        fmt_pin_meta != 0 && unsafe { IsClipboardFormatAvailable(fmt_pin_meta) }.is_ok();
    snap.has_pin_meta = has_pin_meta;

    // 严格按写入者声明的格式顺序判断文本 vs 预览图优先级（Word/WPS/Chrome/IDE 文本附带预览图时不误贴图）
    if !has_pin_meta {
        let mut fmt = unsafe { EnumClipboardFormats(0) };
        while fmt != 0 {
            if fmt == CF_UNICODETEXT_FMT || fmt == CF_TEXT_FMT || fmt == CF_OEMTEXT_FMT {
                snap.prefer_text_over_image = true;
                break;
            }
            if (fmt_png != 0 && fmt == fmt_png)
                || (fmt_image_png != 0 && fmt == fmt_image_png)
                || fmt == CF_DIBV5_FMT
                || fmt == CF_DIB_FMT
                || fmt == CF_BITMAP_FMT
            {
                snap.prefer_text_over_image = false;
                break;
            }
            fmt = unsafe { EnumClipboardFormats(fmt) };
        }
    }

    snap.text = unsafe { read_unicode_or_ansi_text_locked() };
    snap.drop_paths = unsafe { read_drop_paths_locked() };

    // 仅拷贝原始位图字节（PNG > CF_DIBV5 > CF_DIB）；PNG 解码留在锁外
    let png_bytes = unsafe { copy_clipboard_raw_bytes_locked(fmt_png, MAX_CLIPBOARD_IMAGE_BYTES) }
        .or_else(|| {
            unsafe { copy_clipboard_raw_bytes_locked(fmt_image_png, MAX_CLIPBOARD_IMAGE_BYTES) }
        });
    if png_bytes.is_some() {
        snap.raw_png_bytes = png_bytes;
    } else if let Some(dib5) =
        unsafe { copy_clipboard_raw_bytes_locked(CF_DIBV5_FMT, MAX_CLIPBOARD_IMAGE_BYTES) }
    {
        snap.dib_image = decode_dib_bytes_to_image_buf(&dib5);
    } else if let Some(dib) =
        unsafe { copy_clipboard_raw_bytes_locked(CF_DIB_FMT, MAX_CLIPBOARD_IMAGE_BYTES) }
    {
        snap.dib_image = decode_dib_bytes_to_image_buf(&dib);
    }

    // 释放系统剪贴板锁后再检查 CF_HDROP 文件系统元数据，避免 I/O 阻塞系统剪贴板
    drop(_guard);

    let has_valid_image_drop = snap.drop_paths.iter().any(|p| {
        if !is_supported_pin_drop_image_extension(p) {
            return false;
        }
        std::fs::metadata(p)
            .map(|m| m.is_file() && m.len() > 0 && m.len() <= MAX_CLIPBOARD_IMAGE_BYTES as u64)
            .unwrap_or(false)
    });
    if has_valid_image_drop {
        snap.prefer_text_over_image = false;
    }
    snap
}

/// 公共多格式系统剪贴板读图入口（PNG > CF_DIBV5 > CF_DIB），供 F3 与其他贴图路径复用。
#[allow(dead_code)]
pub(crate) fn read_best_clipboard_bitmap_for_pin() -> Option<ImageBuf> {
    let snap = snapshot_system_clipboard_for_pin();
    if let Some(ref png_bytes) = snap.raw_png_bytes
        && let Ok(img) = decode_png_bytes_to_image_buf(png_bytes)
    {
        return Some(img);
    }
    snap.dib_image
}

// ── 2. Direct2D + DirectWrite 世界级微晶字签 & 专业色卡签渲染引擎 ─────────────

fn query_active_pin_card_scale() -> f32 {
    if cfg!(test) {
        return 1.0;
    }
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        return compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 3.5);
    }
    1.0
}

fn find_first_installed_font<'a>(
    dw: &IDWriteFactory,
    candidates: &[&'a str],
    fallback: &'a str,
) -> &'a str {
    let mut collection: Option<IDWriteFontCollection> = None;
    if unsafe { dw.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return fallback;
    }
    let Some(col) = collection else {
        return fallback;
    };
    for &fam in candidates {
        let wide = to_wide_null(fam);
        let mut idx = 0u32;
        let mut exists = BOOL(0);
        if unsafe { col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists) }.is_ok()
            && exists.as_bool()
        {
            return fam;
        }
    }
    fallback
}

fn resolve_mono_font_family(dw: &IDWriteFactory) -> &'static str {
    const MONO: &[&str] = &[
        "JetBrains Mono",
        "Cascadia Mono",
        "Cascadia Code",
        "Consolas",
    ];
    find_first_installed_font(dw, MONO, "Consolas")
}

fn resolve_ui_font_for_script(
    dw: &IDWriteFactory,
    script: PinTextPrimaryScript,
) -> (&'static str, &'static str) {
    const ARABIC: &[&str] = &["Segoe UI", "Tahoma", "Segoe UI Variable Text", "Arial"];
    const THAI: &[&str] = &["Leelawadee UI", "Tahoma", "Segoe UI"];
    const KO: &[&str] = &["Malgun Gothic", "Segoe UI Variable Text", "Segoe UI"];
    const JA: &[&str] = &["Yu Gothic UI", "Meiryo UI", "Segoe UI"];
    const ZH_CN: &[&str] = &[
        "Microsoft YaHei UI",
        "Noto Sans SC",
        "Source Han Sans SC",
        "Segoe UI",
    ];
    const ZH_TW: &[&str] = &["Microsoft JhengHei UI", "Noto Sans TC", "Microsoft YaHei UI"];
    const LATIN: &[&str] = &["Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI"];

    match script {
        PinTextPrimaryScript::Arabic => (find_first_installed_font(dw, ARABIC, "Segoe UI"), "ar-SA"),
        PinTextPrimaryScript::Thai => (find_first_installed_font(dw, THAI, "Leelawadee UI"), "th-TH"),
        PinTextPrimaryScript::Korean => (find_first_installed_font(dw, KO, "Malgun Gothic"), "ko-KR"),
        PinTextPrimaryScript::Japanese => (find_first_installed_font(dw, JA, "Yu Gothic UI"), "ja-JP"),
        PinTextPrimaryScript::Cjk => {
            if OverlayI18n::global().dwrite_locale().eq_ignore_ascii_case("zh-TW") {
                (find_first_installed_font(dw, ZH_TW, "Microsoft JhengHei UI"), "zh-TW")
            } else {
                (find_first_installed_font(dw, ZH_CN, "Microsoft YaHei UI"), "zh-CN")
            }
        }
        PinTextPrimaryScript::Cyrillic => {
            (find_first_installed_font(dw, LATIN, "Segoe UI"), "ru-RU")
        }
        PinTextPrimaryScript::Latin => (find_first_installed_font(dw, LATIN, "Segoe UI"), "en-US"),
    }
}

#[inline]
fn rgba_f(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

/// 渲染专业色卡签（`204 × 146 DIP * scale`，半透自动叠透明棋盘格衬底 + 双环色珠 + HEX/RGB/HSL 三行等宽铭牌）。
pub(crate) fn render_pin_color_swatch_d2d(
    parsed: &ParsedPinColor,
    scale_override: Option<f32>,
) -> Option<RenderedPinCard> {
    let s = scale_override
        .filter(|v| *v > 0.05)
        .unwrap_or_else(query_active_pin_card_scale)
        .clamp(1.0, 3.5);
    let w = (204.0 * s).round().max(64.0) as u32;
    let h = (146.0 * s).round().max(64.0) as u32;
    let fw = w as f32;
    let fh = h as f32;
    let footer_top = (80.0 * s).round();

    let image = crate::native_win::with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, w, h, |rt| {
            draw_color_swatch_on_rt(gfx, rt, fw, fh, footer_top, s, parsed);
        })
        .ok()
    })
    .flatten()?;

    let line_x = (35.0 * s).round() as i32;
    let line_r = (fw - 8.0 * s).round().max((line_x + 20) as f32) as i32;
    let precomputed_ocr_lines = vec![
        OcrLineBox {
            rect: RectI::new(
                line_x,
                (footer_top + 5.0 * s).round() as i32,
                line_r,
                (footer_top + 24.0 * s).round() as i32,
            ),
            text: parsed.canonical_hex.clone(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            rect: RectI::new(
                line_x,
                (footer_top + 25.0 * s).round() as i32,
                line_r,
                (footer_top + 43.0 * s).round() as i32,
            ),
            text: parsed.rgb_label.clone(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
        OcrLineBox {
            rect: RectI::new(
                line_x,
                (footer_top + 43.0 * s).round() as i32,
                line_r,
                (footer_top + 61.0 * s).round() as i32,
            ),
            text: parsed.hsl_label.clone(),
            char_boxes: Vec::new(),
            detected_lang: "en".to_string(),
        },
    ];

    Some(RenderedPinCard {
        image,
        source_text: parsed.canonical_hex.clone(),
        corner_radius_px: 8.0 * s,
        precomputed_ocr_lines,
    })
}

fn draw_color_swatch_on_rt(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    fw: f32,
    fh: f32,
    footer_top: f32,
    s: f32,
    parsed: &ParsedPinColor,
) {
    let rf = parsed.r as f32 / 255.0;
    let gf = parsed.g as f32 / 255.0;
    let bf = parsed.b as f32 / 255.0;
    let af = if parsed.has_explicit_alpha {
        parsed.a as f32 / 255.0
    } else {
        1.0
    };

    unsafe {
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let full_rc = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: fw,
            bottom: fh,
        };
        if let Ok(base) = rt.CreateSolidColorBrush(&rgba_f(0.988, 0.992, 0.996, 1.0), None) {
            rt.FillRectangle(&full_rc, &base);
        }
        if parsed.has_explicit_alpha
            && parsed.a < 255
            && let (Ok(cl), Ok(cd)) = (
                rt.CreateSolidColorBrush(&rgba_f(0.95, 0.96, 0.98, 1.0), None),
                rt.CreateSolidColorBrush(&rgba_f(0.84, 0.87, 0.91, 1.0), None),
            )
        {
            let cell = (8.0 * s).round().max(4.0);
            let mut cy = 0.0f32;
            let mut iy = 0i32;
            while cy < footer_top {
                let mut cx = 0.0f32;
                let mut ix = 0i32;
                while cx < fw {
                    let dark = ((ix + iy) & 1) != 0;
                    let cell_rc = D2D_RECT_F {
                        left: cx,
                        top: cy,
                        right: (cx + cell).min(fw),
                        bottom: (cy + cell).min(footer_top),
                    };
                    rt.FillRectangle(&cell_rc, if dark { &cd } else { &cl });
                    cx += cell;
                    ix += 1;
                }
                cy += cell;
                iy += 1;
            }
        }
        if let Ok(swatch) = rt.CreateSolidColorBrush(&rgba_f(rf, gf, bf, af), None) {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: fw,
                    bottom: footer_top,
                },
                &swatch,
            );
        }
        if let Ok(div) = rt.CreateSolidColorBrush(&rgba_f(0.796, 0.835, 0.882, 0.85), None) {
            rt.DrawLine(
                Vector2 { x: 0.0, y: footer_top },
                Vector2 { x: fw, y: footer_top },
                &div,
                1.0 * s,
                None,
            );
        }

        let dot = D2D1_ELLIPSE {
            point: Vector2 {
                x: 20.0 * s,
                y: footer_top + 32.0 * s,
            },
            radiusX: 7.5 * s,
            radiusY: 7.5 * s,
        };
        if let Ok(opaque_dot) = rt.CreateSolidColorBrush(&rgba_f(rf, gf, bf, 1.0), None) {
            rt.FillEllipse(&dot, &opaque_dot);
        }
        if let Ok(dot_ring) = rt.CreateSolidColorBrush(&rgba_f(0.710, 0.761, 0.831, 0.90), None) {
            rt.DrawEllipse(&dot, &dot_ring, 1.4 * s, None);
        }

        let mono_font = resolve_mono_font_family(&gfx.dwrite_factory);
        let mono_w = to_wide_null(mono_font);
        let loc_w = to_wide_null("en-US");
        if let Ok(hex_fmt) = gfx.dwrite_factory.CreateTextFormat(
            PCWSTR(mono_w.as_ptr()),
            None,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            13.0 * s,
            PCWSTR(loc_w.as_ptr()),
        ) {
            let _ = hex_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = hex_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if let Ok(hex_brush) =
                rt.CreateSolidColorBrush(&rgba_f(0.059, 0.090, 0.165, 0.98), None)
            {
                let h_u16: Vec<u16> = parsed.heading_label.encode_utf16().collect();
                rt.DrawText(
                    &h_u16,
                    &hex_fmt,
                    &D2D_RECT_F {
                        left: 35.0 * s,
                        top: footer_top + 5.0 * s,
                        right: fw - 8.0 * s,
                        bottom: footer_top + 24.0 * s,
                    },
                    &hex_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        if let Ok(sub_fmt) = gfx.dwrite_factory.CreateTextFormat(
            PCWSTR(mono_w.as_ptr()),
            None,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            10.8 * s,
            PCWSTR(loc_w.as_ptr()),
        ) {
            let _ = sub_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = sub_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if let Ok(sub_brush) =
                rt.CreateSolidColorBrush(&rgba_f(0.278, 0.333, 0.412, 0.94), None)
            {
                let rgb_u16: Vec<u16> = parsed.rgb_label.encode_utf16().collect();
                rt.DrawText(
                    &rgb_u16,
                    &sub_fmt,
                    &D2D_RECT_F {
                        left: 35.0 * s,
                        top: footer_top + 25.0 * s,
                        right: fw - 8.0 * s,
                        bottom: footer_top + 43.0 * s,
                    },
                    &sub_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
                let hsl_u16: Vec<u16> = parsed.hsl_label.encode_utf16().collect();
                rt.DrawText(
                    &hsl_u16,
                    &sub_fmt,
                    &D2D_RECT_F {
                        left: 35.0 * s,
                        top: footer_top + 43.0 * s,
                        right: fw - 8.0 * s,
                        bottom: footer_top + 61.0 * s,
                    },
                    &sub_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        // 8px 同心微圆角高反差轮廓（贴在纯白网页上依然分明）
        let inset = 0.6 * s;
        let corner_r = (8.0 * s - inset).max(2.0);
        if let Ok(border) = rt.CreateSolidColorBrush(&rgba_f(0.750, 0.796, 0.855, 0.92), None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: inset,
                    top: inset,
                    right: fw - inset,
                    bottom: fh - inset,
                },
                radiusX: corner_r,
                radiusY: corner_r,
            };
            rt.DrawRoundedRectangle(&rr, &border, 1.1 * s, None);
        }
    }
}

/// 渲染世界级高清微晶字签（1:1 对齐 `v1.7.25`：纯净纸面 + 2×3 浅灰微晶六点抓手 + 多脚本 + 斜杠零等宽 + 零 OCR 误差逐字符盒）。
pub(crate) fn render_pin_text_card_d2d(
    raw_text: &str,
    scale_override: Option<f32>,
) -> Option<RenderedPinCard> {
    let clean_source = trim_clipboard_source_text(raw_text);
    if clean_source.is_empty() {
        return None;
    }
    let (display_text, _truncated) = normalize_pin_card_display_text(&clean_source);
    if display_text.is_empty() {
        return None;
    }

    let s = scale_override
        .filter(|v| *v > 0.05)
        .unwrap_or_else(query_active_pin_card_scale)
        .clamp(1.0, 3.5);
    let has_explicit_newline = display_text.contains('\n');
    let use_mono = should_use_monospace_for_pin_note(&display_text);
    let (primary_script, has_complex) = detect_pin_text_primary_script(&display_text);
    let is_rtl = matches!(primary_script, PinTextPrimaryScript::Arabic);

    let max_text_width = (if has_explicit_newline || display_text.chars().count() > 42 {
        560.0
    } else {
        440.0
    }) * s;
    let font_px = (if use_mono && !has_explicit_newline {
        15.0
    } else if has_complex {
        15.5
    } else {
        14.5
    }) * s;
    let utf16: Vec<u16> = display_text.encode_utf16().collect();

    crate::native_win::with_overlay_gfx(|gfx| {
        let dw = &gfx.dwrite_factory;
        let mono_font = resolve_mono_font_family(dw);
        let (ui_font, primary_locale) = resolve_ui_font_for_script(dw, primary_script);
        let base_font = if use_mono { mono_font } else { ui_font };
        let base_font_w = to_wide_null(base_font);
        let loc_w = to_wide_null(primary_locale);

        let text_format = unsafe {
            dw.CreateTextFormat(
                PCWSTR(base_font_w.as_ptr()),
                None,
                if use_mono {
                    DWRITE_FONT_WEIGHT_NORMAL
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_px,
                PCWSTR(loc_w.as_ptr()),
            )
        }
        .ok()?;
        unsafe {
            let _ = text_format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            if is_rtl {
                let _ = text_format.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            }
        }

        let layout = unsafe {
            dw.CreateTextLayout(&utf16, &text_format, max_text_width, 1760.0 * s)
        }
        .ok()?;

        // 斜杠零 Typography（精准区分 0 与 O）
        let slashed_zero_typo = unsafe { dw.CreateTypography() }.ok();
        if let Some(ref typo) = slashed_zero_typo {
            let _ = unsafe {
                typo.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_SLASHED_ZERO,
                    parameter: 1,
                })
            };
        }

        if use_mono {
            if let Some(ref typo) = slashed_zero_typo {
                let _ = unsafe {
                    layout.SetTypography(
                        typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: utf16.len() as u32,
                        },
                    )
                };
            }
        } else {
            apply_multiscript_and_mono_token_spans(
                dw,
                &layout,
                &display_text,
                mono_font,
                slashed_zero_typo.as_ref(),
            );
        }

        let mut metrics = DWRITE_TEXT_METRICS::default();
        if unsafe { layout.GetMetrics(&mut metrics) }.is_err() {
            return None;
        }
        let (extra_top, extra_bottom) = match unsafe { layout.GetOverhangMetrics() } {
            Ok(overhang) => (overhang.top.ceil().max(0.0), overhang.bottom.ceil().max(0.0)),
            Err(_) => (0.0, 0.0),
        };

        let effective_multiline = has_explicit_newline || metrics.lineCount > 1;
        let pad_left = 24.0 * s;
        let pad_right = (if effective_multiline { 22.0 } else { 24.0 }) * s;
        let pad_top = (if effective_multiline { 13.0 } else { 11.0 }) * s + extra_top;
        let pad_bottom = (if effective_multiline { 13.0 } else { 11.0 }) * s + extra_bottom;

        let measured_w = metrics
            .widthIncludingTrailingWhitespace
            .max(metrics.width)
            .ceil()
            + 2.0 * s;
        let measured_h = metrics.height.ceil();

        let min_w = (if effective_multiline { 188.0 } else { 124.0 } * s).round() as u32;
        let max_w = (max_text_width + pad_left + pad_right).ceil() as u32;
        let min_h = (if effective_multiline { 58.0 } else { 42.0 } * s).round() as u32;
        let max_h = (1800.0 * s).round() as u32;

        let w = ((measured_w + pad_left + pad_right).ceil() as u32).clamp(min_w, max_w.max(min_w));
        let h = ((measured_h + pad_top + pad_bottom).ceil() as u32).clamp(min_h, max_h.max(min_h));

        let precomputed_ocr_lines = extract_dwrite_ocr_lines(
            &layout,
            &utf16,
            pad_left,
            pad_top,
            pad_right,
            font_px,
            w as i32,
            h as i32,
            primary_locale,
        );

        let image = render_d2d_offscreen_premul(gfx, w, h, |rt| {
            draw_text_card_on_rt(
                rt,
                w as f32,
                h as f32,
                s,
                effective_multiline,
                pad_left,
                pad_top,
                &layout,
            );
        })
        .ok()?;

        Some(RenderedPinCard {
            image,
            source_text: clean_source,
            corner_radius_px: 8.0 * s,
            precomputed_ocr_lines,
        })
    })
    .flatten()
}

fn apply_multiscript_and_mono_token_spans(
    dw: &IDWriteFactory,
    layout: &IDWriteTextLayout,
    display_text: &str,
    mono_font: &str,
    slashed_zero_typo: Option<&windows::Win32::Graphics::DirectWrite::IDWriteTypography>,
) {
    let mono_w = to_wide_null(mono_font);
    let chars: Vec<(usize, char)> = display_text.char_indices().collect();
    let mut utf16_offsets = Vec::with_capacity(chars.len() + 1);
    let mut cur_u16 = 0u32;
    for &(_, ch) in &chars {
        utf16_offsets.push(cur_u16);
        cur_u16 += ch.len_utf16() as u32;
    }
    utf16_offsets.push(cur_u16);

    let mut idx = 0usize;
    let n = chars.len();
    let mut cached_arabic: Option<Vec<u16>> = None;
    let mut cached_thai: Option<Vec<u16>> = None;
    let mut cached_ko: Option<Vec<u16>> = None;
    let mut cached_ja: Option<Vec<u16>> = None;

    while idx < n {
        let ch = chars[idx].1;
        if is_arabic_char(ch) {
            let start = idx;
            while idx < n && is_arabic_char(chars[idx].1) {
                idx += 1;
            }
            let fam = cached_arabic.get_or_insert_with(|| {
                to_wide_null(resolve_ui_font_for_script(dw, PinTextPrimaryScript::Arabic).0)
            });
            let loc = to_wide_null("ar-SA");
            let rng = DWRITE_TEXT_RANGE {
                startPosition: utf16_offsets[start],
                length: utf16_offsets[idx] - utf16_offsets[start],
            };
            unsafe {
                let _ = layout.SetFontFamilyName(PCWSTR(fam.as_ptr()), rng);
                let _ = layout.SetLocaleName(PCWSTR(loc.as_ptr()), rng);
            }
            continue;
        }
        if is_thai_char(ch) {
            let start = idx;
            while idx < n && is_thai_char(chars[idx].1) {
                idx += 1;
            }
            let fam = cached_thai.get_or_insert_with(|| {
                to_wide_null(resolve_ui_font_for_script(dw, PinTextPrimaryScript::Thai).0)
            });
            let loc = to_wide_null("th-TH");
            let rng = DWRITE_TEXT_RANGE {
                startPosition: utf16_offsets[start],
                length: utf16_offsets[idx] - utf16_offsets[start],
            };
            unsafe {
                let _ = layout.SetFontFamilyName(PCWSTR(fam.as_ptr()), rng);
                let _ = layout.SetLocaleName(PCWSTR(loc.as_ptr()), rng);
            }
            continue;
        }
        if is_hangul_char(ch) {
            let start = idx;
            while idx < n && is_hangul_char(chars[idx].1) {
                idx += 1;
            }
            let fam = cached_ko.get_or_insert_with(|| {
                to_wide_null(resolve_ui_font_for_script(dw, PinTextPrimaryScript::Korean).0)
            });
            let loc = to_wide_null("ko-KR");
            let rng = DWRITE_TEXT_RANGE {
                startPosition: utf16_offsets[start],
                length: utf16_offsets[idx] - utf16_offsets[start],
            };
            unsafe {
                let _ = layout.SetFontFamilyName(PCWSTR(fam.as_ptr()), rng);
                let _ = layout.SetLocaleName(PCWSTR(loc.as_ptr()), rng);
            }
            continue;
        }
        if is_japanese_kana_char(ch) {
            let start = idx;
            while idx < n && is_japanese_kana_char(chars[idx].1) {
                idx += 1;
            }
            let fam = cached_ja.get_or_insert_with(|| {
                to_wide_null(resolve_ui_font_for_script(dw, PinTextPrimaryScript::Japanese).0)
            });
            let loc = to_wide_null("ja-JP");
            let rng = DWRITE_TEXT_RANGE {
                startPosition: utf16_offsets[start],
                length: utf16_offsets[idx] - utf16_offsets[start],
            };
            unsafe {
                let _ = layout.SetFontFamilyName(PCWSTR(fam.as_ptr()), rng);
                let _ = layout.SetLocaleName(PCWSTR(loc.as_ptr()), rng);
            }
            continue;
        }
        if ch.is_ascii_graphic() {
            let start = idx;
            let byte_start = chars[start].0;
            while idx < n && chars[idx].1.is_ascii_graphic() {
                idx += 1;
            }
            let byte_end = if idx < n {
                chars[idx].0
            } else {
                display_text.len()
            };
            let tok = &display_text[byte_start..byte_end];
            if is_high_legibility_mono_token(tok) {
                let rng = DWRITE_TEXT_RANGE {
                    startPosition: utf16_offsets[start],
                    length: utf16_offsets[idx] - utf16_offsets[start],
                };
                unsafe {
                    let _ = layout.SetFontFamilyName(PCWSTR(mono_w.as_ptr()), rng);
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, rng);
                    if let Some(typo) = slashed_zero_typo {
                        let _ = layout.SetTypography(typo, rng);
                    }
                }
            }
            continue;
        }
        idx += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_dwrite_ocr_lines(
    layout: &IDWriteTextLayout,
    utf16: &[u16],
    pad_left: f32,
    pad_top: f32,
    pad_right: f32,
    font_px: f32,
    w: i32,
    h: i32,
    detected_lang: &str,
) -> Vec<OcrLineBox> {
    let mut line_count = 0u32;
    let _ = unsafe { layout.GetLineMetrics(None, &mut line_count) };
    if line_count == 0 {
        return Vec::new();
    }
    let mut lines_raw = vec![DWRITE_LINE_METRICS::default(); line_count as usize];
    if unsafe { layout.GetLineMetrics(Some(&mut lines_raw), &mut line_count) }.is_err() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(line_count as usize);
    let mut cur_pos = 0usize;
    for lm in lines_raw.iter().take(line_count as usize) {
        let total_len = lm.length as usize;
        let trail_nl = lm.newlineLength as usize;
        let mut vis_len = total_len.saturating_sub(trail_nl);
        while vis_len > 0 && cur_pos + vis_len <= utf16.len() {
            let tail = utf16[cur_pos + vis_len - 1];
            if tail == b'\r' as u16 || tail == b'\n' as u16 {
                vis_len -= 1;
            } else {
                break;
            }
        }
        if vis_len > 0 && cur_pos + vis_len <= utf16.len() {
            let line_u16 = &utf16[cur_pos..cur_pos + vis_len];
            let line_text = String::from_utf16_lossy(line_u16);
            let mut min_x = i32::MAX;
            let mut min_y = i32::MAX;
            let mut max_x = i32::MIN;
            let mut max_y = i32::MIN;
            let mut char_boxes = Vec::with_capacity(vis_len);

            let mut off = 0usize;
            while off < vis_len {
                let cp_len = if off + 1 < vis_len
                    && (0xD800..=0xDBFF).contains(&line_u16[off])
                    && (0xDC00..=0xDFFF).contains(&line_u16[off + 1])
                {
                    2usize
                } else {
                    1usize
                };
                let mut htm = [DWRITE_HIT_TEST_METRICS::default(); 4];
                let mut actual_cnt = 0u32;
                let hr = unsafe {
                    layout.HitTestTextRange(
                        (cur_pos + off) as u32,
                        cp_len as u32,
                        pad_left,
                        pad_top,
                        Some(&mut htm),
                        &mut actual_cnt,
                    )
                };
                let cb = if hr.is_ok() && actual_cnt > 0 {
                    let m = htm[0];
                    let x1 = (m.left.floor() as i32).clamp(0, (w - 1).max(0));
                    let y1 = (m.top.floor() as i32).clamp(0, (h - 1).max(0));
                    let x2 = ((m.left + m.width).ceil() as i32).clamp(x1 + 1, w.max(x1 + 1));
                    let y2 = ((m.top + m.height).ceil() as i32).clamp(y1 + 1, h.max(y1 + 1));
                    min_x = min_x.min(x1);
                    min_y = min_y.min(y1);
                    max_x = max_x.max(x2);
                    max_y = max_y.max(y2);
                    RectI::new(x1, y1, x2, y2)
                } else {
                    RectI::from_xywh(
                        pad_left as i32,
                        pad_top as i32,
                        8,
                        font_px.round().max(12.0) as i32,
                    )
                };
                char_boxes.push(cb);
                off += cp_len;
            }

            let line_rect = if min_x < max_x && min_y < max_y {
                RectI::new(min_x, min_y, max_x, max_y)
            } else {
                RectI::from_xywh(
                    pad_left as i32,
                    pad_top as i32,
                    (w - (pad_left + pad_right) as i32).max(1),
                    font_px.round().max(12.0) as i32,
                )
            };
            if !line_text.is_empty() {
                out.push(OcrLineBox {
                    rect: line_rect,
                    text: line_text,
                    char_boxes,
                    detected_lang: detected_lang.to_string(),
                });
            }
        }
        cur_pos += total_len;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_text_card_on_rt(
    rt: &ID2D1RenderTarget,
    fw: f32,
    fh: f32,
    s: f32,
    effective_multiline: bool,
    pad_left: f32,
    pad_top: f32,
    layout: &IDWriteTextLayout,
) {
    unsafe {
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let full_rc = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: fw,
            bottom: fh,
        };

        // 1. 纯净高级亮白纸面底舱 (#FFFFFF -> #F9FAFB)
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: rgba_f(1.0, 1.0, 1.0, 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: rgba_f(0.976, 0.980, 0.984, 1.0),
            },
        ];
        if let Ok(stop_col) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(bg_brush) = rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { x: 0.0, y: 0.0 },
                    endPoint: Vector2 { x: 0.0, y: fh },
                },
                None,
                &stop_col,
            )
        {
            rt.FillRectangle(&full_rc, &bg_brush);
        } else if let Ok(solid) = rt.CreateSolidColorBrush(&rgba_f(1.0, 1.0, 1.0, 1.0), None) {
            rt.FillRectangle(&full_rc, &solid);
        }

        // 2. 左侧极简 2x3 浅灰微晶六点拖拽抓手
        if let Ok(grip) = rt.CreateSolidColorBrush(&rgba_f(0.580, 0.639, 0.722, 0.62), None) {
            let dot_r = (1.25 * s).max(1.05);
            let col_gap = 4.2 * s;
            let row_gap = 4.6 * s;
            let grip_left_x = 9.2 * s;
            let grip_center_y = if effective_multiline {
                22.0 * s
            } else {
                fh * 0.5
            };
            for r in -1..=1 {
                let cy = grip_center_y + (r as f32) * row_gap;
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: grip_left_x,
                            y: cy,
                        },
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    &grip,
                );
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: grip_left_x + col_gap,
                            y: cy,
                        },
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    &grip,
                );
            }
        }

        // 3. 8px * s 同心微圆角高反差抗融边轮廓
        let inset = 0.6 * s;
        let corner_r = (8.0 * s - inset).max(2.0);
        if let Ok(rim) = rt.CreateSolidColorBrush(&rgba_f(0.68, 0.74, 0.82, 0.90), None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: inset,
                    top: inset,
                    right: fw - inset,
                    bottom: fh - inset,
                },
                radiusX: corner_r,
                radiusY: corner_r,
            };
            rt.DrawRoundedRectangle(&rr, &rim, 1.1 * s, None);
        }

        // 4. 高对比度深邃石墨黑正文 (#0F172A，不强制 CLIP 防泰语/重音顶底声调被削边)
        if let Ok(text_brush) = rt.CreateSolidColorBrush(&rgba_f(0.059, 0.090, 0.165, 0.99), None) {
            rt.DrawTextLayout(
                Vector2 {
                    x: pad_left,
                    y: pad_top,
                },
                layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }
}

/// 统一入口：根据剪贴板文本/色值渲染高清微晶字签或专业色卡签（自动识别全 CSS/HEX 色值）。
pub(crate) fn render_pin_text_or_color_card_with_blocks(
    kind: &str,
    text: &str,
    color_hex: Option<&str>,
    scale_override: Option<f32>,
) -> Option<RenderedPinCard> {
    let explicit_color = color_hex.map(str::trim).filter(|s| !s.is_empty());
    if let Some(hex_raw) = explicit_color
        && let Some(parsed) = parse_pin_color_string(hex_raw)
    {
        return render_pin_color_swatch_d2d(&parsed, scale_override);
    }
    if (kind.eq_ignore_ascii_case("color") || explicit_color.is_none())
        && let Some(parsed) = parse_pin_color_string(text)
    {
        return render_pin_color_swatch_d2d(&parsed, scale_override);
    }
    render_pin_text_card_d2d(text, scale_override)
}

// ── 3. F3 连续历史贴图会话与剪贴板融合调度中枢 ────────────────────────────────

struct ClipboardPinCandidate {
    image: ImageBuf,
    decoded_gif: Option<DecodedGifAnimation>,
    gif_path: Option<PathBuf>,
    is_text_card: bool,
    source_text: String,
    card_corner_radius: f32,
    precomputed_ocr_lines: Vec<OcrLineBox>,
    content_fingerprint: u64,
}

enum LazyPasteSlot {
    Clipboard(ClipboardPinCandidate),
    History {
        entry_id: u64,
        content_fingerprint: u64,
    },
}

fn build_clipboard_candidates_from_snapshot(
    snap: &RawClipboardSnapshot,
    latest_history_fp: u64,
) -> Vec<ClipboardPinCandidate> {
    let mut out = Vec::new();
    let mut seen_fps = HashSet::new();

    let clean_text = snap
        .text
        .as_deref()
        .map(trim_clipboard_source_text)
        .filter(|s| !s.is_empty());

    // 路径 A：富文本/Office/IDE 将文本声明在预览位图之前，优先生成高清微晶字签或色卡签
    if snap.prefer_text_over_image
        && let Some(ref txt) = clean_text
        && let Some(card) = render_pin_text_or_color_card_with_blocks("text", txt, None, None)
    {
        let fp = compute_pin_content_fingerprint(&card.image, &card.source_text, None);
        if fp != 0 {
            seen_fps.insert(fp);
        }
        out.push(ClipboardPinCandidate {
            image: card.image,
            decoded_gif: None,
            gif_path: None,
            is_text_card: true,
            source_text: card.source_text,
            card_corner_radius: card.corner_radius_px,
            precomputed_ocr_lines: card.precomputed_ocr_lines,
            content_fingerprint: fp,
        });
        return out;
    }

    // 路径 B：资源管理器 CF_HDROP 多图 / 动画 GIF 文件
    if !snap.drop_paths.is_empty() {
        for raw_path in &snap.drop_paths {
            if out.len() >= MAX_CLIPBOARD_DROP_IMAGES {
                break;
            }
            if !is_supported_pin_drop_image_extension(raw_path) {
                continue;
            }
            let p = Path::new(raw_path);
            let Ok(meta) = std::fs::metadata(p) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_CLIPBOARD_IMAGE_BYTES as u64 {
                continue;
            }
            if PinGifDecoder::has_gif_extension(p)
                && let Ok(anim) = PinGifDecoder::decode_file(p)
                && anim.is_valid()
            {
                let first = anim.frames[0].clone();
                let is_anim = anim.frame_count() > 1;
                let fp = compute_pin_content_fingerprint(
                    &first,
                    "",
                    is_anim.then_some(raw_path.as_str()),
                );
                if fp != 0 && !seen_fps.insert(fp) {
                    continue;
                }
                out.push(ClipboardPinCandidate {
                    image: first,
                    decoded_gif: is_anim.then_some(anim),
                    gif_path: is_anim.then(|| p.to_path_buf()),
                    is_text_card: false,
                    source_text: String::new(),
                    card_corner_radius: 0.0,
                    precomputed_ocr_lines: Vec::new(),
                    content_fingerprint: fp,
                });
                continue;
            }
            if let Ok(img) = decode_image_file_to_image_buf(p) {
                let fp = compute_pin_image_fingerprint(&img);
                if fp != 0 && !seen_fps.insert(fp) {
                    continue;
                }
                out.push(ClipboardPinCandidate {
                    image: img,
                    decoded_gif: None,
                    gif_path: None,
                    is_text_card: false,
                    source_text: String::new(),
                    card_corner_radius: 0.0,
                    precomputed_ocr_lines: Vec::new(),
                    content_fingerprint: fp,
                });
            }
        }
    }

    // 路径 C：剪贴板内存位图（PNG > CF_DIBV5 > CF_DIB）
    if out.is_empty() {
        let clip_img = snap
            .raw_png_bytes
            .as_deref()
            .and_then(|b| decode_png_bytes_to_image_buf(b).ok())
            .or_else(|| snap.dib_image.clone());
        if let Some(img) = clip_img {
            let fp = compute_pin_image_fingerprint(&img);
            // 单图且与 CaptureHistory[0] 像素内容完全一致时跳过冗余前槽，由历史槽携带原始 region 原位还原
            let matches_latest_history = latest_history_fp != 0 && fp == latest_history_fp;
            if !matches_latest_history {
                out.push(ClipboardPinCandidate {
                    image: img,
                    decoded_gif: None,
                    gif_path: None,
                    is_text_card: false,
                    source_text: String::new(),
                    card_corner_radius: 0.0,
                    precomputed_ocr_lines: Vec::new(),
                    content_fingerprint: fp,
                });
            }
            return out;
        }
    }

    // 路径 D：纯文本 / CSS & HEX 色值兜底
    if out.is_empty()
        && let Some(ref txt) = clean_text
        && let Some(card) = render_pin_text_or_color_card_with_blocks("text", txt, None, None)
    {
        let fp = compute_pin_content_fingerprint(&card.image, &card.source_text, None);
        out.push(ClipboardPinCandidate {
            image: card.image,
            decoded_gif: None,
            gif_path: None,
            is_text_card: true,
            source_text: card.source_text,
            card_corner_radius: card.corner_radius_px,
            precomputed_ocr_lines: card.precomputed_ocr_lines,
            content_fingerprint: fp,
        });
    }

    out
}

fn focus_existing_pin_by_fingerprint(target_fp: u64) -> Option<u64> {
    if target_fp == 0 {
        return None;
    }
    let found = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let mut best: Option<(u64, u64)> = None;
        for (&id, inst) in &reg.instances {
            if inst.all_hidden {
                continue;
            }
            if inst.content_fingerprint == target_fp
                && best.is_none_or(|(_, seq)| inst.last_active_seq >= seq)
            {
                best = Some((id, inst.last_active_seq));
            }
        }
        if let Some((pin_id, _)) = best
            && let Some(inst) = reg.instances.get_mut(&pin_id)
        {
            if inst.collapsed {
                inst.collapsed = false;
                if let Some(unfolded) = inst.unfolded_rect.take() {
                    inst.rect = unfolded;
                }
            }
            let _ = sync_pin_main_window(inst, true);
            if inst.border_chrome.visible {
                let _ = sync_pin_border_chrome(inst);
            }
            Some((pin_id, inst.hwnd_raw, inst.always_on_top))
        } else {
            None
        }
    };
    if let Some((pin_id, hwnd_raw, always_on_top)) = found {
        if hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(if always_on_top {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    }),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return Some(pin_id);
    }
    None
}

/// F3 / 托盘贴图 / 贴图内 `Ctrl+V` 统一世界级领域入口：
/// 自动融合系统剪贴板（文本 / 色卡 / PNG / DIBV5 / DIB / 多图与动图 GIF）与 `CaptureHistory`，
/// 支持 3 秒连续回溯、64-bit 指纹防重复套娃、已有贴图展开聚焦与微晶便签垂直堆叠。
pub(crate) fn paste_next_history_or_clipboard_live(
    hotkey_uses_shift: bool,
    cursor_override: Option<(i32, i32)>,
) -> Result<u64, String> {
    let shift_held = unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    let force_duplicate = !hotkey_uses_shift && shift_held;

    let active_fps: HashSet<u64> = if force_duplicate {
        HashSet::new()
    } else {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .values()
            .filter(|inst| !inst.all_hidden && inst.content_fingerprint != 0)
            .map(|inst| inst.content_fingerprint)
            .collect()
    };

    // 1. 零解码采集 CaptureHistory 轻量元数据槽位
    let (history_metas, history_head_id, latest_history_fp) = {
        let Ok(hist) = CaptureHistory::global().lock() else {
            return Err("CaptureHistory lock poisoned".to_string());
        };
        let count = hist.len();
        let mut metas = Vec::with_capacity(count);
        for i in 0..count {
            if let Some(m) = hist.get_metadata(i)
                && m.id != 0
            {
                metas.push(m);
            }
        }
        let head_id = metas.first().map_or(0, |m| m.id);
        let head_fp = metas.first().map_or(0, |m| m.content_fingerprint);
        (metas, head_id, head_fp)
    };

    // 2. 抓拍并解析系统剪贴板候选
    let clip_snap = snapshot_system_clipboard_for_pin();
    let clip_candidates = build_clipboard_candidates_from_snapshot(&clip_snap, latest_history_fp);

    let mut slots: Vec<LazyPasteSlot> =
        Vec::with_capacity(clip_candidates.len() + history_metas.len());
    let mut slot_metas: Vec<PinPasteSlotMeta> =
        Vec::with_capacity(clip_candidates.len() + history_metas.len());

    for cand in clip_candidates {
        slot_metas.push(PinPasteSlotMeta {
            is_from_clipboard: true,
            content_fingerprint: cand.content_fingerprint,
        });
        slots.push(LazyPasteSlot::Clipboard(cand));
    }
    for meta in &history_metas {
        slot_metas.push(PinPasteSlotMeta {
            is_from_clipboard: false,
            content_fingerprint: meta.content_fingerprint,
        });
        slots.push(LazyPasteSlot::History {
            entry_id: meta.id,
            content_fingerprint: meta.content_fingerprint,
        });
    }

    if slots.is_empty() {
        let msg = OverlayI18n::global().tr(
            "剪贴板与历史记录中暂无可贴内容",
            "Nothing available in clipboard or capture history to pin",
        );
        show_pin_toast(&msg);
        return Err("clipboard and capture history are empty".to_string());
    }

    let now_ms = now_epoch_ms();
    let decision = {
        let mut sess = paste_session_state()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        sess.step_next(
            now_ms,
            clip_snap.sequence_number,
            history_metas.len(),
            history_head_id,
            &slot_metas,
            (!force_duplicate).then_some(&active_fps),
            force_duplicate,
        )
    }
    .ok_or_else(|| "no paste candidate decision".to_string())?;

    // 3. 全部候选均已在当前桌面展示 -> 展开并置顶聚焦对应已有贴图 + 零 Emoji 微晶轻提示
    if decision.already_visible_on_desktop && !force_duplicate {
        let existing_id = focus_existing_pin_by_fingerprint(decision.matched_existing_fingerprint);
        let msg = if decision.total_count <= 1 {
            OverlayI18n::global().tr(
                "该贴图已在桌面显示（暂无更多历史截图）",
                "Already pinned on desktop (no more history)",
            )
        } else {
            let cnt = decision.total_count;
            OverlayI18n::global().tr(
                &format!("全部 {cnt} 张历史贴图均已在桌面显示"),
                &format!("All {cnt} history pins are already on desktop"),
            )
        };
        show_pin_toast(&msg);
        return existing_id.ok_or_else(|| "candidate already visible on desktop".to_string());
    }

    // 4. 按需水合最终选中的唯一槽位（历史文件外部缺失时自动向后顺延）
    let mut materialized: Option<(ClipboardPinCandidate, Option<RectI>, PinSpawnOrigin)> = None;
    for offset in 0..slots.len() {
        let try_idx = (decision.target_index + offset) % slots.len();
        match &slots[try_idx] {
            LazyPasteSlot::Clipboard(c) => {
                let origin = if c.is_text_card {
                    PinSpawnOrigin::TextCard
                } else if c.decoded_gif.is_some() {
                    PinSpawnOrigin::GifAnimation
                } else {
                    PinSpawnOrigin::ClipboardImage
                };
                materialized = Some((
                    ClipboardPinCandidate {
                        image: c.image.clone(),
                        decoded_gif: c.decoded_gif.clone(),
                        gif_path: c.gif_path.clone(),
                        is_text_card: c.is_text_card,
                        source_text: c.source_text.clone(),
                        card_corner_radius: c.card_corner_radius,
                        precomputed_ocr_lines: c.precomputed_ocr_lines.clone(),
                        content_fingerprint: c.content_fingerprint,
                    },
                    None,
                    origin,
                ));
                break;
            }
            LazyPasteSlot::History {
                entry_id,
                content_fingerprint,
            } => {
                let hydrated = CaptureHistory::global()
                    .lock()
                    .ok()
                    .and_then(|h| h.get_by_id(*entry_id));
                if let Some(entry) = hydrated {
                    let img = (*entry.image).clone();
                    let pref_region = (entry.region.width > 0 && entry.region.height > 0)
                        .then_some(RectI::from_xywh(
                            entry.region.x,
                            entry.region.y,
                            entry.region.width,
                            entry.region.height,
                        ));
                    let fp = if *content_fingerprint != 0 {
                        *content_fingerprint
                    } else {
                        compute_pin_image_fingerprint(&img)
                    };
                    materialized = Some((
                        ClipboardPinCandidate {
                            image: img,
                            decoded_gif: None,
                            gif_path: None,
                            is_text_card: false,
                            source_text: String::new(),
                            card_corner_radius: 0.0,
                            precomputed_ocr_lines: Vec::new(),
                            content_fingerprint: fp,
                        },
                        pref_region,
                        PinSpawnOrigin::CaptureHistory,
                    ));
                    break;
                }
            }
        }
    }

    let Some((chosen, preferred_region, spawn_origin_kind)) = materialized else {
        let msg = OverlayI18n::global().tr(
            "剪贴板与历史记录中暂无可贴内容",
            "Nothing available in clipboard or capture history to pin",
        );
        show_pin_toast(&msg);
        return Err("all paste slots failed to materialize".to_string());
    };

    // 5. 计算智能弹出坐标（微晶字签/色卡开启垂直便签栈，历史截图原位还原）
    let cursor_pt = cursor_override.unwrap_or_else(|| {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            (pt.x, pt.y)
        } else {
            let wa = query_primary_work_area();
            (wa.left + wa.width() / 2, wa.top + wa.height() / 2)
        }
    });
    let work = query_work_area_for_rect(RectI::from_xywh(cursor_pt.0, cursor_pt.1, 1, 1));
    let ui_scale = compute_effective_ui_scale_for_point(cursor_pt).clamp(1.0, 3.0);
    let existing_pins: Vec<RectI> = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .values()
            .filter(|p| !p.all_hidden)
            .map(|p| p.rect)
            .collect()
    };

    let img_w = chosen.image.width().max(32) as i32;
    let img_h = chosen.image.height().max(32) as i32;
    let (pad_x, pad_y) = preferred_region
        .map(|pr| {
            let px = if img_w > pr.width() {
                (img_w - pr.width()) / 2
            } else {
                0
            };
            let py = if img_h > pr.height() {
                (img_h - pr.height()) / 2
            } else {
                0
            };
            (px, py)
        })
        .unwrap_or((0, 0));

    let spawn_origin = PinSpawnCalculator::calculate(&PinSpawnInput {
        image_width: img_w,
        image_height: img_h,
        pad_x,
        pad_y,
        cursor: PointI::new(cursor_pt.0, cursor_pt.1),
        work_area: work,
        virtual_screen: work,
        preferred_region: (!chosen.is_text_card).then_some(preferred_region).flatten(),
        existing_pins,
        cascade_offset: (28.0_f32 * ui_scale).round() as i32,
        stack_vertically_on_intersect: chosen.is_text_card,
        stack_gap: (8.0_f32 * ui_scale).round().max(4.0) as i32,
        ..Default::default()
    });
    let spawn_rect = RectI::from_xywh(spawn_origin.x, spawn_origin.y, img_w, img_h);

    let created_id = create_pin_internal_with_origin(
        None,
        chosen.image,
        chosen.decoded_gif,
        spawn_rect,
        String::new(),
        String::new(),
        0,
        String::new(),
        Some(spawn_origin_kind),
        true,
    )?;

    if let Ok(mut reg) = pin_registry().lock()
        && let Some(inst) = reg.instances.get_mut(&created_id)
    {
        inst.content_fingerprint = chosen.content_fingerprint;
        inst.card_corner_radius = chosen.card_corner_radius;
        if chosen.is_text_card {
            inst.is_text_card = true;
            inst.pinned_source_text = chosen.source_text;
            if !chosen.precomputed_ocr_lines.is_empty() {
                inst.ocr_lines = chosen.precomputed_ocr_lines;
            }
            inst.live_ocr_auto_triggered = true;
        }
        if chosen.gif_path.is_some() {
            inst.gif_source_path = chosen.gif_path;
        }
    }

    t3k_info!(
        "F3 PinPasteCoordinator: pasted pin_id={} [{}/{}] size={}x{} text_card={}",
        created_id,
        decision.target_index + 1,
        decision.total_count,
        img_w,
        img_h,
        chosen.is_text_card
    );
    Ok(created_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_pin_text_card_produces_compact_image_and_exact_dwrite_ocr_lines() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let card = render_pin_text_or_color_card_with_blocks(
            "text",
            "Hello Tools3000\n密码: Hycan@!0798",
            None,
            Some(1.0),
        )
        .expect("must render text pin card");
        assert!(card.image.width() >= 188 && card.image.width() <= 620);
        assert!(card.image.height() >= 58);
        assert_eq!(card.source_text, "Hello Tools3000\n密码: Hycan@!0798");
        assert_eq!(card.precomputed_ocr_lines.len(), 2);
        assert_eq!(card.precomputed_ocr_lines[0].text, "Hello Tools3000");
        assert_eq!(card.precomputed_ocr_lines[1].text, "密码: Hycan@!0798");
        assert!(!card.precomputed_ocr_lines[0].char_boxes.is_empty());
    }

    #[test]
    fn render_pin_color_swatch_supports_hex_and_rgba_transparency() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let card = render_pin_text_or_color_card_with_blocks(
            "text",
            "rgba(37, 99, 235, 0.5)",
            None,
            Some(1.0),
        )
        .expect("must render rgba color swatch card");
        assert_eq!(card.image.width(), 204);
        assert_eq!(card.image.height(), 146);
        assert_eq!(card.source_text, "#2563EB80");
        assert_eq!(card.precomputed_ocr_lines.len(), 3);
        assert_eq!(card.precomputed_ocr_lines[0].text, "#2563EB80");
    }
}
