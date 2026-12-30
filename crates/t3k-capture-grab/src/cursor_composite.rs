//! 真实鼠标光标双背景 Alpha 精确提取与冻结帧永久合成器 (`cursor_composite.rs`)。
//!
//! 1:1 复刻 `main:src/capture/CursorOverlay.cpp` 的黑/白双 DIB 差值法：
//! - 分别向全黑 (`0x00000000`) 与全白 (`0x00FFFFFF`) 32-bit DIB 绘制 `DrawIconEx(..., DI_NORMAL)`；
//! - 精确还原含半透明阴影与 XOR 反色指针的真实 Alpha 通道与直通 RGB 像素；
//! - 按屏幕物理坐标 `(cursor_x - virtual_origin.0 - hotspot_x, cursor_y - virtual_origin.1 - hotspot_y)`
//!   叠加合成至冻结 BGRA8 画布（完全兼容负坐标副屏与越界裁剪）。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use t3k_graphics::{ImageBuf, PixelFormat};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetObjectW, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HCURSOR,
    ICONINFO,
};

const MAX_CURSOR_DIMENSION: i32 = 512;

/// 纯算法：将直通 BGRA8 光标位图按 Alpha 混合到目标冻结画布（支持负坐标原点与任意边界裁剪）。
///
/// 返回 `true` 表示至少有 1 个非透明光标像素成功叠加到画布内。
#[allow(clippy::too_many_arguments)]
pub fn blend_cursor_bgra_onto_canvas(
    canvas: &mut ImageBuf,
    virtual_origin: (i32, i32),
    cursor_bgra: &[u8],
    cursor_w: u32,
    cursor_h: u32,
    cursor_screen_pos: (i32, i32),
    hotspot: (i32, i32),
) -> bool {
    let cw = cursor_w as usize;
    let ch = cursor_h as usize;
    if cw == 0
        || ch == 0
        || canvas.width() == 0
        || canvas.height() == 0
        || cursor_bgra.len() < cw.saturating_mul(ch).saturating_mul(4)
    {
        return false;
    }
    let bpp = match canvas.format() {
        PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => 4usize,
        PixelFormat::Bgr8 => 3usize,
        PixelFormat::Gray8 => return false,
    };

    let dst_origin_x = cursor_screen_pos.0 - virtual_origin.0 - hotspot.0;
    let dst_origin_y = cursor_screen_pos.1 - virtual_origin.1 - hotspot.1;
    let canvas_w = canvas.width() as i32;
    let canvas_h = canvas.height() as i32;

    let mut blended_any = false;
    for y in 0..ch {
        let py = dst_origin_y + (y as i32);
        if py < 0 || py >= canvas_h {
            continue;
        }
        let drow = canvas.row_mut(py as u32);
        let srow = &cursor_bgra[y * cw * 4..(y + 1) * cw * 4];
        for x in 0..cw {
            let px = dst_origin_x + (x as i32);
            if px < 0 || px >= canvas_w {
                continue;
            }
            let sp = &srow[x * 4..x * 4 + 4];
            let alpha = sp[3] as u32;
            if alpha == 0 {
                continue;
            }
            let inv = 255u32 - alpha;
            let off = (px as usize) * bpp;
            drow[off] = ((sp[0] as u32 * alpha + drow[off] as u32 * inv + 127) / 255) as u8;
            drow[off + 1] =
                ((sp[1] as u32 * alpha + drow[off + 1] as u32 * inv + 127) / 255) as u8;
            drow[off + 2] =
                ((sp[2] as u32 * alpha + drow[off + 2] as u32 * inv + 127) / 255) as u8;
            if bpp == 4 {
                drow[off + 3] = 255;
            }
            blended_any = true;
        }
    }
    blended_any
}

struct DibSurface {
    dc: HDC,
    bmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u32,
}

