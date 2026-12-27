//! `worker-ort` 专属 PP-OCRv4/v5/v6 三段式 ONNX Runtime 真实推理引擎。
//!
//! 物理隔离红线（方案 A+）：
//! - 仅在 `#[cfg(feature = "worker-ort")]` 下编译，主宿主 0 链接 `onnxruntime`；
//! - 实现模型包多语种发现、ONNX Protobuf 内嵌字典提取 (`field 14` / `0x72`)、PP-OCRv5 `ir_version` 检验与兼容、
//!   Stage-1 DBNet 切片检测、Stage-2 180 度方向分类、Stage-3 SVTR/CRNN 48px 批推理、CTC 解码、
//!   字符框逆透视回投、同形字纠偏、XY-Cut 排版、段落合并、表格重建与 96x320 Canary 闭环自检。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::engines::deep_postprocess::{
    DET_BINARY_THRESH, DET_BOX_SCORE_THRESH, DET_UNCLIP_RATIO, decode_ctc_greedy,
    postprocess_db_map, project_char_spans_to_image, warp_perspective_quad,
};
use crate::engines::ort_runtime::{
    DynamicOrtRuntime, GraphOptimizationLevel, ORT_API_VERSION_MIN, OrtAllocatorType, OrtEnvGuard,
    OrtLoggingLevel, OrtMemType, OrtMemoryInfoGuard, OrtSessionGuard, OrtSessionOptionsGuard,
    OrtValueGuard, is_valid_onnx_buffer, run_canary_self_test,
};
use crate::engines::tile_detector::{DEFAULT_DET_MAX_SIDE_LEN, DeepOcrTileDetector, dedup_tiled_detections};
use crate::policy::dedup::deduplicate_cross_block_overlaps;
use crate::policy::homoglyph::correct_line_ascii_homoglyphs;
use crate::policy::layout_xycut::assemble_recognized_blocks_with_layout;
use crate::policy::paragraph_merge::smart_merge_paragraphs_with_layout;
use crate::policy::table::{OcrTableGrid, reconstruct_table};
use crate::types::{
    CtcDecodeOutput, DbDetectedQuad, DeepOcrRunStats, OcrError, OcrImage, OcrResult, PixelRect,
    Point2f,
};

pub const DET_IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const DET_IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];
pub const CLS_HEIGHT: u32 = 48;
pub const CLS_WIDTH: u32 = 192;
pub const CLS_ROTATE_180_THRESH: f32 = 0.90;
pub const REC_TARGET_HEIGHT: u32 = 48;
pub const REC_MAX_WIDTH: u32 = 960;
pub const REC_MIN_LINE_CONFIDENCE: f32 = 0.35;
pub const MIN_DICT_KEYS_EMBEDDED: usize = 16;
pub const MAX_ONNX_MODEL_BYTES: u64 = 192 * 1024 * 1024;
pub const KNOWN_SCRIPT_DIRS: [&str; 4] = ["latin", "cyrillic", "arabic", "devanagari"];

// ── 后端类别与模型包元数据 ────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeepOcrBackendKind {
    OrtDirectMl,
    OrtCpu,
}

