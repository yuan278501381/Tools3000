//! `ocr.*` 15 条缺失路由补齐（P1 0 onnxruntime 链接，推理委托 P4 `ocr` Worker，结果窗委托 P3）。

use std::path::Path;

use serde_json::{Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_system::fs_atomic::atomic_write_bytes;

use crate::composition::HostCompositionRoot;
use crate::constants::EXE_WORKER;
use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::supervisor::resolve_host_bin_dir;

use super::{
    check_airgap, check_and_set_pointer, dispatch_p4_worker_job, notify_resident,
    probe_local_path_nonblocking,
};

fn scan_ocr_models_status(data_dir: &Path) -> Value {
    let ocr_dir = data_dir.join("models").join("ocr");
    let scripts_dir = ocr_dir.join("scripts");
    let mut server_models = Vec::new();
    if ocr_dir.is_dir()
        && let Ok(rd) = std::fs::read_dir(&ocr_dir)
    {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file() {
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                server_models.push(json!({
                    "name": entry.file_name().to_string_lossy(),
                    "path": p.display().to_string(),
                    "fileBytes": bytes,
                    "installed": bytes >= 1024,
                }));
            }
        }
    }
    let mut script_packs = Vec::new();
    for id in ["latin", "cyrillic", "arabic", "devanagari"] {
        let pack_dir = scripts_dir.join(id);
        let bytes: u64 = if pack_dir.is_dir() {
            std::fs::read_dir(&pack_dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.metadata().ok().map(|m| m.len()))
                .sum()
        } else {
            0
        };
        script_packs.push(json!({
            "id": id,
            "installed": bytes >= 1024,
            "downloading": false,
            "fileBytes": bytes,
        }));
    }
    let worker_available = resolve_host_bin_dir().join(EXE_WORKER).is_file();
    json!({
        "modelDir": ocr_dir.display().to_string(),
        "serverInstalled": server_models.iter().any(|m| m["installed"].as_bool().unwrap_or(false)),
        "serverModels": server_models,
        "scriptPacks": script_packs,
        "winrtAvailable": true,
        "workerBinary": EXE_WORKER,
        "workerAvailable": worker_available,
        "downloading": false,
    })
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 1. ocr.cancelModelDownload
    let dir_c = data_dir.clone();
    root.register_host_fn("ocr.cancelModelDownload", move |_req| {
        let mut st = scan_ocr_models_status(&dir_c);
        if let Some(obj) = st.as_object_mut() {
            obj.insert("cancelled".to_string(), json!(true));
        }
        Ok(st)
    })?;

    // 2. ocr.closeResultWindow -> P3 OverlayHost
    let reg_crw = root.registry();
    let br_crw = root.bridge();
    root.register_host_fn("ocr.closeResultWindow", move |req| {
        Ok(notify_resident(
            &reg_crw,
            &br_crw,
            ResidentRole::OverlayHost,
            "ocr",
            "closeResultWindow",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    // 3. ocr.deleteScriptPack
    let dir_dsp = data_dir.clone();
    let comp_dsp = root.compliance();
    root.register_host_fn("ocr.deleteScriptPack", move |req| {
        let id = req
            .payload
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "invalid script pack 'id'"))?;
        let target = dir_dsp.join("models").join("ocr").join("scripts").join(id);
        let removed = if target.is_dir() {
            std::fs::remove_dir_all(&target).is_ok()
        } else {
            false
        };
        comp_dsp.record_audit("ocr.deleteScriptPack", id, "ok", "L2");
        Ok(json!({ "success": true, "id": id, "removed": removed, "status": scan_ocr_models_status(&dir_dsp) }))
    })?;

    // 4. ocr.deleteServerModel
    let dir_dsm = data_dir.clone();
    let comp_dsm = root.compliance();
    root.register_host_fn("ocr.deleteServerModel", move |_req| {
        let ocr_dir = dir_dsm.join("models").join("ocr");
        let mut deleted = 0usize;
        if ocr_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&ocr_dir)
        {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_file() && std::fs::remove_file(&p).is_ok() {
                    deleted += 1;
                }
            }
        }
        comp_dsm.record_audit("ocr.deleteServerModel", "ocr_server", "ok", "L2");
        Ok(json!({ "success": true, "deletedCount": deleted, "status": scan_ocr_models_status(&dir_dsm) }))
    })?;

    // 5-6. ocr.{downloadModel, downloadScriptPack} (受 airgap_mode 阻断，WinHTTP 原子下载)
    let comp_dm = root.compliance();
    let cfg_dm = root.config();
    let dir_dm = data_dir.clone();
    root.register_host_fn("ocr.downloadModel", move |req| {
        let model_name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\']))
            .unwrap_or("ppocr_v4_mobile.onnx");
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                cfg_dm
                    .get_value("/ocr/modelDownloadUrl")
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_else(|| {
                format!(
                    "https://github.com/yuan278501381/Tools3000/releases/download/models-v1/{model_name}"
                )
            });
        check_airgap(&comp_dm, &cfg_dm, "ocr.downloadModel", &url)?;

        let ocr_dir = dir_dm.join("models").join("ocr");
        let _ = std::fs::create_dir_all(&ocr_dir);
        let dest = ocr_dir.join(model_name);
        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "url": url,
                "status": scan_ocr_models_status(&dir_dm),
            }));
        }
        let (bytes_written, _) = crate::http_client::download_to_file(&url, &dest, 120_000, 512 * 1024 * 1024)
            .map_err(|e| RpcError::new("OCR_DOWNLOAD_FAILED", e))?;
        let sha = t3k_update::compute_file_sha256_hex(&dest)
            .map_err(|e| RpcError::new("SHA256_FAILED", e.to_string()))?;
        if let Some(exp) = req.payload.get("sha256").and_then(Value::as_str)
            && !sha.eq_ignore_ascii_case(exp.trim())
        {
            let _ = std::fs::remove_file(&dest);
            return Err(RpcError::new("SHA256_MISMATCH", "ocr model sha256 mismatch"));
        }
        comp_dm.record_audit("ocr.downloadModel", &url, "ok", "L0");
        Ok(json!({
            "success": true,
            "bytes": bytes_written,
            "sha256": sha,
            "path": dest.display().to_string(),
            "status": scan_ocr_models_status(&dir_dm),
        }))
    })?;

    let comp_ds = root.compliance();
    let cfg_ds = root.config();
    let dir_ds = data_dir.clone();
    root.register_host_fn("ocr.downloadScriptPack", move |req| {
        let id = req
            .payload
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\']))
            .unwrap_or("latin");
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                format!(
                    "https://github.com/yuan278501381/Tools3000/releases/download/models-v1/ocr_script_{id}.onnx"
                )
            });
        check_airgap(&comp_ds, &cfg_ds, "ocr.downloadScriptPack", &url)?;

        let pack_dir = dir_ds.join("models").join("ocr").join("scripts").join(id);
        let _ = std::fs::create_dir_all(&pack_dir);
        let dest = pack_dir.join(format!("{id}.onnx"));
        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(json!({
                "success": true,
                "id": id,
                "dryRun": true,
                "status": scan_ocr_models_status(&dir_ds),
            }));
        }
        let (bytes_written, _) = crate::http_client::download_to_file(&url, &dest, 120_000, 512 * 1024 * 1024)
            .map_err(|e| RpcError::new("OCR_SCRIPT_DOWNLOAD_FAILED", e))?;
        comp_ds.record_audit("ocr.downloadScriptPack", id, "ok", "L0");
        Ok(json!({
            "success": true,
            "id": id,
            "bytes": bytes_written,
            "path": dest.display().to_string(),
            "status": scan_ocr_models_status(&dir_ds),
        }))
    })?;

    // 7. ocr.getModelStatus
    let dir_gms = data_dir.clone();
    root.register_host_fn("ocr.getModelStatus", move |_req| {
        Ok(scan_ocr_models_status(&dir_gms))
    })?;

    // 8. ocr.importOfflinePack
    let dir_iop = data_dir.clone();
    let comp_iop = root.compliance();
    root.register_host_fn("ocr.importOfflinePack", move |req| {
        let src = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if src.is_empty() || !Path::new(src).is_file() {
            return Ok(json!({ "success": false, "cancelled": src.is_empty(), "status": scan_ocr_models_status(&dir_iop) }));
        }
        let bytes = std::fs::read(src).map_err(|e| RpcError::new("OCR_PACK_READ_FAILED", e.to_string()))?;
        let ocr_dir = dir_iop.join("models").join("ocr");
        let _ = std::fs::create_dir_all(&ocr_dir);
        let fname = Path::new(src)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("offline_ocr_pack.bin");
        let dst = ocr_dir.join(fname);
        atomic_write_bytes(&dst, &bytes, true)
            .map_err(|e| RpcError::new("OCR_PACK_WRITE_FAILED", e.to_string()))?;
        comp_iop.record_audit("ocr.importOfflinePack", dst.display().to_string(), "ok", "L2");
        Ok(json!({ "success": true, "path": dst.display().to_string(), "status": scan_ocr_models_status(&dir_iop) }))
    })?;

    // 9. ocr.openResultWindow -> P3 OverlayHost
    let reg_orw = root.registry();
    let br_orw = root.bridge();
    root.register_host_fn("ocr.openResultWindow", move |req| {
        Ok(notify_resident(
            &reg_orw,
            &br_orw,
            ResidentRole::OverlayHost,
            "ocr",
            "openResultWindow",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    // 10. ocr.recognizeImageFile -> P4 WorkerMode::Ocr
    let reg_rec = root.registry();
    let dir_rec = data_dir.clone();
    root.register_host_fn("ocr.recognizeImageFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Ok(dispatch_p4_worker_job(
            &reg_rec,
            &dir_rec,
            WorkerMode::Ocr,
            json!({
                "imagePath": p.display().to_string(),
                "language": req.payload.get("language").cloned().unwrap_or_else(|| json!("auto")),
            }),
        ))
    })?;

    // 11. ocr.recognizeVlm (受 airgap_mode 阻断外发，转发至 translate.parseVlmOcr)
    let comp_vlm = root.compliance();
    let cfg_vlm = root.config();
    let br_vlm = root.bridge();
    root.register_host_fn("ocr.recognizeVlm", move |req| {
        check_airgap(&comp_vlm, &cfg_vlm, "ocr.recognizeVlm", "vlm_endpoint")?;
        let resp = br_vlm.dispatch_sync(RpcRequest {
            method: "translate.parseVlmOcr".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        if resp.ok {
            Ok(resp.data.unwrap_or_else(|| json!({ "success": true })))
        } else {
            Err(resp.error.unwrap_or_else(|| RpcError::new("OCR_VLM_FAILED", "vlm ocr failed")))
        }
    })?;

    // 12-15. rescanModels / resetSafeCpuMode / selectResultRange / testCustomVlm
    let dir_res = data_dir;
    root.register_host_fn("ocr.rescanModels", move |_req| {
        Ok(scan_ocr_models_status(&dir_res))
    })?;

    let cfg_cpu = root.config();
    let sync_cpu = root.domain_sync();
    let comp_cpu = root.compliance();
    root.register_host_fn("ocr.resetSafeCpuMode", move |_req| {
        check_and_set_pointer(&comp_cpu, &cfg_cpu, &sync_cpu, "ocr.resetSafeCpuMode", "/ocr/safeCpuMode", json!(false))?;
        Ok(json!({ "success": true, "safeCpuMode": false }))
    })?;

    let reg_sel = root.registry();
    let br_sel = root.bridge();
    root.register_host_fn("ocr.selectResultRange", move |req| {
        Ok(notify_resident(
            &reg_sel,
            &br_sel,
            ResidentRole::OverlayHost,
            "ocr",
            "selectResultRange",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    let comp_tv = root.compliance();
    let cfg_tv = root.config();
    root.register_host_fn("ocr.testCustomVlm", move |req| {
        check_airgap(&comp_tv, &cfg_tv, "ocr.testCustomVlm", "custom_vlm")?;
        let base_url = req
            .payload
            .get("baseUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .trim_end_matches('/');
        let model = req
            .payload
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let api_key = req
            .payload
            .get("apiKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) || model.is_empty()
        {
            return Ok(json!({
                "ok": false,
                "baseUrl": base_url,
                "model": model,
                "error": "invalid baseUrl or empty model",
            }));
        }
        let probe_url = if base_url.ends_with("/models") {
            base_url.to_string()
        } else {
            format!("{base_url}/models")
        };
        let mut headers = Vec::new();
        if !api_key.is_empty() {
            headers.push(("Authorization".to_string(), format!("Bearer {api_key}")));
        }
        let header_refs: Vec<(&str, &str)> =
            headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let t0 = std::time::Instant::now();
        match crate::http_client::http_request("GET", &probe_url, &header_refs, None, 8_000, 1024 * 1024) {
            Ok(resp) => {
                let elapsed_ms = t0.elapsed().as_millis() as u64;
                let ok = (200..400).contains(&resp.status_code)
                    || resp.status_code == 401
                    || resp.status_code == 403;
                Ok(json!({
                    "ok": ok && resp.status_code < 400,
                    "status": resp.status_code,
                    "elapsedMs": elapsed_ms,
                    "baseUrl": base_url,
                    "model": model,
                }))
            }
            Err(err) => Ok(json!({
                "ok": false,
                "baseUrl": base_url,
                "model": model,
                "error": err,
            })),
        }
    })?;

    Ok(())
}