impl DibSurface {
    fn new(width: i32, height: i32) -> Option<Self> {
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return None;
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
        let mut bits: *mut c_void = null_mut();
        let Ok(bmp) = (unsafe { CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            unsafe {
                let _ = DeleteDC(dc);
            }
            return None;
        };
        if bits.is_null() {
            unsafe {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
            }
            return None;
        }
        let old_obj = unsafe { SelectObject(dc, bmp.into()) };
        if old_obj.is_invalid() {
            unsafe {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
            }
            return None;
        }
        Some(Self {
            dc,
            bmp,
            old_obj,
            bits: bits as *mut u32,
        })
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old_obj);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

struct ExtractedCursor {
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    hotspot: (i32, i32),
}

fn extract_cursor_bgra(cursor: HCURSOR) -> Option<ExtractedCursor> {
    if cursor.is_invalid() || cursor.0.is_null() {
        return None;
    }
    let mut icon_info = ICONINFO::default();
    if unsafe { GetIconInfo(cursor.into(), &mut icon_info) }.is_err() {
        return None;
    }
    let mut bm = BITMAP::default();
    let have_bm = if !icon_info.hbmColor.is_invalid() {
        unsafe {
            GetObjectW(
                icon_info.hbmColor.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            ) == size_of::<BITMAP>() as i32
        }
    } else if !icon_info.hbmMask.is_invalid() {
        let ok = unsafe {
            GetObjectW(
                icon_info.hbmMask.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            ) == size_of::<BITMAP>() as i32
        };
        if ok {
            bm.bmHeight /= 2;
        }
        ok
    } else {
        false
    };

    unsafe {
        if !icon_info.hbmColor.is_invalid() {
            let _ = DeleteObject(icon_info.hbmColor.into());
        }
        if !icon_info.hbmMask.is_invalid() {
            let _ = DeleteObject(icon_info.hbmMask.into());
        }
    }

    if !have_bm
        || bm.bmWidth <= 0
        || bm.bmHeight <= 0
        || bm.bmWidth > MAX_CURSOR_DIMENSION
        || bm.bmHeight > MAX_CURSOR_DIMENSION
    {
        return None;
    }

    let w = bm.bmWidth;
    let h = bm.bmHeight;
    let black = DibSurface::new(w, h)?;
    let white = DibSurface::new(w, h)?;
    let pixel_count = (w as usize).checked_mul(h as usize)?;

    unsafe {
        let b_slice = std::slice::from_raw_parts_mut(black.bits, pixel_count);
        let w_slice = std::slice::from_raw_parts_mut(white.bits, pixel_count);
        b_slice.fill(0x0000_0000);
        w_slice.fill(0x00FF_FFFF);
        if DrawIconEx(black.dc, 0, 0, cursor.into(), w, h, 0, None, DI_NORMAL).is_err()
            || DrawIconEx(white.dc, 0, 0, cursor.into(), w, h, 0, None, DI_NORMAL).is_err()
        {
            return None;
        }
    }

    let b_slice = unsafe { std::slice::from_raw_parts(black.bits, pixel_count) };
    let w_slice = unsafe { std::slice::from_raw_parts(white.bits, pixel_count) };
    let mut bgra = vec![0u8; pixel_count * 4];

    for i in 0..pixel_count {
        let bp = b_slice[i];
        let wp = w_slice[i];
        let bb = (bp & 0xFF) as i32;
        let bg = ((bp >> 8) & 0xFF) as i32;
        let br = ((bp >> 16) & 0xFF) as i32;
        let db = ((wp & 0xFF) as i32) - bb;
        let dg = (((wp >> 8) & 0xFF) as i32) - bg;
        let dr = (((wp >> 16) & 0xFF) as i32) - br;
        let delta = db.max(dg).max(dr);
        let alpha = (255 - delta).clamp(0, 255);
        let dst = &mut bgra[i * 4..i * 4 + 4];
        dst[3] = alpha as u8;
        if alpha > 0 {
            dst[0] = ((bb * 255) / alpha).clamp(0, 255) as u8;
            dst[1] = ((bg * 255) / alpha).clamp(0, 255) as u8;
            dst[2] = ((br * 255) / alpha).clamp(0, 255) as u8;
        }
    }

    Some(ExtractedCursor {
        bgra,
        width: w as u32,
        height: h as u32,
        hotspot: (icon_info.xHotspot as i32, icon_info.yHotspot as i32),
    })
}

/// 采集当前真实系统鼠标指针并永久合成到冻结虚拟桌面底图（对齐 `CursorOverlay::applyPermanent`）。
pub fn composite_live_cursor_onto_bgra(
    canvas: &mut ImageBuf,
    virtual_origin: (i32, i32),
) -> bool {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut info) }.is_err() {
        return false;
    }
    if (info.flags.0 & CURSOR_SHOWING.0) == 0 {
        return false;
    }
    let Some(extracted) = extract_cursor_bgra(info.hCursor) else {
        return false;
    };
    blend_cursor_bgra_onto_canvas(
        canvas,
        virtual_origin,
        &extracted.bgra,
        extracted.width,
        extracted.height,
        (info.ptScreenPos.x, info.ptScreenPos.y),
        extracted.hotspot,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_alpha_blending_supports_negative_virtual_origin_and_edge_clipping() {
        // 负坐标虚拟桌面原点 (-1920, 0)，画布 100x100，纯黑底
        let mut canvas =
            ImageBuf::filled_bgra(100, 100, PixelFormat::Bgra8Straight, [0, 0, 0, 255]).unwrap();
        // 2x2 光标：左上全白不透明、右上半透明红、左下透明、右下全蓝不透明
        let cursor = [
            255, 255, 255, 255, // (0,0) white
            0, 0, 255, 128, // (1,0) 50% red
            0, 255, 0, 0, // (0,1) transparent
            255, 0, 0, 255, // (1,1) blue
        ];
        let ok = blend_cursor_bgra_onto_canvas(
            &mut canvas,
            (-1920, 0),
            &cursor,
            2,
            2,
            (-1910, 10),
            (1, 1),
        );
        assert!(ok);
        // hotspot (1,1) -> 左上角落在画布局部 (9, 9)
        assert_eq!(&canvas.row(9)[9 * 4..9 * 4 + 4], &[255, 255, 255, 255]);
        assert_eq!(&canvas.row(9)[10 * 4..10 * 4 + 4], &[0, 0, 128, 255]);
        assert_eq!(&canvas.row(10)[9 * 4..9 * 4 + 4], &[0, 0, 0, 255]);
        assert_eq!(&canvas.row(10)[10 * 4..10 * 4 + 4], &[255, 0, 0, 255]);
    }
}
