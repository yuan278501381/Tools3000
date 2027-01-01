use super::*;

// ── 96×320 Canary 探针自检 ────────────────────────────────────────────────────

/// 96×320 合成 Canary 探针自检结果。
#[derive(Debug, Clone, PartialEq)]
pub struct CanarySelfTestReport {
    pub passed: bool,
    pub det_peak_prob: f32,
    pub decoded_text: String,
    pub failure_reason: String,
}

/// 执行 96×320 合成 Canary 自检：生成确定性高对比 `"TOOLS 2026"` 合成图，
/// 调用注入的检测/识别推理闭包并严格验证 DBNet 概率图峰值、动态范围与 CTC 有效非空白解码。
pub fn run_canary_self_test<FDet, FRec>(run_det: FDet, run_rec: FRec) -> CanarySelfTestReport
where
    FDet: FnOnce(&OcrImage) -> Result<(Vec<f32>, usize, usize), String>,
    FRec: FnOnce(&OcrImage) -> Result<CtcDecodeOutput, String>,
{
    let canary = build_synthetic_ocr_canary_image();
    if !has_strong_text_like_edge_contrast(&canary) {
        return CanarySelfTestReport {
            passed: false,
            det_peak_prob: 0.0,
            decoded_text: String::new(),
            failure_reason: "synthetic_canary_lacks_edge_contrast".to_string(),
        };
    }

    let (prob_map, map_w, map_h) = match run_det(&canary) {
        Ok(v) => v,
        Err(reason) => {
            return CanarySelfTestReport {
                passed: false,
                det_peak_prob: 0.0,
                decoded_text: String::new(),
                failure_reason: format!("det_eval_failed:{reason}"),
            };
        }
    };

    let det_peak_prob = match validate_det_probe_probability_map(&prob_map, map_w, map_h) {
        Ok(peak) => peak,
        Err(reason) => {
            return CanarySelfTestReport {
                passed: false,
                det_peak_prob: 0.0,
                decoded_text: String::new(),
                failure_reason: reason,
            };
        }
    };

    let decoded = match run_rec(&canary) {
        Ok(d) => d,
        Err(reason) => {
            return CanarySelfTestReport {
                passed: false,
                det_peak_prob,
                decoded_text: String::new(),
                failure_reason: format!("rec_eval_failed:{reason}"),
            };
        }
    };

    if let Err(reason) = validate_rec_probe_decoded_output(&decoded) {
        return CanarySelfTestReport {
            passed: false,
            det_peak_prob,
            decoded_text: decoded.text,
            failure_reason: reason,
        };
    }

    CanarySelfTestReport {
        passed: true,
        det_peak_prob,
        decoded_text: decoded.text,
        failure_reason: String::new(),
    }
}

/// 轻量校验 ONNX ModelProto 二进制头部（Protobuf varint `ir_version` tag=0x08 与最小体积）。
pub fn is_valid_onnx_buffer(data: &[u8], min_bytes: usize) -> bool {
    if data.len() < min_bytes.max(16) {
        return false;
    }
    let first_non_ws = data
        .iter()
        .take(16)
        .copied()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
    if matches!(first_non_ws, Some(b'<' | b'{' | b'[')) {
        return false;
    }
    let tag = data[0];
    let wire = tag & 0x07;
    let field = tag >> 3;
    (1..=20).contains(&field) && (wire == 0 || wire == 2)
}

