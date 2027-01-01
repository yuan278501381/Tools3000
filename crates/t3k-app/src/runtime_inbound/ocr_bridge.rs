//! OCR 运行期统一桥接路由（从 `input_bridges.rs` & `mod.rs` 外抽，保证文件体积收敛）。
//!
//! 对齐 `P0-21`：
//! 1. 截屏/贴图主 OCR 路径 (`overlay.delegateWorker("ocr")`) 与 P3 上行 `ocr.recognize*`
//!    均按 `/ocr/engine` + `/ocr/*` 配置补全 `engine` / `modelTier` / `scriptMode` /
//!    `computeBackend` / `safeCpuMode` / `language`；
//! 2. `engine == "vlm"` 自动转入 `ocr.recognizeVlm`（DPAPI 解密自定义密钥并支持回退）；
//! 3. `engine == "windows"` 设置非模型目录标记走 P4 WinRT 原生 Windows OCR。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::RpcRequest;
use t3k_ipc::{HostEnvelope, OutboundPriority};

use super::super::managed_registry::{ResidentRole, WorkerMode};
use super::super::rpc_domains::dispatch_p4_worker_job;
use super::super::runtime_wiring::P1RuntimeCoordinator;

const WINRT_ONLY_MODEL_DIR_SENTINEL: &str = "__winrt_only__";
static OCR_BRIDGE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedOcrDispatchOptions {
    pub engine: String,
    pub language: String,
    pub model_tier: String,
    pub script_mode: String,
    pub compute_backend: String,
    pub safe_cpu_mode: bool,
    pub model_dir: String,
}

fn read_nonempty_str(payload: &Value, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// 从请求载荷与 `ConfigStore` 归一化 OCR 推理全量参数，兼容 `engine = vlm / windows / local`。
pub(crate) fn resolve_ocr_dispatch_options(
    cfg: &ConfigStore,
    data_dir: &Path,
    payload: &Value,
) -> ResolvedOcrDispatchOptions {
    let raw_engine = read_nonempty_str(payload, "engine")
        .unwrap_or_else(|| cfg.get_or("/ocr/engine", "auto".to_string()));
    let engine_low = raw_engine.to_ascii_lowercase();
    let engine = match engine_low.as_str() {
        "vlm" | "custom_vlm" | "ai" => "vlm".to_string(),
        "windows" | "winrt" | "winrt_ocr" => "windows".to_string(),
        "local" | "paddle" | "rapid" | "auto" => engine_low,
        other if !other.is_empty() => other.to_string(),
        _ => "auto".to_string(),
    };

    let language = read_nonempty_str(payload, "language")
        .unwrap_or_else(|| cfg.get_or("/ocr/language", "auto".to_string()));
    let model_tier = read_nonempty_str(payload, "modelTier")
        .unwrap_or_else(|| cfg.get_or("/ocr/modelTier", "mobile".to_string()));
    let script_mode = read_nonempty_str(payload, "scriptMode")
        .unwrap_or_else(|| cfg.get_or("/ocr/scriptMode", "auto".to_string()));
    let compute_backend = read_nonempty_str(payload, "computeBackend")
        .unwrap_or_else(|| cfg.get_or("/ocr/computeBackend", "auto".to_string()));
    let safe_cpu_mode = payload
        .get("safeCpuMode")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| cfg.get_or("/ocr/safeCpuMode", false));

    let explicit_model_dir = payload
        .get("modelDir")
        .and_then(Value::as_str)
        .map(str::trim);
    let model_dir = if engine == "windows" {
        WINRT_ONLY_MODEL_DIR_SENTINEL.to_string()
    } else if let Some(explicit) = explicit_model_dir.filter(|s| !s.is_empty()) {
        explicit.to_string()
    } else {
        data_dir.join("models").join("ocr").display().to_string()
    };

    ResolvedOcrDispatchOptions {
        engine,
        language,
        model_tier,
        script_mode,
        compute_backend,
        safe_cpu_mode,
        model_dir,
    }
}

