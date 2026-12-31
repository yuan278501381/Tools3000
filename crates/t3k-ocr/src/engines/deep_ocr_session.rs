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
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::engines::deep_postprocess::{
    DET_BINARY_THRESH, DET_BOX_SCORE_THRESH, DET_UNCLIP_RATIO, analyze_det_probability_map,
    decode_ctc_greedy, postprocess_db_map, project_char_spans_to_image,
    select_server_refine_candidates, warp_perspective_quad,
};
use crate::engines::ort_runtime::{
    DynamicOrtRuntime, GraphOptimizationLevel, ORT_API_VERSION_MIN, OrtAllocatorType, OrtEnvGuard,
    OrtLoggingLevel, OrtMemType, OrtMemoryInfoGuard, OrtSessionGuard, OrtSessionOptionsGuard,
    OrtValueGuard, is_valid_onnx_buffer, run_canary_self_test,
};
use crate::engines::preprocess::preprocess_image_for_ocr;
use crate::engines::tile_detector::{DEFAULT_DET_MAX_SIDE_LEN, DeepOcrTileDetector, dedup_tiled_detections};
use crate::policy::compute::{
    DetBucketLruTracker, DetCanvasBucket, RuntimeZeroQuadAction, SVTR_DML_REC_BUCKETS,
    SafeCpuCooldownLatch, assign_strips_to_svtr_buckets, evaluate_runtime_zero_quad_guard,
    has_strong_text_like_edge_contrast, is_pathologically_slow_gpu_inference,
    select_det_canvas_bucket,
};
use crate::policy::dedup::deduplicate_cross_block_overlaps;
use crate::policy::homoglyph::correct_line_ascii_homoglyphs;
use crate::policy::layout_xycut::assemble_recognized_blocks_with_layout;
use crate::policy::paragraph_merge::smart_merge_paragraphs_with_layout;
use crate::policy::probe_cache::{
    OcrGpuProbeCacheRecord, OcrGpuProbeSignatureInput, OcrProbeCache,
};
use crate::policy::table::{OcrTableGrid, reconstruct_table};
use crate::types::{
    CtcDecodeOutput, DbDetectedQuad, DeepOcrRunStats, DetProbMapDiagnostics, OcrError, OcrImage,
    OcrResult, PixelRect, Point2f,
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
pub const KNOWN_SCRIPT_DIRS: [&str; 4] = ["korean", "cyrillic", "arabic", "thai"];
const LEGACY_SCRIPT_DIRS: [&str; 2] = ["latin", "devanagari"];
const HORIZONTAL_FLIP_VOTE_CONF_THRESH: f32 = 0.72;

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
    pub server_rec_model_path: Option<PathBuf>,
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

    let server_rec_path = first_existing_file(
        model_dir,
        &[
            "PP-OCRv6_rec_medium.onnx",
            "PP-OCRv5_rec_server.onnx",
            "ch_PP-OCRv4_rec_server.onnx",
        ],
    );

    let rec_path = first_existing_file(
        model_dir,
        &[
            "PP-OCRv6_rec_small.onnx",
            "PP-OCRv6_rec_mobile.onnx",
            "ch_PP-OCRv5_rec.onnx",
            "ch_PP-OCRv5_rec_infer.onnx",
            "ch_PP-OCRv4_rec.onnx",
            "ch_PP-OCRv4_rec_infer.onnx",
            "PP-OCRv6_rec_medium.onnx",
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

    // 优先扫描根目录官方 4 大 PP-OCRv5 按需扩展包（korean/cyrillic/arabic/thai）及兼容扩展包
    let mut script_packs = Vec::new();
    let mut seen_scripts = HashSet::new();
    for &(script_id, root_file) in &[
        ("korean", "korean_PP-OCRv5_rec_mobile.onnx"),
        ("cyrillic", "cyrillic_PP-OCRv5_rec_mobile.onnx"),
        ("arabic", "arabic_PP-OCRv5_rec_mobile.onnx"),
        ("thai", "th_PP-OCRv5_rec_mobile.onnx"),
        ("latin", "latin_PP-OCRv5_rec_mobile.onnx"),
        ("japan", "japan_PP-OCRv4_rec_mobile.onnx"),
    ] {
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

    // 向下兼容扫描 scripts/{korean,cyrillic,arabic,thai,latin,devanagari} 子目录
    let scripts_root = model_dir.join("scripts");
    for script_id in KNOWN_SCRIPT_DIRS.iter().chain(LEGACY_SCRIPT_DIRS.iter()).copied() {
        if seen_scripts.contains(script_id) {
            continue;
        }
        let sub_dir = scripts_root.join(script_id);
        if sub_dir.is_dir() {
            let sub_rec = first_existing_file(
                &sub_dir,
                &[
                    &format!("{script_id}.onnx"),
                    &format!("{script_id}_PP-OCRv5_rec_mobile.onnx"),
                    "th_PP-OCRv5_rec_mobile.onnx",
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

    // 仅当 server_rec_path 与主 rec_path 不同时启用独立二阶精修会话
    let server_rec_model_path = server_rec_path.filter(|p| p != &rec_path);

    Ok(OcrModelPack {
        model_dir: model_dir.to_path_buf(),
        generation,
        det_model_path: det_path,
        cls_model_path: cls_path,
        rec_model_path: rec_path,
        server_rec_model_path,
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

/// Stage 1 DBNet 固定画布桶预处理（专用于 DirectML GPU 固定输入形状零重编译）。
pub fn preprocess_det_bgr_bucket_nchw_f32(
    image: &OcrImage,
    bucket: DetCanvasBucket,
) -> Result<(Vec<f32>, [i64; 4], f32, f32), OcrError> {
    if image.is_empty() {
        return Err(OcrError::InvalidInput("empty image for det bucket".into()));
    }
    let w = image.width.max(1);
    let h = image.height.max(1);
    let fit_scale = (bucket.width as f32 / w as f32).min(bucket.height as f32 / h as f32);
    let desired_scale = if w.max(h) < 240 {
        fit_scale.min(2.0)
    } else if w.max(h) < 1180 {
        fit_scale.min(1.55)
    } else {
        fit_scale.min(1.0)
    };
    let scaled_w = (((w as f32) * desired_scale).round() as u32).clamp(1, bucket.width);
    let scaled_h = (((h as f32) * desired_scale).round() as u32).clamp(1, bucket.height);
    let ratio_w = (scaled_w as f32) / (w as f32);
    let ratio_h = (scaled_h as f32) / (h as f32);

    let bgr = image.to_bgr8();
    let resized = if scaled_w == bgr.width && scaled_h == bgr.height {
        bgr
    } else if ratio_w < 1.0 && ratio_h < 1.0 {
        bgr.resize_area(scaled_w, scaled_h)
            .ok_or_else(|| OcrError::RuntimeFailure("det bucket resize_area failed".into()))?
    } else {
        bgr.resize_bilinear(scaled_w, scaled_h)
            .ok_or_else(|| OcrError::RuntimeFailure("det bucket resize_bilinear failed".into()))?
    };

    let bw = bucket.width as usize;
    let bh = bucket.height as usize;
    let plane = bh * bw;
    let mut tensor = vec![0.0f32; 3 * plane];
    let inv255 = 1.0f32 / 255.0f32;
    let inv_std = [
        1.0f32 / DET_IMAGENET_STD[0],
        1.0f32 / DET_IMAGENET_STD[1],
        1.0f32 / DET_IMAGENET_STD[2],
    ];
    let (c0, rest) = tensor.split_at_mut(plane);
    let (c1, c2) = rest.split_at_mut(plane);
    for y in 0..scaled_h {
        let row = resized.row(y);
        let base = (y as usize) * bw;
        for x in 0..scaled_w as usize {
            let px = &row[x * 3..x * 3 + 3];
            c0[base + x] = (f32::from(px[0]) * inv255 - DET_IMAGENET_MEAN[0]) * inv_std[0];
            c1[base + x] = (f32::from(px[1]) * inv255 - DET_IMAGENET_MEAN[1]) * inv_std[1];
            c2[base + x] = (f32::from(px[2]) * inv255 - DET_IMAGENET_MEAN[2]) * inv_std[2];
        }
    }
    Ok((
        tensor,
        [1, 3, i64::from(bucket.height), i64::from(bucket.width)],
        ratio_w,
        ratio_h,
    ))
}

/// Stage 3 Rec 固定甜点桶宽预处理（用于 DirectML 4 档甜点桶 `16x160 / 16x320 / 4x640 / 2x960` 零重编译）。
pub fn preprocess_rec_batch_bgr_nchw_f32_fixed_width(
    crops: &[&OcrImage],
    fixed_width: u32,
) -> Result<RecBatchPreprocessOutput, OcrError> {
    if crops.is_empty() {
        return Err(OcrError::InvalidInput("empty rec batch".into()));
    }
    let aligned_w = fixed_width.clamp(32, REC_MAX_WIDTH);
    let plane = (REC_TARGET_HEIGHT as usize) * (aligned_w as usize);
    let sample_floats = 3 * plane;
    let mut batch = vec![0.0f32; crops.len() * sample_floats];
    let mut valid_ratios = Vec::with_capacity(crops.len());
    let scale = 2.0f32 / 255.0f32;

    for (b, crop) in crops.iter().enumerate() {
        if crop.is_empty() {
            return Err(OcrError::InvalidInput("empty crop in rec batch".into()));
        }
        let target_w = compute_rec_scaled_width_48(crop.width, crop.height).min(aligned_w);
        let bgr = crop.to_bgr8();
        let resized = if bgr.height < REC_TARGET_HEIGHT {
            bgr.resize_bilinear(target_w, REC_TARGET_HEIGHT)
        } else {
            bgr.resize_area(target_w, REC_TARGET_HEIGHT)
        }
        .ok_or_else(|| OcrError::RuntimeFailure("rec bucket resize failed".into()))?;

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

struct ServerRecSession {
    session: OrtSessionGuard,
    dict_keys: Vec<String>,
}

/// ONNX Runtime PP-OCRv4/v5/v6 真实推理会话（DML GPU 优先 + CPU EP 无缝回退 + 96x320 Canary 校验 + OcrProbeCache 慢 GPU 降级落盘 + 二阶 Server 精修）。
///
/// 字段声明顺序严格锁定 Drop 逆序销毁铁律（Rust 按声明顺序从上到下 Drop）：
/// 1. 全部 `OrtSessionGuard`（`script_session`、`server_rec_session`、`det_session`、`cls_session`、`rec_session`）
/// 2. `OrtMemoryInfoGuard` (`cpu_mem`)
/// 3. `OrtEnvGuard` (`env`)
/// 4. `Arc<DynamicOrtRuntime>` (`runtime`)
pub struct DeepOcrSession {
    script_session: Option<ActiveScriptSession>,
    server_rec_session: Option<ServerRecSession>,
    det_session: OrtSessionGuard,
    cls_session: Option<OrtSessionGuard>,
    rec_session: OrtSessionGuard,
    cpu_mem: OrtMemoryInfoGuard,
    env: OrtEnvGuard,
    runtime: Arc<DynamicOrtRuntime>,
    pack: OcrModelPack,
    backend_kind: DeepOcrBackendKind,
    probe_cache_path: Option<PathBuf>,
    probe_signature: String,
    dict_keys: Vec<String>,
    vocab_with_blank: Vec<String>,
    det_bucket_lru: DetBucketLruTracker,
    safe_cpu_latch: SafeCpuCooldownLatch,
    configured_model_tier: String,
}

fn unix_now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn infer_probe_cache_path_from_model_dir(model_dir: &Path) -> Option<PathBuf> {
    // 仅当 model_dir 符合 `<data_dir>/models/ocr` 规范层级时启用持久化探针缓存（避免临时测试目录污染）
    let models_dir = model_dir.parent()?;
    if !models_dir
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("models"))
    {
        return None;
    }
    let data_dir = models_dir.parent()?;
    Some(OcrProbeCache::default_cache_path(data_dir))
}

fn build_pack_probe_signature(pack: &OcrModelPack) -> String {
    let (det_bytes, det_mtime) = OcrProbeCache::query_file_stamp(&pack.det_model_path);
    let (rec_bytes, rec_mtime) = OcrProbeCache::query_file_stamp(&pack.rec_model_path);
    OcrProbeCache::build_signature(&OcrGpuProbeSignatureInput {
        engine_generation: pack.generation.clone(),
        model_tier: if pack.server_rec_model_path.is_some() {
            "server".to_string()
        } else {
            "mobile".to_string()
        },
        det_file_bytes: det_bytes,
        det_mtime_ticks: det_mtime,
        rec_file_bytes: rec_bytes,
        rec_mtime_ticks: rec_mtime,
        ..Default::default()
    })
}

impl DeepOcrSession {
    /// 打开模型目录并初始化 ONNX Runtime 三段式流水线（含多路径探测 + OcrProbeCache + DML 探测 + 96x320 Canary 自检与自动降级）。
    pub fn try_open(
        model_dir: &Path,
        language: Option<&str>,
        prefer_dml: bool,
    ) -> Result<Self, OcrError> {
        let runtime = Arc::new(DynamicOrtRuntime::load_from_application_or_model_dir(
            Some(model_dir),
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
        let probe_cache_path = infer_probe_cache_path_from_model_dir(model_dir);
        let probe_signature = build_pack_probe_signature(&pack);

        let cached_prefer_cpu = probe_cache_path
            .as_deref()
            .and_then(|p| OcrProbeCache::load_if_matches(&probe_signature, p))
            .is_some_and(|rec| rec.prefer_cpu);

        let try_dml = prefer_dml && !cached_prefer_cpu && runtime.has_dml_symbol();
        if try_dml {
            let gpu_t0 = Instant::now();
            match Self::init_with_backend(
                Arc::clone(&runtime),
                &pack,
                &dict_keys,
                &vocab_with_blank,
                DeepOcrBackendKind::OrtDirectMl,
                probe_cache_path.clone(),
                probe_signature.clone(),
            ) {
                Ok(mut sess) => {
                    if let Err(err) = sess.verify_canary() {
                        t3k_logging::t3k_warn!(
                            "DeepOcrSession DirectML Canary 自检失败，降级 CPU EP 并落盘探针缓存: {}",
                            err
                        );
                        if let Some(ref cp) = probe_cache_path {
                            let _ = OcrProbeCache::save_prefer_cpu_decision(
                                &probe_signature,
                                gpu_t0.elapsed().as_millis() as i64,
                                0,
                                "dml_canary_failed",
                                cp,
                            );
                        }
                    } else {
                        if let Some(ref cp) = probe_cache_path {
                            let _ = OcrProbeCache::save(
                                &OcrGpuProbeCacheRecord {
                                    signature: probe_signature.clone(),
                                    supports_batch_eval: true,
                                    prefer_cpu: false,
                                    gpu_probe_ms: gpu_t0.elapsed().as_millis() as i64,
                                    cpu_probe_ms: 0,
                                    demotion_reason: String::new(),
                                },
                                cp,
                            );
                        }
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
            probe_cache_path,
            probe_signature,
        )?;
        if try_dml {
            cpu_sess
                .safe_cpu_latch
                .engage(unix_now_seconds(), "dml_fallback_to_cpu");
        }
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
        probe_cache_path: Option<PathBuf>,
        probe_signature: String,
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

        let configured_model_tier = if pack.server_rec_model_path.is_some() {
            "server".to_string()
        } else {
            "mobile".to_string()
        };
        Ok(Self {
            script_session: None,
            server_rec_session: None,
            det_session,
            cls_session,
            rec_session,
            cpu_mem,
            env,
            runtime,
            pack: pack.clone(),
            backend_kind: backend,
            probe_cache_path,
            probe_signature,
            dict_keys: dict_keys.to_vec(),
            vocab_with_blank: vocab_with_blank.to_vec(),
            det_bucket_lru: DetBucketLruTracker::new(),
            safe_cpu_latch: SafeCpuCooldownLatch::new(),
            configured_model_tier,
        })
    }

    fn ensure_server_rec_session(&mut self) -> bool {
        if self.server_rec_session.is_some() {
            return true;
        }
        let Some(ref server_path) = self.pack.server_rec_model_path else {
            return false;
        };
        let Ok((keys, _)) = load_ocr_dictionary(server_path, self.pack.dict_path.as_deref()) else {
            return false;
        };
        let Ok(opts) = Self::build_session_options(&self.runtime, DeepOcrBackendKind::OrtCpu) else {
            return false;
        };
        let Ok(session) = Self::load_session_compatible(&self.env, server_path, &opts) else {
            return false;
        };
        self.server_rec_session = Some(ServerRecSession {
            session,
            dict_keys: keys,
        });
        true
    }

    fn recognize_single_crop_with_active_rec(
        &mut self,
        crop: &OcrImage,
        use_script: bool,
    ) -> Option<CtcDecodeOutput> {
        let (batch_data, shape, valid_ratios) = preprocess_rec_batch_bgr_nchw_f32(&[crop]).ok()?;
        let in_val = OrtValueGuard::from_f32_vec(
            Arc::clone(&self.runtime),
            &self.cpu_mem,
            batch_data,
            &shape,
        )
        .ok()?;
        let (out_val, active_keys): (OrtValueGuard, &[String]) = if use_script {
            let s_ref = self.script_session.as_mut()?;
            let out = s_ref.session.run_single(&in_val).ok()?;
            (out, &s_ref.dict_keys)
        } else {
            let out = self.rec_session.run_single(&in_val).ok()?;
            (out, &self.dict_keys)
        };
        let (dims, logits) = out_val.extract_f32_tensor().ok()?;
        let (seq_t, num_classes) = extract_tc_from_rec_dims(&dims).ok()?;
        Some(decode_ctc_greedy_line(
            &logits,
            seq_t,
            num_classes,
            active_keys,
            valid_ratios[0],
        ))
    }

    fn recognize_single_crop_with_server_rec(&mut self, crop: &OcrImage) -> Option<CtcDecodeOutput> {
        let (batch_data, shape, valid_ratios) = preprocess_rec_batch_bgr_nchw_f32(&[crop]).ok()?;
        let in_val = OrtValueGuard::from_f32_vec(
            Arc::clone(&self.runtime),
            &self.cpu_mem,
            batch_data,
            &shape,
        )
        .ok()?;
        let srv = self.server_rec_session.as_mut()?;
        let out_val = srv.session.run_single(&in_val).ok()?;
        let (dims, logits) = out_val.extract_f32_tensor().ok()?;
        let (seq_t, num_classes) = extract_tc_from_rec_dims(&dims).ok()?;
        Some(decode_ctc_greedy_line(
            &logits,
            seq_t,
            num_classes,
            &srv.dict_keys,
            valid_ratios[0],
        ))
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

    #[inline]
    pub fn safe_cpu_latch(&self) -> &SafeCpuCooldownLatch {
        &self.safe_cpu_latch
    }

    #[inline]
    pub const fn is_safe_cpu_latched(&self, now_unix_sec: i64) -> bool {
        self.safe_cpu_latch.is_latched(now_unix_sec)
    }

    #[inline]
    pub fn active_det_bucket_count(&self) -> usize {
        self.det_bucket_lru.active_count()
    }

    pub fn set_model_tier(&mut self, tier: Option<&str>) {
        let norm = tier
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        self.configured_model_tier = match norm.as_deref() {
            Some("mobile") | Some("small") => "mobile".to_string(),
            Some("server") | Some("medium") => "server".to_string(),
            _ => {
                if self.pack.server_rec_model_path.is_some() {
                    "server".to_string()
                } else {
                    "mobile".to_string()
                }
            }
        };
    }

    pub fn model_tier(&self) -> &str {
        &self.configured_model_tier
    }

    fn should_allow_server_refine(&self) -> bool {
        self.pack.server_rec_model_path.is_some()
            && !matches!(self.configured_model_tier.as_str(), "mobile" | "small")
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

    fn run_det_single_with_diag(
        &mut self,
        image: &OcrImage,
    ) -> Result<(Vec<DbDetectedQuad>, DetProbMapDiagnostics, Option<DetCanvasBucket>), OcrError>
    {
        let (data, shape, ratio_w, ratio_h, used_bucket) =
            if self.backend_kind == DeepOcrBackendKind::OrtDirectMl {
                let bucket = select_det_canvas_bucket(image.width, image.height);
                let _evicted = self.det_bucket_lru.touch(bucket.index);
                let (d, s, rw, rh) = preprocess_det_bgr_bucket_nchw_f32(image, bucket)?;
                (d, s, rw, rh, Some(bucket))
            } else {
                let (d, s, rw, rh) =
                    preprocess_det_bgr_nchw_f32(image, DEFAULT_DET_MAX_SIDE_LEN as u32)?;
                (d, s, rw, rh, None)
            };
        let in_val =
            OrtValueGuard::from_f32_vec(Arc::clone(&self.runtime), &self.cpu_mem, data, &shape)?;
        let out_val = self.det_session.run_single(&in_val)?;
        let (dims, probs) = out_val.extract_f32_tensor()?;
        let (map_h, map_w) =
            extract_hw_from_det_dims(&dims).map_err(OcrError::RuntimeFailure)?;
        let diag = analyze_det_probability_map(&probs, map_w, map_h, DET_BINARY_THRESH);
        let quads = postprocess_db_map(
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
        );
        Ok((quads, diag, used_bucket))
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

    /// 执行 PP-OCRv4/v5/v6 三段式全链路识别（含预处理抗干扰、分桶策略、方向纠偏、透视矫正、批识别、同形字、段落与表格重建）。
    pub fn recognize(
        &mut self,
        image: &OcrImage,
        language: Option<&str>,
    ) -> Result<DeepOcrPageOutput, OcrError> {
        let allow_server = self.should_allow_server_refine();
        self.recognize_with_options(image, language, allow_server)
    }

    /// 带二阶 Server 精修开关的完整三段式推理入口。
    pub fn recognize_with_options(
        &mut self,
        image: &OcrImage,
        language: Option<&str>,
        allow_server_refine: bool,
    ) -> Result<DeepOcrPageOutput, OcrError> {
        if image.is_empty() {
            return Err(OcrError::InvalidInput("empty input image".into()));
        }
        let now_sec = unix_now_seconds();
        if self.backend_kind == DeepOcrBackendKind::OrtDirectMl
            && self.safe_cpu_latch.is_latched(now_sec)
        {
            return Err(OcrError::RuntimeFailure(format!(
                "directml_safe_cpu_cooldown_latched: {}",
                self.safe_cpu_latch.last_reason()
            )));
        }

        let t_total = Instant::now();
        let raw_bgr = image.to_bgr8();
        let (proc_bgr, prep_report) = preprocess_image_for_ocr(&raw_bgr);
        let bgr = if prep_report.red_stamp_suppressed
            || prep_report.watermark_suppressed
            || prep_report.local_dark_bands_enhanced
            || prep_report.code_gutter_x.is_some()
        {
            proc_bgr
        } else {
            raw_bgr
        };

        // Stage 1: DBNet 检测（常规图直通 / 超长图纵向滑窗切块 + 跨片去重 + DirectML 固定画布桶）
        let t_det = Instant::now();
        let plan = DeepOcrTileDetector::plan_vertical_tiles(
            bgr.width as i32,
            bgr.height as i32,
            DEFAULT_DET_MAX_SIDE_LEN,
        );
        let mut last_det_diag = DetProbMapDiagnostics::default();
        let mut det_bucket_label: Option<&'static str> = None;
        let quads = if !plan.use_tiling {
            let (q, diag, bucket) = self.run_det_single_with_diag(&bgr)?;
            last_det_diag = diag;
            det_bucket_label = bucket.map(|b| b.label);
            q
        } else {
            let mut per_tile = Vec::with_capacity(plan.tiles.len());
            for tile in &plan.tiles {
                let roi = PixelRect::new(0, tile.y_start, bgr.width as i32, tile.height());
                let tile_img = bgr
                    .crop(roi)
                    .ok_or_else(|| OcrError::RuntimeFailure("tile crop failed".into()))?;
                let (q, diag, bucket) = self.run_det_single_with_diag(&tile_img)?;
                last_det_diag = diag;
                if det_bucket_label.is_none() {
                    det_bucket_label = bucket.map(|b| b.label);
                }
                per_tile.push(q);
            }
            dedup_tiled_detections(&per_tile, &plan, bgr.width as i32, bgr.height as i32)
        };
        let det_ms = t_det.elapsed().as_millis() as i64;
        let detected_quads = quads.len() as u32;

        if quads.is_empty() {
            if self.backend_kind == DeepOcrBackendKind::OrtDirectMl {
                let strong_contrast = has_strong_text_like_edge_contrast(&bgr);
                match evaluate_runtime_zero_quad_guard(true, strong_contrast, &last_det_diag, false) {
                    RuntimeZeroQuadAction::ImmediateBackendFault => {
                        self.safe_cpu_latch.engage(now_sec, "dml_det_non_finite_or_empty");
                        if let Some(ref cp) = self.probe_cache_path {
                            let _ = OcrProbeCache::save_prefer_cpu_decision(
                                &self.probe_signature,
                                det_ms,
                                0,
                                "dml_det_non_finite_or_empty",
                                cp,
                            );
                        }
                        return Err(OcrError::RuntimeFailure(
                            "DirectML det returned non-finite or empty prob map".to_string(),
                        ));
                    }
                    RuntimeZeroQuadAction::RunOneShotCanaryRecheck => {
                        if let Err(err) = self.verify_canary() {
                            self.safe_cpu_latch.engage(now_sec, "dml_runtime_zero_quad_canary_failed");
                            if let Some(ref cp) = self.probe_cache_path {
                                let _ = OcrProbeCache::save_prefer_cpu_decision(
                                    &self.probe_signature,
                                    det_ms,
                                    0,
                                    "dml_runtime_zero_quad_canary_failed",
                                    cp,
                                );
                            }
                            return Err(OcrError::RuntimeFailure(format!(
                                "DirectML zero-quad Canary recheck failed: {err}"
                            )));
                        }
                    }
                    RuntimeZeroQuadAction::None => {}
                }
            }
            let stats = DeepOcrRunStats {
                total_ms: t_total.elapsed().as_millis() as i64,
                det_ms,
                detected_quads: 0,
                active_sessions: if self.cls_session.is_some() { 3 } else { 2 },
                bucket_profile: det_bucket_label.map(|l| format!("det={l}")).unwrap_or_default(),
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
        // DirectML 路径严格走 SVTR_DML_REC_BUCKETS (16x160 / 16x320 / 4x640 / 2x960) 甜点桶零重编译
        let t_rec = Instant::now();
        let req_script = normalize_script_language(language);
        let use_script = req_script.is_some_and(|s| self.ensure_script_session(s));
        let detected_script = if use_script {
            req_script.unwrap_or("cjk").to_string()
        } else {
            "cjk".to_string()
        };

        let strip_count = prepared.len() as u32;
        let mut raw_decoded: Vec<CtcDecodeOutput> = vec![CtcDecodeOutput::default(); prepared.len()];
        let mut rec_bucket_labels: Vec<&'static str> = Vec::new();

        if self.backend_kind == DeepOcrBackendKind::OrtDirectMl {
            let strip_widths: Vec<u32> = prepared
                .iter()
                .map(|p| compute_rec_scaled_width_48(p.crop.width, p.crop.height))
                .collect();
            let bucket_groups = assign_strips_to_svtr_buckets(&strip_widths);
            for (bucket_idx, indices) in bucket_groups.iter().enumerate() {
                if indices.is_empty() {
                    continue;
                }
                let spec = SVTR_DML_REC_BUCKETS[bucket_idx];
                rec_bucket_labels.push(spec.label);
                for chunk_indices in indices.chunks(spec.batch_size) {
                    let refs: Vec<&OcrImage> =
                        chunk_indices.iter().map(|&idx| &prepared[idx].crop).collect();
                    let (batch_data, shape, valid_ratios) =
                        preprocess_rec_batch_bgr_nchw_f32_fixed_width(&refs, spec.width)?;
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
                    for (b, &orig_idx) in chunk_indices.iter().enumerate() {
                        let off = b.saturating_mul(sample_floats);
                        if off + sample_floats > logits.len() {
                            continue;
                        }
                        raw_decoded[orig_idx] = decode_ctc_greedy_line(
                            &logits[off..off + sample_floats],
                            seq_t,
                            num_classes,
                            active_keys,
                            valid_ratios[b],
                        );
                    }
                }
            }
        } else {
            const REC_BATCH_SIZE: usize = 8;
            for (chunk_idx, chunk) in prepared.chunks(REC_BATCH_SIZE).enumerate() {
                let base_idx = chunk_idx * REC_BATCH_SIZE;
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
                for (b, _prep) in chunk.iter().enumerate() {
                    let off = b.saturating_mul(sample_floats);
                    if off + sample_floats > logits.len() {
                        continue;
                    }
                    raw_decoded[base_idx + b] = decode_ctc_greedy_line(
                        &logits[off..off + sample_floats],
                        seq_t,
                        num_classes,
                        active_keys,
                        valid_ratios[b],
                    );
                }
            }
        }

        // Stage 3.2: 水平框 180° 翻转投票（低置信度水平条带经 Cls/180° 复识择优，防止倒置图文漏识）
        if self.cls_session.is_some() {
            for (idx, prep) in prepared.iter_mut().enumerate() {
                if prep.rotated_vertical {
                    continue;
                }
                let cur_conf = raw_decoded.get(idx).map(|d| d.confidence).unwrap_or(0.0);
                let cur_empty = raw_decoded.get(idx).is_none_or(|d| d.text.is_empty());
                if cur_empty || cur_conf < HORIZONTAL_FLIP_VOTE_CONF_THRESH {
                    let mut flipped = prep.crop.clone();
                    if self.check_rotate_180(&mut flipped)
                        && let Some(alt) = self.recognize_single_crop_with_active_rec(&flipped, use_script)
                        && !alt.text.is_empty()
                        && (cur_empty || alt.confidence > cur_conf + 0.04)
                    {
                        prep.crop = flipped;
                        prep.rotated_180 = !prep.rotated_180;
                        raw_decoded[idx] = alt;
                    }
                }
            }
        }

        // Stage 3.5: 二阶高精度 Server/Medium 精修（仅精修低置信度候选行，严守 GPU 12 / CPU 6 条预算）
        let t_refine = Instant::now();
        let mut server_refine_candidate_count = 0u32;
        let mut server_refined_count = 0u32;
        if allow_server_refine && !use_script && self.pack.server_rec_model_path.is_some() {
            let candidates = select_server_refine_candidates(
                &raw_decoded,
                self.backend_kind == DeepOcrBackendKind::OrtDirectMl,
            );
            server_refine_candidate_count = candidates.len() as u32;
            if !candidates.is_empty() && self.ensure_server_rec_session() {
                for &cand_idx in &candidates {
                    if let Some(prep) = prepared.get(cand_idx)
                        && let Some(refined) = self.recognize_single_crop_with_server_rec(&prep.crop)
                        && !refined.text.is_empty()
                        && refined.confidence >= raw_decoded[cand_idx].confidence
                    {
                        raw_decoded[cand_idx] = refined;
                        server_refined_count += 1;
                    }
                }
            }
        }
        let refine_ms = if server_refine_candidate_count > 0 {
            t_refine.elapsed().as_millis() as i64
        } else {
            0
        };

        let mut decoded_lines = Vec::with_capacity(prepared.len());
        for (prep, dec) in prepared.iter().zip(raw_decoded) {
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
        let rec_ms = t_rec.elapsed().as_millis() as i64;

        let _ = deduplicate_cross_block_overlaps(&mut decoded_lines);
        let assembled = assemble_recognized_blocks_with_layout(decoded_lines, Some(&bgr));
        let merged = smart_merge_paragraphs_with_layout(&assembled, None);
        let table_grid = reconstruct_table(&assembled);

        let bucket_profile = if let Some(dl) = det_bucket_label {
            if rec_bucket_labels.is_empty() {
                format!("det={dl}")
            } else {
                format!("det={dl};rec={}", rec_bucket_labels.join(","))
            }
        } else {
            String::new()
        };

        let stats = DeepOcrRunStats {
            total_ms: t_total.elapsed().as_millis() as i64,
            load_ms: 0,
            det_ms,
            pack_ms,
            rec_ms,
            refine_ms,
            detected_quads,
            strip_count,
            server_refine_candidate_count,
            server_refined_count,
            active_sessions: if self.cls_session.is_some() { 3 } else { 2 }
                + u32::from(self.script_session.is_some())
                + u32::from(self.server_rec_session.is_some()),
            auto_script_switched: use_script,
            bucket_profile,
            detected_script,
            active_tier: self.active_tier().to_string(),
            engine_generation: self.pack.generation.clone(),
            active_backend: self.backend_kind.as_backend_name().to_string(),
        };

        // 运行期病态慢 GPU 熔断落盘（保护后续调用免二次等待）
        if self.backend_kind == DeepOcrBackendKind::OrtDirectMl {
            if is_pathologically_slow_gpu_inference(&stats) {
                self.safe_cpu_latch
                    .engage(now_sec, "runtime_pathologically_slow_gpu");
                if let Some(ref cp) = self.probe_cache_path {
                    t3k_logging::t3k_warn!(
                        "DeepOcrSession 检测到运行期病态慢 GPU (total={}ms, rec={}ms, strips={})，持久化切换 CPU EP",
                        stats.total_ms,
                        stats.rec_ms,
                        stats.strip_count
                    );
                    let _ = OcrProbeCache::save_prefer_cpu_decision(
                        &self.probe_signature,
                        stats.total_ms,
                        0,
                        "runtime_pathologically_slow_gpu",
                        cp,
                    );
                }
            } else {
                self.safe_cpu_latch.record_success();
            }
        }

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
#[path = "deep_ocr_session_tests.rs"]
mod tests;
