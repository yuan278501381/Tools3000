//! PP-OCRv6 离线模型包管理、多镜像容灾可取消下载器、ONNX 头校验与 ZIP/目录离线导入器。
//!
//! 1:1 对齐 `main:src/ocr/DeepOcrEngineModel.cpp` 与 GPUI `settings_media/ocr_models.rs`，
//! 严守 P1 零 `onnxruntime.dll` 链接与零重型 AI 依赖红线。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use flate2::read::DeflateDecoder;
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_ocr::policy::compute::normalize_compute_backend;
use t3k_ocr::policy::probe_cache::OcrProbeCache;
use t3k_system::fs_atomic::atomic_write_bytes;

use crate::constants::EXE_WORKER;
use crate::http_client::DownloadCancelToken;
use crate::supervisor::resolve_host_bin_dir;

use super::resilient_downloader::{
    MirrorEndpoint, MirrorRegion, ResilientDownloadOptions, atomic_move_part_to_dest,
    download_to_part_file, extract_url_host,
};

pub const OCR_V6_DET_FILE: &str = "PP-OCRv6_det_small.onnx";
pub const OCR_CLS_FILE: &str = "ch_ppocr_mobile_v2.0_cls.onnx";
pub const OCR_V6_REC_FILE: &str = "PP-OCRv6_rec_small.onnx";
pub const OCR_V6_SERVER_REC_FILE: &str = "PP-OCRv6_rec_medium.onnx";

// 兼容历史 v4/v5 命名（仅用于升级检测与只读识别）
pub const OCR_V4_DET_FILE: &str = "ch_PP-OCRv4_det.onnx";
pub const OCR_V4_REC_FILE: &str = "ch_PP-OCRv4_rec.onnx";
pub const OCR_V4_SERVER_REC_FILE: &str = "ch_PP-OCRv4_rec_server.onnx";
pub const OCR_V5_SERVER_REC_FILE: &str = "PP-OCRv5_rec_server.onnx";
pub const OCR_LEGACY_KEYS_FILE: &str = "ppocr_keys_v1.txt";

const OCR_DL_USER_AGENT: &str = "Tools3000/1.7 (PP-OCRv6 Offline Model Installer)";
const MAX_ONNX_MODEL_BYTES: u64 = 192 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct ModelMirrorSpec {
    pub url: &'static str,
    pub region: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct OcrModelFileSpec {
    pub file_name: &'static str,
    pub min_valid_bytes: u64,
    pub estimated_bytes: u64,
    pub mirrors: &'static [ModelMirrorSpec],
}

#[derive(Debug, Clone, Copy)]
pub struct OcrScriptPackSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub file: OcrModelFileSpec,
}

pub const V6_BASE_SPECS: &[OcrModelFileSpec] = &[
    OcrModelFileSpec {
        file_name: OCR_V6_DET_FILE,
        min_valid_bytes: 256,
        estimated_bytes: 5_000_000,
        mirrors: &[
            ModelMirrorSpec {
                url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx",
                region: "global",
            },
            ModelMirrorSpec {
                url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv6/det/PP-OCRv6_det_small.onnx",
                region: "global",
            },
        ],
    },
    OcrModelFileSpec {
        file_name: OCR_CLS_FILE,
        min_valid_bytes: 256,
        estimated_bytes: 583_000,
        mirrors: &[
            ModelMirrorSpec {
                url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx",
                region: "global",
            },
            ModelMirrorSpec {
                url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx",
                region: "global",
            },
            ModelMirrorSpec {
                url: "https://hf-mirror.com/SWHL/RapidOCR/resolve/main/PP-OCRv1/ch_ppocr_mobile_v2.0_cls_infer.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://huggingface.co/SWHL/RapidOCR/resolve/main/PP-OCRv1/ch_ppocr_mobile_v2.0_cls_infer.onnx",
                region: "global",
            },
        ],
    },
    OcrModelFileSpec {
        file_name: OCR_V6_REC_FILE,
        min_valid_bytes: 256,
        estimated_bytes: 26_150_000,
        mirrors: &[
            ModelMirrorSpec {
                url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
                region: "global",
            },
            ModelMirrorSpec {
                url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
                region: "china",
            },
            ModelMirrorSpec {
                url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
                region: "global",
            },
        ],
    },
];

pub const V6_SERVER_SPEC: OcrModelFileSpec = OcrModelFileSpec {
    file_name: OCR_V6_SERVER_REC_FILE,
    min_valid_bytes: 256,
    estimated_bytes: 73_100_000,
    mirrors: &[
        ModelMirrorSpec {
            url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_medium.onnx",
            region: "china",
        },
        ModelMirrorSpec {
            url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_medium.onnx",
            region: "global",
        },
        ModelMirrorSpec {
            url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv6/rec/PP-OCRv6_rec_medium.onnx",
            region: "china",
        },
        ModelMirrorSpec {
            url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv6/rec/PP-OCRv6_rec_medium.onnx",
            region: "global",
        },
    ],
};

