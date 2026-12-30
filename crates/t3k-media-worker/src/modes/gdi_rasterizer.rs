//! Win32 GDI 高清晰文本/表格/分页页面光栅化与进程内串行互斥守卫。
//!
//! 关键并发安全说明：
//! - Win32 GDI 文本管线在桌面环境中常被第三方字体渲染挂钩（如 `MacType64.Core.dll`）
//!   拦截 `CreateFontW` / `SelectObject` / `ExtTextOutW` / `GetTextExtentPoint32W`，此类挂钩的
//!   全局字形/字体缓存并非线程安全，多线程并发调用会触发堆破坏 (`0xc0000374 STATUS_HEAP_CORRUPTION`)；
//! - 因此进程内所有 Win32 GDI 文本/字体光栅化必须统一经由 [`with_gdi_raster_lock`] 串行进入，
//!   且所有 `DrawTextW` 文本切片均通过 [`draw_text_w_nul_safe`] 保证尾部附带 NUL 哨兵。

use std::ffi::c_void;
use std::sync::Mutex;

use t3k_graphics::{ImageBuf, PixelFormat};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
    DeleteDC, DeleteObject, DrawTextW, FF_MODERN, FF_SWISS, FillRect, GdiFlush, HBITMAP, HBRUSH,
    HDC, HFONT, HGDIOBJ, HPEN, LineTo, MoveToEx, OUT_TT_PRECIS, PS_SOLID, RoundRect, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};

use super::office_pdf::{ParsedBlock, ParsedDocumentMeta};

static GDI_RASTER_LOCK: Mutex<()> = Mutex::new(());

/// 在进程级 Win32 GDI 光栅化互斥锁保护下执行回调，防止多线程同时进入 GDI / 字体渲染挂钩引发堆破坏。
pub(crate) fn with_gdi_raster_lock<R>(f: impl FnOnce() -> R) -> R {
    let _guard = GDI_RASTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// 以尾随 NUL 哨兵安全调用 `DrawTextW`（显式传递 `len` 个 UTF-16 码元，同时保证 `ptr[len] == 0`）。
///
/// # Safety
/// 调用方必须确保 `hdc` 为当前线程持有或已通过 [`with_gdi_raster_lock`] 串行化的有效 Win32 设备上下文句柄。
pub(crate) unsafe fn draw_text_w_nul_safe(
    hdc: HDC,
    text: &str,
    rc: &mut RECT,
    format: DRAW_TEXT_FORMAT,
) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let len = wide.len();
    if len == 0 {
        return 0;
    }
    wide.push(0);
    unsafe { DrawTextW(hdc, &mut wide[..len], rc, format) }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

struct MemDcGuard(HDC);
impl Drop for MemDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct GdiObjGuard(HGDIOBJ);
impl Drop for GdiObjGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
}

struct SelectGuard {
    hdc: HDC,
    prev: HGDIOBJ,
}
impl SelectGuard {
    fn select(hdc: HDC, obj: HGDIOBJ) -> Self {
        let prev = unsafe { SelectObject(hdc, obj) };
        Self { hdc, prev }
    }
}
impl Drop for SelectGuard {
    fn drop(&mut self) {
        if !self.hdc.is_invalid() && !self.prev.is_invalid() {
            unsafe {
                let _ = SelectObject(self.hdc, self.prev);
            }
        }
    }
}

fn create_ui_font(face: &str, px_height: i32, weight: i32, pitch_family: u8) -> HFONT {
    let mut face_buf = [0u16; 32];
    for (dst, src) in face_buf.iter_mut().zip(face.encode_utf16().take(31)) {
        *dst = src;
    }
    unsafe {
        CreateFontW(
            -px_height.max(8),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            pitch_family as u32,
            windows::core::PCWSTR(face_buf.as_ptr()),
        )
    }
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn accent_rgb(format: &str) -> (u8, u8, u8) {
    match format {
        "pdf" => (214, 56, 56),
        "xlsx" | "xlsm" | "xls" | "ods" | "et" => (26, 134, 78),
        "pptx" | "pptm" | "ppt" | "odp" | "dps" => (218, 96, 36),
        _ => (37, 99, 235),
    }
}

fn fill_solid_rect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, c: COLORREF) {
    let brush: HBRUSH = unsafe { CreateSolidBrush(c) };
    if brush.is_invalid() {
        return;
    }
    let _bg = GdiObjGuard(HGDIOBJ(brush.0));
    let rc = RECT {
        left,
        top,
        right,
        bottom,
    };
    unsafe {
        let _ = FillRect(hdc, &rc, brush);
    }
}