/// 将归一化后的 OCR 执行参数写入工作载荷（覆盖默认缺省，保留显式业务字段如 `imagePath`/`rect`）。
pub(crate) fn enrich_ocr_job_payload(
    cfg: &ConfigStore,
    data_dir: &Path,
    payload: &mut Value,
) -> ResolvedOcrDispatchOptions {
    let opts = resolve_ocr_dispatch_options(cfg, data_dir, payload);
    if !payload.is_object() {
        *payload = json!({});
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("engine".to_string(), json!(opts.engine));
        obj.insert("language".to_string(), json!(opts.language));
        obj.insert("modelTier".to_string(), json!(opts.model_tier));
        obj.insert("scriptMode".to_string(), json!(opts.script_mode));
        obj.insert("computeBackend".to_string(), json!(opts.compute_backend));
        obj.insert("safeCpuMode".to_string(), json!(opts.safe_cpu_mode));
        obj.insert("modelDir".to_string(), json!(opts.model_dir));
    }
    opts
}

fn decode_base64_bytes(raw: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in raw.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn prepare_winrt_cropped_payload(data_dir: &Path, payload: &Value) -> (Value, Option<std::path::PathBuf>) {
    let mut next = payload.clone();
    if let Some(obj) = next.as_object_mut()
        && obj.get("imagePath").is_none()
        && let Some(p) = obj.get("path").cloned()
    {
        obj.insert("imagePath".to_string(), p);
    }
    let Some(b64_raw) = payload
        .get("imageBase64")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return (next, None);
    };
    let clean = b64_raw
        .find("base64,")
        .map(|i| &b64_raw[i + 7..])
        .unwrap_or(b64_raw);
    let Some(bytes) = decode_base64_bytes(clean) else {
        return (next, None);
    };
    let tmp_dir = data_dir.join("tmp_worker_jobs");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let seq = OCR_BRIDGE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = tmp_dir.join(format!("ocr_winrt_{}_{}.png", std::process::id(), seq));
    if std::fs::write(&tmp, &bytes).is_ok() {
        if let Some(obj) = next.as_object_mut() {
            obj.insert("imagePath".to_string(), json!(tmp.display().to_string()));
        }
        return (next, Some(tmp));
    }
    (next, None)
}

/// 分派 P3 `overlay.delegateWorker("ocr")` 任务：
/// `vlm` 走 `ocr.recognizeVlm`（含 DPAPI 解密与自动回退），其余走 P4 `WorkerMode::Ocr`（含 `windows` WinRT 路径）。
pub(crate) fn spawn_overlay_ocr_delegation(
    coord: &Arc<P1RuntimeCoordinator>,
    rpc_id: u64,
    target: String,
    method: String,
    trace_id: Option<String>,
    mut job_payload: Value,
) {
    let opts = enrich_ocr_job_payload(coord.config_store(), coord.data_dir(), &mut job_payload);
    let reg = Arc::clone(coord.registry());
    let br = Arc::clone(coord.bridge());
    let data_dir = coord.data_dir().to_path_buf();
    let trace_owned = trace_id.clone().unwrap_or_default();

    let _ = thread::Builder::new()
        .name(format!("t3k-p3-ocr-{rpc_id}"))
        .spawn(move || {
            let result = if opts.engine == "vlm" {
                let mut vlm_payload = job_payload.clone();
                if let Some(obj) = vlm_payload.as_object_mut()
                    && obj.get("path").is_none()
                    && let Some(p) = obj.get("imagePath").cloned()
                {
                    obj.insert("path".to_string(), p);
                }
                let resp = br.dispatch_sync(RpcRequest {
                    method: "ocr.recognizeVlm".to_string(),
                    trace_id: trace_owned,
                    payload: vlm_payload,
                });
                resp.data.unwrap_or_else(|| {
                    json!({
                        "success": false,
                        "ok": false,
                        "error": resp.error.map(|e| e.message).unwrap_or_else(|| "VLM OCR failed".to_string()),
                    })
                })
            } else {
                let (mut worker_payload, tmp_guard) = prepare_winrt_cropped_payload(&data_dir, &job_payload);
                if let Some(obj) = worker_payload.as_object_mut() {
                    obj.insert("modelDir".to_string(), json!(opts.model_dir));
                    obj.insert("engine".to_string(), json!(opts.engine));
                }
                let out = dispatch_p4_worker_job(&reg, &data_dir, WorkerMode::Ocr, worker_payload);
                if let Some(tmp) = tmp_guard {
                    let _ = std::fs::remove_file(tmp);
                }
                out
            };

            if rpc_id != 0 {
                let _ = reg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope {
                        kind: "rpc_resp".to_string(),
                        id: rpc_id,
                        target,
                        method,
                        payload: result,
                        trace_id,
                    },
                    OutboundPriority::ControlHigh,
                );
            }
        });
}

