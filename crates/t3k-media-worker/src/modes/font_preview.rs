//! 字体文件隔离预览器 (`FontPreview`)。
//!
//! 严格对照原 C++ `src/core/utils/FontPreview.cpp` 与 GPUI `FontData` 契约：
//! - 使用 `ttf-parser@0.25.1` + `flate2` 解析 **TTF / OTF / TTC / WOFF**（支持 WOFF 压缩表解压重构 SFNT、
//!   TTC 多字体族枚举、可变字体 `fvar` 轴读取及 CJK 字形覆盖探测）；
//! - 基于 `ttf_parser::OutlineBuilder` + `resvg::tiny_skia` 纯内存矢量光栅化多字号样本 PNG `dataUri`
//!   （0 系统字体目录写入、0 注册表污染、100% x64/ARM64 兼容）。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use t3k_capture_markup::encode_image_png_bytes;
use t3k_graphics::{ImageBuf, PixelFormat};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag, name_id};

use super::cad_preview::encode_base64_std;

const MAX_FONT_READ_BYTES: u64 = 32 * 1024 * 1024;
const MAGIC_WOFF: u32 = 0x774F_4646; // "wOFF"
const MAGIC_WOFF2: u32 = 0x774F_4632; // "wOF2"
const MAGIC_TTCF: u32 = 0x7474_6366; // "ttcf"
const MAGIC_OTTO: u32 = 0x4F54_544F; // "OTTO"

/// 可变字体轴描述（1:1 对齐 GPUI `FontAxis`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontAxisInfo {
    pub tag: String,
    pub min: f64,
    pub default: f64,
    pub max: f64,
}

/// 字体元数据与多字号样本预览输出（1:1 对齐 GPUI `FontData`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontInspectResult {
    pub ok: bool,
    pub format: String,
    pub family_name: String,
    pub subfamily_name: String,
    pub full_name: String,
    pub version: String,
    pub copyright: String,
    pub designer: String,
    pub glyph_count: u64,
    pub weight_class: u64,
    pub is_italic: bool,
    pub is_variable: bool,
    pub has_cjk_support: bool,
    pub face_count: usize,
    pub face_names: Vec<String>,
    pub axes: Vec<FontAxisInfo>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sample_data_uri: String,
    pub sample_width: u32,
    pub sample_height: u32,
}

