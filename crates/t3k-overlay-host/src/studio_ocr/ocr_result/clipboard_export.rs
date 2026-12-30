//! OCR 结果工作台高保真剪贴板与多格式文件导出 (`studio_ocr/ocr_result/clipboard_export.rs`)。
//!
//! 1:1 对齐 `main:src/ocr/OcrResultWindowWorkbench.cpp`:
//! - 复制译图双写 `"PNG"` + 白底合成 24-bit bottom-up `CF_DIB`（消除黑边且兼顾新老软件）；
//! - 复制表格双写 `CF_HTML` (`HTML Format`) + `CF_UNICODETEXT` (TSV)，Excel/Word/Notion 粘贴直出原生表格；
//! - 保存译图严格按用户选择路径与扩展名（`.png` / `.jpg` / `.jpeg`）经 PNG / WIC JPEG 编码原子写出，绝不强拼时间戳；
//! - 全部异步导出回调均投递 `WM_APP_OCR_REPAINT`（绝不误投 `WM_PAINT` 空更新区）。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;

use serde_json::{Value, json};
use t3k_capture_markup::encode_image_png_bytes;
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_ocr::policy::table::{OcrTableGrid, build_cf_html_clipboard_payload};
use t3k_system::fs_atomic::{atomic_write_bytes, atomic_write_str};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::PCWSTR;

use super::{OcrResultWindow, WM_APP_OCR_REPAINT, global_ocr_result_window};
use crate::capture::collage_editor::export::encode_image_wic_jpeg;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{now_epoch_ms, resolve_capture_save_dir, to_wide_null};
use crate::overlay_i18n::OverlayI18n;

const CF_UNICODETEXT_FMT: u32 = 13;

/// 向 Windows 剪贴板写入一段任意字节数据（所有权成功移交系统，失败自动 `GlobalFree`）。
unsafe fn set_clipboard_bytes(fmt: u32, bytes: &[u8]) -> bool {
    if fmt == 0 || bytes.is_empty() {
        return false;
    }
    let Ok(hmem) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }) else {
        return false;
    };
    let ptr = unsafe { GlobalLock(hmem) } as *mut u8;
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hmem);
        if SetClipboardData(fmt, Some(HANDLE(hmem.0))).is_ok() {
            true
        } else {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            false
        }
    }
}

/// 将 `ImageBuf` 双格式写入剪贴板：`"PNG"` + 24-bit bottom-up 白底合成 `CF_DIB`（1:1 对齐 `main:208-297`）。
pub fn write_image_png_and_dib24_to_clipboard(img: &ImageBuf) -> bool {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let w = bgra.width() as usize;
    let h = bgra.height() as usize;
    if w == 0 || h == 0 {
        return false;
    }

    let png_bytes = encode_image_png_bytes(&bgra, png::Compression::Fast).unwrap_or_default();

    // 构建标准 24 位底向上 (biHeight > 0) CF_DIB（Alpha 与白底合成消除黑边）
    let row_stride = (w * 3 + 3) & !3usize;
    let hdr_size = size_of::<BITMAPINFOHEADER>();
    let dib_size = hdr_size + row_stride * h;
    let mut dib_buf = vec![0u8; dib_size];
    let bih = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: w as i32,
        biHeight: h as i32, // 正高度 = bottom-up DIB
        biPlanes: 1,
        biBitCount: 24,
        biCompression: BI_RGB.0,
        biSizeImage: (row_stride * h) as u32,
        ..Default::default()
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            &bih as *const BITMAPINFOHEADER as *const u8,
            dib_buf.as_mut_ptr(),
            hdr_size,
        );
    }
    let src_stride = bgra.stride();
    let src_bytes = bgra.as_bytes();
    for y in 0..h {
        let src_y = h - 1 - y;
        let srow = &src_bytes[src_y * src_stride..src_y * src_stride + w * 4];
        let drow = &mut dib_buf[hdr_size + y * row_stride..hdr_size + y * row_stride + w * 3];
        for x in 0..w {
            let b = srow[x * 4] as u32;
            let g = srow[x * 4 + 1] as u32;
            let r = srow[x * 4 + 2] as u32;
            let a = srow[x * 4 + 3] as u32;
            if a == 255 {
                drow[x * 3] = b as u8;
                drow[x * 3 + 1] = g as u8;
                drow[x * 3 + 2] = r as u8;
            } else {
                let inv = 255 - a;
                drow[x * 3] = ((b * a + 255 * inv + 127) / 255) as u8;
                drow[x * 3 + 1] = ((g * a + 255 * inv + 127) / 255) as u8;
                drow[x * 3 + 2] = ((r * a + 255 * inv + 127) / 255) as u8;
            }
        }
    }

    let png_fmt_w = to_wide_null("PNG");
    let cf_png = unsafe { RegisterClipboardFormatW(PCWSTR(png_fmt_w.as_ptr())) };

    unsafe {
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if !opened {
            return false;
        }
        let _ = EmptyClipboard();
        let mut wrote_any = false;
        if cf_png != 0 && !png_bytes.is_empty() && set_clipboard_bytes(cf_png, &png_bytes) {
            wrote_any = true;
        }
        if set_clipboard_bytes(CF_DIB.0 as u32, &dib_buf) {
            wrote_any = true;
        }
        let _ = CloseClipboard();
        wrote_any
    }
}