impl DeepOcrBackendKind {
    pub const fn as_tier_str(self) -> &'static str {
        match self {
            Self::OrtDirectMl => "ort_ppocr_dml",
            Self::OrtCpu => "ort_ppocr_cpu",
        }
    }

    pub const fn as_backend_name(self) -> &'static str {
        match self {
            Self::OrtDirectMl => "ort_dml_gpu",
            Self::OrtCpu => "ort_cpu",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrScriptPack {
    pub script_id: String,
    pub rec_model_path: PathBuf,
    pub dict_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrModelPack {
    pub model_dir: PathBuf,
    pub generation: String,
    pub det_model_path: PathBuf,
    pub cls_model_path: Option<PathBuf>,
    pub rec_model_path: PathBuf,
    pub dict_path: Option<PathBuf>,
    pub script_packs: Vec<OcrScriptPack>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OnnxModelProtoSummary {
    pub ir_version: u64,
    pub max_default_opset: u64,
    pub has_graph: bool,
    pub has_embedded_dict: bool,
}

/// OCR 整页推理结构化输出（含段落合并结果与表格网格重建）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeepOcrPageOutput {
    pub lines: Vec<OcrResult>,
    pub stats: DeepOcrRunStats,
    pub merged_text: String,
    pub table_grid: OcrTableGrid,
    pub tier: String,
}

// ── ONNX Protobuf 解析、字典提取与 ir_version 检验 ─────────────────────────────

fn read_varint(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    while *cursor < data.len() && shift < 64 {
        let b = data[*cursor];
        *cursor += 1;
        val |= u64::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift += 7;
    }
    None
}

fn skip_wire_field(data: &[u8], cursor: &mut usize, wire: u32) -> bool {
    match wire {
        0 => read_varint(data, cursor).is_some(),
        1 => {
            if data.len() - *cursor < 8 {
                return false;
            }
            *cursor += 8;
            true
        }
        2 => {
            let Some(len) = read_varint(data, cursor) else {
                return false;
            };
            let Ok(len_us) = usize::try_from(len) else {
                return false;
            };
            if data.len() - *cursor < len_us {
                return false;
            }
            *cursor += len_us;
            true
        }
        5 => {
            if data.len() - *cursor < 4 {
                return false;
            }
            *cursor += 4;
            true
        }
        _ => false,
    }
}

fn parse_metadata_entry<'a>(entry: &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let mut pos = 0usize;
    let mut key: &'a [u8] = &[];
    let mut val: &'a [u8] = &[];
    while pos < entry.len() {
        let tag = read_varint(entry, &mut pos)?;
        if tag == 0 {
            return None;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        if wire == 2 {
            let len = usize::try_from(read_varint(entry, &mut pos)?).ok()?;
            if entry.len() - pos < len {
                return None;
            }
            let slice = &entry[pos..pos + len];
            pos += len;
            if field == 1 {
                key = slice;
            } else if field == 2 {
                val = slice;
            }
        } else if !skip_wire_field(entry, &mut pos, wire) {
            return None;
        }
    }
    Some((key, val))
}

fn split_dict_payload_lines(payload: &[u8]) -> Option<Vec<String>> {
    let text = std::str::from_utf8(payload).ok()?;
    let mut keys = Vec::new();
    for (idx, raw_line) in text.split('\n').enumerate() {
        let mut line = raw_line.trim_end_matches(['\r', '\n']);
        if idx == 0 {
            line = line.strip_prefix('\u{FEFF}').unwrap_or(line);
        }
        if !line.is_empty() {
            keys.push(line.to_string());
        }
    }
    if keys.len() >= MIN_DICT_KEYS_EMBEDDED {
        Some(keys)
    } else {
        None
    }
}

/// 检验 ONNX ModelProto 的 `ir_version`、`opset_import` 与内嵌字典元数据状态（兼容 PP-OCRv4/v5/v6）。
pub fn inspect_onnx_model_proto(data: &[u8]) -> Option<OnnxModelProtoSummary> {
    if !is_valid_onnx_buffer(data, 16) {
        return None;
    }
    let mut summary = OnnxModelProtoSummary::default();
    let mut pos = 0usize;
    while pos < data.len() {
        let tag = read_varint(data, &mut pos)?;
        if tag == 0 {
            break;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        match (field, wire) {
            (1, 0) => {
                summary.ir_version = read_varint(data, &mut pos)?;
            }
            (7, 2) => {
                let len = usize::try_from(read_varint(data, &mut pos)?).ok()?;
                if data.len() - pos < len {
                    return None;
                }
                summary.has_graph = len > 0;
                pos += len;
            }
            (8, 2) => {
                let len = usize::try_from(read_varint(data, &mut pos)?).ok()?;
                if data.len() - pos < len {
                    return None;
                }
                let sub = &data[pos..pos + len];
                pos += len;
                let mut sp = 0usize;
                let mut domain: &[u8] = &[];
                let mut ver = 0u64;
                while sp < sub.len() {
                    let Some(st) = read_varint(sub, &mut sp) else {
                        break;
                    };
                    if st == 0 {
                        break;
                    }
                    let sw = (st & 0x07) as u32;
                    let sf = (st >> 3) as u32;
                    if sf == 1 && sw == 2 {
                        let Ok(sl) = usize::try_from(read_varint(sub, &mut sp).unwrap_or(usize::MAX as u64)) else {
                            break;
                        };
                        if sub.len() - sp < sl {
                            break;
                        }
                        domain = &sub[sp..sp + sl];
                        sp += sl;
                    } else if sf == 2 && sw == 0 {
                        ver = read_varint(sub, &mut sp).unwrap_or(0);
                    } else if !skip_wire_field(sub, &mut sp, sw) {
                        break;
                    }
                }
                if (domain.is_empty() || domain == b"ai.onnx") && ver > summary.max_default_opset {
                    summary.max_default_opset = ver;
                }
            }
            (14, 2) => {
                let len = usize::try_from(read_varint(data, &mut pos)?).ok()?;
                if data.len() - pos < len {
                    return None;
                }
                let sub = &data[pos..pos + len];
                pos += len;
                if let Some((k, v)) = parse_metadata_entry(sub)
                    && (k == b"character" || k == b"dict")
                    && !v.is_empty()
                {
                    summary.has_embedded_dict = true;
                }
            }
            _ => {
                if !skip_wire_field(data, &mut pos, wire) {
                    return None;
                }
            }
        }
    }
    Some(summary)
}

/// 针对旧版推理引擎的 PP-OCRv5/v6 高 `ir_version` 在内存中执行安全钳位（opset<=12 钳至 7，否则 8）。
pub fn clamp_onnx_ir_version(onnx_bytes: &mut [u8]) -> bool {
    let Some(summary) = inspect_onnx_model_proto(onnx_bytes) else {
        return false;
    };
    let mut pos = 0usize;
    while pos < onnx_bytes.len() {
        let Some(tag) = read_varint(onnx_bytes, &mut pos) else {
            return false;
        };
        if tag == 0 {
            return false;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        if field == 1 && wire == 0 {
            let val_start = pos;
            let Some(val) = read_varint(onnx_bytes, &mut pos) else {
                return false;
            };
            if pos - val_start == 1 && val <= 127 {
                let target_ir = if summary.max_default_opset > 0 && summary.max_default_opset <= 12 {
                    7
                } else {
                    8
                };
                if val > target_ir {
                    onnx_bytes[val_start] = target_ir as u8;
                    return true;
                }
            }
            return false;
        }
        if !skip_wire_field(onnx_bytes, &mut pos, wire) {
            return false;
        }
    }
    false
}

/// 从 ONNX `ModelProto.metadata_props`（field 14, tag `0x72`）提取 `"character"` / `"dict"` 词典行（带尾部特征兜底）。
pub fn extract_embedded_character_dict_from_onnx(data: &[u8]) -> Option<Vec<String>> {
    if data.len() < 32 {
        return None;
    }

    // 路径 1: 标准 Protobuf ModelProto 顶层遍历 metadata_props (field 14, wire type 2 => 0x72)
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(tag) = read_varint(data, &mut pos) else {
            break;
        };
        if tag == 0 {
            break;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        if wire == 2 {
            let Some(len_u64) = read_varint(data, &mut pos) else {
                break;
            };
            let Ok(len) = usize::try_from(len_u64) else {
                break;
            };
            if data.len() - pos < len {
                break;
            }
            if field == 14
                && let Some((k, v)) = parse_metadata_entry(&data[pos..pos + len])
                && (k == b"character" || k == b"dict")
                && !v.is_empty()
                && let Some(keys) = split_dict_payload_lines(v)
            {
                return Some(keys);
            }
            pos += len;
        } else if !skip_wire_field(data, &mut pos, wire) {
            break;
        }
    }

    // 路径 2: 尾部特征标记兜底扫描 (`\x0A\x09character\x12` 或 `\x0A\x04dict\x12`)
    const CHAR_MARKER: &[u8] = b"\x0A\x09character\x12";
    const DICT_MARKER: &[u8] = b"\x0A\x04dict\x12";
    let scan_window = data.len().min(512 * 1024);
    let scan_start = data.len() - scan_window;
    for marker in [CHAR_MARKER, DICT_MARKER] {
        let mut i = scan_start;
        while i + marker.len() < data.len() {
            if &data[i..i + marker.len()] == marker {
                let mut vpos = i + marker.len();
                if let Some(vlen_u64) = read_varint(data, &mut vpos)
                    && let Ok(vlen) = usize::try_from(vlen_u64)
                    && vlen > 0
                    && data.len() - vpos >= vlen
                    && let Some(keys) = split_dict_payload_lines(&data[vpos..vpos + vlen])
                {
                    return Some(keys);
                }
            }
            i += 1;
        }
    }
    None
}

/// 从磁盘字典文件加载字符行（自动剥离 UTF-8 BOM）。
pub fn load_dictionary_file(dict_path: &Path) -> Option<Vec<String>> {
    let raw = fs::read(dict_path).ok()?;
    split_dict_payload_lines(&raw)
}

/// 为 CTC 词表前置 blank token `""`（下标 0 为 blank，1..=N 为字符键）。
pub fn build_ctc_vocab_with_blank(keys: &[String]) -> Vec<String> {
    let mut vocab = Vec::with_capacity(keys.len() + 1);
    vocab.push(String::new());
    vocab.extend(keys.iter().cloned());
    vocab
}

/// 综合加载识别模型字典（优先 ONNX 内嵌 `metadata_props`，回退 `ppocr_keys_v1.txt`），并返回不含 blank 的纯键与含前导 blank `""` 的 CTC 词表。
pub fn load_ocr_dictionary(
    rec_model_path: &Path,
    fallback_dict_path: Option<&Path>,
) -> Result<(Vec<String>, Vec<String>), OcrError> {
    let meta = fs::metadata(rec_model_path)
        .map_err(|e| OcrError::IoError(format!("stat rec model failed: {e}")))?;
    if meta.len() == 0 || meta.len() > MAX_ONNX_MODEL_BYTES {
        return Err(OcrError::InvalidInput(format!(
            "rec model size {} out of bounds",
            meta.len()
        )));
    }
    let bytes = fs::read(rec_model_path)
        .map_err(|e| OcrError::IoError(format!("read rec model failed: {e}")))?;

    let raw_keys = if let Some(embedded) = extract_embedded_character_dict_from_onnx(&bytes) {
        embedded
    } else if let Some(dict_p) = fallback_dict_path
        && let Some(file_keys) = load_dictionary_file(dict_p)
    {
        file_keys
    } else {
        return Err(OcrError::EngineUnavailable(format!(
            "no embedded character dict or ppocr_keys_v1.txt found for {}",
            rec_model_path.display()
        )));
    };
    let vocab_with_blank = build_ctc_vocab_with_blank(&raw_keys);
    Ok((raw_keys, vocab_with_blank))
}

// ── 模型包目录扫描与多语种发现 ────────────────────────────────────────────────

fn first_existing_file(dir: &Path, candidates: &[&str]) -> Option<PathBuf> {
    for name in candidates {
        let p = dir.join(name);
        if p.is_file() && fs::metadata(&p).is_ok_and(|m| m.len() >= 16) {
            return Some(p);
        }
    }
    None
}

fn find_onnx_matching(dir: &Path, must_contain: &str) -> Option<PathBuf> {
    let rd = fs::read_dir(dir).ok()?;
    let mut matches: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("onnx"))
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().contains(must_contain))
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

pub fn normalize_script_language(raw: Option<&str>) -> Option<&'static str> {
    let s = raw?.trim().to_ascii_lowercase();
    if s.is_empty() || s == "auto" || s == "cjk" || s == "zh" || s == "zh-cn" || s == "zh-hans" {
        return None;
    }
    if matches!(
        s.as_str(),
        "latin" | "en" | "fr" | "de" | "es" | "pt" | "pt-br" | "it" | "vi" | "id" | "tr"
    ) {
        return Some("latin");
    }
    if matches!(s.as_str(), "cyrillic" | "ru" | "uk" | "bg" | "sr" | "be") {
        return Some("cyrillic");
    }
    if matches!(s.as_str(), "arabic" | "ar" | "fa" | "ur") {
        return Some("arabic");
    }
    if matches!(s.as_str(), "devanagari" | "hi" | "mr" | "ne" | "sa") {
        return Some("devanagari");
    }
    if matches!(s.as_str(), "korean" | "ko" | "kr") {
        return Some("korean");
    }
    if matches!(s.as_str(), "thai" | "th") {
        return Some("thai");
    }
    if matches!(s.as_str(), "japan" | "ja" | "jp") {
        return Some("japan");
    }
    None
}

/// 扫描 `model_dir`（默认 `<dataDir>/models/ocr`）及其 `scripts/{latin,cyrillic,arabic,devanagari}` 多语种扩展包。
pub fn discover_ocr_model_pack(model_dir: &Path) -> Result<OcrModelPack, OcrError> {
    if !model_dir.is_dir() {
        return Err(OcrError::EngineUnavailable(format!(
            "OCR model directory does not exist: {}",
            model_dir.display()
        )));
    }

    let det_path = first_existing_file(
        model_dir,
        &[
            "PP-OCRv6_det_small.onnx",
            "ch_PP-OCRv5_det.onnx",
            "ch_PP-OCRv5_det_infer.onnx",
            "ch_PP-OCRv4_det.onnx",
            "ch_PP-OCRv4_det_infer.onnx",
            "det.onnx",
        ],
    )
    .or_else(|| find_onnx_matching(model_dir, "det"))
    .ok_or_else(|| {
        OcrError::EngineUnavailable(format!(
            "no DBNet det ONNX model found in {}",
            model_dir.display()
        ))
    })?;

    let cls_path = first_existing_file(
        model_dir,
        &[
            "ch_ppocr_mobile_v2.0_cls.onnx",
            "ch_ppocr_mobile_v2.0_cls_infer.onnx",
            "cls.onnx",
        ],
    )
    .or_else(|| find_onnx_matching(model_dir, "cls"));

    let rec_path = first_existing_file(
        model_dir,
        &[
            "PP-OCRv6_rec_medium.onnx",
            "PP-OCRv6_rec_small.onnx",
            "ch_PP-OCRv5_rec.onnx",
            "ch_PP-OCRv5_rec_infer.onnx",
            "ch_PP-OCRv4_rec.onnx",
            "ch_PP-OCRv4_rec_infer.onnx",
            "ch_PP-OCRv4_rec_server.onnx",
            "rec.onnx",
        ],
    )
    .or_else(|| find_onnx_matching(model_dir, "rec"))
    .ok_or_else(|| {
        OcrError::EngineUnavailable(format!(
            "no SVTR/CRNN rec ONNX model found in {}",
            model_dir.display()
        ))
    })?;

    let det_name = det_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let generation = if det_name.contains("v6") {
        "v6"
    } else if det_name.contains("v5") {
        "v5"
    } else {
        "v4"
    }
    .to_string();

    let dict_path = first_existing_file(model_dir, &["ppocr_keys_v1.txt", "dict.txt", "keys.txt"]);

    // 扫描 scripts/{latin,cyrillic,arabic,devanagari} 及根目录下兼容命名多语种扩展包
    let mut script_packs = Vec::new();
    let mut seen_scripts = HashSet::new();
    let scripts_root = model_dir.join("scripts");
    for script_id in KNOWN_SCRIPT_DIRS {
        let sub_dir = scripts_root.join(script_id);
        if sub_dir.is_dir() {
            let sub_rec = first_existing_file(
                &sub_dir,
                &[
                    &format!("{script_id}.onnx"),
                    &format!("{script_id}_PP-OCRv5_rec_mobile.onnx"),
                    "rec.onnx",
                ],
            )
            .or_else(|| find_onnx_matching(&sub_dir, ".onnx"))
            .or_else(|| find_onnx_matching(&sub_dir, "rec"));
            if let Some(rec_p) = sub_rec {
                let d_p = first_existing_file(&sub_dir, &["dict.txt", "keys.txt", "ppocr_keys_v1.txt"]);
                seen_scripts.insert(script_id.to_string());
                script_packs.push(OcrScriptPack {
                    script_id: script_id.to_string(),
                    rec_model_path: rec_p,
                    dict_path: d_p,
                });
            }
        }
    }

    for &(script_id, root_file) in &[
        ("latin", "latin_PP-OCRv5_rec_mobile.onnx"),
        ("cyrillic", "cyrillic_PP-OCRv5_rec_mobile.onnx"),
        ("arabic", "arabic_PP-OCRv5_rec_mobile.onnx"),
        ("korean", "korean_PP-OCRv5_rec_mobile.onnx"),
        ("thai", "th_PP-OCRv5_rec_mobile.onnx"),
        ("japan", "japan_PP-OCRv4_rec_mobile.onnx"),
    ] {
        if seen_scripts.contains(script_id) {
            continue;
        }
        let p = model_dir.join(root_file);
        if p.is_file() && fs::metadata(&p).is_ok_and(|m| m.len() >= 16) {
            seen_scripts.insert(script_id.to_string());
            script_packs.push(OcrScriptPack {
                script_id: script_id.to_string(),
                rec_model_path: p,
                dict_path: None,
            });
        }
    }

    Ok(OcrModelPack {
        model_dir: model_dir.to_path_buf(),
        generation,
        det_model_path: det_path,
        cls_model_path: cls_path,
        rec_model_path: rec_path,
        dict_path,
        script_packs,
    })
}

// ── 3-Stage 纯 Rust 预处理 & CTC 行解码原语 ──────────────────────────────────

/// 计算 DBNet 32 倍数对齐缩放尺寸及反投影比例 `(aligned_w, aligned_h, ratio_w, ratio_h)`。
pub fn compute_det_resize_dims_32_aligned(
    in_w: u32,
    in_h: u32,
    max_side_len: u32,
) -> (u32, u32, f32, f32) {
    let w = in_w.max(1);
    let h = in_h.max(1);
    let max_side = w.max(h);
    let max_limit = max_side_len.max(32);
    let desired_ratio = if max_side > max_limit {
        (max_limit as f32) / (max_side as f32)
    } else if max_side < 240 {
        2.0
    } else if max_side < 1180 {
        1.55f32.min((max_limit as f32) / (max_side as f32))
    } else {
        1.0
    };
    let align_w = ((((w as f32) * desired_ratio) / 32.0).round() as u32 * 32).max(32);
    let align_h = ((((h as f32) * desired_ratio) / 32.0).round() as u32 * 32).max(32);
    let ratio_w = (align_w as f32) / (w as f32);
    let ratio_h = (align_h as f32) / (h as f32);
    (align_w, align_h, ratio_w, ratio_h)
}

/// Stage 1 DBNet 预处理：缩放到 32 倍数尺寸并转换为 BGR NCHW f32（ImageNet 均值方差归一化）。
pub fn preprocess_det_bgr_nchw_f32(
    image: &OcrImage,
    max_side_len: u32,
) -> Result<(Vec<f32>, [i64; 4], f32, f32), OcrError> {
    if image.is_empty() {
        return Err(OcrError::InvalidInput("empty image for det".into()));
    }
    let (align_w, align_h, ratio_w, ratio_h) =
        compute_det_resize_dims_32_aligned(image.width, image.height, max_side_len);
    let bgr = image.to_bgr8();
    let resized = if align_w == bgr.width && align_h == bgr.height {
        bgr
    } else if ratio_w < 1.0 && ratio_h < 1.0 {
        bgr.resize_area(align_w, align_h)
            .ok_or_else(|| OcrError::RuntimeFailure("det resize_area failed".into()))?
    } else {
        bgr.resize_bilinear(align_w, align_h)
            .ok_or_else(|| OcrError::RuntimeFailure("det resize_bilinear failed".into()))?
    };

    let plane = (align_h as usize) * (align_w as usize);
    let mut tensor = vec![0.0f32; 3 * plane];
    let inv255 = 1.0f32 / 255.0f32;
    let inv_std = [
        1.0f32 / DET_IMAGENET_STD[0],
        1.0f32 / DET_IMAGENET_STD[1],
        1.0f32 / DET_IMAGENET_STD[2],
    ];

    let (c0, rest) = tensor.split_at_mut(plane);
    let (c1, c2) = rest.split_at_mut(plane);
    for y in 0..align_h {
        let row = resized.row(y);
        let base = (y as usize) * (align_w as usize);
        for x in 0..align_w as usize {
            let px = &row[x * 3..x * 3 + 3];
            c0[base + x] = (f32::from(px[0]) * inv255 - DET_IMAGENET_MEAN[0]) * inv_std[0];
            c1[base + x] = (f32::from(px[1]) * inv255 - DET_IMAGENET_MEAN[1]) * inv_std[1];
            c2[base + x] = (f32::from(px[2]) * inv255 - DET_IMAGENET_MEAN[2]) * inv_std[2];
        }
    }
    Ok((
        tensor,
        [1, 3, i64::from(align_h), i64::from(align_w)],
        ratio_w,
        ratio_h,
    ))
}

/// Stage 2 Cls 预处理：`48x192` BGR NCHW f32 归一化 `(v / 255.0 - 0.5) / 0.5`。
pub fn preprocess_cls_bgr_nchw_f32(crop: &OcrImage) -> Result<(Vec<f32>, [i64; 4]), OcrError> {
    if crop.is_empty() {
        return Err(OcrError::InvalidInput("empty crop for cls".into()));
    }
    let aspect = (crop.width as f32) / (crop.height.max(1) as f32);
    let resized_w = ((CLS_HEIGHT as f32) * aspect)
        .ceil()
        .clamp(8.0, CLS_WIDTH as f32) as u32;
    let bgr = crop.to_bgr8();
    let resized = bgr
        .resize_bilinear(resized_w, CLS_HEIGHT)
        .ok_or_else(|| OcrError::RuntimeFailure("cls resize failed".into()))?;

    let plane = (CLS_HEIGHT as usize) * (CLS_WIDTH as usize);
    let mut tensor = vec![0.0f32; 3 * plane];
    let scale = 2.0f32 / 255.0f32;
    let (c0, rest) = tensor.split_at_mut(plane);
    let (c1, c2) = rest.split_at_mut(plane);
    for y in 0..CLS_HEIGHT {
        let row = resized.row(y);
        let base = (y as usize) * (CLS_WIDTH as usize);
        for x in 0..resized_w as usize {
            let px = &row[x * 3..x * 3 + 3];
            c0[base + x] = f32::from(px[0]) * scale - 1.0;
            c1[base + x] = f32::from(px[1]) * scale - 1.0;
            c2[base + x] = f32::from(px[2]) * scale - 1.0;
        }
    }
    Ok((
        tensor,
        [1, 3, i64::from(CLS_HEIGHT), i64::from(CLS_WIDTH)],
    ))
}

/// 计算 Stage 3 Rec 保持纵横比缩放至高度 48px 后的内容宽度。
#[inline]
pub fn compute_rec_scaled_width_48(crop_w: u32, crop_h: u32) -> u32 {
    let ratio = (crop_w.max(1) as f32) / (crop_h.max(1) as f32);
    ((REC_TARGET_HEIGHT as f32) * ratio)
        .ceil()
        .clamp(8.0, REC_MAX_WIDTH as f32) as u32
}

/// Stage 3 Rec 批量预处理输出：`(NCHW f32 缓冲, [B, 3, 48, W], 各样本有效宽度比例)`。
pub type RecBatchPreprocessOutput = (Vec<f32>, [i64; 4], Vec<f32>);

/// Stage 3 Rec 批量预处理：高度等比缩放到 48px，宽度对齐至批次内 32 倍数上限，右补零填充。
pub fn preprocess_rec_batch_bgr_nchw_f32(
    crops: &[&OcrImage],
) -> Result<RecBatchPreprocessOutput, OcrError> {
    if crops.is_empty() {
        return Err(OcrError::InvalidInput("empty rec batch".into()));
    }
    let mut scaled_crops = Vec::with_capacity(crops.len());
    let mut max_w = 32u32;
    for crop in crops {
        if crop.is_empty() {
            return Err(OcrError::InvalidInput("empty crop in rec batch".into()));
        }
        let target_w = compute_rec_scaled_width_48(crop.width, crop.height);
        max_w = max_w.max(target_w);
        let bgr = crop.to_bgr8();
        let resized = if bgr.height < REC_TARGET_HEIGHT {
            bgr.resize_bilinear(target_w, REC_TARGET_HEIGHT)
        } else {
            bgr.resize_area(target_w, REC_TARGET_HEIGHT)
        }
        .ok_or_else(|| OcrError::RuntimeFailure("rec resize failed".into()))?;
        scaled_crops.push(resized);
    }

    let aligned_w = (max_w.div_ceil(32) * 32).clamp(32, REC_MAX_WIDTH);
    let plane = (REC_TARGET_HEIGHT as usize) * (aligned_w as usize);
    let sample_floats = 3 * plane;
    let mut batch = vec![0.0f32; crops.len() * sample_floats];
    let mut valid_ratios = Vec::with_capacity(crops.len());
    let scale = 2.0f32 / 255.0f32;

    for (b, resized) in scaled_crops.iter().enumerate() {
        let copy_w = resized.width.min(aligned_w);
        valid_ratios.push((copy_w as f32) / (aligned_w as f32));
        let sample_slice = &mut batch[b * sample_floats..(b + 1) * sample_floats];
        let (c0, rest) = sample_slice.split_at_mut(plane);
        let (c1, c2) = rest.split_at_mut(plane);
        for y in 0..REC_TARGET_HEIGHT {
            let row = resized.row(y);
            let base = (y as usize) * (aligned_w as usize);
            for x in 0..copy_w as usize {
                let px = &row[x * 3..x * 3 + 3];
                c0[base + x] = f32::from(px[0]) * scale - 1.0;
                c1[base + x] = f32::from(px[1]) * scale - 1.0;
                c2[base + x] = f32::from(px[2]) * scale - 1.0;
            }
        }
    }

    Ok((
        batch,
        [
            crops.len() as i64,
            3,
            i64::from(REC_TARGET_HEIGHT),
            i64::from(aligned_w),
        ],
        valid_ratios,
    ))
}

/// 单行 SVTR/CRNN CTC Greedy 解码封装（去除首尾空白并同步修剪 `chars`）。
pub fn decode_ctc_greedy_line(
    logits_or_probs: &[f32],
    time_steps: usize,
    num_classes: usize,
    dict_keys: &[String],
    valid_width_ratio: f32,
) -> CtcDecodeOutput {
    let mut out = decode_ctc_greedy(
        logits_or_probs,
        time_steps,
        num_classes,
        dict_keys,
        valid_width_ratio,
    );
    while out.chars.first().is_some_and(|c| c.utf8_char == " ") {
        out.chars.remove(0);
    }
    while out.chars.last().is_some_and(|c| c.utf8_char == " ") {
        out.chars.pop();
    }
    if out.chars.is_empty() {
        return CtcDecodeOutput::default();
    }
    let mut text = String::new();
    let mut sum = 0.0f32;
    for ch in &out.chars {
        text.push_str(&ch.utf8_char);
        sum += ch.confidence;
    }
    out.text = text;
    out.confidence = sum / (out.chars.len() as f32);
    out
}

/// 180 度旋转图像（用于 Stage 2 方向纠偏）。
pub fn rotate_image_180(img: &OcrImage) -> OcrImage {
    let Some(mut out) = OcrImage::new_zeroed(img.width, img.height, img.format) else {
        return img.clone();
    };
    let ch = img.channels();
    for y in 0..img.height {
        let srow = img.row(y);
        let dy = img.height - 1 - y;
        let drow = out.row_mut(dy);
        for x in 0..img.width as usize {
            let dx = (img.width as usize) - 1 - x;
            drow[dx * ch..dx * ch + ch].copy_from_slice(&srow[x * ch..x * ch + ch]);
        }
    }
    out
}

// ── DeepOcrSession 完整三段式推理会话 ─────────────────────────────────────────

struct ActiveScriptSession {
    script_id: String,
    session: OrtSessionGuard,
    dict_keys: Vec<String>,
}

/// ONNX Runtime PP-OCRv4/v5/v6 真实推理会话（DML GPU 优先 + CPU EP 无缝回退 + 96x320 Canary 校验）。
///
/// 字段声明顺序严格锁定 Drop 逆序销毁铁律（Rust 按声明顺序从上到下 Drop）：
/// 1. 全部 `OrtSessionGuard`（`script_session`、`det_session`、`cls_session`、`rec_session`）
/// 2. `OrtMemoryInfoGuard` (`cpu_mem`)
/// 3. `OrtEnvGuard` (`env`)
/// 4. `Arc<DynamicOrtRuntime>` (`runtime`)
pub struct DeepOcrSession {
    script_session: Option<ActiveScriptSession>,
    det_session: OrtSessionGuard,
    cls_session: Option<OrtSessionGuard>,
    rec_session: OrtSessionGuard,
    cpu_mem: OrtMemoryInfoGuard,
    env: OrtEnvGuard,
    runtime: Arc<DynamicOrtRuntime>,
    pack: OcrModelPack,
    backend_kind: DeepOcrBackendKind,
    dict_keys: Vec<String>,
    vocab_with_blank: Vec<String>,
}

impl DeepOcrSession {
    /// 打开模型目录并初始化 ONNX Runtime 三段式流水线（含 DML 探测 + 96x320 Canary 自检与自动降级）。
    pub fn try_open(
        model_dir: &Path,
        language: Option<&str>,
        prefer_dml: bool,
    ) -> Result<Self, OcrError> {
        let runtime = Arc::new(DynamicOrtRuntime::load_from_application_dir(
            ORT_API_VERSION_MIN,
        )?);
        Self::try_open_with_runtime(runtime, model_dir, language, prefer_dml)
    }

    /// 使用显式加载的 `DynamicOrtRuntime` 打开推理会话（方便自定义 DLL 路径及单测注入）。
    pub fn try_open_with_runtime(
        runtime: Arc<DynamicOrtRuntime>,
        model_dir: &Path,
        language: Option<&str>,
        prefer_dml: bool,
    ) -> Result<Self, OcrError> {
        let pack = discover_ocr_model_pack(model_dir)?;
        let (dict_keys, vocab_with_blank) =
            load_ocr_dictionary(&pack.rec_model_path, pack.dict_path.as_deref())?;

        let try_dml = prefer_dml && runtime.has_dml_symbol();
        if try_dml {
            match Self::init_with_backend(
                Arc::clone(&runtime),
                &pack,
                &dict_keys,
                &vocab_with_blank,
                DeepOcrBackendKind::OrtDirectMl,
            ) {
                Ok(mut sess) => {
                    if let Err(err) = sess.verify_canary() {
                        t3k_logging::t3k_warn!(
                            "DeepOcrSession DirectML Canary 自检失败，降级 CPU EP: {}",
                            err
                        );
                    } else {
                        if let Some(lang) = normalize_script_language(language) {
                            let _ = sess.ensure_script_session(lang);
                        }
                        return Ok(sess);
                    }
                }
                Err(err) => {
                    t3k_logging::t3k_warn!(
                        "DeepOcrSession DirectML EP 初始化失败，降级 CPU EP: {}",
                        err
                    );
                }
            }
        }

        let mut cpu_sess = Self::init_with_backend(
            runtime,
            &pack,
            &dict_keys,
            &vocab_with_blank,
            DeepOcrBackendKind::OrtCpu,
        )?;
        // 析构前先完成自检
        if let Err(err) = cpu_sess.verify_canary() {
            return Err(OcrError::RuntimeFailure(format!(
                "DeepOcrSession CPU Canary 自检失败: {err}"
            )));
        }
        if let Some(lang) = normalize_script_language(language) {
            let _ = cpu_sess.ensure_script_session(lang);
        }
        Ok(cpu_sess)
    }

    fn build_session_options(
        runtime: &Arc<DynamicOrtRuntime>,
        backend: DeepOcrBackendKind,
    ) -> Result<OrtSessionOptionsGuard, OcrError> {
        let mut opts = OrtSessionOptionsGuard::create(Arc::clone(runtime))?;
        opts.set_graph_optimization_level(GraphOptimizationLevel::EnableAll)?;
        let hw_threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4) as i32)
            .unwrap_or(2);
        opts.set_intra_op_num_threads(hw_threads)?;
        opts.set_inter_op_num_threads(1)?;
        if backend == DeepOcrBackendKind::OrtDirectMl {
            opts.try_append_execution_provider_dml(0)?;
        }
        Ok(opts)
    }

    fn load_session_compatible(
        env: &OrtEnvGuard,
        path: &Path,
        opts: &OrtSessionOptionsGuard,
    ) -> Result<OrtSessionGuard, OcrError> {
        match OrtSessionGuard::from_file(env, path, opts) {
            Ok(s) => Ok(s),
            Err(first_err) => {
                // 对 PP-OCRv5/v6 高 ir_version 执行内存级兼容重试
                let Ok(mut bytes) = fs::read(path) else {
                    return Err(first_err);
                };
                if clamp_onnx_ir_version(&mut bytes) {
                    OrtSessionGuard::from_memory(env, &bytes, opts)
                } else {
                    Err(first_err)
                }
            }
        }
    }

    fn init_with_backend(
        runtime: Arc<DynamicOrtRuntime>,
        pack: &OcrModelPack,
        dict_keys: &[String],
        vocab_with_blank: &[String],
        backend: DeepOcrBackendKind,
    ) -> Result<Self, OcrError> {
        let env = OrtEnvGuard::create(Arc::clone(&runtime), OrtLoggingLevel::Warning, "t3k_ocr")?;
        let cpu_mem = OrtMemoryInfoGuard::create_cpu(
            Arc::clone(&runtime),
            OrtAllocatorType::ArenaAllocator,
            OrtMemType::Default,
        )?;
        let opts = Self::build_session_options(&runtime, backend)?;
        let det_session = Self::load_session_compatible(&env, &pack.det_model_path, &opts)?;
        let rec_session = Self::load_session_compatible(&env, &pack.rec_model_path, &opts)?;
        // Cls 极轻量，统一放 CPU EP 省显存与重编译耗时
        let cls_session = if let Some(cls_p) = pack.cls_model_path.as_deref() {
            let cpu_opts = Self::build_session_options(&runtime, DeepOcrBackendKind::OrtCpu)?;
            Self::load_session_compatible(&env, cls_p, &cpu_opts).ok()
        } else {
            None
        };

        Ok(Self {
            script_session: None,
            det_session,
            cls_session,
            rec_session,
            cpu_mem,
            env,
            runtime,
            pack: pack.clone(),
            backend_kind: backend,
            dict_keys: dict_keys.to_vec(),
            vocab_with_blank: vocab_with_blank.to_vec(),
        })
    }

    #[inline]
    pub const fn backend_kind(&self) -> DeepOcrBackendKind {
        self.backend_kind
    }

    #[inline]
    pub const fn active_tier(&self) -> &'static str {
        self.backend_kind.as_tier_str()
    }

    #[inline]
    pub fn model_dir(&self) -> &Path {
        &self.pack.model_dir
    }

    #[inline]
    pub fn vocab_with_blank(&self) -> &[String] {
        &self.vocab_with_blank
    }

    /// 运行 96x320 合成 Canary 真实 Det+Rec 推理闭环自检。
    pub fn verify_canary(&mut self) -> Result<(), OcrError> {
        let runtime = Arc::clone(&self.runtime);
        let cpu_mem = &self.cpu_mem;
        let det_sess = &mut self.det_session;
        let rec_sess = &mut self.rec_session;
        let dict_keys = &self.dict_keys;

        let report = run_canary_self_test(
            |canary_img| {
                let (data, shape, _, _) = preprocess_det_bgr_nchw_f32(canary_img, 1280)
                    .map_err(|e| e.to_string())?;
                let in_val =
                    OrtValueGuard::from_f32_vec(Arc::clone(&runtime), cpu_mem, data, &shape)
                        .map_err(|e| e.to_string())?;
                let out_val = det_sess.run_single(&in_val).map_err(|e| e.to_string())?;
                let (dims, probs) = out_val.extract_f32_tensor().map_err(|e| e.to_string())?;
                let (map_h, map_w) = extract_hw_from_det_dims(&dims)?;
                Ok((probs, map_w, map_h))
            },
            |canary_img| {
                let crop = canary_img
                    .crop(PixelRect::new(14, 18, 292, 60))
                    .unwrap_or_else(|| canary_img.clone());
                let (data, shape, valid_ratios) =
                    preprocess_rec_batch_bgr_nchw_f32(&[&crop]).map_err(|e| e.to_string())?;
                let in_val =
                    OrtValueGuard::from_f32_vec(Arc::clone(&runtime), cpu_mem, data, &shape)
                        .map_err(|e| e.to_string())?;
                let out_val = rec_sess.run_single(&in_val).map_err(|e| e.to_string())?;
                let (dims, logits) = out_val.extract_f32_tensor().map_err(|e| e.to_string())?;
                let (seq_t, num_classes) = extract_tc_from_rec_dims(&dims)?;
                Ok(decode_ctc_greedy_line(
                    &logits,
                    seq_t,
                    num_classes,
                    dict_keys,
                    valid_ratios[0],
                ))
            },
        );

        if report.passed {
            Ok(())
        } else {
            Err(OcrError::RuntimeFailure(report.failure_reason))
        }
    }

    fn ensure_script_session(&mut self, script_id: &str) -> bool {
        if self
            .script_session
            .as_ref()
            .is_some_and(|s| s.script_id == script_id)
        {
            return true;
        }
        let Some(pack) = self
            .pack
            .script_packs
            .iter()
            .find(|p| p.script_id == script_id)
        else {
            return false;
        };
        let Ok((keys, _)) = load_ocr_dictionary(&pack.rec_model_path, pack.dict_path.as_deref())
        else {
            return false;
        };
        let Ok(opts) = Self::build_session_options(&self.runtime, DeepOcrBackendKind::OrtCpu)
        else {
            return false;
        };
        let Ok(session) = Self::load_session_compatible(&self.env, &pack.rec_model_path, &opts)
        else {
            return false;
        };
        self.script_session = Some(ActiveScriptSession {
            script_id: script_id.to_string(),
            session,
            dict_keys: keys,
        });
        true
    }

    fn run_det_single(&mut self, image: &OcrImage) -> Result<Vec<DbDetectedQuad>, OcrError> {
        let (data, shape, ratio_w, ratio_h) =
            preprocess_det_bgr_nchw_f32(image, DEFAULT_DET_MAX_SIDE_LEN as u32)?;
        let in_val =
            OrtValueGuard::from_f32_vec(Arc::clone(&self.runtime), &self.cpu_mem, data, &shape)?;
        let out_val = self.det_session.run_single(&in_val)?;
        let (dims, probs) = out_val.extract_f32_tensor()?;
        let (map_h, map_w) =
            extract_hw_from_det_dims(&dims).map_err(OcrError::RuntimeFailure)?;
        Ok(postprocess_db_map(
            &probs,
            map_w,
            map_h,
            image.width,
            image.height,
            ratio_w,
            ratio_h,
            DET_BINARY_THRESH,
            DET_BOX_SCORE_THRESH,
            DET_UNCLIP_RATIO,
        ))
    }

    fn check_rotate_180(&mut self, crop: &mut OcrImage) -> bool {
        let Some(cls_sess) = self.cls_session.as_mut() else {
            return false;
        };
        let Ok((data, shape)) = preprocess_cls_bgr_nchw_f32(crop) else {
            return false;
        };
        let Ok(in_val) =
            OrtValueGuard::from_f32_vec(Arc::clone(&self.runtime), &self.cpu_mem, data, &shape)
        else {
            return false;
        };
        let Ok(out_val) = cls_sess.run_single(&in_val) else {
            return false;
        };
        let Ok((_, probs)) = out_val.extract_f32_tensor() else {
            return false;
        };
        if probs.len() < 2 {
            return false;
        }
        let mut p0 = probs[0];
        let mut p1 = probs[1];
        if p0 < 0.0 || p1 < 0.0 || (p0 + p1) > 1.02 || (p0 + p1) < 0.98 {
            let m = p0.max(p1);
            let e0 = (p0 - m).exp();
            let e1 = (p1 - m).exp();
            p1 = e1 / (e0 + e1);
            p0 = e0 / (e0 + e1);
        }
        let _ = p0;
        if p1 >= CLS_ROTATE_180_THRESH {
            *crop = rotate_image_180(crop);
            return true;
        }
        false
    }

    /// 执行 PP-OCRv4/v5/v6 三段式全链路识别（含分片检测、方向纠偏、透视矫正、批识别、同形字、段落与表格重建）。
    pub fn recognize(
        &mut self,
        image: &OcrImage,
        language: Option<&str>,
    ) -> Result<DeepOcrPageOutput, OcrError> {
        if image.is_empty() {
            return Err(OcrError::InvalidInput("empty input image".into()));
        }
        let t_total = Instant::now();
        let bgr = image.to_bgr8();

        // Stage 1: DBNet 检测（常规图直通 / 超长图纵向滑窗切块 + 跨片去重）
        let t_det = Instant::now();
        let plan = DeepOcrTileDetector::plan_vertical_tiles(
            bgr.width as i32,
            bgr.height as i32,
            DEFAULT_DET_MAX_SIDE_LEN,
        );
        let quads = if !plan.use_tiling {
            self.run_det_single(&bgr)?
        } else {
            let mut per_tile = Vec::with_capacity(plan.tiles.len());
            for tile in &plan.tiles {
                let roi = PixelRect::new(0, tile.y_start, bgr.width as i32, tile.height());
                let tile_img = bgr
                    .crop(roi)
                    .ok_or_else(|| OcrError::RuntimeFailure("tile crop failed".into()))?;
                per_tile.push(self.run_det_single(&tile_img)?);
            }
            dedup_tiled_detections(&per_tile, &plan, bgr.width as i32, bgr.height as i32)
        };
        let det_ms = t_det.elapsed().as_millis() as i64;
        let detected_quads = quads.len() as u32;

        if quads.is_empty() {
            let stats = DeepOcrRunStats {
                total_ms: t_total.elapsed().as_millis() as i64,
                det_ms,
                detected_quads: 0,
                active_sessions: if self.cls_session.is_some() { 3 } else { 2 },
                active_tier: self.active_tier().to_string(),
                engine_generation: self.pack.generation.clone(),
                active_backend: self.backend_kind.as_backend_name().to_string(),
                detected_script: "cjk".to_string(),
                ..Default::default()
            };
            return Ok(DeepOcrPageOutput {
                lines: Vec::new(),
                stats,
                merged_text: String::new(),
                table_grid: OcrTableGrid::default(),
                tier: self.active_tier().to_string(),
            });
        }

        // Stage 2: 3x3 透视裁剪 + 可选 Cls 180 度方向纠偏
        let t_pack = Instant::now();
        struct PreparedCrop {
            line_box: PixelRect,
            crop: OcrImage,
            inv_h: [[f64; 3]; 3],
            rotated_vertical: bool,
            rotated_180: bool,
        }
        let mut prepared = Vec::with_capacity(quads.len());
        for quad in &quads {
            let Some(mut warped) = warp_perspective_quad(&bgr, quad.corners) else {
                continue;
            };
            if warped.image.width < 2 || warped.image.height < 2 {
                continue;
            }
            let rotated_180 = if warped.rotated_vertical {
                self.check_rotate_180(&mut warped.image)
            } else {
                false
            };
            let line_box = quad_bounding_rect(&quad.corners, bgr.width as i32, bgr.height as i32);
            prepared.push(PreparedCrop {
                line_box,
                crop: warped.image,
                inv_h: warped.inverse_homography,
                rotated_vertical: warped.rotated_vertical,
                rotated_180,
            });
        }
        let pack_ms = t_pack.elapsed().as_millis() as i64;
        if prepared.is_empty() {
            return Ok(DeepOcrPageOutput {
                tier: self.active_tier().to_string(),
                ..Default::default()
            });
        }

        // Stage 3: SVTR / CRNN 微批推理 + CTC Greedy 解码 + 字符盒逆透视反投影
        let t_rec = Instant::now();
        let req_script = normalize_script_language(language);
        let use_script = req_script.is_some_and(|s| self.ensure_script_session(s));
        let detected_script = if use_script {
            req_script.unwrap_or("cjk").to_string()
        } else {
            "cjk".to_string()
        };

        let strip_count = prepared.len() as u32;
        let mut decoded_lines = Vec::with_capacity(prepared.len());
        const REC_BATCH_SIZE: usize = 8;

        for chunk in prepared.chunks(REC_BATCH_SIZE) {
            let refs: Vec<&OcrImage> = chunk.iter().map(|p| &p.crop).collect();
            let (batch_data, shape, valid_ratios) = preprocess_rec_batch_bgr_nchw_f32(&refs)?;
            let in_val = OrtValueGuard::from_f32_vec(
                Arc::clone(&self.runtime),
                &self.cpu_mem,
                batch_data,
                &shape,
            )?;

            let (out_val, active_keys): (OrtValueGuard, &[String]) = if use_script {
                let s_ref = self.script_session.as_mut().expect("checked use_script");
                let out = s_ref.session.run_single(&in_val)?;
                (out, &s_ref.dict_keys)
            } else {
                let out = self.rec_session.run_single(&in_val)?;
                (out, &self.dict_keys)
            };

            let (dims, logits) = out_val.extract_f32_tensor()?;
            let (seq_t, num_classes) =
                extract_tc_from_rec_dims(&dims).map_err(OcrError::RuntimeFailure)?;
            let sample_floats = seq_t.saturating_mul(num_classes);
            for (b, prep) in chunk.iter().enumerate() {
                let off = b.saturating_mul(sample_floats);
                if off + sample_floats > logits.len() {
                    break;
                }
                let dec = decode_ctc_greedy_line(
                    &logits[off..off + sample_floats],
                    seq_t,
                    num_classes,
                    active_keys,
                    valid_ratios[b],
                );
                if dec.text.is_empty() || dec.confidence < REC_MIN_LINE_CONFIDENCE {
                    continue;
                }
                let char_boxes = project_char_spans_to_image(
                    &dec.text,
                    &dec.chars,
                    prep.crop.width,
                    prep.crop.height,
                    prep.rotated_180,
                    prep.rotated_vertical,
                    Some(&prep.inv_h),
                    prep.line_box,
                    bgr.width as i32,
                    bgr.height as i32,
                );
                let mut res = OcrResult {
                    text: dec.text,
                    confidence: dec.confidence,
                    box_rect: prep.line_box,
                    char_boxes,
                    layout_region_id: 0,
                    aligned_row_id: -1,
                };
                let _ = correct_line_ascii_homoglyphs(&mut res, Some(&bgr));
                decoded_lines.push(res);
            }
        }
        let rec_ms = t_rec.elapsed().as_millis() as i64;

        let _ = deduplicate_cross_block_overlaps(&mut decoded_lines);
        let assembled = assemble_recognized_blocks_with_layout(decoded_lines, Some(&bgr));
        let merged = smart_merge_paragraphs_with_layout(&assembled, None);
        let table_grid = reconstruct_table(&assembled);

        let stats = DeepOcrRunStats {
            total_ms: t_total.elapsed().as_millis() as i64,
            load_ms: 0,
            det_ms,
            pack_ms,
            rec_ms,
            refine_ms: 0,
            detected_quads,
            strip_count,
            server_refine_candidate_count: 0,
            server_refined_count: 0,
            active_sessions: if self.cls_session.is_some() { 3 } else { 2 }
                + u32::from(self.script_session.is_some()),
            auto_script_switched: use_script,
            bucket_profile: String::new(),
            detected_script,
            active_tier: self.active_tier().to_string(),
            engine_generation: self.pack.generation.clone(),
            active_backend: self.backend_kind.as_backend_name().to_string(),
        };

        Ok(DeepOcrPageOutput {
            lines: assembled,
            stats,
            merged_text: merged.text,
            table_grid,
            tier: self.active_tier().to_string(),
        })
    }
}