fn read_be_u16(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

fn read_be_u32(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// 将 WOFF (`wOFF`) 解压重构为标准 SFNT (TTF/OTF) 字节流供 `ttf-parser` 解析。
pub fn decode_woff_to_sfnt(woff: &[u8]) -> Option<Vec<u8>> {
    if woff.len() < 44 || read_be_u32(woff, 0)? != MAGIC_WOFF {
        return None;
    }
    let flavor = read_be_u32(woff, 4)?;
    let num_tables = read_be_u16(woff, 12)? as usize;
    let total_sfnt_size = read_be_u32(woff, 16)? as usize;
    if num_tables == 0 || num_tables > 256 || total_sfnt_size > MAX_FONT_READ_BYTES as usize {
        return None;
    }
    let dir_end = 44usize.checked_add(num_tables.checked_mul(20)?)?;
    if dir_end > woff.len() {
        return None;
    }

    let sfnt_hdr_len = 12 + num_tables * 16;
    let mut out = vec![0u8; sfnt_hdr_len];
    let mut total_unpacked = sfnt_hdr_len;
    out[0..4].copy_from_slice(&flavor.to_be_bytes());
    out[4..6].copy_from_slice(&(num_tables as u16).to_be_bytes());
    let mut max_pow2 = 1u16;
    let mut entry_sel = 0u16;
    while (max_pow2 << 1) <= num_tables as u16 {
        max_pow2 <<= 1;
        entry_sel += 1;
    }
    let search_range = max_pow2 * 16;
    let range_shift = (num_tables as u16) * 16 - search_range;
    out[6..8].copy_from_slice(&search_range.to_be_bytes());
    out[8..10].copy_from_slice(&entry_sel.to_be_bytes());
    out[10..12].copy_from_slice(&range_shift.to_be_bytes());

    for i in 0..num_tables {
        let rec = 44 + i * 20;
        let tag = read_be_u32(woff, rec)?;
        let offset = read_be_u32(woff, rec + 4)? as usize;
        let comp_len = read_be_u32(woff, rec + 8)? as usize;
        let orig_len = read_be_u32(woff, rec + 12)? as usize;
        let orig_checksum = read_be_u32(woff, rec + 16)?;

        if offset.checked_add(comp_len)? > woff.len() || orig_len > 16 * 1024 * 1024 {
            return None;
        }
        let padded_len = orig_len.checked_add(3).map(|v| v & !3)?;
        let next_total = total_unpacked.checked_add(padded_len)?;
        if next_total > MAX_FONT_READ_BYTES as usize {
            return None;
        }
        total_unpacked = next_total;

        let src_slice = &woff[offset..offset + comp_len];
        let table_bytes = if comp_len == orig_len {
            src_slice.to_vec()
        } else {
            let mut dec = ZlibDecoder::new(src_slice).take(orig_len as u64 + 1);
            let mut buf = Vec::with_capacity(orig_len);
            dec.read_to_end(&mut buf).ok()?;
            if buf.len() != orig_len {
                return None;
            }
            buf
        };

        let out_off = out.len() as u32;
        out.extend_from_slice(&table_bytes);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }

        let sfnt_rec = 12 + i * 16;
        out[sfnt_rec..sfnt_rec + 4].copy_from_slice(&tag.to_be_bytes());
        out[sfnt_rec + 4..sfnt_rec + 8].copy_from_slice(&orig_checksum.to_be_bytes());
        out[sfnt_rec + 8..sfnt_rec + 12].copy_from_slice(&out_off.to_be_bytes());
        out[sfnt_rec + 12..sfnt_rec + 16].copy_from_slice(&(orig_len as u32).to_be_bytes());
    }

    Some(out)
}

fn pick_name(face: &Face<'_>, target_id: u16) -> String {
    let mut best: Option<(i32, String)> = None;
    for name in face.names() {
        if name.name_id != target_id {
            continue;
        }
        let Some(text) = name.to_string() else {
            continue;
        };
        let cleaned = text.trim().to_string();
        if cleaned.is_empty() {
            continue;
        }
        let prio = match (name.platform_id, name.language_id) {
            (ttf_parser::PlatformId::Windows, 0x0804) => 100,
            (ttf_parser::PlatformId::Windows, 0x0409) => 90,
            (ttf_parser::PlatformId::Windows, _) => 70,
            (ttf_parser::PlatformId::Unicode, _) => 60,
            (ttf_parser::PlatformId::Macintosh, 0) => 40,
            _ => 10,
        };
        if best.as_ref().is_none_or(|(bp, _)| prio > *bp) {
            best = Some((prio, cleaned));
        }
    }
    best.map(|(_, s)| s).unwrap_or_default()
}

struct SkiaGlyphBuilder {
    pb: resvg::tiny_skia::PathBuilder,
}

impl OutlineBuilder for SkiaGlyphBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.pb.close();
    }
}