/// 接管 P3 上行 `ocr.recognizeVlm` / `ocr.recognizeImageFile` / `ocr.recognizeRegion` 回调转发。
pub(crate) fn try_handle_ocr_inbound(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) -> bool {
    let target = env.target.as_str();
    let method = env.method.as_str();
    if !(matches!(
        method,
        "ocr.recognizeVlm" | "ocr.recognizeImageFile" | "ocr.recognizeRegion"
    ) || (target == "ocr"
        && matches!(
            method,
            "recognizeVlm" | "recognizeImageFile" | "recognizeRegion"
        )))
    {
        return false;
    }

    let rpc_method = if method.starts_with("ocr.") {
        method.to_string()
    } else {
        format!("ocr.{method}")
    };
    let rpc_id = env.id;
    let t_owned = env.target.clone();
    let m_owned = env.method.clone();
    let trace = env.trace_id.clone();
    let mut payload = env.payload.clone();
    let opts = enrich_ocr_job_payload(coord.config_store(), coord.data_dir(), &mut payload);
    let c_bg = Arc::clone(coord);

    let _ = thread::Builder::new()
        .name("t3k-ocr-inbound".to_string())
        .spawn(move || {
            let result_val = if rpc_method == "ocr.recognizeVlm" || opts.engine == "vlm" {
                let resp = c_bg.bridge().dispatch_sync(RpcRequest {
                    method: "ocr.recognizeVlm".to_string(),
                    trace_id: trace.clone().unwrap_or_default(),
                    payload: payload.clone(),
                });
                resp.data.unwrap_or_else(|| {
                    json!({
                        "success": resp.ok,
                        "error": resp.error.map(|e| e.message).unwrap_or_default(),
                    })
                })
            } else if opts.engine == "windows" {
                let (mut worker_payload, tmp_guard) =
                    prepare_winrt_cropped_payload(c_bg.data_dir(), &payload);
                if let Some(obj) = worker_payload.as_object_mut() {
                    obj.insert("modelDir".to_string(), json!(WINRT_ONLY_MODEL_DIR_SENTINEL));
                    obj.insert("engine".to_string(), json!("windows"));
                }
                let out = dispatch_p4_worker_job(
                    c_bg.registry(),
                    c_bg.data_dir(),
                    WorkerMode::Ocr,
                    worker_payload,
                );
                if let Some(tmp) = tmp_guard {
                    let _ = std::fs::remove_file(tmp);
                }
                out
            } else {
                let bridge_method = if rpc_method == "ocr.recognizeRegion" {
                    if payload.get("imageBase64").is_some() || payload.get("rect").is_some() {
                        "ocr.recognizeRegion"
                    } else {
                        "ocr.recognizeImageFile"
                    }
                } else {
                    rpc_method.as_str()
                };
                let resp = c_bg.bridge().dispatch_sync(RpcRequest {
                    method: bridge_method.to_string(),
                    trace_id: trace.clone().unwrap_or_default(),
                    payload: payload.clone(),
                });
                resp.data.unwrap_or_else(|| {
                    json!({
                        "success": resp.ok,
                        "error": resp.error.map(|e| e.message).unwrap_or_default(),
                    })
                })
            };

            if rpc_id != 0 {
                let _ = c_bg.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope {
                        kind: "rpc_resp".to_string(),
                        id: rpc_id,
                        target: t_owned,
                        method: m_owned,
                        payload: result_val,
                        trace_id: trace,
                    },
                    OutboundPriority::ControlHigh,
                );
            } else {
                let _ = c_bg.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("ocr", "showResult", result_val),
                    OutboundPriority::ControlHigh,
                );
            }
        });
    true
}