pub const OCR_SCRIPT_PACK_SPECS: &[OcrScriptPackSpec] = &[
    OcrScriptPackSpec {
        id: "korean",
        title: "Korean Pack (PP-OCRv5)",
        file: OcrModelFileSpec {
            file_name: "korean_PP-OCRv5_rec_mobile.onnx",
            min_valid_bytes: 256,
            estimated_bytes: 13_484_032,
            mirrors: &[
                ModelMirrorSpec {
                    url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/korean_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/korean_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
                ModelMirrorSpec {
                    url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/korean_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/korean_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
            ],
        },
    },
    OcrScriptPackSpec {
        id: "cyrillic",
        title: "Cyrillic Pack (PP-OCRv5)",
        file: OcrModelFileSpec {
            file_name: "cyrillic_PP-OCRv5_rec_mobile.onnx",
            min_valid_bytes: 256,
            estimated_bytes: 8_074_035,
            mirrors: &[
                ModelMirrorSpec {
                    url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/cyrillic_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/cyrillic_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
                ModelMirrorSpec {
                    url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/cyrillic_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/cyrillic_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
            ],
        },
    },
    OcrScriptPackSpec {
        id: "arabic",
        title: "Arabic Pack (PP-OCRv5)",
        file: OcrModelFileSpec {
            file_name: "arabic_PP-OCRv5_rec_mobile.onnx",
            min_valid_bytes: 256,
            estimated_bytes: 8_021_606,
            mirrors: &[
                ModelMirrorSpec {
                    url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/arabic_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/arabic_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
                ModelMirrorSpec {
                    url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/arabic_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/arabic_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
            ],
        },
    },
    OcrScriptPackSpec {
        id: "thai",
        title: "Thai Pack (PP-OCRv5)",
        file: OcrModelFileSpec {
            file_name: "th_PP-OCRv5_rec_mobile.onnx",
            min_valid_bytes: 256,
            estimated_bytes: 7_916_748,
            mirrors: &[
                ModelMirrorSpec {
                    url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/th_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/th_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
                ModelMirrorSpec {
                    url: "https://modelscope.cn/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/th_PP-OCRv5_rec_mobile.onnx",
                    region: "china",
                },
                ModelMirrorSpec {
                    url: "https://www.modelscope.ai/models/RapidAI/RapidOCR/resolve/master/onnx/PP-OCRv5/rec/th_PP-OCRv5_rec_mobile.onnx",
                    region: "global",
                },
            ],
        },
    },
];

pub fn find_script_pack_spec(id: &str) -> Option<&'static OcrScriptPackSpec> {
    let norm = id.trim().to_ascii_lowercase();
    OCR_SCRIPT_PACK_SPECS
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(&norm))
}

pub fn normalize_script_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "korean" | "ko" => "korean".to_string(),
        "cyrillic" | "ru" | "uk" | "bg" => "cyrillic".to_string(),
        "arabic" | "ar" | "fa" | "ur" => "arabic".to_string(),
        "thai" | "th" => "thai".to_string(),
        _ => "auto".to_string(),
    }
}

/// 轻量 ONNX ModelProto 头部合法性验证（零 ONNX 依赖；拒收 HTML 404 页或空/截断文件）。
pub fn is_valid_onnx_header_bytes(bytes: &[u8], min_bytes: usize) -> bool {
    if bytes.len() < min_bytes.max(16) {
        return false;
    }
    let head = &bytes[..bytes.len().min(64)];
    if head.starts_with(b"<!DOCTYPE")
        || head.starts_with(b"<html")
        || head.starts_with(b"<HTML")
        || head.starts_with(b"<?xml")
        || head.starts_with(b"{")
    {
        return false;
    }
    // 校验首个 Protobuf ModelProto 字段 tag：合法 field ∈ 1..=14 且 wire_type ∈ {0, 1, 2, 5}
    let mut pos = 0usize;
    let mut valid_fields = 0usize;
    while pos < bytes.len().min(512) && valid_fields < 4 {
        let Some(tag) = read_proto_varint(bytes, &mut pos) else {
            break;
        };
        if tag == 0 {
            break;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        if !(1..=20).contains(&field) || !matches!(wire, 0 | 1 | 2 | 5) {
            return false;
        }
        valid_fields += 1;
        match wire {
            0 => {
                if read_proto_varint(bytes, &mut pos).is_none() {
                    break;
                }
            }
            1 => {
                if bytes.len() - pos < 8 {
                    break;
                }
                pos += 8;
            }
            2 => {
                let Some(len) = read_proto_varint(bytes, &mut pos) else {
                    break;
                };
                if field == 7 && len > 0 {
                    // 命中 GraphProto 字段即可确认结构有效
                    return true;
                }
                let Ok(len_us) = usize::try_from(len) else {
                    return false;
                };
                if bytes.len() - pos < len_us {
                    // 头采样窗口只读前 4KB，若长字段超出探测窗仍视为合法前缀
                    return valid_fields >= 1;
                }
                pos += len_us;
            }
            5 => {
                if bytes.len() - pos < 4 {
                    break;
                }
                pos += 4;
            }
            _ => return false,
        }
    }
    valid_fields >= 1
}

fn read_proto_varint(data: &[u8], cursor: &mut usize) -> Option<u64> {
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

/// 完整 ONNX ModelProto 结构完整性校验（零 ONNX 依赖，1:1 对齐 `main:DeepOcrEngineModel.cpp:isCompleteOnnxModelProto`）。
pub fn is_complete_onnx_model_proto(data: &[u8], min_bytes: usize) -> bool {
    if !is_valid_onnx_header_bytes(data, min_bytes) {
        return false;
    }
    let mut pos = 0usize;
    let mut has_ir_version = false;
    let mut has_graph = false;
    while pos < data.len() {
        let Some(tag) = read_proto_varint(data, &mut pos) else {
            return false;
        };
        if tag == 0 {
            return false;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        if field == 0 || field > 64 {
            return false;
        }
        match wire {
            0 => {
                let Some(val) = read_proto_varint(data, &mut pos) else {
                    return false;
                };
                if field == 1 && val > 0 && val <= 128 {
                    has_ir_version = true;
                }
            }
            1 => {
                if data.len() - pos < 8 {
                    return false;
                }
                pos += 8;
            }
            2 => {
                let Some(len) = read_proto_varint(data, &mut pos) else {
                    return false;
                };
                let Ok(len_us) = usize::try_from(len) else {
                    return false;
                };
                if data.len() - pos < len_us {
                    return false;
                }
                if field == 7 && len_us > 0 {
                    has_graph = true;
                }
                pos += len_us;
            }
            5 => {
                if data.len() - pos < 4 {
                    return false;
                }
                pos += 4;
            }
            _ => return false,
        }
    }
    has_ir_version && has_graph
}

/// ONNX IR 版本无损钳位（`opset <= 12 -> IR 7`, 其余 `-> IR 8`），1:1 对齐 `main:DeepOcrEngineModel.cpp:clampOnnxIrVersionForWinMl`。
pub fn clamp_onnx_ir_version_for_winml(onnx_bytes: &mut [u8]) -> bool {
    if onnx_bytes.len() < 16 {
        return false;
    }
    let n = onnx_bytes.len();
    let mut pos = 0usize;
    let mut has_ir = false;
    let mut ir_val_start = 0usize;
    let mut ir_val_bytes = 0usize;
    let mut ir_val = 0u64;
    let mut max_default_opset = 0u64;

    while pos < n {
        let Some(tag) = read_proto_varint(onnx_bytes, &mut pos) else {
            break;
        };
        if tag == 0 {
            break;
        }
        let wire = (tag & 0x07) as u32;
        let field = (tag >> 3) as u32;
        match wire {
            0 => {
                let val_start = pos;
                let Some(val) = read_proto_varint(onnx_bytes, &mut pos) else {
                    break;
                };
                if field == 1 {
                    has_ir = true;
                    ir_val_start = val_start;
                    ir_val_bytes = pos - val_start;
                    ir_val = val;
                }
            }
            2 => {
                let Some(len) = read_proto_varint(onnx_bytes, &mut pos) else {
                    break;
                };
                let Ok(len_us) = usize::try_from(len) else {
                    break;
                };
                if len_us > n - pos {
                    break;
                }
                if field == 8 && len_us > 0 {
                    let sub = &onnx_bytes[pos..pos + len_us];
                    let mut sp = 0usize;
                    let mut domain = "";
                    let mut op_ver = 0u64;
                    while sp < sub.len() {
                        let Some(st) = read_proto_varint(sub, &mut sp) else {
                            break;
                        };
                        if st == 0 {
                            break;
                        }
                        let sw = (st & 0x07) as u32;
                        let sf = (st >> 3) as u32;
                        match sw {
                            0 => {
                                let Some(sv) = read_proto_varint(sub, &mut sp) else {
                                    break;
                                };
                                if sf == 2 {
                                    op_ver = sv;
                                }
                            }
                            2 => {
                                let Some(sl) = read_proto_varint(sub, &mut sp) else {
                                    break;
                                };
                                let Ok(sl_us) = usize::try_from(sl) else {
                                    break;
                                };
                                if sl_us > sub.len() - sp {
                                    break;
                                }
                                if sf == 1 {
                                    domain = std::str::from_utf8(&sub[sp..sp + sl_us]).unwrap_or("");
                                }
                                sp += sl_us;
                            }
                            1 => {
                                if sub.len() - sp < 8 {
                                    break;
                                }
                                sp += 8;
                            }
                            5 => {
                                if sub.len() - sp < 4 {
                                    break;
                                }
                                sp += 4;
                            }
                            _ => break,
                        }
                    }
                    if (domain.is_empty() || domain == "ai.onnx") && op_ver > max_default_opset {
                        max_default_opset = op_ver;
                    }
                }
                pos += len_us;
            }
            1 => {
                if n - pos < 8 {
                    break;
                }
                pos += 8;
            }
            5 => {
                if n - pos < 4 {
                    break;
                }
                pos += 4;
            }
            _ => break,
        }
    }

    if !has_ir || ir_val_bytes != 1 || ir_val > 127 {
        return false;
    }
    let target_ir = if max_default_opset > 0 && max_default_opset <= 12 {
        7u64
    } else {
        8u64
    };
    if ir_val > target_ir {
        onnx_bytes[ir_val_start] = target_ir as u8;
        return true;
    }
    false
}

/// 验证完整 ONNX 文件并在需要时执行原地 IR<=8 无损钳位。
pub fn verify_and_normalize_onnx_file(path: &Path, min_bytes: u64, clamp_ir: bool) -> Result<u64, String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat failed: {e}"))?;
    if !meta.is_file() || meta.len() < min_bytes.max(16) || meta.len() > MAX_ONNX_MODEL_BYTES {
        return Err(format!("invalid_onnx_size:{}", meta.len()));
    }
    let mut bytes = fs::read(path).map_err(|e| format!("read failed: {e}"))?;
    if !is_complete_onnx_model_proto(&bytes, min_bytes as usize) {
        return Err("incomplete_or_invalid_onnx_proto".to_string());
    }
    if clamp_ir && clamp_onnx_ir_version_for_winml(&mut bytes) {
        atomic_write_bytes(path, &bytes, true).map_err(|e| format!("clamp ir write failed: {e}"))?;
    }
    Ok(bytes.len() as u64)
}

pub fn is_valid_onnx_file(path: &Path, min_bytes: u64) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < min_bytes.max(16) || meta.len() > MAX_ONNX_MODEL_BYTES {
        return false;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let to_read = (meta.len() as usize).min(4096);
    let mut buf = vec![0u8; to_read];
    let Ok(got) = f.read(&mut buf) else {
        return false;
    };
    is_valid_onnx_header_bytes(&buf[..got], got.min(min_bytes as usize))
}

pub fn ocr_model_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models").join("ocr")
}

pub fn is_v6_base_bundle_present(dir: &Path) -> bool {
    V6_BASE_SPECS
        .iter()
        .all(|spec| is_valid_onnx_file(&dir.join(spec.file_name), spec.min_valid_bytes))
}

pub fn is_v4_base_bundle_present(dir: &Path) -> bool {
    is_valid_onnx_file(&dir.join(OCR_V4_DET_FILE), 256)
        && is_valid_onnx_file(&dir.join(OCR_CLS_FILE), 256)
        && is_valid_onnx_file(&dir.join(OCR_V4_REC_FILE), 256)
}

pub fn is_server_model_present(dir: &Path) -> bool {
    [
        OCR_V6_SERVER_REC_FILE,
        OCR_V5_SERVER_REC_FILE,
        OCR_V4_SERVER_REC_FILE,
    ]
    .iter()
    .any(|name| is_valid_onnx_file(&dir.join(name), 256))
}

pub fn script_pack_installed_bytes(dir: &Path, spec: &OcrScriptPackSpec) -> Option<u64> {
    let root_path = dir.join(spec.file.file_name);
    if is_valid_onnx_file(&root_path, spec.file.min_valid_bytes) {
        return fs::metadata(&root_path).ok().map(|m| m.len());
    }
    // 兼容历史 scripts/<id>/ 目录
    let legacy_dir = dir.join("scripts").join(spec.id);
    for candidate in [
        legacy_dir.join(spec.file.file_name),
        legacy_dir.join(format!("{}.onnx", spec.id)),
        legacy_dir.join("rec.onnx"),
    ] {
        if is_valid_onnx_file(&candidate, spec.file.min_valid_bytes) {
            return fs::metadata(&candidate).ok().map(|m| m.len());
        }
    }
    None
}

fn mirror_label_for_url(url: &str, region: &str) -> String {
    let low = url.to_ascii_lowercase();
    if low.contains("modelscope.cn") {
        "ModelScope CN".to_string()
    } else if low.contains("modelscope.ai") {
        "ModelScope Global".to_string()
    } else if low.contains("hf-mirror.com") {
        "HF-Mirror CN".to_string()
    } else if low.contains("huggingface.co") {
        "HuggingFace Global".to_string()
    } else if low.contains("github") {
        "GitHub".to_string()
    } else if region == "china" {
        "China Mirror".to_string()
    } else {
        "Global Mirror".to_string()
    }
}

fn extract_host_from_url(url: &str) -> String {
    url.trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?']).next())
        .unwrap_or("")
        .to_string()
}

fn serialize_file_for_manifest(spec: &OcrModelFileSpec, model_dir: &Path) -> Value {
    let path = model_dir.join(spec.file_name);
    let installed = is_valid_onnx_file(&path, spec.min_valid_bytes);
    let actual_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let mirrors: Vec<Value> = spec
        .mirrors
        .iter()
        .map(|m| {
            json!({
                "label": mirror_label_for_url(m.url, m.region),
                "region": m.region,
                "host": extract_host_from_url(m.url),
                "url": m.url,
            })
        })
        .collect();
    json!({
        "fileName": spec.file_name,
        "installed": installed,
        "fileBytes": actual_bytes,
        "estimatedBytes": spec.estimated_bytes,
        "mirrors": mirrors,
    })
}

pub fn build_offline_download_manifest(model_dir: &Path) -> Value {
    let target_dir = model_dir.display().to_string();
    let mut packs = Vec::new();
    packs.push(json!({
        "packId": "mobile_base",
        "packTitle": "PP-OCRv6 Mobile Base",
        "targetDir": target_dir,
        "installed": is_v6_base_bundle_present(model_dir),
        "files": V6_BASE_SPECS
            .iter()
            .map(|s| serialize_file_for_manifest(s, model_dir))
            .collect::<Vec<_>>(),
    }));
    packs.push(json!({
        "packId": "server_enhance",
        "packTitle": "PP-OCRv6 Server High-Precision",
        "targetDir": target_dir,
        "installed": is_server_model_present(model_dir),
        "files": [serialize_file_for_manifest(&V6_SERVER_SPEC, model_dir)],
    }));
    for sp in OCR_SCRIPT_PACK_SPECS {
        packs.push(json!({
            "packId": format!("script_{}", sp.id),
            "packTitle": sp.title,
            "targetDir": target_dir,
            "installed": script_pack_installed_bytes(model_dir, sp).is_some(),
            "files": [serialize_file_for_manifest(&sp.file, model_dir)],
        }));
    }
    json!({
        "targetDir": target_dir,
        "packs": packs,
    })
}

// ── 后台可取消下载状态机 ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct OcrDownloadRuntimeState {
    pub downloading: bool,
    pub downloading_server: bool,
    pub downloading_script_pack: String,
    pub phase: String,
    pub progress_percent: i64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub current_file: String,
    pub active_mirror_host: String,
    pub mirror_index: i64,
    pub mirror_total: i64,
    pub error: String,
}

pub struct OcrDownloadManager {
    state: Mutex<OcrDownloadRuntimeState>,
    cancel_token: Arc<DownloadCancelToken>,
}

impl OcrDownloadManager {
    pub fn global() -> &'static Self {
        static INST: OnceLock<OcrDownloadManager> = OnceLock::new();
        INST.get_or_init(|| Self {
            state: Mutex::new(OcrDownloadRuntimeState::default()),
            cancel_token: DownloadCancelToken::new(),
        })
    }

    pub fn snapshot(&self) -> OcrDownloadRuntimeState {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn cancel(&self) -> bool {
        // 句柄级瞬时取消：逆序关闭正在阻塞的 WinHTTP 句柄
        self.cancel_token.cancel();
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let was_dl = st.downloading;
        st.downloading = false;
        st.downloading_server = false;
        st.downloading_script_pack.clear();
        st.phase.clear();
        st.speed_bytes_per_sec = 0;
        st.error.clear();
        was_dl
    }

    fn infer_region_for_url(url: &str) -> MirrorRegion {
        let low = url.to_ascii_lowercase();
        if low.contains("modelscope.cn") || low.contains("hf-mirror.com") {
            MirrorRegion::China
        } else if low.contains("modelscope.ai")
            || low.contains("huggingface.co")
            || low.contains("github.com")
        {
            MirrorRegion::Global
        } else {
            MirrorRegion::Auto
        }
    }

    fn cleanup_legacy_v4_files(dir: &Path) {
        if !is_v6_base_bundle_present(dir) {
            return;
        }
        for legacy in [
            OCR_V4_DET_FILE,
            OCR_V4_REC_FILE,
            OCR_V4_SERVER_REC_FILE,
            OCR_LEGACY_KEYS_FILE,
            "japan_PP-OCRv4_rec_mobile.onnx",
            "latin_PP-OCRv5_rec_mobile.onnx",
        ] {
            let _ = fs::remove_file(dir.join(legacy));
        }
    }

    /// 启动异步（或测试同步）韧性下载模型任务：
    /// 经统一 `ResilientModelDownloader` 双区域 3s 竞速 + HTTP Range 断点续传 + 8s/12s 看门狗 + 句柄级即时取消 + ONNX IR<=8 钳位与坏源剔除重试。
    #[allow(clippy::too_many_arguments)]
    pub fn start_download(
        &'static self,
        data_dir: PathBuf,
        specs: Vec<(String, u64, u64, Vec<String>)>,
        is_server: bool,
        script_pack_id: String,
        expected_sha256: Option<String>,
        proxy_url: Option<String>,
        sync_blocking: bool,
    ) -> Result<(), String> {
        if specs.is_empty() {
            return Err("no model files selected for download".to_string());
        }
        {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if st.downloading {
                return Err("another OCR model download is already in progress".to_string());
            }
            let total_est: u64 = specs.iter().map(|s| s.2).sum();
            self.cancel_token.reset();
            *st = OcrDownloadRuntimeState {
                downloading: true,
                downloading_server: is_server,
                downloading_script_pack: script_pack_id.clone(),
                phase: "probing".to_string(),
                progress_percent: 0,
                downloaded_bytes: 0,
                total_bytes: total_est,
                speed_bytes_per_sec: 0,
                current_file: specs[0].0.clone(),
                active_mirror_host: String::new(),
                mirror_index: 0,
                mirror_total: specs[0].3.len() as i64,
                error: String::new(),
            };
        }

        let work = move || -> Result<(), String> {
            let target_dir = ocr_model_dir(&data_dir);
            let _ = fs::create_dir_all(&target_dir);
            let total_est: u64 = specs.iter().map(|s| s.2).sum::<u64>().max(1);
            let mut cumulative_done = 0u64;
            let started_all = Instant::now();

            for (file_name, min_bytes, est_bytes, urls) in &specs {
                if self.cancel_token.is_cancelled() {
                    return Err("cancelled".to_string());
                }
                let dest = target_dir.join(file_name);
                if expected_sha256.is_none() && is_valid_onnx_file(&dest, *min_bytes) {
                    let fsz = fs::metadata(&dest).map(|m| m.len()).unwrap_or(*est_bytes);
                    cumulative_done = cumulative_done.saturating_add(fsz);
                    continue;
                }

                let part_path = target_dir.join(format!("{file_name}.part"));
                let mut mirrors: Vec<MirrorEndpoint> = urls
                    .iter()
                    .map(|u| {
                        let region = Self::infer_region_for_url(u);
                        let label = mirror_label_for_url(
                            u,
                            match region {
                                MirrorRegion::China => "china",
                                MirrorRegion::Global => "global",
                                MirrorRegion::Auto => "auto",
                            },
                        );
                        MirrorEndpoint::new(u.clone(), region, label)
                    })
                    .collect();

                let mut file_ok = false;
                let mut last_err = "all mirrors failed".to_string();

                while !mirrors.is_empty() {
                    if self.cancel_token.is_cancelled() {
                        return Err("cancelled".to_string());
                    }
                    {
                        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
                        st.current_file = file_name.clone();
                        st.mirror_total = mirrors.len() as i64;
                    }

                    let dl_opts = ResilientDownloadOptions {
                        user_agent: OCR_DL_USER_AGENT.to_string(),
                        proxy_url: proxy_url.clone(),
                        max_file_bytes: MAX_ONNX_MODEL_BYTES,
                        expected_file_bytes: *est_bytes,
                        ..Default::default()
                    };

                    let outcome = download_to_part_file(
                        &mirrors,
                        &part_path,
                        &dl_opts,
                        Some(&self.cancel_token),
                        |prog| {
                            let combined = cumulative_done.saturating_add(prog.file_bytes_downloaded);
                            let eff_total = if specs.len() == 1 {
                                prog.file_total_bytes.max(*est_bytes).max(combined).max(1)
                            } else {
                                total_est.max(combined)
                            };
                            let pct = ((combined as f64 / eff_total as f64) * 100.0)
                                .round()
                                .clamp(0.0, 99.0) as i64;
                            if let Ok(mut st) = self.state.try_lock() {
                                st.phase = prog.phase.clone();
                                st.downloaded_bytes = combined;
                                st.total_bytes = eff_total;
                                st.progress_percent = pct;
                                st.speed_bytes_per_sec = prog.speed_bytes_per_sec.max(0.0) as u64;
                                if !prog.active_mirror_host.is_empty() {
                                    st.active_mirror_host = prog.active_mirror_host.clone();
                                }
                                if prog.mirror_index > 0 {
                                    st.mirror_index = prog.mirror_index;
                                }
                                if prog.mirror_total > 0 {
                                    st.mirror_total = prog.mirror_total;
                                }
                            }
                        },
                    );

                    if outcome.cancelled || self.cancel_token.is_cancelled() {
                        return Err("cancelled".to_string());
                    }
                    if !outcome.success {
                        last_err = outcome.error;
                        break;
                    }

                    {
                        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
                        st.phase = "verifying".to_string();
                        st.speed_bytes_per_sec = 0;
                    }

                    // 严格验证完整性：显式 SHA-256 或 ONNX ModelProto 全量完整性校验 + IR<=8 无损钳位
                    let verify_ok = if let Some(ref exp_sha) = expected_sha256 {
                        let actual_sha =
                            t3k_update::compute_file_sha256_hex(&part_path).unwrap_or_default();
                        if !actual_sha.eq_ignore_ascii_case(exp_sha.trim()) {
                            last_err = "sha256_mismatch".to_string();
                            false
                        } else {
                            true
                        }
                    } else {
                        match verify_and_normalize_onnx_file(&part_path, *min_bytes, true) {
                            Ok(_) => true,
                            Err(e) => {
                                last_err = format!("invalid_onnx:{file_name}:{e}");
                                false
                            }
                        }
                    };

                    if !verify_ok {
                        t3k_warn!(
                            "[WARN] OCR 模型校验失败，剔除坏源重试: file={}, mirror={}, err={}",
                            file_name,
                            outcome.active_mirror_host,
                            last_err
                        );
                        let _ = fs::remove_file(&part_path);
                        let bad_host = outcome.active_mirror_host;
                        let prev_len = mirrors.len();
                        mirrors.retain(|m| extract_url_host(&m.url) != bad_host);
                        if mirrors.len() == prev_len {
                            break;
                        }
                        continue;
                    }

                    atomic_move_part_to_dest(&part_path, &dest)?;
                    let final_sz = fs::metadata(&dest).map(|m| m.len()).unwrap_or(outcome.bytes_written);
                    cumulative_done = cumulative_done.saturating_add(final_sz);
                    file_ok = true;
                    break;
                }

                if !file_ok {
                    return Err(last_err);
                }
            }

            if script_pack_id.is_empty() && !is_server {
                Self::cleanup_legacy_v4_files(&target_dir);
            }
            let elapsed_ms = started_all.elapsed().as_millis();
            t3k_info!(
                "[OK] OCR 模型下载并校验完成 (files={}, server={}, script='{}', elapsed={}ms)",
                specs.len(),
                is_server,
                script_pack_id,
                elapsed_ms
            );
            Ok(())
        };

        let finish = move |res: Result<(), String>| {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            st.downloading = false;
            st.downloading_server = false;
            st.downloading_script_pack.clear();
            st.speed_bytes_per_sec = 0;
            st.phase.clear();
            match res {
                Ok(()) => {
                    st.progress_percent = 100;
                    st.error.clear();
                }
                Err(e) if e == "cancelled" => {
                    st.error.clear();
                }
                Err(e) => {
                    t3k_warn!("[WARN] OCR 模型下载失败: {e}");
                    st.error = e;
                }
            }
        };

        if sync_blocking {
            let r = work();
            finish(r.clone());
            return r;
        }

        std::thread::Builder::new()
            .name("t3k-ocr-model-dl".to_string())
            .spawn(move || {
                let r = work();
                finish(r);
            })
            .map_err(|e| format!("spawn ocr model download thread failed: {e}"))?;
        Ok(())
    }
}

// ── 离线模型包导入（支持多 .onnx / 2 层目录 / .zip 解压 + 防 Zip Slip） ──────

fn known_official_model_names() -> HashMap<String, (&'static str, u64)> {
    let mut map = HashMap::new();
    for s in V6_BASE_SPECS {
        map.insert(s.file_name.to_ascii_lowercase(), (s.file_name, s.min_valid_bytes));
    }
    // 兼容 cls 镜像原名导入后自动映射至标准文件名
    map.insert(
        "ch_ppocr_mobile_v2.0_cls_mobile.onnx".to_string(),
        (OCR_CLS_FILE, 256),
    );
    map.insert(
        "ch_ppocr_mobile_v2.0_cls_infer.onnx".to_string(),
        (OCR_CLS_FILE, 256),
    );
    map.insert(
        V6_SERVER_SPEC.file_name.to_ascii_lowercase(),
        (V6_SERVER_SPEC.file_name, V6_SERVER_SPEC.min_valid_bytes),
    );
    map.insert(
        OCR_V5_SERVER_REC_FILE.to_ascii_lowercase(),
        (OCR_V5_SERVER_REC_FILE, 256),
    );
    for sp in OCR_SCRIPT_PACK_SPECS {
        map.insert(
            sp.file.file_name.to_ascii_lowercase(),
            (sp.file.file_name, sp.file.min_valid_bytes),
        );
    }
    map
}

fn collect_onnx_from_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_file() {
            if p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("onnx"))
            {
                out.push(p);
            }
        } else if p.is_dir() && depth < 2 {
            collect_onnx_from_dir(&p, depth + 1, out);
        }
    }
}