fn draw_line(hdc: HDC, x0: i32, y0: i32, x1: i32, y1: i32, pen: HPEN) {
    let _sel = SelectGuard::select(hdc, HGDIOBJ(pen.0));
    unsafe {
        let _ = MoveToEx(hdc, x0, y0, None);
        let _ = LineTo(hdc, x1, y1);
    }
}

fn measure_block_height(
    hdc: HDC,
    block: &ParsedBlock,
    body_w: i32,
    body_font_h: i32,
    heading_font_h: i32,
    heading_font: HFONT,
    body_font: HFONT,
) -> i32 {
    match block {
        ParsedBlock::Heading(text) => {
            let _sel = SelectGuard::select(hdc, HGDIOBJ(heading_font.0));
            if text.is_empty() {
                return heading_font_h + 6;
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: body_w.max(32),
                bottom: 0,
            };
            unsafe {
                draw_text_w_nul_safe(
                    hdc,
                    text,
                    &mut rc,
                    DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
                );
            }
            (rc.bottom - rc.top).max(heading_font_h) + (heading_font_h / 2).max(4)
        }
        ParsedBlock::Paragraph(text) => {
            let _sel = SelectGuard::select(hdc, HGDIOBJ(body_font.0));
            if text.is_empty() {
                return body_font_h + 4;
            }
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: body_w.max(32),
                bottom: 0,
            };
            unsafe {
                draw_text_w_nul_safe(
                    hdc,
                    text,
                    &mut rc,
                    DT_CALCRECT | DT_WORDBREAK | DT_LEFT | DT_NOPREFIX,
                );
            }
            (rc.bottom - rc.top).max(body_font_h) + (body_font_h / 3).max(4)
        }
        ParsedBlock::TableRow { .. } => (body_font_h * 16 / 10).max(16),
    }
}

pub(super) fn render_page_via_win32_gdi(
    meta: &ParsedDocumentMeta,
    page_index: u32,
    w: u32,
    h: u32,
) -> Option<ImageBuf> {
    with_gdi_raster_lock(|| render_page_via_win32_gdi_locked(meta, page_index, w, h))
}