/// 将重建表格双格式写入剪贴板：`CF_HTML` (`HTML Format`) + `CF_UNICODETEXT` (TSV)（1:1 对齐 `main:1236-1255`）。
pub fn copy_table_with_cf_html_to_clipboard(table: &OcrTableGrid) -> bool {
    if !table.is_table {
        return false;
    }
    let tsv = table.to_tsv("\r\n");
    if tsv.is_empty() {
        return false;
    }
    let html_frag = table.to_html_table();
    let cf_html_payload = build_cf_html_clipboard_payload(&html_frag);

    let mut wide_u16: Vec<u16> = tsv.encode_utf16().collect();
    wide_u16.push(0);
    let wide_bytes =
        unsafe { std::slice::from_raw_parts(wide_u16.as_ptr() as *const u8, wide_u16.len() * 2) };

    let mut html_bytes = cf_html_payload.into_bytes();
    html_bytes.push(0);

    let html_fmt_w = to_wide_null("HTML Format");
    let cf_html = unsafe { RegisterClipboardFormatW(PCWSTR(html_fmt_w.as_ptr())) };

    unsafe {
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if !opened {
            return false;
        }
        let _ = EmptyClipboard();
        let mut wrote_any = false;
        if set_clipboard_bytes(CF_UNICODETEXT_FMT, wide_bytes) {
            wrote_any = true;
        }
        if cf_html != 0 && set_clipboard_bytes(cf_html, &html_bytes) {
            wrote_any = true;
        }
        let _ = CloseClipboard();
        wrote_any
    }
}

/// 将图像按用户精确路径与扩展名编码为 PNG 或 JPEG 并原子写入（1:1 对齐 `main:1377-1402`）。
pub fn save_image_to_exact_path(img: &ImageBuf, target_path: &std::path::Path) -> Result<(), String> {
    let mut out_path = target_path.to_path_buf();
    let ext = out_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if ext.is_empty() {
        out_path.set_extension("png");
    }
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let bytes = if ext == "jpg" || ext == "jpeg" {
        encode_image_wic_jpeg(img)?
    } else {
        encode_image_png_bytes(img, png::Compression::Fast)?
    };
    atomic_write_bytes(&out_path, &bytes, false).map_err(|e| e.to_string())
}