/// 纯 Rust 安全 ZIP 解包器（仅读取 Store=0 / Deflate=8 压缩方法的 `.onnx` 条目，拒绝路径穿越）。
fn extract_onnx_entries_from_zip(zip_path: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let data = fs::read(zip_path).map_err(|e| format!("read zip failed: {e}"))?;
    // 定位 End of Central Directory (EOCD: 0x06054b50)
    let min_eocd = 22usize;
    if data.len() < min_eocd {
        return Err("zip file too small".to_string());
    }
    let search_start = data.len().saturating_sub(65557);
    let mut eocd_pos = None;
    let mut i = data.len() - min_eocd;
    loop {
        if &data[i..i + 4] == b"PK\x05\x06" {
            eocd_pos = Some(i);
            break;
        }
        if i <= search_start {
            break;
        }
        i -= 1;
    }
    let eocd = eocd_pos.ok_or_else(|| "invalid zip: missing EOCD".to_string())?;
    let total_entries = u16::from_le_bytes([data[eocd + 10], data[eocd + 11]]) as usize;
    let cd_offset = u32::from_le_bytes([
        data[eocd + 16],
        data[eocd + 17],
        data[eocd + 18],
        data[eocd + 19],
    ]) as usize;

    let mut out = Vec::new();
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
            break;
        }
        let method = u16::from_le_bytes([data[pos + 10], data[pos + 11]]);
        let comp_size = u32::from_le_bytes([
            data[pos + 20],
            data[pos + 21],
            data[pos + 22],
            data[pos + 23],
        ]) as usize;
        let uncomp_size = u32::from_le_bytes([
            data[pos + 24],
            data[pos + 25],
            data[pos + 26],
            data[pos + 27],
        ]) as u64;
        let name_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 30], data[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[pos + 32], data[pos + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            data[pos + 42],
            data[pos + 43],
            data[pos + 44],
            data[pos + 45],
        ]) as usize;
        if pos + 46 + name_len > data.len() {
            break;
        }
        let raw_name = String::from_utf8_lossy(&data[pos + 46..pos + 46 + name_len]).to_string();
        pos += 46 + name_len + extra_len + comment_len;

        // 严格防 Zip Slip：只取末级文件名且仅处理 .onnx 且体积 <= MAX_ONNX_MODEL_BYTES
        if raw_name.contains("..") || raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }
        let leaf = raw_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !leaf.to_ascii_lowercase().ends_with(".onnx") || uncomp_size > MAX_ONNX_MODEL_BYTES {
            continue;
        }
        if local_off + 30 > data.len() || &data[local_off..local_off + 4] != b"PK\x03\x04" {
            continue;
        }
        let l_name_len = u16::from_le_bytes([data[local_off + 26], data[local_off + 27]]) as usize;
        let l_extra_len = u16::from_le_bytes([data[local_off + 28], data[local_off + 29]]) as usize;
        let payload_start = local_off + 30 + l_name_len + l_extra_len;
        let payload_end = payload_start.saturating_add(comp_size);
        if payload_end > data.len() {
            continue;
        }
        let comp_slice = &data[payload_start..payload_end];
        let extracted = match method {
            0 => comp_slice.to_vec(),
            8 => {
                let dec = DeflateDecoder::new(comp_slice);
                let mut buf = Vec::with_capacity((uncomp_size as usize).min(32 * 1024 * 1024));
                let mut limited = dec.take(MAX_ONNX_MODEL_BYTES + 1);
                if limited.read_to_end(&mut buf).is_err() || buf.len() as u64 > MAX_ONNX_MODEL_BYTES {
                    continue;
                }
                buf
            }
            _ => continue,
        };
        out.push((leaf, extracted));
    }
    Ok(out)
}