fn render_page_via_win32_gdi_locked(
    meta: &ParsedDocumentMeta,
    page_index: u32,
    w: u32,
    h: u32,
) -> Option<ImageBuf> {
    let hdc = MemDcGuard(unsafe { CreateCompatibleDC(None) });
    if hdc.0.is_invalid() {
        return None;
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [Default::default()],
    };

    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let hbm: HBITMAP = unsafe {
        CreateDIBSection(Some(hdc.0), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).ok()?
    };
    if hbm.is_invalid() || bits_ptr.is_null() {
        return None;
    }
    let _bm_guard = GdiObjGuard(HGDIOBJ(hbm.0));
    let _bm_sel = SelectGuard::select(hdc.0, HGDIOBJ(hbm.0));

    unsafe {
        SetBkMode(hdc.0, TRANSPARENT);
    }

    // 1. 画布背景与纸张边界
    let desk_margin = ((w.min(h)) / 42).clamp(2, 18) as i32;
    fill_solid_rect(hdc.0, 0, 0, w as i32, h as i32, rgb(240, 243, 248));

    let sheet_l = desk_margin;
    let sheet_t = desk_margin;
    let sheet_r = (w as i32) - desk_margin;
    let sheet_b = (h as i32) - desk_margin;
    fill_solid_rect(hdc.0, sheet_l, sheet_t, sheet_r, sheet_b, rgb(255, 255, 255));

    let border_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(208, 215, 226)) };
    let _bp_guard = GdiObjGuard(HGDIOBJ(border_pen.0));
    draw_line(hdc.0, sheet_l, sheet_t, sheet_r - 1, sheet_t, border_pen);
    draw_line(hdc.0, sheet_r - 1, sheet_t, sheet_r - 1, sheet_b - 1, border_pen);
    draw_line(hdc.0, sheet_r - 1, sheet_b - 1, sheet_l, sheet_b - 1, border_pen);
    draw_line(hdc.0, sheet_l, sheet_b - 1, sheet_l, sheet_t, border_pen);

    // 2. 顶部强调色条
    let (ar, ag, ab) = accent_rgb(&meta.format);
    let accent_h = ((h / 80).clamp(3, 8)) as i32;
    fill_solid_rect(hdc.0, sheet_l, sheet_t, sheet_r, sheet_t + accent_h, rgb(ar, ag, ab));

    // 3. 字体准备（包含中文时优选 Microsoft YaHei UI，否则 Segoe UI，页脚使用 Consolas）
    let use_yahei = has_cjk(&meta.preview_text)
        || meta.title.as_deref().is_some_and(has_cjk)
        || meta.author.as_deref().is_some_and(has_cjk);
    let ui_face = if use_yahei { "Microsoft YaHei UI" } else { "Segoe UI" };

    let scale = (w as f32 / 800.0).min(h as f32 / 1050.0).clamp(0.36, 1.6);
    let title_h = ((22.0 * scale).round() as i32).clamp(11, 34);
    let heading_h = ((17.0 * scale).round() as i32).clamp(10, 26);
    let body_h = ((14.0 * scale).round() as i32).clamp(9, 22);
    let meta_h = ((12.0 * scale).round() as i32).clamp(8, 18);

    let title_font = create_ui_font(ui_face, title_h, 700, FF_SWISS.0 | DEFAULT_PITCH.0);
    let heading_font = create_ui_font(ui_face, heading_h, 600, FF_SWISS.0 | DEFAULT_PITCH.0);
    let body_font = create_ui_font(ui_face, body_h, 400, FF_SWISS.0 | DEFAULT_PITCH.0);
    let badge_font = create_ui_font("Consolas", meta_h, 700, FF_MODERN.0 | DEFAULT_PITCH.0);
    let mono_font = create_ui_font("Consolas", meta_h, 400, FF_MODERN.0 | DEFAULT_PITCH.0);

    let _tf_g = GdiObjGuard(HGDIOBJ(title_font.0));
    let _hf_g = GdiObjGuard(HGDIOBJ(heading_font.0));
    let _bf_g = GdiObjGuard(HGDIOBJ(body_font.0));
    let _bgf_g = GdiObjGuard(HGDIOBJ(badge_font.0));
    let _mf_g = GdiObjGuard(HGDIOBJ(mono_font.0));

    let pad_x = ((w as f32) * 0.06).round().clamp(10.0, 64.0) as i32;
    let content_l = sheet_l + pad_x;
    let content_r = sheet_r - pad_x;
    let content_w = (content_r - content_l).max(32);

    // 4. 页眉：格式徽章 + 文档标题 + 作者
    let mut cur_y = sheet_t + accent_h + (pad_x / 2).max(6);
    let badge_w = (meta_h * (meta.format.len().max(3) as i32 + 2)).clamp(34, 96);
    let badge_h = (meta_h + 8).clamp(14, 28);
    {
        let badge_brush = unsafe { CreateSolidBrush(rgb(ar, ag, ab)) };
        let badge_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(ar, ag, ab)) };
        let _bbg = GdiObjGuard(HGDIOBJ(badge_brush.0));
        let _bpg = GdiObjGuard(HGDIOBJ(badge_pen.0));
        let _s1 = SelectGuard::select(hdc.0, HGDIOBJ(badge_brush.0));
        let _s2 = SelectGuard::select(hdc.0, HGDIOBJ(badge_pen.0));
        unsafe {
            let _ = RoundRect(hdc.0, content_l, cur_y, content_l + badge_w, cur_y + badge_h, 6, 6);
        }
        let _sf = SelectGuard::select(hdc.0, HGDIOBJ(badge_font.0));
        unsafe {
            SetTextColor(hdc.0, rgb(255, 255, 255));
        }
        let fmt_upper = meta.format.to_ascii_uppercase();
        let mut brc = RECT {
            left: content_l,
            top: cur_y,
            right: content_l + badge_w,
            bottom: cur_y + badge_h,
        };
        unsafe {
            draw_text_w_nul_safe(
                hdc.0,
                &fmt_upper,
                &mut brc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
    }

    let title_str = meta
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Document Preview");
    {
        let _sf = SelectGuard::select(hdc.0, HGDIOBJ(title_font.0));
        unsafe {
            SetTextColor(hdc.0, rgb(24, 30, 42));
        }
        let mut trc = RECT {
            left: content_l + badge_w + 10,
            top: cur_y - 1,
            right: content_r,
            bottom: cur_y + badge_h + 6,
        };
        if trc.right > trc.left + 20 {
            unsafe {
                draw_text_w_nul_safe(
                    hdc.0,
                    title_str,
                    &mut trc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
    }
    cur_y += badge_h + 4;

    if let Some(author) = meta.author.as_deref().filter(|s| !s.trim().is_empty()) {
        let _sf = SelectGuard::select(hdc.0, HGDIOBJ(mono_font.0));
        unsafe {
            SetTextColor(hdc.0, rgb(100, 112, 128));
        }
        let author_line = format!("Author: {author}");
        let mut arc = RECT {
            left: content_l,
            top: cur_y,
            right: content_r,
            bottom: cur_y + meta_h + 4,
        };
        unsafe {
            draw_text_w_nul_safe(
                hdc.0,
                &author_line,
                &mut arc,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        cur_y += meta_h + 6;
    }

    let sep_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(224, 230, 238)) };
    let _sp_g = GdiObjGuard(HGDIOBJ(sep_pen.0));
    draw_line(hdc.0, content_l, cur_y, content_r, cur_y, sep_pen);
    cur_y += (pad_x / 3).max(6);

    let footer_h = meta_h + (pad_x / 2).max(10);
    let body_bottom = sheet_b - footer_h - 6;

    // 5. 正文区（加密告警 / 空文档提示 / 显式分页 / 自动按行高分页）
    let blocks_to_render: Vec<ParsedBlock> = if meta.encrypted {
        vec![
            ParsedBlock::Heading("Encrypted Document".to_string()),
            ParsedBlock::Paragraph(
                "Preview is restricted because this file is encrypted or password-protected."
                    .to_string(),
            ),
        ]
    } else if !meta.explicit_pages.is_empty() {
        let idx = (page_index as usize).min(meta.explicit_pages.len() - 1);
        meta.explicit_pages[idx].clone()
    } else if !meta.blocks.is_empty() {
        meta.blocks.clone()
    } else if !meta.preview_text.trim().is_empty() {
        meta.preview_text
            .lines()
            .map(|l| ParsedBlock::Paragraph(l.trim().to_string()))
            .filter(|b| !matches!(b, ParsedBlock::Paragraph(s) if s.is_empty()))
            .collect()
    } else {
        vec![ParsedBlock::Paragraph(
            "No extractable text content found on this page.".to_string(),
        )]
    };

    let avail_body_h = (body_bottom - cur_y).max(24);
    let start_block_idx = if !meta.explicit_pages.is_empty() || page_index == 0 {
        0
    } else {
        // 按测量块高跳过前 page_index 页内容实现真实分页
        let mut cur_page = 0u32;
        let mut page_used = 0i32;
        let mut target_idx = blocks_to_render.len();
        for (idx, blk) in blocks_to_render.iter().enumerate() {
            let bh = measure_block_height(
                hdc.0,
                blk,
                content_w,
                body_h,
                heading_h,
                heading_font,
                body_font,
            );
            if page_used > 0 && page_used + bh > avail_body_h {
                cur_page += 1;
                page_used = 0;
                if cur_page == page_index {
                    target_idx = idx;
                    break;
                }
            }
            page_used += bh;
        }
        target_idx
    };

    let grid_pen = unsafe { CreatePen(PS_SOLID, 1, rgb(206, 214, 226)) };
    let _gp_g = GdiObjGuard(HGDIOBJ(grid_pen.0));

    let mut draw_y = cur_y;
    let mut table_row_parity = 0usize;
    for blk in blocks_to_render.iter().skip(start_block_idx) {
        let bh = measure_block_height(
            hdc.0,
            blk,
            content_w,
            body_h,
            heading_h,
            heading_font,
            body_font,
        );
        if draw_y + bh > body_bottom && draw_y > cur_y {
            break;
        }
        match blk {
            ParsedBlock::Heading(text) => {
                table_row_parity = 0;
                let _sf = SelectGuard::select(hdc.0, HGDIOBJ(heading_font.0));
                unsafe {
                    SetTextColor(hdc.0, rgb(ar.min(180), ag.min(160), ab.max(60)));
                }
                let mut rc = RECT {
                    left: content_l,
                    top: draw_y,
                    right: content_r,
                    bottom: body_bottom,
                };
                unsafe {
                    draw_text_w_nul_safe(
                        hdc.0,
                        text,
                        &mut rc,
                        DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
                    );
                }
            }
            ParsedBlock::Paragraph(text) => {
                table_row_parity = 0;
                let _sf = SelectGuard::select(hdc.0, HGDIOBJ(body_font.0));
                unsafe {
                    SetTextColor(hdc.0, rgb(36, 42, 54));
                }
                let mut rc = RECT {
                    left: content_l,
                    top: draw_y,
                    right: content_r,
                    bottom: body_bottom,
                };
                unsafe {
                    draw_text_w_nul_safe(
                        hdc.0,
                        text,
                        &mut rc,
                        DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
                    );
                }
            }
            ParsedBlock::TableRow { cells, is_header } => {
                let cols = cells.len().clamp(1, 10);
                let row_h = bh.min((body_bottom - draw_y).max(12));
                let fill_c = if *is_header {
                    rgb(236, 242, 250)
                } else if table_row_parity.is_multiple_of(2) {
                    rgb(255, 255, 255)
                } else {
                    rgb(248, 250, 252)
                };
                table_row_parity += 1;
                fill_solid_rect(hdc.0, content_l, draw_y, content_r, draw_y + row_h, fill_c);
                draw_line(hdc.0, content_l, draw_y, content_r, draw_y, grid_pen);
                draw_line(hdc.0, content_l, draw_y + row_h, content_r, draw_y + row_h, grid_pen);

                let cell_w = (content_w / (cols as i32)).max(16);
                let cell_font = if *is_header { heading_font } else { body_font };
                let _sf = SelectGuard::select(hdc.0, HGDIOBJ(cell_font.0));
                unsafe {
                    SetTextColor(
                        hdc.0,
                        if *is_header { rgb(20, 30, 48) } else { rgb(48, 56, 68) },
                    );
                }

                for (col_idx, cell_text) in cells.iter().take(cols).enumerate() {
                    let cx0 = content_l + (col_idx as i32) * cell_w;
                    let cx1 = if col_idx + 1 == cols {
                        content_r
                    } else {
                        (cx0 + cell_w).min(content_r)
                    };
                    draw_line(hdc.0, cx0, draw_y, cx0, draw_y + row_h, grid_pen);
                    if !cell_text.is_empty() {
                        let mut crc = RECT {
                            left: cx0 + 4,
                            top: draw_y + 1,
                            right: (cx1 - 4).max(cx0 + 6),
                            bottom: draw_y + row_h - 1,
                        };
                        unsafe {
                            draw_text_w_nul_safe(
                                hdc.0,
                                cell_text,
                                &mut crc,
                                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                            );
                        }
                    }
                }
                draw_line(hdc.0, content_r, draw_y, content_r, draw_y + row_h, grid_pen);
            }
        }
        draw_y += bh;
    }

    // 6. 页脚分隔线与页码
    let footer_y = sheet_b - footer_h;
    draw_line(hdc.0, content_l, footer_y, content_r, footer_y, sep_pen);
    {
        let _sf = SelectGuard::select(hdc.0, HGDIOBJ(mono_font.0));
        unsafe {
            SetTextColor(hdc.0, rgb(110, 120, 136));
        }
        let total_pages = meta.page_count.max(1);
        let page_label = format!("Page {} / {}", page_index + 1, total_pages);
        let mut prc = RECT {
            left: content_l,
            top: footer_y + 3,
            right: content_r,
            bottom: sheet_b - 2,
        };
        unsafe {
            draw_text_w_nul_safe(
                hdc.0,
                &page_label,
                &mut prc,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
    }

    unsafe {
        let _ = GdiFlush();
    }

    // 7. 读取 32-bpp BGRA DIBSection 像素并强制设置不透明 Alpha = 255（GDI 绘制会清零 Alpha 字节）
    let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let raw_slice = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), byte_len) };
    let mut out_bytes = raw_slice.to_vec();
    for px in out_bytes.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    ImageBuf::from_vec(w, h, (w as usize) * 4, PixelFormat::Bgra8Straight, out_bytes)
}