fn render_multi_size_sample_png(face: &Face<'_>, header_title: &str, has_cjk: bool) -> Option<(String, u32, u32)> {
    let upem = face.units_per_em().max(1) as f32;
    let width = 880u32;
    let height = 360u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    pixmap.fill(resvg::tiny_skia::Color::from_rgba8(248, 250, 252, 255));

    let mut ink = resvg::tiny_skia::Paint::default();
    ink.set_color_rgba8(22, 27, 34, 255);
    ink.anti_alias = true;

    let mut accent = resvg::tiny_skia::Paint::default();
    accent.set_color_rgba8(37, 99, 235, 255);
    accent.anti_alias = true;

    let lines: [(f32, &str, bool); 4] = [
        (22.0, header_title, true),
        (20.0, "ABCDEFGHIJKLMNOPQRSTUVWXYZ  abcdefghijklmnopqrstuvwxyz", false),
        (32.0, "The quick brown fox jumps over 0123456789", false),
        (
            44.0,
            if has_cjk {
                "永和九年 字体设计 AaBb 2026"
            } else {
                "AaBbCcDdEe 0123456789 !@#&"
            },
            false,
        ),
    ];

    let mut cursor_y = 48.0f32;
    let mut drew_any_glyph = false;

    for (px_size, text, is_accent) in lines {
        let scale = px_size / upem;
        let mut cursor_x = 32.0f32;
        let paint = if is_accent { &accent } else { &ink };

        for ch in text.chars() {
            if cursor_x > (width as f32 - 36.0) {
                break;
            }
            let gid = face.glyph_index(ch).unwrap_or(GlyphId(0));
            let advance = face
                .glyph_hor_advance(gid)
                .map(|a| a as f32 * scale)
                .unwrap_or(px_size * 0.52);

            let mut builder = SkiaGlyphBuilder {
                pb: resvg::tiny_skia::PathBuilder::new(),
            };
            if face.outline_glyph(gid, &mut builder).is_some()
                && let Some(path) = builder.pb.finish()
            {
                let xform = resvg::tiny_skia::Transform::from_scale(scale, -scale)
                    .post_translate(cursor_x, cursor_y);
                pixmap.fill_path(
                    &path,
                    paint,
                    resvg::tiny_skia::FillRule::Winding,
                    xform,
                    None,
                );
                drew_any_glyph = true;
            }
            cursor_x += advance;
        }
        cursor_y += px_size * 1.45 + 16.0;
    }

    if !drew_any_glyph {
        return None;
    }

    let mut img = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
    let src = pixmap.data();
    let dst = img.as_bytes_mut();
    for (s, d) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = 255;
    }
    let png_bytes = encode_image_png_bytes(&img, png::Compression::Fast).ok()?;
    Some((
        format!("data:image/png;base64,{}", encode_base64_std(&png_bytes)),
        width,
        height,
    ))
}

fn populate_from_face(face: &Face<'_>, out: &mut FontInspectResult) {
    let typographic_family = pick_name(face, name_id::TYPOGRAPHIC_FAMILY);
    let legacy_family = pick_name(face, name_id::FAMILY);
    out.family_name = if !typographic_family.is_empty() {
        typographic_family
    } else {
        legacy_family
    };

    let typographic_sub = pick_name(face, name_id::TYPOGRAPHIC_SUBFAMILY);
    let legacy_sub = pick_name(face, name_id::SUBFAMILY);
    out.subfamily_name = if !typographic_sub.is_empty() {
        typographic_sub
    } else {
        legacy_sub
    };
    out.full_name = pick_name(face, name_id::FULL_NAME);
    out.version = pick_name(face, name_id::VERSION);
    out.copyright = pick_name(face, name_id::COPYRIGHT_NOTICE);
    out.designer = pick_name(face, name_id::DESIGNER);

    out.glyph_count = face.number_of_glyphs() as u64;
    out.weight_class = face.weight().to_number() as u64;
    out.is_italic = face.is_italic() || face.is_oblique();
    out.is_variable = face.is_variable();

    if out.is_variable {
        out.axes = face
            .variation_axes()
            .into_iter()
            .map(|ax| FontAxisInfo {
                tag: tag_to_string(ax.tag),
                min: ax.min_value as f64,
                default: ax.def_value as f64,
                max: ax.max_value as f64,
            })
            .collect();
    }

    // 检查是否覆盖常见 CJK 字符
    out.has_cjk_support = ['中', '文', '字', '体', '永']
        .iter()
        .any(|&ch| face.glyph_index(ch).is_some_and(|g| g.0 != 0));
}

fn tag_to_string(tag: Tag) -> String {
    let b = tag.to_bytes();
    String::from_utf8_lossy(&b).into_owned()
}