pub fn import_offline_pack_sources(
    data_dir: &Path,
    source_paths: &[PathBuf],
) -> Result<(Vec<String>, String), String> {
    if OcrDownloadManager::global().snapshot().downloading {
        return Err("Model download is currently in progress. Please cancel or wait before importing.".to_string());
    }
    if source_paths.is_empty() {
        return Err("No input files, folders, or zip archives were provided.".to_string());
    }
    let known = known_official_model_names();
    let target_dir = ocr_model_dir(data_dir);
    let _ = fs::create_dir_all(&target_dir);

    let mut imported = Vec::new();
    let mut imported_set = HashSet::new();
    let mut errors = Vec::new();

    for src in source_paths {
        if src.is_dir() {
            let mut files = Vec::new();
            collect_onnx_from_dir(src, 0, &mut files);
            for f in files {
                import_single_onnx_file(&f, &known, &target_dir, &mut imported, &mut imported_set, &mut errors);
            }
        } else if src.is_file() {
            let ext = src
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "zip" {
                match extract_onnx_entries_from_zip(src) {
                    Ok(entries) => {
                        for (leaf, mut bytes) in entries {
                            let key = leaf.to_ascii_lowercase();
                            if let Some(&(canonical_name, min_b)) = known.get(&key) {
                                if !is_complete_onnx_model_proto(&bytes, min_b as usize) {
                                    errors.push(format!("Invalid ONNX header in zip entry: {leaf}"));
                                    continue;
                                }
                                let _ = clamp_onnx_ir_version_for_winml(&mut bytes);
                                let dst = target_dir.join(canonical_name);
                                if atomic_write_bytes(&dst, &bytes, true).is_ok()
                                    && imported_set.insert(canonical_name.to_string())
                                {
                                    imported.push(canonical_name.to_string());
                                }
                            }
                        }
                    }
                    Err(e) => errors.push(e),
                }
            } else if ext == "onnx" {
                import_single_onnx_file(src, &known, &target_dir, &mut imported, &mut imported_set, &mut errors);
            } else {
                errors.push(format!("Unsupported offline pack file: {}", src.display()));
            }
        } else {
            errors.push(format!("Path not found: {}", src.display()));
        }
    }

    if imported.is_empty() {
        return Err(errors.into_iter().next().unwrap_or_else(|| {
            "No recognized official PP-OCRv6 model files matched in the selected source(s).".to_string()
        }));
    }

    OcrDownloadManager::cleanup_legacy_v4_files(&target_dir);
    let summary = imported.join(", ");
    Ok((imported, summary))
}