fn extract_hw_from_det_dims(dims: &[i64]) -> Result<(usize, usize), String> {
    match dims {
        [_, _, h, w] if *h > 0 && *w > 0 => Ok((*h as usize, *w as usize)),
        [h, w] if *h > 0 && *w > 0 => Ok((*h as usize, *w as usize)),
        _ => Err(format!("unexpected det output shape: {dims:?}")),
    }
}

fn extract_tc_from_rec_dims(dims: &[i64]) -> Result<(usize, usize), String> {
    match dims {
        [_, t, c] if *t > 0 && *c > 1 => Ok((*t as usize, *c as usize)),
        [t, c] if *t > 0 && *c > 1 => Ok((*t as usize, *c as usize)),
        _ => Err(format!("unexpected rec output shape: {dims:?}")),
    }
}

fn quad_bounding_rect(corners: &[Point2f; 4], max_w: i32, max_h: i32) -> PixelRect {
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for p in corners {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    let x1 = (min_x.floor() as i32).clamp(0, max_w - 1);
    let y1 = (min_y.floor() as i32).clamp(0, max_h - 1);
    let x2 = (max_x.ceil() as i32).clamp(x1 + 1, max_w);
    let y2 = (max_y.ceil() as i32).clamp(y1 + 1, max_h);
    PixelRect::new(x1, y1, x2 - x1, y2 - y1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrPixelFormat;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "t3k_deep_ocr_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn encode_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                break;
            }
            out.push(b | 0x80);
        }
    }

    fn append_ld_field(out: &mut Vec<u8>, field: u32, payload: &[u8]) {
        encode_varint(out, (u64::from(field) << 3) | 2);
        encode_varint(out, payload.len() as u64);
        out.extend_from_slice(payload);
    }

    fn build_synthetic_model_proto(ir_version: u64, opset: u64, dict_text: Option<&str>) -> Vec<u8> {
        let mut proto = Vec::new();
        // field 1: ir_version
        encode_varint(&mut proto, 1 << 3);
        encode_varint(&mut proto, ir_version);
        // field 7: graph (dummy non-empty)
        append_ld_field(&mut proto, 7, b"\x12\x04main");
        // field 8: opset_import { version = opset }
        let mut opset_msg = Vec::new();
        encode_varint(&mut opset_msg, 2 << 3);
        encode_varint(&mut opset_msg, opset);
        append_ld_field(&mut proto, 8, &opset_msg);
        // field 14 (0x72): metadata_props
        if let Some(dict) = dict_text {
            let mut entry = Vec::new();
            append_ld_field(&mut entry, 1, b"character");
            append_ld_field(&mut entry, 2, dict.as_bytes());
            append_ld_field(&mut proto, 14, &entry);
        }
        proto
    }

    #[test]
    fn model_proto_extracts_embedded_dict_and_prepends_blank_and_clamps_ir_version() {
        let keys_src: String = (0..24)
            .map(|i| format!("{}", char::from(b'A' + (i as u8))))
            .collect::<Vec<_>>()
            .join("\n");
        let mut proto = build_synthetic_model_proto(10, 14, Some(&keys_src));

        let summary = inspect_onnx_model_proto(&proto).expect("valid model proto");
        assert_eq!(summary.ir_version, 10);
        assert_eq!(summary.max_default_opset, 14);
        assert!(summary.has_graph);
        assert!(summary.has_embedded_dict);

        let extracted = extract_embedded_character_dict_from_onnx(&proto).expect("dict extracted");
        assert_eq!(extracted.len(), 24);
        assert_eq!(extracted[0], "A");
        assert_eq!(extracted[23], "X");

        let vocab = build_ctc_vocab_with_blank(&extracted);
        assert_eq!(vocab.len(), 25);
        assert_eq!(vocab[0], "");
        assert_eq!(vocab[1], "A");

        assert!(clamp_onnx_ir_version(&mut proto));
        let after = inspect_onnx_model_proto(&proto).unwrap();
        assert_eq!(after.ir_version, 8);
    }

    #[test]
    fn model_pack_discovery_finds_base_and_multi_language_scripts() {
        let dir = temp_dir("pack");
        let proto = build_synthetic_model_proto(8, 12, None);
        fs::write(dir.join("ch_PP-OCRv5_det.onnx"), &proto).unwrap();
        fs::write(dir.join("ch_ppocr_mobile_v2.0_cls.onnx"), &proto).unwrap();
        fs::write(dir.join("ch_PP-OCRv5_rec.onnx"), &proto).unwrap();
        fs::write(
            dir.join("ppocr_keys_v1.txt"),
            "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\nA\nB\nC\nD\nE\nF\nG\n",
        )
        .unwrap();

        for s in ["latin", "cyrillic", "arabic", "devanagari"] {
            let sd = dir.join("scripts").join(s);
            fs::create_dir_all(&sd).unwrap();
            fs::write(sd.join(format!("{s}.onnx")), &proto).unwrap();
        }

        let pack = discover_ocr_model_pack(&dir).expect("discover pack");
        assert_eq!(pack.generation, "v5");
        assert!(pack.cls_model_path.is_some());
        assert_eq!(pack.script_packs.len(), 4);

        let (keys, vocab) =
            load_ocr_dictionary(&pack.rec_model_path, pack.dict_path.as_deref()).unwrap();
        assert_eq!(keys.len(), 17);
        assert_eq!(vocab[0], "");
        assert_eq!(vocab[1], "0");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preprocessing_32_aligned_det_48x192_cls_48px_rec_and_ctc_decode() {
        let img = OcrImage::filled(100, 50, OcrPixelFormat::Bgr8, [255, 128, 0, 255]).unwrap();

        let (det_buf, det_shape, rw, rh) = preprocess_det_bgr_nchw_f32(&img, 1280).unwrap();
        assert_eq!(det_shape[0], 1);
        assert_eq!(det_shape[1], 3);
        assert_eq!(det_shape[2] % 32, 0);
        assert_eq!(det_shape[3] % 32, 0);
        assert_eq!(det_buf.len(), (3 * det_shape[2] * det_shape[3]) as usize);
        assert!(rw > 1.0 && rh > 1.0);
        // Channel 0 (B=255 -> 1.0): (1.0 - 0.485) / 0.229 ~= 2.2489
        assert!((det_buf[0] - (1.0 - 0.485) / 0.229).abs() < 1e-3);

        let (cls_buf, cls_shape) = preprocess_cls_bgr_nchw_f32(&img).unwrap();
        assert_eq!(cls_shape, [1, 3, 48, 192]);
        assert_eq!(cls_buf.len(), 3 * 48 * 192);
        // Channel 0 (B=255): 255 * 2/255 - 1 = 1.0
        assert!((cls_buf[0] - 1.0).abs() < 1e-3);

        assert_eq!(compute_rec_scaled_width_48(100, 25), 192);
        let (rec_buf, rec_shape, ratios) = preprocess_rec_batch_bgr_nchw_f32(&[&img]).unwrap();
        assert_eq!(rec_shape, [1, 3, 48, 96]);
        assert_eq!(rec_buf.len(), 3 * 48 * 96);
        assert!((ratios[0] - 1.0).abs() < 1e-5);

        let dict = vec!["T".into(), "3".into(), "K".into()];
        let mut probs = vec![0.0f32; 6 * 4];
        for (t, &cls) in [0usize, 1, 1, 2, 0, 3].iter().enumerate() {
            probs[t * 4 + cls] = 0.95;
            probs[t * 4 + ((cls + 1) % 4)] = 0.05;
        }
        let line = decode_ctc_greedy_line(&probs, 6, 4, &dict, 1.0);
        assert_eq!(line.text, "T3K");
        assert_eq!(line.chars.len(), 3);
    }

    #[test]
    fn try_open_missing_dll_or_models_returns_clean_error_without_panic() {
        let dir = temp_dir("empty_models");
        let err = DeepOcrSession::try_open(&dir, None, true);
        assert!(err.is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deep_ocr_session_dml_canary_fallback_and_three_stage_pipeline_with_mock_ort() {
        use crate::engines::ort_runtime::{
            OrtAllocator, OrtApiBase, OrtApiV16, OrtCharT, OrtEnv, OrtMemoryInfo, OrtSession,
            OrtSessionOptions, OrtStatus, OrtStatusPtr, OrtTensorTypeAndShapeInfo, OrtValue,
        };
        use std::collections::HashMap;
        use std::ffi::{CString, c_char, c_int, c_void};
        use std::ptr;
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

        static DML_SELECTED: AtomicBool = AtomicBool::new(false);
        static LIVE_SESSIONS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_MEM_INFOS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_ENVS: AtomicIsize = AtomicIsize::new(0);
        static LIFECYCLE_STATE: std::sync::OnceLock<Mutex<HashMap<usize, usize>>> =
            std::sync::OnceLock::new();

        fn env_sessions_map() -> &'static Mutex<HashMap<usize, usize>> {
            LIFECYCLE_STATE.get_or_init(|| Mutex::new(HashMap::new()))
        }

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum SessionRole {
            Det,
            Cls,
            Rec,
        }
        struct MockSession {
            role: SessionRole,
            is_dml: bool,
            env_addr: usize,
        }
        struct MockOpts {
            is_dml: bool,
        }
        struct MockTensor {
            dims: Vec<i64>,
            data: Vec<f32>,
        }

        unsafe extern "system" fn create_env(
            _lvl: i32,
            _id: *const c_char,
            out: *mut *mut OrtEnv,
        ) -> OrtStatusPtr {
            let ptr = Box::into_raw(Box::new(1usize));
            LIVE_ENVS.fetch_add(1, Ordering::SeqCst);
            env_sessions_map().lock().unwrap().insert(ptr as usize, 0);
            unsafe { *out = ptr.cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_env(p: *mut OrtEnv) {
            if !p.is_null() {
                let addr = p as usize;
                let remaining_sessions = env_sessions_map()
                    .lock()
                    .unwrap()
                    .remove(&addr)
                    .expect("ReleaseEnv called on unknown or already-freed OrtEnv");
                assert_eq!(
                    remaining_sessions, 0,
                    "OrtEnv released while {remaining_sessions} bound OrtSession(s) still alive!"
                );
                assert_eq!(
                    LIVE_MEM_INFOS.load(Ordering::SeqCst),
                    0,
                    "OrtEnv released before OrtMemoryInfo"
                );
                LIVE_ENVS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn disable_tel(_env: *const OrtEnv) -> OrtStatusPtr {
            ptr::null_mut()
        }
        unsafe extern "system" fn create_opts(out: *mut *mut OrtSessionOptions) -> OrtStatusPtr {
            DML_SELECTED.store(false, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(MockOpts { is_dml: false })).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_opts(p: *mut OrtSessionOptions) {
            if !p.is_null() {
                unsafe { drop(Box::from_raw(p.cast::<MockOpts>())) };
            }
        }
        unsafe extern "system" fn opt_noop_i32(_o: *mut OrtSessionOptions, _v: i32) -> OrtStatusPtr {
            ptr::null_mut()
        }
        unsafe extern "system" fn opt_noop(_o: *mut OrtSessionOptions) -> OrtStatusPtr {
            ptr::null_mut()
        }
        unsafe extern "system" fn append_dml(
            o: *mut OrtSessionOptions,
            _dev: c_int,
        ) -> OrtStatusPtr {
            unsafe { (*o.cast::<MockOpts>()).is_dml = true };
            DML_SELECTED.store(true, Ordering::SeqCst);
            ptr::null_mut()
        }
        unsafe extern "system" fn create_sess(
            env: *const OrtEnv,
            path: *const OrtCharT,
            opts: *const OrtSessionOptions,
            out: *mut *mut OrtSession,
        ) -> OrtStatusPtr {
            let env_addr = env as usize;
            {
                let mut map = env_sessions_map().lock().unwrap();
                let cnt = map
                    .get_mut(&env_addr)
                    .expect("CreateSession called with freed/unknown OrtEnv");
                *cnt += 1;
            }
            LIVE_SESSIONS.fetch_add(1, Ordering::SeqCst);

            let mut len = 0usize;
            while unsafe { *path.add(len) } != 0 {
                len += 1;
            }
            let wide = unsafe { std::slice::from_raw_parts(path, len) };
            let s = String::from_utf16_lossy(wide).to_ascii_lowercase();
            let role = if s.contains("cls") {
                SessionRole::Cls
            } else if s.contains("rec") || s.contains("scripts") {
                SessionRole::Rec
            } else {
                SessionRole::Det
            };
            let is_dml = unsafe { (*opts.cast::<MockOpts>()).is_dml };
            unsafe {
                *out = Box::into_raw(Box::new(MockSession {
                    role,
                    is_dml,
                    env_addr,
                }))
                .cast()
            };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_sess(p: *mut OrtSession) {
            if !p.is_null() {
                let boxed = unsafe { Box::from_raw(p.cast::<MockSession>()) };
                {
                    let mut map = env_sessions_map().lock().unwrap();
                    let cnt = map
                        .get_mut(&boxed.env_addr)
                        .expect("OrtEnv already released before OrtSession::drop (UAF)");
                    *cnt -= 1;
                }
                LIVE_SESSIONS.fetch_sub(1, Ordering::SeqCst);
            }
        }
        unsafe extern "system" fn get_count(_s: *const OrtSession, out: *mut usize) -> OrtStatusPtr {
            unsafe { *out = 1 };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_alloc(out: *mut *mut OrtAllocator) -> OrtStatusPtr {
            static mut ALLOC: usize = 1;
            unsafe { *out = (&raw mut ALLOC).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_name(
            _s: *const OrtSession,
            _idx: usize,
            _alloc: *mut OrtAllocator,
            out: *mut *mut c_char,
        ) -> OrtStatusPtr {
            unsafe { *out = CString::new("tensor").unwrap().into_raw() };
            ptr::null_mut()
        }
        unsafe extern "system" fn alloc_free(_a: *mut OrtAllocator, p: *mut c_void) -> OrtStatusPtr {
            if !p.is_null() {
                unsafe { drop(CString::from_raw(p.cast())) };
            }
            ptr::null_mut()
        }
        unsafe extern "system" fn create_cpu_mem(
            _at: i32,
            _mt: i32,
            out: *mut *mut OrtMemoryInfo,
        ) -> OrtStatusPtr {
            LIVE_MEM_INFOS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(2usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_mem(p: *mut OrtMemoryInfo) {
            if !p.is_null() {
                LIVE_MEM_INFOS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn create_tensor(
            _info: *const OrtMemoryInfo,
            p_data: *mut c_void,
            p_bytes: usize,
            shape: *const i64,
            shape_len: usize,
            _elem_type: i32,
            out: *mut *mut OrtValue,
        ) -> OrtStatusPtr {
            let dims = unsafe { std::slice::from_raw_parts(shape, shape_len) }.to_vec();
            let data = unsafe {
                std::slice::from_raw_parts(
                    p_data.cast::<f32>(),
                    p_bytes / std::mem::size_of::<f32>(),
                )
            }
            .to_vec();
            unsafe { *out = Box::into_raw(Box::new(MockTensor { dims, data })).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_val(p: *mut OrtValue) {
            if !p.is_null() {
                unsafe { drop(Box::from_raw(p.cast::<MockTensor>())) };
            }
        }
        unsafe extern "system" fn run(
            s: *mut OrtSession,
            _ro: *const crate::engines::ort_runtime::OrtRunOptions,
            _in_names: *const *const c_char,
            inputs: *const *const OrtValue,
            _in_len: usize,
            _out_names: *const *const c_char,
            _out_len: usize,
            outputs: *mut *mut OrtValue,
        ) -> OrtStatusPtr {
            let sess = unsafe { &*s.cast::<MockSession>() };
            assert!(
                env_sessions_map().lock().unwrap().contains_key(&sess.env_addr),
                "OrtSession::run executed while its bound OrtEnv was already freed"
            );
            let in_t = unsafe { &*(*inputs).cast::<MockTensor>() };
            let out_t = match sess.role {
                SessionRole::Det => {
                    let h = in_t.dims[2] as usize;
                    let w = in_t.dims[3] as usize;
                    let mut map = vec![0.01f32; h * w];
                    // DML 模式故意返回全 0 退化概率图，触发 Canary 自检失败并自动降级至 CPU EP！
                    if !sess.is_dml {
                        for y in (h / 5)..(h / 5 + 16).min(h) {
                            for x in (w / 10)..(w * 9 / 10).min(w) {
                                map[y * w + x] = 0.92;
                            }
                        }
                    }
                    MockTensor {
                        dims: vec![1, 1, h as i64, w as i64],
                        data: map,
                    }
                }
                SessionRole::Cls => MockTensor {
                    dims: vec![1, 2],
                    data: vec![0.99, 0.01],
                },
                SessionRole::Rec => {
                    let b = in_t.dims[0] as usize;
                    let t_steps = 8usize;
                    let num_cls = 19usize; // blank + 17 keys + space
                    let mut logits = vec![0.0f32; b * t_steps * num_cls];
                    for bi in 0..b {
                        let base = bi * t_steps * num_cls;
                        // 编码 "AB" (dict[10]="A" -> cls 11, dict[11]="B" -> cls 12)
                        for (t, &cls) in [0usize, 11, 11, 0, 12, 12, 0, 0].iter().enumerate() {
                            logits[base + t * num_cls + cls] = 0.96;
                            logits[base + t * num_cls + ((cls + 1) % num_cls)] = 0.04;
                        }
                    }
                    MockTensor {
                        dims: vec![b as i64, t_steps as i64, num_cls as i64],
                        data: logits,
                    }
                }
            };
            unsafe { *outputs = Box::into_raw(Box::new(out_t)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn is_tensor(_v: *const OrtValue, out: *mut c_int) -> OrtStatusPtr {
            unsafe { *out = 1 };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_shape_info(
            v: *const OrtValue,
            out: *mut *mut OrtTensorTypeAndShapeInfo,
        ) -> OrtStatusPtr {
            let t = unsafe { &*v.cast::<MockTensor>() };
            unsafe { *out = Box::into_raw(Box::new(t.dims.clone())).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_shape_info(p: *mut OrtTensorTypeAndShapeInfo) {
            if !p.is_null() {
                unsafe { drop(Box::from_raw(p.cast::<Vec<i64>>())) };
            }
        }
        unsafe extern "system" fn get_elem_type(
            _i: *const OrtTensorTypeAndShapeInfo,
            out: *mut i32,
        ) -> OrtStatusPtr {
            unsafe { *out = 1 };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_dims_count(
            i: *const OrtTensorTypeAndShapeInfo,
            out: *mut usize,
        ) -> OrtStatusPtr {
            unsafe { *out = (*i.cast::<Vec<i64>>()).len() };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_dims(
            i: *const OrtTensorTypeAndShapeInfo,
            out: *mut i64,
            len: usize,
        ) -> OrtStatusPtr {
            let d = unsafe { &*i.cast::<Vec<i64>>() };
            unsafe { ptr::copy_nonoverlapping(d.as_ptr(), out, len.min(d.len())) };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_elem_count(
            i: *const OrtTensorTypeAndShapeInfo,
            out: *mut usize,
        ) -> OrtStatusPtr {
            let d = unsafe { &*i.cast::<Vec<i64>>() };
            unsafe { *out = d.iter().map(|&x| x as usize).product() };
            ptr::null_mut()
        }
        unsafe extern "system" fn get_mut_data(
            v: *mut OrtValue,
            out: *mut *mut c_void,
        ) -> OrtStatusPtr {
            let t = unsafe { &mut *v.cast::<MockTensor>() };
            unsafe { *out = t.data.as_mut_ptr().cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn release_status(_p: *mut OrtStatus) {}

        let mut api: OrtApiV16 = unsafe { std::mem::zeroed() };
        api.create_env = Some(create_env);
        api.disable_telemetry_events = Some(disable_tel);
        api.create_session = Some(create_sess);
        api.run = Some(run);
        api.create_session_options = Some(create_opts);
        api.set_session_execution_mode = Some(opt_noop_i32);
        api.disable_mem_pattern = Some(opt_noop);
        api.set_session_graph_optimization_level = Some(opt_noop_i32);
        api.set_intra_op_num_threads = Some(opt_noop_i32);
        api.set_inter_op_num_threads = Some(opt_noop_i32);
        api.session_get_input_count = Some(get_count);
        api.session_get_output_count = Some(get_count);
        api.session_get_input_name = Some(get_name);
        api.session_get_output_name = Some(get_name);
        api.create_tensor_with_data_as_ort_value = Some(create_tensor);
        api.is_tensor = Some(is_tensor);
        api.get_tensor_mutable_data = Some(get_mut_data);
        api.get_tensor_element_type = Some(get_elem_type);
        api.get_dimensions_count = Some(get_dims_count);
        api.get_dimensions = Some(get_dims);
        api.get_tensor_shape_element_count = Some(get_elem_count);
        api.get_tensor_type_and_shape = Some(get_shape_info);
        api.create_cpu_memory_info = Some(create_cpu_mem);
        api.allocator_free = Some(alloc_free);
        api.get_allocator_with_default_options = Some(get_alloc);
        api.release_env = Some(release_env);
        api.release_status = Some(release_status);
        api.release_memory_info = Some(release_mem);
        api.release_session = Some(release_sess);
        api.release_value = Some(release_val);
        api.release_tensor_type_and_shape_info = Some(release_shape_info);
        api.release_session_options = Some(release_opts);

        let dir = temp_dir("mock_ort_3stage");
        let keys_txt = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\nA\nB\nC\nD\nE\nF\nG\n";
        let rec_proto = build_synthetic_model_proto(8, 12, Some(keys_txt));
        let base_proto = build_synthetic_model_proto(8, 12, None);
        fs::write(dir.join("ch_PP-OCRv5_det.onnx"), &base_proto).unwrap();
        fs::write(dir.join("ch_ppocr_mobile_v2.0_cls.onnx"), &base_proto).unwrap();
        fs::write(dir.join("ch_PP-OCRv5_rec.onnx"), &rec_proto).unwrap();
        let latin_dir = dir.join("scripts").join("latin");
        fs::create_dir_all(&latin_dir).unwrap();
        fs::write(latin_dir.join("latin.onnx"), &rec_proto).unwrap();

        let api_base = OrtApiBase {
            get_api: None,
            get_version_string: None,
        };
        let rt = Arc::new(DynamicOrtRuntime::from_mock_api_for_test(
            &api_base,
            &api,
            Some(append_dml),
        ));

        {
            // 1. DML 返回全 0 概率图 -> Canary 失败 -> 自动降级至 CPU EP 且 CPU Canary 通过！
            let mut sess = DeepOcrSession::try_open_with_runtime(rt, &dir, Some("latin"), true)
                .expect("DML canary failure must gracefully fall back to CPU EP");
            assert_eq!(sess.backend_kind(), DeepOcrBackendKind::OrtCpu);
            assert_eq!(sess.active_tier(), "ort_ppocr_cpu");
            assert_eq!(sess.vocab_with_blank()[0], "");

            // 2. 运行真实 3-Stage 推理闭环（含 script_session 与同一 OrtEnv 绑定）
            let img =
                OcrImage::filled(320, 120, OcrPixelFormat::Bgr8, [255, 255, 255, 255]).unwrap();
            let page = sess.recognize(&img, Some("latin")).expect("recognize succeeds");
            assert_eq!(page.tier, "ort_ppocr_cpu");
            assert_eq!(page.lines.len(), 1);
            assert_eq!(page.lines[0].text, "AB");
            assert_eq!(page.lines[0].char_boxes.len(), 2);
            assert_eq!(page.merged_text, "AB");
            assert_eq!(page.stats.active_backend, "ort_cpu");
        }

        // 3. 严格验证：全部 Session 先于各自 OrtEnv 释放，无任何泄漏或 UAF
        assert_eq!(LIVE_SESSIONS.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_MEM_INFOS.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_ENVS.load(Ordering::SeqCst), 0);
        assert!(env_sessions_map().lock().unwrap().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