/// 解析字节流中的字体元数据并生成多字号样本 PNG（支持 TTF/OTF/TTC/WOFF）。
pub fn inspect_font_bytes(raw: &[u8], fallback_stem: &str, ext_hint: &str) -> FontInspectResult {
    let mut out = FontInspectResult {
        weight_class: 400,
        face_count: 1,
        ..Default::default()
    };
    if raw.len() < 12 {
        return out;
    }

    let magic = read_be_u32(raw, 0).unwrap_or(0);
    let owned_sfnt: Option<Vec<u8>>;
    let sfnt_bytes: &[u8] = if magic == MAGIC_WOFF {
        out.format = "WOFF".to_string();
        owned_sfnt = decode_woff_to_sfnt(raw);
        if let Some(ref decoded) = owned_sfnt {
            decoded.as_slice()
        } else {
            return out;
        }
    } else if magic == MAGIC_WOFF2 {
        out.format = "WOFF2".to_string();
        out.family_name = fallback_stem.to_string();
        out.full_name = fallback_stem.to_string();
        return out;
    } else {
        out.format = if magic == MAGIC_TTCF {
            "TTC".to_string()
        } else if magic == MAGIC_OTTO || ext_hint.eq_ignore_ascii_case("otf") {
            "OTF".to_string()
        } else {
            "TTF".to_string()
        };
        raw
    };

    let face_count = ttf_parser::fonts_in_collection(sfnt_bytes).unwrap_or(1) as usize;
    out.face_count = face_count.max(1);
    let mut face_names = Vec::with_capacity(out.face_count);

    for idx in 0..out.face_count.min(32) {
        if let Ok(face) = Face::parse(sfnt_bytes, idx as u32) {
            if idx == 0 {
                populate_from_face(&face, &mut out);
                out.ok = true;
                let title = if !out.full_name.is_empty() {
                    out.full_name.clone()
                } else if !out.family_name.is_empty() {
                    out.family_name.clone()
                } else {
                    fallback_stem.to_string()
                };
                if let Some((uri, sw, sh)) =
                    render_multi_size_sample_png(&face, &title, out.has_cjk_support)
                {
                    out.sample_data_uri = uri;
                    out.sample_width = sw;
                    out.sample_height = sh;
                }
            }
            let full = pick_name(&face, name_id::FULL_NAME);
            let fam = pick_name(&face, name_id::FAMILY);
            let label = if !full.is_empty() {
                full
            } else if !fam.is_empty() {
                fam
            } else {
                format!("Face #{}", idx + 1)
            };
            face_names.push(label);
        }
    }
    out.face_names = face_names;

    if out.family_name.is_empty() {
        out.family_name = fallback_stem.to_string();
    }
    if out.full_name.is_empty() {
        out.full_name = out.family_name.clone();
    }
    out
}

/// 检视磁盘字体文件（TTF / OTF / TTC / WOFF / WOFF2）。
pub fn inspect_font_file(path: &Path) -> FontInspectResult {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Font")
        .to_string();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let Ok(meta) = std::fs::metadata(path) else {
        return FontInspectResult::default();
    };
    if meta.len() == 0 || meta.len() > MAX_FONT_READ_BYTES {
        return FontInspectResult::default();
    }
    let Ok(mut file) = File::open(path) else {
        return FontInspectResult::default();
    };
    let mut buf = Vec::with_capacity(meta.len() as usize);
    if file.read_to_end(&mut buf).is_err() {
        return FontInspectResult::default();
    }
    inspect_font_bytes(&buf, &stem, &ext)
}

#[cfg(test)]
mod tests {
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    use super::*;

    /// 构造一个最小完整的可解析 TrueType SFNT（含 cmap/glyf/head/hhea/hmtx/loca/maxp/name/OS/2/post）。
    fn build_minimal_ttf_with_glyph_a() -> Vec<u8> {
        // 1) head (54B)
        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm = 1000
        head[36..38].copy_from_slice(&0i16.to_be_bytes()); // xMin
        head[38..40].copy_from_slice(&0i16.to_be_bytes()); // yMin
        head[40..42].copy_from_slice(&600i16.to_be_bytes()); // xMax
        head[42..44].copy_from_slice(&700i16.to_be_bytes()); // yMax
        head[50..52].copy_from_slice(&1i16.to_be_bytes()); // indexToLocFormat = 1 (long)

        // 2) hhea (36B)
        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes()); // ascender
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
        hhea[34..36].copy_from_slice(&2u16.to_be_bytes()); // numberOfHMetrics = 2