/// 经 P4 `shell-dialog` 另存译图为 PNG/JPG（严格尊重用户输入文件名与 `.jpg` 扩展名，绝不强拼时间戳）。
pub fn save_translated_image_via_worker(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let Some(img) = win.active_canvas_image_buf().cloned() else {
        return;
    };
    let dir = resolve_capture_save_dir();
    let default_name = format!("Tools3000_Translated_{}.png", now_epoch_ms());
    if !OverlayIpcClient::global().has_pipe_session() {
        let out_path = dir.join(&default_name);
        let ok = save_image_to_exact_path(&img, &out_path).is_ok();
        win.set_transient_notice(
            if ok {
                i18n.tr("译图已保存", "Translated image saved")
            } else {
                i18n.tr("保存失败", "Save failed")
            },
            2200,
        );
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let params = json!({
        "mode": "saveFile",
        "title": i18n.tr("保存译图", "Save Translated Image"),
        "ownerHwnd": hwnd_raw as u64,
        "initialDirectory": dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultExtension": "png",
        "filters": [
            { "label": i18n.tr("PNG 图片 (*.png)", "PNG Image (*.png)"), "pattern": "*.png" },
            { "label": i18n.tr("JPEG 图片 (*.jpg;*.jpeg)", "JPEG Image (*.jpg;*.jpeg)"), "pattern": "*.jpg;*.jpeg" }
        ]
    });
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "shell-dialog",
        "saveFile",
        params,
        move |resp| {
            let accepted = resp.get("accepted").and_then(Value::as_bool) == Some(true);
            let selected = resp
                .get("selectedPath")
                .or_else(|| resp.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !accepted || selected.is_empty() {
                return;
            }
            let mut out_path = PathBuf::from(selected);
            if out_path.extension().is_none() {
                let filter_idx = resp
                    .get("selectedFilterIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                out_path.set_extension(if filter_idx == 2 { "jpg" } else { "png" });
            }
            let ok = save_image_to_exact_path(&img, &out_path).is_ok();
            if let Ok(mut g) = global_ocr_result_window().try_lock()
                && g.generation_token == token
            {
                g.set_transient_notice(
                    if ok {
                        OverlayI18n::global().tr("译图已保存", "Translated image saved")
                    } else {
                        OverlayI18n::global().tr("保存失败", "Save failed")
                    },
                    2200,
                );
            }
            post_repaint_for_hwnd(hwnd_raw);
        },
    );
}

/// 导出文档（支持 `.md` / `.txt` / `.csv` 过滤器并按最终路径扩展名写出，回调投递 `WM_APP_OCR_REPAINT`）。
pub fn export_document_via_worker(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let md_content = win.build_markdown_export_string();
    let txt_content = win.document.text_utf8().to_string();
    let csv_content = if win.document.has_table() {
        win.document.effective_table().to_csv(true)
    } else {
        txt_content.clone()
    };
    if md_content.trim().is_empty() && txt_content.trim().is_empty() {
        win.set_transient_notice(i18n.tr("未识别到文字", "No text recognized"), 1600);
        return;
    }
    let default_name = format!("Tools3000_OCR_{}.md", now_epoch_ms());
    let init_dir = resolve_capture_save_dir();
    if !OverlayIpcClient::global().has_pipe_session() {
        let out_path = init_dir.join(&default_name);
        let ok = atomic_write_str(&out_path, &md_content).is_ok();
        let msg = if ok {
            i18n.tr("已导出 Markdown", "Markdown exported")
        } else {
            i18n.tr("导出 Markdown 失败", "Markdown export failed")
        };
        win.set_transient_notice(msg, 2200);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let params = json!({
        "mode": "saveFile",
        "title": i18n.tr("导出结果", "Export Result"),
        "ownerHwnd": hwnd_raw as u64,
        "initialDirectory": init_dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultExtension": "md",
        "filters": [
            { "label": "Markdown (*.md)", "pattern": "*.md" },
            { "label": "Text (*.txt)", "pattern": "*.txt" },
            { "label": "CSV (*.csv)", "pattern": "*.csv" }
        ]
    });
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "shell-dialog",
        "saveFile",
        params,
        move |resp| {
            let accepted = resp.get("accepted").and_then(Value::as_bool) == Some(true);
            let selected = resp
                .get("selectedPath")
                .or_else(|| resp.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !accepted || selected.is_empty() {
                return;
            }
            let mut out_path = PathBuf::from(selected);
            if out_path.extension().is_none() {
                out_path.set_extension("md");
            }
            let ext = out_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_else(|| "md".to_string());
            let body = match ext.as_str() {
                "txt" => &txt_content,
                "csv" => &csv_content,
                _ => &md_content,
            };
            let ok = atomic_write_str(&out_path, body).is_ok();
            if let Ok(mut g) = global_ocr_result_window().try_lock()
                && g.generation_token == token
            {
                let msg = if ok {
                    OverlayI18n::global().tr("导出成功", "Exported")
                } else {
                    OverlayI18n::global().tr("导出失败", "Export failed")
                };
                g.set_transient_notice(msg, 2200);
            }
            post_repaint_for_hwnd(hwnd_raw);
        },
    );
}

/// 经 P4 `shell-dialog` 导出 UTF-8 BOM CSV 表格（回调投递 `WM_APP_OCR_REPAINT`）。
pub fn export_csv_via_worker(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let table: OcrTableGrid = win.document.effective_table();
    if !table.is_table {
        return;
    }
    let csv_content = table.to_csv(true);
    let default_name = format!("Tools3000_Table_{}.csv", now_epoch_ms());
    let init_dir = resolve_capture_save_dir();

    if !OverlayIpcClient::global().has_pipe_session() {
        let out_path = init_dir.join(&default_name);
        let ok = atomic_write_str(&out_path, &csv_content).is_ok();
        let msg = if ok {
            i18n.tr("CSV 表格已导出", "CSV exported")
        } else {
            i18n.tr("CSV 导出失败", "CSV export failed")
        };
        win.set_transient_notice(msg, 2200);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let params = json!({
        "mode": "saveFile",
        "title": i18n.tr("导出 CSV", "Export CSV"),
        "ownerHwnd": hwnd_raw as u64,
        "initialDirectory": init_dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultExtension": "csv",
        "filters": [
            { "label": i18n.tr("CSV 表格 (*.csv)", "CSV Spreadsheet (*.csv)"), "pattern": "*.csv" }
        ]
    });
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "shell-dialog",
        "saveFile",
        params,
        move |resp| {
            let accepted = resp.get("accepted").and_then(Value::as_bool) == Some(true);
            let selected = resp
                .get("selectedPath")
                .or_else(|| resp.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !accepted || selected.is_empty() {
                return;
            }
            let mut out_path = PathBuf::from(selected);
            if out_path.extension().is_none() {
                out_path.set_extension("csv");
            }
            let ok = atomic_write_str(&out_path, &csv_content).is_ok();
            if let Ok(mut g) = global_ocr_result_window().try_lock()
                && g.generation_token == token
            {
                let msg = if ok {
                    OverlayI18n::global().tr("CSV 表格已导出", "CSV exported")
                } else {
                    OverlayI18n::global().tr("CSV 导出失败", "CSV export failed")
                };
                g.set_transient_notice(msg, 2200);
            }
            post_repaint_for_hwnd(hwnd_raw);
        },
    );
}

#[inline]
pub fn post_repaint_for_hwnd(hwnd_raw: usize) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut c_void)),
                WM_APP_OCR_REPAINT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}
