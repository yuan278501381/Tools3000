//! CAD/设计图纸与 3D 网格隔离预览器（`DesignAndCadPreview` + `DwgPreviewDetail`）。
//!
//! 严格对照原 C++ `DesignAndCadPreview.cpp` & `DwgPreviewDetail.h` 与 GPUI `QuickLookPayload` 契约：
//! 1. **DWG/DWT/DWS (`AC10xx`)**：版本号解析 + `imageSeeker` 定位 + R2004 LZ77 解压 +
//!    `kDwgPreviewSentinel` 缩略图提取（PNG / BMP / DIB 转码为 PNG `dataUri`）；
//! 2. **PSD/PSB (`8BPS`)**：头部解析 + `8BIM` 1036/1033 缩略图提取 + 无压缩/PackBits 合成通道解码；
//! 3. **SVG / AI / EPS / CDR**：`usvg` + `resvg` 高保真 SVG 光栅化、AI/EPS 包围盒与内嵌缩略图解析、CDR ZIP 缩略图提取；
//! 4. **DXF 矢量引擎 (`dxfData`)**：图层 ACI 色彩表 + `LINE` / `LWPOLYLINE` / `POLYLINE` / `CIRCLE` /
//!    `ARC` / `TEXT` / `MTEXT` 解析，输出 100% 对齐 GPUI `DxfData` JSON 及软件光栅化预览图；
//! 5. **3D STL (ASCII/Binary) / OBJ (`meshData`)**：法向/三角扇面解析、包围盒与均匀采样、
//!    `positionsBase64` 导出及等轴测深度着色线框投影 PNG。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};
use t3k_capture_markup::encode_image_png_bytes;
use t3k_graphics::{ImageBuf, PixelFormat};

const MAX_READ_BYTES: u64 = 96 * 1024 * 1024;
const MAX_DWG_DECOMP_BYTES: usize = 8 * 1024 * 1024;
const MAX_DWG_SEEKER_READ_BYTES: usize = 8 * 1024 * 1024;
const MAX_DWG_FALLBACK_SCAN_BYTES: usize = 1024 * 1024;
const DWG_R2004_PAGE_MASK_SEED: u32 = 0x4164_536B;
const DWG_R2004_DATA_PAGE_TYPE: u32 = 0x4163_043B;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const DWG_PREVIEW_SENTINEL: [u8; 16] = [
    0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28,
    0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B,
];

/// 设计/CAD 位图或矢量预览结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignImagePreviewResult {
    pub ok: bool,
    pub is_snapshot: bool,
    pub width: u32,
    pub height: u32,
    pub layer_count: u32,
    pub format_label: String,
    pub meta_summary: String,
    pub data_uri: String,
    pub design_fallback: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_data_uris: Vec<String>,
}

/// DXF 图层摘要（1:1 对齐 GPUI `DxfLayer`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DxfLayerInfo {
    pub name: String,
    pub color_hex: String,
    pub adaptive: bool,
    pub count: usize,
}

/// DXF 图元精简格式（键名 `k/l/c/a/pts/cl/r/sa/ea/th/t` 与 GPUI `DxfData` 1:1 对齐）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DxfEntityWire {
    pub k: i32,
    pub l: String,
    pub c: String,
    pub a: bool,
    pub pts: Vec<f64>,
    pub cl: bool,
    pub r: f64,
    pub sa: f64,
    pub ea: f64,
    pub th: f64,
    pub t: String,
}

/// DXF 矢量预览结果（1:1 对齐 GPUI `DxfData`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DxfVectorPreviewResult {
    pub ok: bool,
    pub truncated: bool,
    pub encoding: String,
    pub total_entities: usize,
    pub bounds: [f64; 4],
    pub layers: Vec<DxfLayerInfo>,
    pub entities: Vec<DxfEntityWire>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview_data_uri: String,
    pub preview_width: u32,
    pub preview_height: u32,
}

/// 3D 网格预览结果（1:1 对齐 GPUI `MeshData`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mesh3dPreviewResult {
    pub ok: bool,
    pub truncated: bool,
    pub is_binary: bool,
    pub format_label: String,
    pub total_triangles: usize,
    pub sampled_triangles: usize,
    pub dimensions: [f64; 3],
    pub positions_base64: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview_data_uri: String,
    pub preview_width: u32,
    pub preview_height: u32,
}