        // 3) maxp (32B)
        let mut maxp = vec![0u8; 32];
        maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&2u16.to_be_bytes()); // numGlyphs = 2 (.notdef, 'A')

        // 4) hmtx (8B: 2 * (u16 adv + i16 lsb))
        let mut hmtx = Vec::new();
        hmtx.extend_from_slice(&500u16.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
        hmtx.extend_from_slice(&650u16.to_be_bytes());
        hmtx.extend_from_slice(&50i16.to_be_bytes());

        // 5) glyf: glyph 0 empty, glyph 1 triangle contour (50,0 -> 300,700 -> 550,0)
        let mut g1 = Vec::new();
        g1.extend_from_slice(&1i16.to_be_bytes()); // numberOfContours = 1
        g1.extend_from_slice(&50i16.to_be_bytes()); // xMin
        g1.extend_from_slice(&0i16.to_be_bytes()); // yMin
        g1.extend_from_slice(&550i16.to_be_bytes()); // xMax
        g1.extend_from_slice(&700i16.to_be_bytes()); // yMax
        g1.extend_from_slice(&2u16.to_be_bytes()); // endPtsOfContours[0] = 2
        g1.extend_from_slice(&0u16.to_be_bytes()); // instructionLength = 0
        // flags: 3 points, each on-curve (0x01)
        g1.extend_from_slice(&[0x01, 0x01, 0x01]);
        // x deltas (i16): 50, +250, +250
        g1.extend_from_slice(&50i16.to_be_bytes());
        g1.extend_from_slice(&250i16.to_be_bytes());
        g1.extend_from_slice(&250i16.to_be_bytes());
        // y deltas (i16): 0, +700, -700
        g1.extend_from_slice(&0i16.to_be_bytes());
        g1.extend_from_slice(&700i16.to_be_bytes());
        g1.extend_from_slice(&(-700i16).to_be_bytes());
        while !g1.len().is_multiple_of(4) {
            g1.push(0);
        }

        // 6) loca (long format: 3 * u32)
        let mut loca = Vec::new();
        loca.extend_from_slice(&0u32.to_be_bytes());
        loca.extend_from_slice(&0u32.to_be_bytes());
        loca.extend_from_slice(&(g1.len() as u32).to_be_bytes());

        // 7) cmap (format 4 mapping 'A'..'Z' -> glyph 1)
        let mut fmt4 = Vec::new();
        fmt4.extend_from_slice(&4u16.to_be_bytes()); // format
        fmt4.extend_from_slice(&32u16.to_be_bytes()); // length
        fmt4.extend_from_slice(&0u16.to_be_bytes()); // language
        fmt4.extend_from_slice(&4u16.to_be_bytes()); // segCountX2 = 2 * 2
        fmt4.extend_from_slice(&4u16.to_be_bytes()); // searchRange
        fmt4.extend_from_slice(&1u16.to_be_bytes()); // entrySelector
        fmt4.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
        // endCode: ['Z', 0xFFFF]
        fmt4.extend_from_slice(&(0x005Au16).to_be_bytes());
        fmt4.extend_from_slice(&0xFFFFu16.to_be_bytes());
        fmt4.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
        // startCode: ['A', 0xFFFF]
        fmt4.extend_from_slice(&(0x0041u16).to_be_bytes());
        fmt4.extend_from_slice(&0xFFFFu16.to_be_bytes());
        // idDelta: [1 - 0x41 = -64, 1]
        fmt4.extend_from_slice(&((-64i16) as u16).to_be_bytes());
        fmt4.extend_from_slice(&1u16.to_be_bytes());
        // idRangeOffset: [0, 0]
        fmt4.extend_from_slice(&0u16.to_be_bytes());
        fmt4.extend_from_slice(&0u16.to_be_bytes());

        let mut cmap = Vec::new();
        cmap.extend_from_slice(&0u16.to_be_bytes()); // version
        cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
        cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID Windows
        cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID BMP
        cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
        cmap.extend_from_slice(&fmt4);

        // 8) name table (Family = "Tools3000 Sans", Subfamily = "Regular", Full = "Tools3000 Sans Regular")
        let records: [(u16, &str); 3] = [
            (1, "Tools3000 Sans"),
            (2, "Regular"),
            (4, "Tools3000 Sans Regular"),
        ];
        let mut str_blob = Vec::new();
        let mut name_tbl = Vec::new();
        let hdr_sz = 6 + records.len() * 12;
        name_tbl.extend_from_slice(&0u16.to_be_bytes());
        name_tbl.extend_from_slice(&(records.len() as u16).to_be_bytes());
        name_tbl.extend_from_slice(&(hdr_sz as u16).to_be_bytes());
        for (nid, text) in records {
            let off = str_blob.len() as u16;
            let mut u16_bytes = Vec::new();
            for u in text.encode_utf16() {
                u16_bytes.extend_from_slice(&u.to_be_bytes());
            }
            let len = u16_bytes.len() as u16;
            str_blob.extend_from_slice(&u16_bytes);
            name_tbl.extend_from_slice(&3u16.to_be_bytes()); // Windows
            name_tbl.extend_from_slice(&1u16.to_be_bytes()); // Unicode BMP
            name_tbl.extend_from_slice(&0x0409u16.to_be_bytes());
            name_tbl.extend_from_slice(&nid.to_be_bytes());
            name_tbl.extend_from_slice(&len.to_be_bytes());
            name_tbl.extend_from_slice(&off.to_be_bytes());
        }
        name_tbl.extend_from_slice(&str_blob);

        // 9) OS/2 (v0 = 78B, weight = 500)
        let mut os2 = vec![0u8; 78];
        os2[0..2].copy_from_slice(&0u16.to_be_bytes());
        os2[4..6].copy_from_slice(&500u16.to_be_bytes());

        // 10) post (32B, format 3.0)
        let mut post = vec![0u8; 32];
        post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"OS/2", os2),
            (b"cmap", cmap),
            (b"glyf", g1),
            (b"head", head),
            (b"hhea", hhea),
            (b"hmtx", hmtx),
            (b"loca", loca),
            (b"maxp", maxp),
            (b"name", name_tbl),
            (b"post", post),
        ];
        tables.sort_by(|a, b| a.0.cmp(b.0));

        let n = tables.len();
        let dir_end = 12 + n * 16;
        let mut sfnt = vec![0u8; dir_end];
        sfnt[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        sfnt[4..6].copy_from_slice(&(n as u16).to_be_bytes());
        sfnt[6..8].copy_from_slice(&128u16.to_be_bytes());
        sfnt[8..10].copy_from_slice(&3u16.to_be_bytes());
        sfnt[10..12].copy_from_slice(&((n as u16) * 16 - 128).to_be_bytes());

        for (i, (tag, data)) in tables.into_iter().enumerate() {
            let off = sfnt.len() as u32;
            let len = data.len() as u32;
            sfnt.extend_from_slice(&data);
            while !sfnt.len().is_multiple_of(4) {
                sfnt.push(0);
            }
            let rec = 12 + i * 16;
            sfnt[rec..rec + 4].copy_from_slice(tag);
            sfnt[rec + 8..rec + 12].copy_from_slice(&off.to_be_bytes());
            sfnt[rec + 12..rec + 16].copy_from_slice(&len.to_be_bytes());
        }
        sfnt
    }

    fn wrap_sfnt_as_woff(sfnt: &[u8]) -> Vec<u8> {
        let num_tables = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
        let mut woff_dir = Vec::new();
        let mut woff_data = Vec::new();
        let data_start = 44 + num_tables * 20;

        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = &sfnt[rec..rec + 4];
            let orig_cs = &sfnt[rec + 4..rec + 8];
            let orig_off = u32::from_be_bytes(sfnt[rec + 8..rec + 12].try_into().unwrap()) as usize;
            let orig_len = u32::from_be_bytes(sfnt[rec + 12..rec + 16].try_into().unwrap()) as usize;
            let raw_tbl = &sfnt[orig_off..orig_off + orig_len];

            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(raw_tbl).unwrap();
            let comp = enc.finish().unwrap();
            let (stored, comp_len) = if comp.len() < orig_len {
                let l = comp.len();
                (comp, l)
            } else {
                (raw_tbl.to_vec(), orig_len)
            };

            let w_off = (data_start + woff_data.len()) as u32;
            woff_data.extend_from_slice(&stored);
            while !woff_data.len().is_multiple_of(4) {
                woff_data.push(0);
            }

            woff_dir.extend_from_slice(tag);
            woff_dir.extend_from_slice(&w_off.to_be_bytes());
            woff_dir.extend_from_slice(&(comp_len as u32).to_be_bytes());
            woff_dir.extend_from_slice(&(orig_len as u32).to_be_bytes());
            woff_dir.extend_from_slice(orig_cs);
        }

        let total_len = (data_start + woff_data.len()) as u32;
        let mut out = vec![0u8; 44];
        out[0..4].copy_from_slice(&MAGIC_WOFF.to_be_bytes());
        out[4..8].copy_from_slice(&sfnt[0..4]); // flavor
        out[8..12].copy_from_slice(&total_len.to_be_bytes());
        out[12..14].copy_from_slice(&(num_tables as u16).to_be_bytes());
        out[16..20].copy_from_slice(&(sfnt.len() as u32).to_be_bytes());
        out.extend_from_slice(&woff_dir);
        out.extend_from_slice(&woff_data);
        out
    }

    #[test]
    fn ttf_and_woff_extract_metadata_and_render_sample_png() {
        let ttf = build_minimal_ttf_with_glyph_a();
        let res_ttf = inspect_font_bytes(&ttf, "fallback", "ttf");
        assert!(res_ttf.ok);
        assert_eq!(res_ttf.format, "TTF");
        assert_eq!(res_ttf.family_name, "Tools3000 Sans");
        assert_eq!(res_ttf.subfamily_name, "Regular");
        assert_eq!(res_ttf.weight_class, 500);
        assert_eq!(res_ttf.glyph_count, 2);
        assert!(res_ttf.sample_data_uri.starts_with("data:image/png;base64,"));

        let woff = wrap_sfnt_as_woff(&ttf);
        let res_woff = inspect_font_bytes(&woff, "fallback", "woff");
        assert!(res_woff.ok);
        assert_eq!(res_woff.format, "WOFF");
        assert_eq!(res_woff.family_name, "Tools3000 Sans");
        assert!(res_woff.sample_data_uri.starts_with("data:image/png;base64,"));

        // 256 表 * 16 MiB = 4 GiB WOFF 炸弹必须立即拦截返回 None
        let num_tables = 256usize;
        let mut bomb = vec![0u8; 44 + num_tables * 20 + 16];
        bomb[0..4].copy_from_slice(&MAGIC_WOFF.to_be_bytes());
        bomb[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        bomb[12..14].copy_from_slice(&(num_tables as u16).to_be_bytes());
        bomb[16..20].copy_from_slice(&(1024u32).to_be_bytes());
        let data_off = (44 + num_tables * 20) as u32;
        for i in 0..num_tables {
            let rec = 44 + i * 20;
            bomb[rec..rec + 4].copy_from_slice(b"test");
            bomb[rec + 4..rec + 8].copy_from_slice(&data_off.to_be_bytes());
            bomb[rec + 8..rec + 12].copy_from_slice(&4u32.to_be_bytes());
            bomb[rec + 12..rec + 16].copy_from_slice(&(16u32 * 1024 * 1024).to_be_bytes());
        }
        assert!(decode_woff_to_sfnt(&bomb).is_none());
    }
}