fn import_single_onnx_file(
    src: &Path,
    known: &HashMap<String, (&'static str, u64)>,
    target_dir: &Path,
    imported: &mut Vec<String>,
    imported_set: &mut HashSet<String>,
    errors: &mut Vec<String>,
) {
    let leaf = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let key = leaf.to_ascii_lowercase();
    let Some(&(canonical_name, min_b)) = known.get(&key) else {
        return;
    };
    if !is_valid_onnx_file(src, min_b) {
        errors.push(format!("Invalid or corrupted ONNX model file: {leaf}"));
        return;
    }
    let Ok(mut bytes) = fs::read(src) else {
        errors.push(format!("Failed to read model file: {leaf}"));
        return;
    };
    if !is_complete_onnx_model_proto(&bytes, min_b as usize) {
        errors.push(format!("Invalid or corrupted ONNX model file: {leaf}"));
        return;
    }
    let _ = clamp_onnx_ir_version_for_winml(&mut bytes);
    let dst = target_dir.join(canonical_name);
    match atomic_write_bytes(&dst, &bytes, true) {
        Ok(()) => {
            if imported_set.insert(canonical_name.to_string()) {
                imported.push(canonical_name.to_string());
            }
        }
        Err(e) => errors.push(format!("Failed to write {canonical_name}: {e}")),
    }
}

// ── 完整前端契约状态快照 ─────────────────────────────────────────────────────

pub fn build_ocr_model_status(data_dir: &Path, cfg: Option<&ConfigStore>) -> Value {
    let model_dir = ocr_model_dir(data_dir);
    let v6_installed = is_v6_base_bundle_present(&model_dir);
    let v4_installed = is_v4_base_bundle_present(&model_dir);
    let installed = v6_installed || v4_installed;
    let upgrade_available = v4_installed && !v6_installed;
    let engine_generation = if v6_installed {
        "v6"
    } else if v4_installed {
        "v4"
    } else {
        ""
    };
    let server_installed = is_server_model_present(&model_dir);

    let dl = OcrDownloadManager::global().snapshot();
    let state = if dl.downloading {
        "downloading"
    } else if !dl.error.is_empty() {
        "error"
    } else if installed {
        "ready"
    } else {
        "not_installed"
    };

    let configured_tier = cfg
        .and_then(|c| c.get_value("/ocr/modelTier"))
        .and_then(|v| v.as_str().map(str::to_string))
        .map(|s| if s.eq_ignore_ascii_case("server") { "server" } else { "mobile" })
        .unwrap_or("mobile");
    let active_tier = if configured_tier == "server" && server_installed {
        "server"
    } else {
        "mobile"
    };
    let script_mode = cfg
        .and_then(|c| c.get_value("/ocr/scriptMode"))
        .and_then(|v| v.as_str().map(str::to_string))
        .map(|s| normalize_script_mode(&s))
        .unwrap_or_else(|| "auto".to_string());
    let compute_backend = cfg
        .and_then(|c| c.get_value("/ocr/computeBackend"))
        .and_then(|v| v.as_str().map(str::to_string))
        .map(|s| normalize_compute_backend(&s))
        .unwrap_or("auto");

    let safe_cpu_mode = cfg
        .and_then(|c| c.get_value("/ocr/safeCpuMode"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let now_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let cooldown_until = cfg
        .and_then(|c| c.get_value("/ocr/safeCpuCooldownUntilUnix"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let cooldown_remaining = if safe_cpu_mode && cooldown_until > now_sec {
        (cooldown_until - now_sec) as u64
    } else {
        0
    };

    let probe_cache_path = OcrProbeCache::default_cache_path(data_dir);
    let gpu_blacklisted = OcrProbeCache::is_prefer_cpu_cached(&probe_cache_path);
    let active_backend = if !installed {
        "winrt_ocr"
    } else if compute_backend == "cpu" || safe_cpu_mode || (compute_backend == "auto" && gpu_blacklisted) {
        "ort_cpu"
    } else {
        "ort_dml_gpu"
    };

    let mut script_packs = Vec::with_capacity(OCR_SCRIPT_PACK_SPECS.len());
    for sp in OCR_SCRIPT_PACK_SPECS {
        let actual_bytes = script_pack_installed_bytes(&model_dir, sp);
        let is_dl_this = dl.downloading
            && (dl.downloading_script_pack.eq_ignore_ascii_case(sp.id)
                || dl.downloading_script_pack.eq_ignore_ascii_case("all"));
        script_packs.push(json!({
            "id": sp.id,
            "fileName": sp.file.file_name,
            "installed": actual_bytes.is_some(),
            "downloading": is_dl_this,
            "fileBytes": actual_bytes.unwrap_or(0),
            "estimatedBytes": sp.file.estimated_bytes,
        }));
    }

    let worker_available = resolve_host_bin_dir().join(EXE_WORKER).is_file();
    json!({
        "state": state,
        "installed": installed,
        "upgradeAvailable": upgrade_available,
        "serverInstalled": server_installed,
        "downloading": dl.downloading,
        "downloadingServer": dl.downloading_server,
        "downloadingScriptPack": dl.downloading_script_pack,
        "progress": dl.progress_percent,
        "progressPercent": dl.progress_percent,
        "downloadedBytes": dl.downloaded_bytes,
        "totalBytes": dl.total_bytes,
        "speedBytesPerSec": dl.speed_bytes_per_sec,
        "phase": dl.phase,
        "currentFile": dl.current_file,
        "activeMirrorHost": dl.active_mirror_host,
        "mirrorIndex": dl.mirror_index,
        "mirrorTotal": dl.mirror_total,
        "error": dl.error,
        "engineGeneration": engine_generation,
        "modelTier": configured_tier,
        "activeModelTier": active_tier,
        "scriptMode": script_mode,
        "computeBackend": compute_backend,
        "activeBackend": active_backend,
        "gpuRuntimeBlacklisted": gpu_blacklisted,
        "safeCpuMode": safe_cpu_mode,
        "safeCpuCooldownRemainingSec": cooldown_remaining,
        "modelDir": model_dir.display().to_string(),
        "scriptPacks": script_packs,
        "downloadManifest": build_offline_download_manifest(&model_dir),
        "winrtAvailable": true,
        "workerBinary": EXE_WORKER,
        "workerAvailable": worker_available,
    })
}

pub fn delete_server_model_files(data_dir: &Path) -> usize {
    let dir = ocr_model_dir(data_dir);
    let mut deleted = 0usize;
    for name in [
        OCR_V6_SERVER_REC_FILE,
        OCR_V5_SERVER_REC_FILE,
        OCR_V4_SERVER_REC_FILE,
    ] {
        let p = dir.join(name);
        if p.is_file() && fs::remove_file(&p).is_ok() {
            deleted += 1;
        }
    }
    deleted
}

pub fn delete_script_pack_files(data_dir: &Path, pack_id: &str) -> bool {
    let dir = ocr_model_dir(data_dir);
    let mut removed = false;
    if let Some(spec) = find_script_pack_spec(pack_id) {
        let root_file = dir.join(spec.file.file_name);
        if root_file.is_file() && fs::remove_file(&root_file).is_ok() {
            removed = true;
        }
    }
    let legacy_dir = dir.join("scripts").join(pack_id);
    if legacy_dir.is_dir() && fs::remove_dir_all(&legacy_dir).is_ok() {
        removed = true;
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_valid_onnx(min_len: usize) -> Vec<u8> {
        // Protobuf: field 1 (ir_version)=8, field 7 (graph)=payload
        let mut out = vec![0x08, 0x08, 0x3A];
        let payload_len = min_len.max(32);
        let mut v = payload_len as u64;
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                break;
            }
            out.push(b | 0x80);
        }
        out.extend(std::iter::repeat_n(0x42u8, payload_len));
        out
    }

    fn build_store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in entries {
            let local_off = out.len() as u32;
            let name_b = name.as_bytes();
            let sz = data.len() as u32;
            // Local file header
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes()); // ver
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method = store
            out.extend_from_slice(&0u32.to_le_bytes()); // time/date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&sz.to_le_bytes()); // comp
            out.extend_from_slice(&sz.to_le_bytes()); // uncomp
            out.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_b);
            out.extend_from_slice(data);

            // Central directory header
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name_b);
        }
        let cd_off = out.len() as u32;
        let cd_sz = cd.len() as u32;
        out.extend_from_slice(&cd);
        // EOCD
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_sz.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn ocr_model_status_rejects_arbitrary_files_and_supports_zip_import_and_safe_server_delete() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data_dir = std::env::temp_dir().join(format!("t3k_ocr_mgr_{nanos}"));
        let model_dir = ocr_model_dir(&data_dir);
        fs::create_dir_all(&model_dir).unwrap();

        // 1. 垃圾文件绝不能被误判为 installed / serverInstalled
        fs::write(model_dir.join("random_notes.txt"), vec![b'a'; 2048]).unwrap();
        let st0 = build_ocr_model_status(&data_dir, None);
        assert_eq!(st0["installed"], json!(false));
        assert_eq!(st0["serverInstalled"], json!(false));
        assert_eq!(st0["state"], json!("not_installed"));
        let pack_ids: Vec<&str> = st0["scriptPacks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        assert_eq!(pack_ids, vec!["korean", "cyrillic", "arabic", "thai"]);

        // 2. 通过离线 ZIP 包一次性导入 3 件套 + Server + Korean 扩展包（含 Zip Slip 恶意项过滤）
        let valid_onnx = synthetic_valid_onnx(320);
        let zip_bytes = build_store_zip(&[
            ("../evil.onnx", &valid_onnx),
            ("bundle/PP-OCRv6_det_small.onnx", &valid_onnx),
            ("bundle/ch_ppocr_mobile_v2.0_cls.onnx", &valid_onnx),
            ("bundle/PP-OCRv6_rec_small.onnx", &valid_onnx),
            ("bundle/PP-OCRv6_rec_medium.onnx", &valid_onnx),
            ("bundle/korean_PP-OCRv5_rec_mobile.onnx", &valid_onnx),
        ]);
        let zip_path = data_dir.join("offline_pack.zip");
        fs::write(&zip_path, &zip_bytes).unwrap();

        let (imported, _summary) = import_offline_pack_sources(&data_dir, &[zip_path]).unwrap();
        assert_eq!(imported.len(), 5);
        assert!(!data_dir.join("evil.onnx").exists());

        let st1 = build_ocr_model_status(&data_dir, None);
        assert_eq!(st1["installed"], json!(true));
        assert_eq!(st1["serverInstalled"], json!(true));
        assert_eq!(st1["engineGeneration"], json!("v6"));
        assert_eq!(st1["state"], json!("ready"));
        assert_eq!(st1["scriptPacks"][0]["installed"], json!(true));

        // 3. deleteServerModel 仅删 Server 模型，绝不误删 Mobile 3 件套与韩语扩展包
        let del_cnt = delete_server_model_files(&data_dir);
        assert_eq!(del_cnt, 1);
        let st2 = build_ocr_model_status(&data_dir, None);
        assert_eq!(st2["installed"], json!(true));
        assert_eq!(st2["serverInstalled"], json!(false));
        assert_eq!(st2["scriptPacks"][0]["installed"], json!(true));

        let _ = fs::remove_dir_all(&data_dir);
    }
}