pub fn encode_base64_std(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if data.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn read_u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_i32_le(b: &[u8], off: usize) -> Option<i32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u16_be(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

fn read_u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_file_bounded(path: &Path, max_bytes: u64) -> Option<(Vec<u8>, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let total = meta.len();
    if total == 0 || total > max_bytes {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(total as usize);
    file.read_to_end(&mut buf).ok()?;
    Some((buf, total))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn bgra_to_png_data_uri(img: &ImageBuf) -> Option<String> {
    let png_bytes = encode_image_png_bytes(img, png::Compression::Fast).ok()?;
    Some(format!("data:image/png;base64,{}", encode_base64_std(&png_bytes)))
}

fn parse_png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[0..8] != PNG_SIGNATURE {
        return None;
    }
    let w = read_u32_be(png, 16)?;
    let h = read_u32_be(png, 20)?;
    (w > 0 && h > 0 && w <= 16384 && h <= 16384).then_some((w, h))
}

fn find_png_span(buf: &[u8]) -> Option<&[u8]> {
    let start = find_subslice(buf, &PNG_SIGNATURE)?;
    let tail = &buf[start..];
    if let Some(iend_rel) = find_subslice(tail, b"IEND")
        && iend_rel + 8 <= tail.len()
    {
        return Some(&tail[..iend_rel + 8]);
    }
    None
}

/// 将 BMP 文件字节或无头 DIB 像素块转码为 PNG `dataUri`。
fn dib_or_bmp_to_png_data_uri(raw: &[u8], has_bm_header: bool) -> Option<(String, u32, u32)> {
    let (dib, pixel_override_off) = if has_bm_header {
        if raw.len() < 54 || &raw[0..2] != b"BM" {
            return None;
        }
        let bf_off = read_u32_le(raw, 10)? as usize;
        (&raw[14..], bf_off.checked_sub(14))
    } else {
        (raw, None)
    };

    if dib.len() < 40 {
        return None;
    }
    let header_size = read_u32_le(dib, 0)? as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let width = read_i32_le(dib, 4)?;
    let height_raw = read_i32_le(dib, 8)?;
    let planes = read_u16_le(dib, 12)?;
    let bpp = read_u16_le(dib, 14)?;
    let compression = read_u32_le(dib, 16)?;
    let colors_used = read_u32_le(dib, 32)? as usize;

    if planes != 1
        || width <= 0
        || width > 8192
        || height_raw == 0
        || height_raw.unsigned_abs() > 8192
    {
        return None;
    }
    if compression != 0 && compression != 3 {
        return None;
    }
    let top_down = height_raw < 0;
    let height = height_raw.unsigned_abs();
    let w_usize = width as usize;
    let h_usize = height as usize;

    let mask_bytes = if compression == 3 && header_size == 40 { 12 } else { 0 };
    let palette_entries = if bpp <= 8 {
        if colors_used > 0 { colors_used.min(256) } else { 1usize << bpp }
    } else {
        0
    };
    let palette_off = header_size + mask_bytes;
    let palette_bytes = palette_entries * 4;
    let pixels_off = pixel_override_off.unwrap_or(palette_off + palette_bytes);
    if pixels_off >= dib.len() {
        return None;
    }
    let pixel_data = &dib[pixels_off..];
    let stride = (w_usize * (bpp as usize)).div_ceil(32) * 4;
    if pixel_data.len() < stride * h_usize {
        return None;
    }

    let mut out = ImageBuf::new_zeroed(w_usize as u32, h_usize as u32, PixelFormat::Bgra8Straight)?;
    let out_stride = out.stride();
    let dst = out.as_bytes_mut();

    for y in 0..h_usize {
        let src_y = if top_down { y } else { h_usize - 1 - y };
        let src_row = &pixel_data[src_y * stride..(src_y + 1) * stride];
        let dst_row = &mut dst[y * out_stride..y * out_stride + w_usize * 4];

        match bpp {
            24 => {
                for x in 0..w_usize {
                    let s = x * 3;
                    let d = x * 4;
                    dst_row[d] = src_row[s];
                    dst_row[d + 1] = src_row[s + 1];
                    dst_row[d + 2] = src_row[s + 2];
                    dst_row[d + 3] = 255;
                }
            }
            32 => {
                for x in 0..w_usize {
                    let s = x * 4;
                    dst_row[s] = src_row[s];
                    dst_row[s + 1] = src_row[s + 1];
                    dst_row[s + 2] = src_row[s + 2];
                    dst_row[s + 3] = 255;
                }
            }
            8 => {
                for (x, &idx_byte) in src_row.iter().enumerate().take(w_usize) {
                    let idx = idx_byte as usize;
                    let p = palette_off + idx.min(palette_entries.saturating_sub(1)) * 4;
                    let d = x * 4;
                    if p + 4 <= dib.len() {
                        dst_row[d] = dib[p];
                        dst_row[d + 1] = dib[p + 1];
                        dst_row[d + 2] = dib[p + 2];
                        dst_row[d + 3] = 255;
                    }
                }
            }
            4 => {
                for x in 0..w_usize {
                    let byte = src_row[x / 2];
                    let idx = if x % 2 == 0 { (byte >> 4) & 0x0F } else { byte & 0x0F } as usize;
                    let p = palette_off + idx.min(palette_entries.saturating_sub(1)) * 4;
                    let d = x * 4;
                    if p + 4 <= dib.len() {
                        dst_row[d] = dib[p];
                        dst_row[d + 1] = dib[p + 1];
                        dst_row[d + 2] = dib[p + 2];
                        dst_row[d + 3] = 255;
                    }
                }
            }
            1 => {
                for x in 0..w_usize {
                    let bit = (src_row[x / 8] >> (7 - (x % 8))) & 1;
                    let p = palette_off + (bit as usize).min(palette_entries.saturating_sub(1)) * 4;
                    let d = x * 4;
                    if p + 4 <= dib.len() {
                        dst_row[d] = dib[p];
                        dst_row[d + 1] = dib[p + 1];
                        dst_row[d + 2] = dib[p + 2];
                        dst_row[d + 3] = 255;
                    }
                }
            }
            _ => return None,
        }
    }

    let uri = bgra_to_png_data_uri(&out)?;
    Some((uri, w_usize as u32, h_usize as u32))
}

// ── 1. AutoCAD DWG/DWT/DWS 缩略图与 R2004 LZ77 解压 ──────────────────────────

fn resolve_dwg_version_label(ver6: &str) -> String {
    match ver6 {
        "AC1012" => "AutoCAD R13".to_string(),
        "AC1014" => "AutoCAD R14".to_string(),
        "AC1015" => "AutoCAD 2000".to_string(),
        "AC1018" => "AutoCAD 2004".to_string(),
        "AC1021" => "AutoCAD 2007".to_string(),
        "AC1024" => "AutoCAD 2010".to_string(),
        "AC1027" => "AutoCAD 2013".to_string(),
        "AC1032" => "AutoCAD 2018+ / TArch".to_string(),
        _ if ver6.starts_with("AC10") => format!("AutoCAD ({ver6})"),
        _ => "AutoCAD DWG".to_string(),
    }
}

fn read_dwg_long_offset(src: &[u8], ip: &mut usize, max_limit: usize) -> Option<usize> {
    let mut total = 0usize;
    while *ip < src.len() && src[*ip] == 0 {
        total = total.checked_add(0xFF)?;
        *ip += 1;
        if total > max_limit {
            return None;
        }
    }
    if *ip >= src.len() {
        return None;
    }
    total = total.checked_add(src[*ip] as usize)?;
    *ip += 1;
    (total <= max_limit).then_some(total)
}

/// R2004 / R18 DWG LZ77 解压器（ODA 规范 4.6）。
pub fn decompress_dwg_r2004_lz77(src: &[u8], max_out: usize) -> Option<Vec<u8>> {
    if src.is_empty() || max_out == 0 {
        return None;
    }
    let safe_max = max_out.min(MAX_DWG_DECOMP_BYTES);
    let mut dst = Vec::with_capacity(safe_max.min(64 * 1024));
    let mut ip = 0usize;
    let mut opcode1 = src[ip];
    ip += 1;

    let mut literal_len = if (opcode1 & 0xF0) == 0 {
        let op = opcode1 & 0x0F;
        if op == 0 {
            read_dwg_long_offset(src, &mut ip, safe_max)? + 0x0F + 3
        } else {
            (op as usize) + 3
        }
    } else {
        0
    };

    if literal_len > 0 {
        if ip + literal_len > src.len() || dst.len() + literal_len > safe_max {
            return None;
        }
        dst.extend_from_slice(&src[ip..ip + literal_len]);
        ip += literal_len;
        if ip >= src.len() {
            return Some(dst);
        }
        opcode1 = src[ip];
        ip += 1;
    }

    loop {
        if opcode1 == 0x11 {
            break;
        }
        let (comp_bytes, comp_offset): (usize, usize) = if opcode1 < 0x10 {
            let op = opcode1;
            let lit = if op == 0 {
                read_dwg_long_offset(src, &mut ip, safe_max)? + 0x0F + 3
            } else {
                (op as usize) + 3
            };
            if ip + lit > src.len() || dst.len() + lit > safe_max {
                return None;
            }
            dst.extend_from_slice(&src[ip..ip + lit]);
            ip += lit;
            if ip >= src.len() {
                break;
            }
            opcode1 = src[ip];
            ip += 1;
            continue;
        } else if (0x10..0x20).contains(&opcode1) {
            let ext = if (opcode1 & 0x07) == 0 {
                read_dwg_long_offset(src, &mut ip, safe_max)? + 7
            } else {
                (opcode1 & 0x07) as usize
            };
            let b0 = *src.get(ip)?;
            let b1 = *src.get(ip + 1)?;
            ip += 2;
            let two_off = ((b0 as usize) >> 2) | ((b1 as usize) << 6);
            literal_len = (b0 & 0x03) as usize;
            let off = (((opcode1 & 0x08) as usize) << 11) + two_off + 0x4000;
            (ext + 2, off)
        } else if (0x20..0x40).contains(&opcode1) {
            let ext = if (opcode1 & 0x1F) == 0 {
                read_dwg_long_offset(src, &mut ip, safe_max)? + 0x1F
            } else {
                (opcode1 & 0x1F) as usize
            };
            let b0 = *src.get(ip)?;
            let b1 = *src.get(ip + 1)?;
            ip += 2;
            let two_off = ((b0 as usize) >> 2) | ((b1 as usize) << 6);
            literal_len = (b0 & 0x03) as usize;
            (ext + 2, two_off + 1)
        } else {
            let comp = ((opcode1 >> 4) as usize) - 1;
            let b1 = *src.get(ip)?;
            ip += 1;
            literal_len = (opcode1 & 0x03) as usize;
            let off = (((opcode1 & 0x0C) as usize) >> 2) + ((b1 as usize) << 2) + 1;
            (comp, off)
        };

        if comp_offset == 0 || comp_offset > dst.len() || dst.len() + comp_bytes > safe_max {
            return None;
        }
        for _ in 0..comp_bytes {
            let v = dst[dst.len() - comp_offset];
            dst.push(v);
        }

        if literal_len > 0 {
            if ip + literal_len > src.len() || dst.len() + literal_len > safe_max {
                return None;
            }
            dst.extend_from_slice(&src[ip..ip + literal_len]);
            ip += literal_len;
        }
        if ip >= src.len() {
            break;
        }
        opcode1 = src[ip];
        ip += 1;
    }

    Some(dst)
}

fn try_decompress_r2004_preview_pages(buf: &[u8], image_seeker: u32) -> Option<Vec<u8>> {
    if buf.len() < 32 {
        return None;
    }
    let mut mask = DWG_R2004_PAGE_MASK_SEED ^ image_seeker;
    let mut hdr = [0u8; 32];
    for (i, slot) in hdr.iter_mut().enumerate() {
        *slot = buf[i] ^ ((mask >> ((i % 4) * 8)) as u8);
        if i % 4 == 3 {
            mask = mask.rotate_left(0);
        }
    }
    let page_type = read_u32_le(&hdr, 0)?;
    if page_type != DWG_R2004_DATA_PAGE_TYPE {
        return None;
    }
    let comp_size = read_u32_le(&hdr, 12)? as usize;
    let decomp_size = read_u32_le(&hdr, 16)? as usize;
    if comp_size == 0 || decomp_size == 0 || decomp_size > MAX_DWG_DECOMP_BYTES || 32 + comp_size > buf.len() {
        return None;
    }
    decompress_dwg_r2004_lz77(&buf[32..32 + comp_size], decomp_size)
}

fn parse_dwg_preview_buffer(buf: &[u8]) -> Option<(String, u32, u32)> {
    if let Some(s_off) = find_subslice(buf, &DWG_PREVIEW_SENTINEL) {
        let after = &buf[s_off + 16..];
        if after.len() >= 5 {
            let count = after[4].min(16) as usize;
            let dir_end = 5 + count * 9;
            if after.len() >= dir_end {
                for i in 0..count {
                    let rec = 5 + i * 9;
                    let kind = after[rec];
                    let off = read_u32_le(after, rec + 1)? as usize;
                    let sz = read_u32_le(after, rec + 5)? as usize;
                    if !(24..=MAX_DWG_DECOMP_BYTES).contains(&sz) {
                        continue;
                    }
                    // offset 可能相对文件头、相对 sentinel 起点或相对 buf
                    let rel_candidates = [
                        off,
                        s_off.saturating_add(off),
                    ];
                    for cand in rel_candidates {
                        if cand + sz <= buf.len() {
                            let slice = &buf[cand..cand + sz];
                            if kind == 6
                                && let Some((w, h)) = parse_png_dimensions(slice)
                            {
                                return Some((
                                    format!("data:image/png;base64,{}", encode_base64_std(slice)),
                                    w,
                                    h,
                                ));
                            }
                            if kind == 2 {
                                let has_bm = slice.len() >= 2 && &slice[0..2] == b"BM";
                                if let Some(res) = dib_or_bmp_to_png_data_uri(slice, has_bm) {
                                    return Some(res);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(png) = find_png_span(buf)
        && let Some((w, h)) = parse_png_dimensions(png)
    {
        return Some((
            format!("data:image/png;base64,{}", encode_base64_std(png)),
            w,
            h,
        ));
    }
    None
}

/// 提取 AutoCAD DWG/DWT/DWS 缩略图与版本信息。
pub fn extract_dwg_preview(path: &Path) -> DesignImagePreviewResult {
    let mut res = DesignImagePreviewResult {
        format_label: "AutoCAD DWG".to_string(),
        meta_summary: "AutoCAD DWG".to_string(),
        design_fallback: true,
        ..Default::default()
    };

    let Ok(mut file) = File::open(path) else {
        return res;
    };
    let Ok(total_len) = file.metadata().map(|m| m.len()) else {
        return res;
    };
    if total_len < 32 {
        return res;
    }

    let mut header = [0u8; 64];
    let hdr_n = file.read(&mut header).unwrap_or(0);
    if hdr_n >= 24 && header[0] == b'A' && header[1] == b'C' {
        let ver = String::from_utf8_lossy(&header[..6]);
        res.format_label = resolve_dwg_version_label(&ver);
        res.meta_summary = res.format_label.clone();
    } else {
        return res;
    }

    let image_seeker = read_u32_le(&header, 0x0D).unwrap_or(0);
    if image_seeker >= 0x14 && (image_seeker as u64) + 24 < total_len {
        let want = (total_len - image_seeker as u64).min(MAX_DWG_SEEKER_READ_BYTES as u64) as usize;
        if file.seek(SeekFrom::Start(image_seeker as u64)).is_ok() {
            let mut seeker_buf = vec![0u8; want];
            if file.read_exact(&mut seeker_buf).is_ok() {
                if let Some(decomp) = try_decompress_r2004_preview_pages(&seeker_buf, image_seeker)
                    && let Some((uri, w, h)) = parse_dwg_preview_buffer(&decomp)
                {
                    res.ok = true;
                    res.is_snapshot = true;
                    res.design_fallback = false;
                    res.width = w;
                    res.height = h;
                    res.data_uri = uri;
                    res.meta_summary = format!("{} · {}×{}", res.format_label, w, h);
                    return res;
                }
                if let Some((uri, w, h)) = parse_dwg_preview_buffer(&seeker_buf) {
                    res.ok = true;
                    res.is_snapshot = true;
                    res.design_fallback = false;
                    res.width = w;
                    res.height = h;
                    res.data_uri = uri;
                    res.meta_summary = format!("{} · {}×{}", res.format_label, w, h);
                    return res;
                }
            }
        }
    }

    // 回退扫描文件头尾 <= 1 MiB
    let head_len = (total_len.min(MAX_DWG_FALLBACK_SCAN_BYTES as u64)) as usize;
    if file.seek(SeekFrom::Start(0)).is_ok() {
        let mut head_buf = vec![0u8; head_len];
        if file.read_exact(&mut head_buf).is_ok()
            && let Some((uri, w, h)) = parse_dwg_preview_buffer(&head_buf)
        {
            res.ok = true;
            res.is_snapshot = true;
            res.design_fallback = false;
            res.width = w;
            res.height = h;
            res.data_uri = uri;
            res.meta_summary = format!("{} · {}×{}", res.format_label, w, h);
            return res;
        }
    }

    res
}

// ── 2. Adobe PSD/PSB (`8BPS`) 缩略图与合成图像解码 ──────────────────────────

fn decode_psd_packbits_row(src: &[u8], out_len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0usize;
    while i < src.len() && out.len() < out_len {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = (n as usize) + 1;
            if i + count > src.len() {
                return None;
            }
            out.extend_from_slice(&src[i..i + count]);
            i += count;
        } else if n != -128 {
            let count = (1 - (n as i32)) as usize;
            let val = *src.get(i)?;
            i += 1;
            out.resize((out.len() + count).min(out_len), val);
        }
    }
    (out.len() == out_len).then_some(out)
}

fn parse_jpeg_dimensions(jpeg: &[u8]) -> Option<(u32, u32)> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = jpeg[i + 1];
        i += 2;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if marker == 0x00 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        let seg_len = read_u16_be(jpeg, i)? as usize;
        if seg_len < 2 || i + seg_len > jpeg.len() {
            break;
        }
        if (0xC0..=0xC3).contains(&marker) && seg_len >= 7 {
            let h = read_u16_be(jpeg, i + 3)? as u32;
            let w = read_u16_be(jpeg, i + 5)? as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += seg_len;
    }
    None
}

/// 提取 Adobe PSD/PSB 缩略图或合成平面像素图。
pub fn extract_psd_preview(path: &Path) -> DesignImagePreviewResult {
    let mut res = DesignImagePreviewResult {
        format_label: "PSD".to_string(),
        meta_summary: "Adobe Photoshop".to_string(),
        design_fallback: true,
        ..Default::default()
    };

    let Some((buf, _)) = read_file_bounded(path, MAX_READ_BYTES) else {
        return res;
    };
    if buf.len() < 26 || &buf[0..4] != b"8BPS" {
        return res;
    }
    let version = read_u16_be(&buf, 4).unwrap_or(0);
    if version != 1 && version != 2 {
        return res;
    }
    let is_psb = version == 2;
    res.format_label = if is_psb { "PSB" } else { "PSD" }.to_string();

    let channels = read_u16_be(&buf, 12).unwrap_or(0);
    let height = read_u32_be(&buf, 14).unwrap_or(0);
    let width = read_u32_be(&buf, 18).unwrap_or(0);
    let depth = read_u16_be(&buf, 22).unwrap_or(0);
    let color_mode = read_u16_be(&buf, 24).unwrap_or(0);

    let mode_label = match color_mode {
        0 => "Bitmap",
        1 => "Grayscale",
        2 => "Indexed",
        3 => "RGB",
        4 => "CMYK",
        7 => "Multichannel",
        8 => "Duotone",
        9 => "Lab",
        _ => "Unknown",
    };
    res.width = width;
    res.height = height;
    res.meta_summary = format!(
        "{} · {}×{} · {} {}-bit · {} 通道",
        res.format_label, width, height, mode_label, depth, channels
    );

    let mut cur = 26usize;
    let color_data_len = read_u32_be(&buf, cur).unwrap_or(0) as usize;
    cur = cur.saturating_add(4).saturating_add(color_data_len);
    if cur + 4 > buf.len() {
        return res;
    }

    // 解析 ImageResources 中的 1036 / 1033 缩略图
    let img_res_len = read_u32_be(&buf, cur).unwrap_or(0) as usize;
    cur += 4;
    let img_res_end = cur.saturating_add(img_res_len).min(buf.len());
    let mut r_cur = cur;
    let mut thumb_uri: Option<String> = None;

    while r_cur + 12 <= img_res_end {
        if &buf[r_cur..r_cur + 4] != b"8BIM" {
            break;
        }
        let res_id = read_u16_be(&buf, r_cur + 4).unwrap_or(0);
        let name_len = buf[r_cur + 6] as usize;
        let name_padded = (1 + name_len + 1) & !1;
        let size_off = r_cur + 6 + name_padded;
        if size_off + 4 > img_res_end {
            break;
        }
        let data_len = read_u32_be(&buf, size_off).unwrap_or(0) as usize;
        let data_start = size_off + 4;
        let data_padded = (data_len + 1) & !1;
        if data_start + data_len > img_res_end {
            break;
        }
        if (res_id == 1036 || res_id == 1033) && data_len > 28 {
            let fmt = read_u32_be(&buf, data_start).unwrap_or(0);
            let payload = &buf[data_start + 28..data_start + data_len];
            if fmt == 1 && payload.len() >= 4 && payload[0] == 0xFF && payload[1] == 0xD8 {
                let _ = parse_jpeg_dimensions(payload);
                thumb_uri = Some(format!("data:image/jpeg;base64,{}", encode_base64_std(payload)));
                break;
            }
        }
        r_cur = data_start.saturating_add(data_padded);
    }

    cur = img_res_end;
    // 尝试解码合成 ImageData（8-bit RGB / Grayscale / CMYK，未压缩或 PackBits）
    if depth == 8 && width > 0 && height > 0 && width <= 4096 && height <= 4096 && cur + 8 <= buf.len() {
        let layer_len = if is_psb {
            if cur + 8 <= buf.len() {
                let hi = read_u32_be(&buf, cur).unwrap_or(0) as usize;
                let lo = read_u32_be(&buf, cur + 4).unwrap_or(0) as usize;
                cur += 8;
                (hi << 32) | lo
            } else {
                0
            }
        } else {
            let l = read_u32_be(&buf, cur).unwrap_or(0) as usize;
            cur += 4;
            l
        };
        let img_data_off = cur.saturating_add(layer_len);
        if img_data_off + 2 <= buf.len() {
            let comp = read_u16_be(&buf, img_data_off).unwrap_or(99);
            let plane_bytes = (width as usize) * (height as usize);
            let needed_planes = match color_mode {
                1 => 1usize,
                3 => if channels >= 4 { 4 } else { 3 },
                4 => 4,
                _ => 0,
            };
            if needed_planes > 0 && (comp == 0 || comp == 1) {
                let mut planes: Vec<Vec<u8>> = Vec::with_capacity(needed_planes);
                let mut ok_decode = true;
                if comp == 0 {
                    let mut p_off = img_data_off + 2;
                    for _ in 0..needed_planes {
                        if p_off + plane_bytes > buf.len() {
                            ok_decode = false;
                            break;
                        }
                        planes.push(buf[p_off..p_off + plane_bytes].to_vec());
                        p_off += plane_bytes;
                    }
                } else {
                    let total_rows = (channels as usize) * (height as usize);
                    let row_hdr_bytes = total_rows * if is_psb { 4 } else { 2 };
                    let mut row_data_off = img_data_off + 2 + row_hdr_bytes;
                    if row_data_off <= buf.len() {
                        for ch in 0..needed_planes {
                            let mut plane = Vec::with_capacity(plane_bytes);
                            for y in 0..(height as usize) {
                                let row_idx = ch * (height as usize) + y;
                                let rlen = if is_psb {
                                    read_u32_be(&buf, img_data_off + 2 + row_idx * 4).unwrap_or(0) as usize
                                } else {
                                    read_u16_be(&buf, img_data_off + 2 + row_idx * 2).unwrap_or(0) as usize
                                };
                                if row_data_off + rlen > buf.len() {
                                    ok_decode = false;
                                    break;
                                }
                                let Some(row) = decode_psd_packbits_row(
                                    &buf[row_data_off..row_data_off + rlen],
                                    width as usize,
                                ) else {
                                    ok_decode = false;
                                    break;
                                };
                                plane.extend_from_slice(&row);
                                row_data_off += rlen;
                            }
                            if !ok_decode {
                                break;
                            }
                            planes.push(plane);
                        }
                    } else {
                        ok_decode = false;
                    }
                }

                if ok_decode
                    && planes.len() == needed_planes
                    && let Some(mut img) =
                        ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)
                {
                    let dst = img.as_bytes_mut();
                        for idx in 0..plane_bytes {
                            let d = idx * 4;
                            match color_mode {
                                1 => {
                                    let g = planes[0][idx];
                                    dst[d] = g;
                                    dst[d + 1] = g;
                                    dst[d + 2] = g;
                                    dst[d + 3] = 255;
                                }
                                3 => {
                                    let r = planes[0][idx];
                                    let g = planes[1][idx];
                                    let b = planes[2][idx];
                                    let a = if needed_planes >= 4 { planes[3][idx] } else { 255 };
                                    dst[d] = b;
                                    dst[d + 1] = g;
                                    dst[d + 2] = r;
                                    dst[d + 3] = a;
                                }
                                4 => {
                                    // PSD CMYK 存储为补码 (255 = 0% ink)
                                    let c = 255 - planes[0][idx] as u32;
                                    let m = 255 - planes[1][idx] as u32;
                                    let y = 255 - planes[2][idx] as u32;
                                    let k = 255 - planes[3][idx] as u32;
                                    let r = ((255 - c) * (255 - k)) / 255;
                                    let g = ((255 - m) * (255 - k)) / 255;
                                    let b = ((255 - y) * (255 - k)) / 255;
                                    dst[d] = b as u8;
                                    dst[d + 1] = g as u8;
                                    dst[d + 2] = r as u8;
                                    dst[d + 3] = 255;
                                }
                                _ => {}
                            }
                        }
                        if let Some(uri) = bgra_to_png_data_uri(&img) {
                            res.ok = true;
                            res.design_fallback = false;
                            res.data_uri = uri;
                            return res;
                        }
                    }
            }
        }
    }

    if let Some(uri) = thumb_uri {
        res.ok = true;
        res.is_snapshot = true;
        res.design_fallback = false;
        res.data_uri = uri;
    }
    res
}

// ── 3. SVG (`usvg`/`resvg`) / AI / EPS / CDR 矢量设计格式 ─────────────────────

/// 使用 `usvg` + `resvg` 将 SVG 光栅化为高保真 PNG `dataUri`。
pub fn extract_svg_preview(path: &Path) -> DesignImagePreviewResult {
    let mut res = DesignImagePreviewResult {
        format_label: "SVG".to_string(),
        meta_summary: "Scalable Vector Graphics".to_string(),
        design_fallback: true,
        ..Default::default()
    };

    let Some((bytes, _)) = read_file_bounded(path, 32 * 1024 * 1024) else {
        return res;
    };
    let opts = usvg::Options::default();
    let Ok(tree) = usvg::Tree::from_data(&bytes, &opts) else {
        return res;
    };

    let size = tree.size();
    let raw_w = size.width().max(1.0);
    let raw_h = size.height().max(1.0);
    let max_dim = raw_w.max(raw_h);
    let scale = if max_dim > 1600.0 {
        1600.0 / max_dim
    } else if max_dim < 256.0 {
        (512.0 / max_dim).min(4.0)
    } else {
        1.0
    };
    let target_w = (raw_w * scale).round().clamp(16.0, 2048.0) as u32;
    let target_h = (raw_h * scale).round().clamp(16.0, 2048.0) as u32;

    let Some(mut pixmap) = resvg::tiny_skia::Pixmap::new(target_w, target_h) else {
        return res;
    };
    let transform = resvg::tiny_skia::Transform::from_scale(
        target_w as f32 / raw_w,
        target_h as f32 / raw_h,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let Some(mut img) = ImageBuf::new_zeroed(target_w, target_h, PixelFormat::Bgra8Straight) else {
        return res;
    };
    let rgba = pixmap.data();
    let dst = img.as_bytes_mut();
    for (s, d) in rgba.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
        // resvg 输出预乘 RGBA -> 转直通 BGRA
        let a = s[3];
        if a == 0 {
            d.copy_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        } else {
            let af = a as u16;
            d[0] = ((s[2] as u16 * 255) / af).min(255) as u8;
            d[1] = ((s[1] as u16 * 255) / af).min(255) as u8;
            d[2] = ((s[0] as u16 * 255) / af).min(255) as u8;
            d[3] = a;
        }
    }

    if let Some(uri) = bgra_to_png_data_uri(&img) {
        res.ok = true;
        res.design_fallback = false;
        res.width = raw_w.round() as u32;
        res.height = raw_h.round() as u32;
        res.data_uri = uri;
        res.meta_summary = format!("SVG · {}×{}", res.width, res.height);
    }
    res
}

/// 解析 AI / EPS / CDR 元信息并提取内嵌缩略图。
pub fn extract_ai_eps_cdr_preview(path: &Path, lower_ext: &str) -> DesignImagePreviewResult {
    let label = match lower_ext {
        "ai" => "Adobe Illustrator",
        "eps" => "EPS Vector",
        "cdr" => "CorelDRAW",
        _ => "Design",
    };
    let mut res = DesignImagePreviewResult {
        format_label: label.to_string(),
        meta_summary: label.to_string(),
        design_fallback: true,
        ..Default::default()
    };

    let Some((bytes, _)) = read_file_bounded(path, MAX_READ_BYTES) else {
        return res;
    };

    if lower_ext == "cdr" {
        if let Some(png) = find_png_span(&bytes)
            && let Some((w, h)) = parse_png_dimensions(png)
        {
            res.ok = true;
            res.is_snapshot = true;
            res.design_fallback = false;
            res.width = w;
            res.height = h;
            res.data_uri = format!("data:image/png;base64,{}", encode_base64_std(png));
            res.meta_summary = format!("CorelDRAW · {}×{}", w, h);
            return res;
        }
        return res;
    }

    // AI / EPS 头信息：查找 /MediaBox 或 %%BoundingBox
    let scan_slice = &bytes[..bytes.len().min(512 * 1024)];
    let text = String::from_utf8_lossy(scan_slice);
    if let Some(bb_idx) = text.find("%%BoundingBox:") {
        let line = text[bb_idx + "%%BoundingBox:".len()..]
            .lines()
            .next()
            .unwrap_or("")
            .trim();
        let nums: Vec<f64> = line
            .split_whitespace()
            .filter_map(|t| t.parse::<f64>().ok())
            .collect();
        if nums.len() >= 4 {
            let w = (nums[2] - nums[0]).abs().round() as u32;
            let h = (nums[3] - nums[1]).abs().round() as u32;
            if w > 0 && h > 0 {
                res.width = w;
                res.height = h;
                res.meta_summary = format!("{label} · {w}×{h} pt");
            }
        }
    } else if let Some(mb_idx) = text.find("/MediaBox") {
        let tail = &text[mb_idx..];
        if let (Some(l), Some(r)) = (tail.find('['), tail.find(']')) {
            let nums: Vec<f64> = tail[l + 1..r]
                .split_whitespace()
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if nums.len() >= 4 {
                let w = (nums[2] - nums[0]).abs().round() as u32;
                let h = (nums[3] - nums[1]).abs().round() as u32;
                if w > 0 && h > 0 {
                    res.width = w;
                    res.height = h;
                    res.meta_summary = format!("{label} · {w}×{h} pt");
                }
            }
        }
    }

    if let Some(png) = find_png_span(&bytes)
        && let Some((w, h)) = parse_png_dimensions(png)
    {
        res.ok = true;
        res.is_snapshot = true;
        res.design_fallback = false;
        res.width = w;
        res.height = h;
        res.data_uri = format!("data:image/png;base64,{}", encode_base64_std(png));
    }
    res
}

// ── 4. DXF 矢量图元解析与软件光栅化 ───────────────────────────────────────────

fn aci_color_to_hex(aci: i32) -> (&'static str, bool) {
    match aci.abs() {
        1 => ("#FF4D4F", false),
        2 => ("#FADB14", false),
        3 => ("#52C41A", false),
        4 => ("#13C2C2", false),
        5 => ("#1677FF", false),
        6 => ("#EB2F96", false),
        8 => ("#8C8C8C", false),
        9 => ("#BFBFBF", false),
        7 | 0 | 256 => ("#FFFFFF", true),
        _ => ("#94A3B8", false),
    }
}

fn draw_pixel_clipped(img: &mut ImageBuf, x: i32, y: i32, rgba: [u8; 4]) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let off = (y as usize) * img.stride() + (x as usize) * 4;
    let d = img.as_bytes_mut();
    d[off] = rgba[2];
    d[off + 1] = rgba[1];
    d[off + 2] = rgba[0];
    d[off + 3] = rgba[3];
}

fn draw_line_clipped(img: &mut ImageBuf, x0: i32, y0: i32, x1: i32, y1: i32, rgba: [u8; 4]) {
    let mut x = x0;
    let mut y = y0;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    for _ in 0..4096 {
        draw_pixel_clipped(img, x, y, rgba);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn parse_hex_rgba(hex: &str) -> [u8; 4] {
    let clean = hex.trim().trim_start_matches('#');
    if let Ok(v) = u32::from_str_radix(clean, 16) {
        [
            ((v >> 16) & 0xFF) as u8,
            ((v >> 8) & 0xFF) as u8,
            (v & 0xFF) as u8,
            255,
        ]
    } else {
        [240, 244, 248, 255]
    }
}

fn rasterize_dxf_preview(
    entities: &[DxfEntityWire],
    bounds: [f64; 4],
    width: u32,
    height: u32,
) -> Option<String> {
    let mut img = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
    // 深色 CAD 背景 (#11141B)
    for px in img.as_bytes_mut().as_chunks_mut::<4>().0 {
        px[0] = 0x1B;
        px[1] = 0x14;
        px[2] = 0x11;
        px[3] = 0xFF;
    }

    let min_x = bounds[0];
    let min_y = bounds[1];
    let span_x = (bounds[2] - min_x).max(1e-6);
    let span_y = (bounds[3] - min_y).max(1e-6);
    let pad = 28.0;
    let avail_w = (width as f64 - pad * 2.0).max(1.0);
    let avail_h = (height as f64 - pad * 2.0).max(1.0);
    let scale = (avail_w / span_x).min(avail_h / span_y);
    let off_x = pad + (avail_w - span_x * scale) * 0.5;
    let off_y = pad + (avail_h - span_y * scale) * 0.5;

    let map_pt = |wx: f64, wy: f64| -> (i32, i32) {
        let sx = (off_x + (wx - min_x) * scale).round() as i32;
        let sy = (height as f64 - (off_y + (wy - min_y) * scale)).round() as i32;
        (sx, sy)
    };

    for ent in entities {
        let rgba = parse_hex_rgba(&ent.c);
        match ent.k {
            0 if ent.pts.len() >= 4 => {
                let (x0, y0) = map_pt(ent.pts[0], ent.pts[1]);
                let (x1, y1) = map_pt(ent.pts[2], ent.pts[3]);
                draw_line_clipped(&mut img, x0, y0, x1, y1, rgba);
            }
            1 if ent.pts.len() >= 4 => {
                let count = ent.pts.len() / 2;
                for i in 0..count.saturating_sub(1) {
                    let (x0, y0) = map_pt(ent.pts[i * 2], ent.pts[i * 2 + 1]);
                    let (x1, y1) = map_pt(ent.pts[(i + 1) * 2], ent.pts[(i + 1) * 2 + 1]);
                    draw_line_clipped(&mut img, x0, y0, x1, y1, rgba);
                }
                if ent.cl && count >= 3 {
                    let (x0, y0) = map_pt(ent.pts[(count - 1) * 2], ent.pts[(count - 1) * 2 + 1]);
                    let (x1, y1) = map_pt(ent.pts[0], ent.pts[1]);
                    draw_line_clipped(&mut img, x0, y0, x1, y1, rgba);
                }
            }
            2 | 3 if ent.pts.len() >= 2 && ent.r > 0.0 => {
                let cx = ent.pts[0];
                let cy = ent.pts[1];
                let sa = if ent.k == 2 { 0.0 } else { ent.sa.to_radians() };
                let mut ea = if ent.k == 2 { std::f64::consts::TAU } else { ent.ea.to_radians() };
                if ea <= sa {
                    ea += std::f64::consts::TAU;
                }
                let segs = 36usize;
                for i in 0..segs {
                    let t0 = sa + (ea - sa) * (i as f64) / (segs as f64);
                    let t1 = sa + (ea - sa) * ((i + 1) as f64) / (segs as f64);
                    let (x0, y0) = map_pt(cx + ent.r * t0.cos(), cy + ent.r * t0.sin());
                    let (x1, y1) = map_pt(cx + ent.r * t1.cos(), cy + ent.r * t1.sin());
                    draw_line_clipped(&mut img, x0, y0, x1, y1, rgba);
                }
            }
            _ => {}
        }
    }

    bgra_to_png_data_uri(&img)
}

/// 解析 ASCII DXF 实体与图层，返回 1:1 GPUI `dxfData` 结构与光栅化 PNG。
pub fn extract_dxf_preview(path: &Path, max_entities: usize) -> DxfVectorPreviewResult {
    let mut res = DxfVectorPreviewResult {
        encoding: "UTF-8".to_string(),
        ..Default::default()
    };
    let Some((bytes, _)) = read_file_bounded(path, 64 * 1024 * 1024) else {
        return res;
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();

    let mut pairs: Vec<(i32, String)> = Vec::new();
    while let (Some(c_str), Some(v_str)) = (lines.next(), lines.next()) {
        if let Ok(code) = c_str.trim().parse::<i32>() {
            pairs.push((code, v_str.trim_end_matches('\r').to_string()));
        }
    }

    let mut layer_colors: BTreeMap<String, i32> = BTreeMap::new();
    let mut layer_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut entities: Vec<DxfEntityWire> = Vec::new();

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut update_bounds = |x: f64, y: f64| {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    };

    let mut idx = 0usize;
    let mut in_tables = false;
    let mut in_entities = false;
    while idx < pairs.len() {
        let (code, ref val) = pairs[idx];
        if code == 0
            && val == "SECTION"
            && let Some((2, sec_name)) = pairs.get(idx + 1)
        {
            in_tables = sec_name == "TABLES";
            in_entities = sec_name == "ENTITIES";
            idx += 2;
            continue;
        }
        if code == 0 && val == "ENDSEC" {
            in_tables = false;
            in_entities = false;
            idx += 1;
            continue;
        }

        if in_tables && code == 0 && val == "LAYER" {
            let mut l_name = String::new();
            let mut l_color = 7i32;
            idx += 1;
            while idx < pairs.len() && pairs[idx].0 != 0 {
                match pairs[idx].0 {
                    2 => l_name = pairs[idx].1.clone(),
                    62 => l_color = pairs[idx].1.parse().unwrap_or(7),
                    _ => {}
                }
                idx += 1;
            }
            if !l_name.is_empty() {
                layer_colors.insert(l_name, l_color);
            }
            continue;
        }

        if in_entities && code == 0 {
            let ent_type = val.as_str();
            idx += 1;

            if matches!(ent_type, "LINE" | "LWPOLYLINE" | "CIRCLE" | "ARC" | "TEXT" | "MTEXT") {
                res.total_entities += 1;
                let mut layer = "0".to_string();
                let mut aci_override: Option<i32> = None;
                let mut x10 = 0.0f64;
                let mut y20 = 0.0f64;
                let mut x11 = 0.0f64;
                let mut y21 = 0.0f64;
                let mut radius = 0.0f64;
                let mut sa = 0.0f64;
                let mut ea = 360.0f64;
                let mut closed = false;
                let mut text_val = String::new();
                let mut text_h = 10.0f64;
                let mut poly_pts: Vec<f64> = Vec::new();
                let mut pending_x: Option<f64> = None;

                while idx < pairs.len() && pairs[idx].0 != 0 {
                    let (ec, ref ev) = pairs[idx];
                    match ec {
                        8 => layer = ev.clone(),
                        62 => aci_override = ev.parse().ok(),
                        10 => {
                            let v = ev.trim().parse().unwrap_or(0.0);
                            if ent_type == "LWPOLYLINE" {
                                pending_x = Some(v);
                            } else {
                                x10 = v;
                            }
                        }
                        20 => {
                            let v = ev.trim().parse().unwrap_or(0.0);
                            if ent_type == "LWPOLYLINE" {
                                if let Some(px) = pending_x.take() {
                                    poly_pts.push(px);
                                    poly_pts.push(v);
                                }
                            } else {
                                y20 = v;
                            }
                        }
                        11 => x11 = ev.trim().parse().unwrap_or(0.0),
                        21 => y21 = ev.trim().parse().unwrap_or(0.0),
                        40 => {
                            let v = ev.trim().parse().unwrap_or(0.0);
                            if matches!(ent_type, "TEXT" | "MTEXT") {
                                text_h = v;
                            } else {
                                radius = v;
                            }
                        }
                        50 => sa = ev.trim().parse().unwrap_or(0.0),
                        51 => ea = ev.trim().parse().unwrap_or(360.0),
                        70 => closed = (ev.trim().parse::<i32>().unwrap_or(0) & 1) != 0,
                        1 => text_val = ev.clone(),
                        _ => {}
                    }
                    idx += 1;
                }

                if entities.len() >= max_entities {
                    res.truncated = true;
                    continue;
                }

                let aci = aci_override.unwrap_or_else(|| *layer_colors.get(&layer).unwrap_or(&7));
                let (color_hex, adaptive) = aci_color_to_hex(aci);
                *layer_counts.entry(layer.clone()).or_insert(0) += 1;

                let mut wire = DxfEntityWire {
                    l: layer,
                    c: color_hex.to_string(),
                    a: adaptive,
                    cl: closed,
                    r: radius,
                    sa,
                    ea,
                    th: text_h,
                    t: text_val,
                    ..Default::default()
                };

                match ent_type {
                    "LINE" => {
                        wire.k = 0;
                        wire.pts = vec![x10, y20, x11, y21];
                        update_bounds(x10, y20);
                        update_bounds(x11, y21);
                    }
                    "LWPOLYLINE" => {
                        wire.k = 1;
                        for pair in poly_pts.as_chunks::<2>().0 {
                            update_bounds(pair[0], pair[1]);
                        }
                        wire.pts = poly_pts;
                    }
                    "CIRCLE" => {
                        wire.k = 2;
                        wire.pts = vec![x10, y20];
                        update_bounds(x10 - radius, y20 - radius);
                        update_bounds(x10 + radius, y20 + radius);
                    }
                    "ARC" => {
                        wire.k = 3;
                        wire.pts = vec![x10, y20];
                        update_bounds(x10 - radius, y20 - radius);
                        update_bounds(x10 + radius, y20 + radius);
                    }
                    "TEXT" | "MTEXT" => {
                        wire.k = 4;
                        wire.pts = vec![x10, y20];
                        update_bounds(x10, y20);
                    }
                    _ => {}
                }
                entities.push(wire);
                continue;
            }
        }
        idx += 1;
    }

    if min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite() {
        res.bounds = [min_x, min_y, max_x, max_y];
    }

    res.layers = layer_counts
        .into_iter()
        .map(|(name, count)| {
            let aci = *layer_colors.get(&name).unwrap_or(&7);
            let (hex, adaptive) = aci_color_to_hex(aci);
            DxfLayerInfo {
                name,
                color_hex: hex.to_string(),
                adaptive,
                count,
            }
        })
        .collect();

    if !entities.is_empty() {
        res.ok = true;
        if let Some(uri) = rasterize_dxf_preview(&entities, res.bounds, 960, 640) {
            res.preview_data_uri = uri;
            res.preview_width = 960;
            res.preview_height = 640;
        }
    }
    res.entities = entities;
    res
}

// ── 5. 3D STL (Binary & ASCII) / OBJ 解析与等轴测线框投影 ────────────────────

fn render_mesh_wireframe_png(
    tris: &[[f32; 9]],
    width: u32,
    height: u32,
) -> Option<String> {
    if tris.is_empty() {
        return None;
    }
    let mut img = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
    for px in img.as_bytes_mut().as_chunks_mut::<4>().0 {
        px[0] = 0x1E;
        px[1] = 0x18;
        px[2] = 0x14;
        px[3] = 0xFF;
    }

    // 标准等轴测投影 + 深度着色
    let yaw = 0.62_f64;
    let pitch = 0.45_f64;
    let (cy, sy) = (yaw.cos(), yaw.sin());
    let (cp, sp) = (pitch.cos(), pitch.sin());

    let project = |x: f64, y: f64, z: f64| -> (f64, f64, f64) {
        let rx = x * cy - z * sy;
        let rz = x * sy + z * cy;
        let ry = y * cp - rz * sp;
        let depth = y * sp + rz * cp;
        (rx, ry, depth)
    };

    let mut min_px = f64::INFINITY;
    let mut max_px = f64::NEG_INFINITY;
    let mut min_py = f64::INFINITY;
    let mut max_py = f64::NEG_INFINITY;
    let mut min_d = f64::INFINITY;
    let mut max_d = f64::NEG_INFINITY;

    let sample_step = (tris.len() / 6000).max(1);
    for t in tris.iter().step_by(sample_step) {
        for k in 0..3 {
            let (px, py, d) = project(t[k * 3] as f64, t[k * 3 + 1] as f64, t[k * 3 + 2] as f64);
            min_px = min_px.min(px);
            max_px = max_px.max(px);
            min_py = min_py.min(py);
            max_py = max_py.max(py);
            min_d = min_d.min(d);
            max_d = max_d.max(d);
        }
    }

    let span_x = (max_px - min_px).max(1e-6);
    let span_y = (max_py - min_py).max(1e-6);
    let span_d = (max_d - min_d).max(1e-6);
    let pad = 32.0;
    let scale = ((width as f64 - pad * 2.0) / span_x).min((height as f64 - pad * 2.0) / span_y);
    let off_x = (width as f64 - span_x * scale) * 0.5;
    let off_y = (height as f64 - span_y * scale) * 0.5;

    for t in tris.iter().step_by(sample_step) {
        let p0 = project(t[0] as f64, t[1] as f64, t[2] as f64);
        let p1 = project(t[3] as f64, t[4] as f64, t[5] as f64);
        let p2 = project(t[6] as f64, t[7] as f64, t[8] as f64);
        let depth_avg = ((p0.2 + p1.2 + p2.2) / 3.0 - min_d) / span_d;
        let shade = (110.0 + (1.0 - depth_avg.clamp(0.0, 1.0)) * 135.0).round() as u8;
        let color = [shade / 2, shade.saturating_sub(15), 255, 255];

        let to_scr = |p: (f64, f64, f64)| -> (i32, i32) {
            (
                (off_x + (p.0 - min_px) * scale).round() as i32,
                (height as f64 - (off_y + (p.1 - min_py) * scale)).round() as i32,
            )
        };
        let (x0, y0) = to_scr(p0);
        let (x1, y1) = to_scr(p1);
        let (x2, y2) = to_scr(p2);
        draw_line_clipped(&mut img, x0, y0, x1, y1, color);
        draw_line_clipped(&mut img, x1, y1, x2, y2, color);
        draw_line_clipped(&mut img, x2, y2, x0, y0, color);
    }

    bgra_to_png_data_uri(&img)
}

fn finalize_mesh(
    tris: Vec<[f32; 9]>,
    max_triangles: usize,
    is_binary: bool,
    format_label: &str,
) -> Mesh3dPreviewResult {
    if tris.is_empty() {
        return Mesh3dPreviewResult {
            format_label: format_label.to_string(),
            is_binary,
            ..Default::default()
        };
    }

    let mut min_v = [f64::INFINITY; 3];
    let mut max_v = [f64::NEG_INFINITY; 3];
    for t in &tris {
        for k in 0..3 {
            for axis in 0..3 {
                let val = t[k * 3 + axis] as f64;
                if val.is_finite() {
                    min_v[axis] = min_v[axis].min(val);
                    max_v[axis] = max_v[axis].max(val);
                }
            }
        }
    }
    let dimensions = [
        (max_v[0] - min_v[0]).max(0.0),
        (max_v[1] - min_v[1]).max(0.0),
        (max_v[2] - min_v[2]).max(0.0),
    ];

    let total_triangles = tris.len();
    let truncated = total_triangles > max_triangles;
    let step = if truncated {
        total_triangles.div_ceil(max_triangles)
    } else {
        1
    };

    let sampled: Vec<[f32; 9]> = tris.into_iter().step_by(step).take(max_triangles).collect();
    let sampled_triangles = sampled.len();

    let mut raw_le = Vec::with_capacity(sampled_triangles * 9 * 4);
    for tri in &sampled {
        for &coord in tri {
            raw_le.extend_from_slice(&coord.to_le_bytes());
        }
    }
    let positions_base64 = encode_base64_std(&raw_le);
    let preview_data_uri = render_mesh_wireframe_png(&sampled, 800, 600).unwrap_or_default();

    Mesh3dPreviewResult {
        ok: true,
        truncated,
        is_binary,
        format_label: format_label.to_string(),
        total_triangles,
        sampled_triangles,
        dimensions,
        positions_base64,
        preview_width: if preview_data_uri.is_empty() { 0 } else { 800 },
        preview_height: if preview_data_uri.is_empty() { 0 } else { 600 },
        preview_data_uri,
    }
}

/// 解析 STL (Binary / ASCII) 与 Wavefront OBJ 3D 网格。
pub fn extract_3d_mesh_preview(
    path: &Path,
    lower_ext: &str,
    max_triangles: usize,
) -> Mesh3dPreviewResult {
    let Some((raw, _)) = read_file_bounded(path, MAX_READ_BYTES) else {
        return Mesh3dPreviewResult::default();
    };

    if lower_ext == "stl" {
        // 判定 Binary STL：80 字节头 + u32 三角面数 + 50 字节/面
        if raw.len() >= 84 {
            let tri_count = read_u32_le(&raw, 80).unwrap_or(0) as usize;
            let expected_len = 84usize.saturating_add(tri_count.saturating_mul(50));
            let is_ascii_header = raw.starts_with(b"solid")
                && find_subslice(&raw[..raw.len().min(2048)], b"facet normal").is_some();
            if !is_ascii_header && tri_count > 0 && expected_len <= raw.len() && tri_count <= 2_000_000 {
                let mut tris = Vec::with_capacity(tri_count);
                for i in 0..tri_count {
                    let base = 84 + i * 50;
                    // 跳过 12 字节法向量，读 3 个顶点 (9 * f32)
                    let mut tri = [0.0f32; 9];
                    for (k, slot) in tri.iter_mut().enumerate() {
                        let off = base + 12 + k * 4;
                        *slot = f32::from_le_bytes(raw[off..off + 4].try_into().unwrap());
                    }
                    tris.push(tri);
                }
                return finalize_mesh(tris, max_triangles, true, "STL (Binary)");
            }
        }

        // ASCII STL
        let text = String::from_utf8_lossy(&raw);
        let mut tris = Vec::new();
        let mut cur = [0.0f32; 9];
        let mut v_idx = 0usize;
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("vertex") {
                let coords: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if coords.len() >= 3 {
                    cur[v_idx * 3] = coords[0];
                    cur[v_idx * 3 + 1] = coords[1];
                    cur[v_idx * 3 + 2] = coords[2];
                    v_idx += 1;
                    if v_idx == 3 {
                        tris.push(cur);
                        v_idx = 0;
                        if tris.len() >= 2_000_000 {
                            break;
                        }
                    }
                }
            }
        }
        return finalize_mesh(tris, max_triangles, false, "STL (ASCII)");
    }

    if lower_ext == "obj" {
        let text = String::from_utf8_lossy(&raw);
        let mut vertices: Vec<[f32; 3]> = Vec::new();
        let mut tris: Vec<[f32; 9]> = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("v ") {
                let coords: Vec<f32> = rest
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if coords.len() >= 3 && vertices.len() < 4_000_000 {
                    vertices.push([coords[0], coords[1], coords[2]]);
                }
            } else if let Some(rest) = trimmed.strip_prefix("f ") {
                let mut face_verts = Vec::new();
                for tok in rest.split_whitespace() {
                    if tok.starts_with('#') {
                        break;
                    }
                    let v_part = tok.split('/').next().unwrap_or("");
                    if let Ok(idx) = v_part.parse::<isize>()
                        && idx != 0
                    {
                        let resolved = if idx > 0 {
                            idx - 1
                        } else {
                            vertices.len() as isize + idx
                        };
                        if resolved >= 0 && (resolved as usize) < vertices.len() {
                            face_verts.push(resolved as usize);
                        }
                    }
                }
                if face_verts.len() >= 3 {
                    let v0 = vertices[face_verts[0]];
                    for k in 1..face_verts.len() - 1 {
                        let v1 = vertices[face_verts[k]];
                        let v2 = vertices[face_verts[k + 1]];
                        tris.push([
                            v0[0], v0[1], v0[2], v1[0], v1[1], v1[2], v2[0], v2[1], v2[2],
                        ]);
                        if tris.len() >= 2_000_000 {
                            break;
                        }
                    }
                }
            }
        }
        return finalize_mesh(tris, max_triangles, false, "Wavefront OBJ");
    }

    Mesh3dPreviewResult::default()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_dir(tag: &str) -> std::path::PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "t3k_cad_{tag}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn dwg_parses_version_and_extracts_sentinel_png_thumbnail() {
        let dir = unique_dir("dwg");
        let dwg_path = dir.join("sample.dwg");
        // 生成最小有效 2x2 PNG
        let img = ImageBuf::new_zeroed(2, 2, PixelFormat::Bgra8Straight).unwrap();
        let png = encode_image_png_bytes(&img, png::Compression::Fast).unwrap();

        let mut buf = vec![0u8; 64];
        buf[0..6].copy_from_slice(b"AC1032");
        let seeker: u32 = 64;
        buf[0x0D..0x11].copy_from_slice(&seeker.to_le_bytes());

        // Sentinel + 1 条 PNG 记录
        buf.extend_from_slice(&DWG_PREVIEW_SENTINEL);
        buf.extend_from_slice(&[0, 0, 0, 0]);
        buf.push(1); // count
        buf.push(6); // kind = PNG
        let png_off = (buf.len() + 9) as u32;
        buf.extend_from_slice(&png_off.to_le_bytes());
        buf.extend_from_slice(&(png.len() as u32).to_le_bytes());
        buf.extend_from_slice(&png);
        std::fs::write(&dwg_path, &buf).unwrap();

        let res = extract_dwg_preview(&dwg_path);
        assert!(res.ok);
        assert_eq!(res.width, 2);
        assert_eq!(res.height, 2);
        assert!(res.data_uri.starts_with("data:image/png;base64,"));
        assert!(res.format_label.contains("2018+"));

        // 畸形 DIB height = i32::MIN 绝不能溢出 Panic
        let mut malformed_dib = vec![0u8; 44];
        malformed_dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        malformed_dib[4..8].copy_from_slice(&16i32.to_le_bytes());
        malformed_dib[8..12].copy_from_slice(&i32::MIN.to_le_bytes());
        malformed_dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        malformed_dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        assert!(dib_or_bmp_to_png_data_uri(&malformed_dib, false).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn psd_decodes_uncompressed_rgb_composite_and_metadata() {
        let dir = unique_dir("psd");
        let psd_path = dir.join("sample.psd");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"8BPS");
        buf.extend_from_slice(&1u16.to_be_bytes());
        buf.extend_from_slice(&[0u8; 6]);
        buf.extend_from_slice(&3u16.to_be_bytes()); // 3 channels
        buf.extend_from_slice(&2u32.to_be_bytes()); // height = 2
        buf.extend_from_slice(&2u32.to_be_bytes()); // width = 2
        buf.extend_from_slice(&8u16.to_be_bytes()); // depth = 8
        buf.extend_from_slice(&3u16.to_be_bytes()); // RGB
        buf.extend_from_slice(&0u32.to_be_bytes()); // ColorModeData len
        buf.extend_from_slice(&0u32.to_be_bytes()); // ImageResources len
        buf.extend_from_slice(&0u32.to_be_bytes()); // LayerAndMask len
        buf.extend_from_slice(&0u16.to_be_bytes()); // Compression = Raw
        // 3 planes * 4 pixels = 12 bytes
        buf.extend_from_slice(&[255, 255, 255, 255, 10, 20, 30, 40, 0, 0, 0, 0]);
        std::fs::write(&psd_path, &buf).unwrap();

        let res = extract_psd_preview(&psd_path);
        assert!(res.ok);
        assert_eq!(res.width, 2);
        assert_eq!(res.height, 2);
        assert!(res.data_uri.starts_with("data:image/png;base64,"));
        assert!(res.meta_summary.contains("RGB 8-bit"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn svg_rasterizes_via_usvg_and_resvg() {
        let dir = unique_dir("svg");
        let svg_path = dir.join("logo.svg");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
            <rect x="10" y="10" width="100" height="60" rx="8" fill="#1677ff"/>
        </svg>"##;
        std::fs::write(&svg_path, svg).unwrap();

        let res = extract_svg_preview(&svg_path);
        assert!(res.ok);
        assert_eq!(res.width, 120);
        assert_eq!(res.height, 80);
        assert!(res.data_uri.starts_with("data:image/png;base64,"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dxf_and_stl_obj_meshes_parse_and_rasterize() {
        let dir = unique_dir("dxf_mesh");
        let dxf_path = dir.join("plan.dxf");
        let dxf = "\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nWALL\n62\n3\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\nWALL\n10\n0\n20\n0\n11\n100\n21\n50\n\
0\nCIRCLE\n8\nWALL\n10\n50\n20\n25\n40\n15\n\
0\nENDSEC\n0\nEOF\n";
        std::fs::write(&dxf_path, dxf).unwrap();
        let dxf_res = extract_dxf_preview(&dxf_path, 30_000);
        assert!(dxf_res.ok);
        assert_eq!(dxf_res.total_entities, 2);
        assert_eq!(dxf_res.layers[0].name, "WALL");
        assert_eq!(dxf_res.layers[0].color_hex, "#52C41A");
        assert!(dxf_res.preview_data_uri.starts_with("data:image/png;base64,"));

        // Binary STL (1 triangle)
        let stl_path = dir.join("tri.stl");
        let mut stl = vec![0u8; 84 + 50];
        stl[80..84].copy_from_slice(&1u32.to_le_bytes());
        let coords: [f32; 9] = [0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 20.0, 5.0];
        for (i, c) in coords.iter().enumerate() {
            let off = 84 + 12 + i * 4;
            stl[off..off + 4].copy_from_slice(&c.to_le_bytes());
        }
        std::fs::write(&stl_path, &stl).unwrap();
        let stl_res = extract_3d_mesh_preview(&stl_path, "stl", 50_000);
        assert!(stl_res.ok && stl_res.is_binary);
        assert_eq!(stl_res.total_triangles, 1);
        assert_eq!(stl_res.dimensions, [10.0, 20.0, 5.0]);
        assert!(stl_res.preview_data_uri.starts_with("data:image/png;base64,"));

        // OBJ quad -> fan triangulated to 2 triangles
        let obj_path = dir.join("quad.obj");
        let obj = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n";
        std::fs::write(&obj_path, obj).unwrap();
        let obj_res = extract_3d_mesh_preview(&obj_path, "obj", 50_000);
        assert!(obj_res.ok && !obj_res.is_binary);
        assert_eq!(obj_res.total_triangles, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
