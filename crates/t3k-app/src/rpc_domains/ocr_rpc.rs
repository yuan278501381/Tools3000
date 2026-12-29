//! `ocr.*` 15 条全量路由（P1 0 onnxruntime 链接；模型管理由 `ocr_models_mgr` 承载，推理委托 P4 `ocr` Worker，结果窗委托 P3）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use t3k_extension_sdk::RpcError;
use t3k_ocr::policy::probe_cache::OcrProbeCache;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::ocr_models_mgr::{
    OCR_SCRIPT_PACK_SPECS, OcrDownloadManager, V6_BASE_SPECS, V6_SERVER_SPEC,
    build_ocr_model_status, delete_script_pack_files, delete_server_model_files,
    find_script_pack_spec, import_offline_pack_sources,
};
use super::{
    check_airgap, check_and_set_pointer, dispatch_p4_worker_job, notify_resident,
    probe_local_path_nonblocking,
};

static VLM_FB_SEQ: AtomicU64 = AtomicU64::new(1);

fn configured_http_proxy(cfg: &t3k_config::ConfigStore) -> Option<String> {
    cfg.get_value("/network/proxyUrl")
        .or_else(|| cfg.get_value("/general/proxyUrl"))
        .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 1. ocr.cancelModelDownload -> 真实置位 AtomicBool 取消后台下载线程
    let dir_c = data_dir.clone();
    let cfg_c = root.config();
    root.register_host_fn("ocr.cancelModelDownload", move |_req| {
        let was_downloading = OcrDownloadManager::global().cancel();
        let st = build_ocr_model_status(&dir_c, Some(&cfg_c));
        let mut out = st.clone();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("cancelled".to_string(), json!(true));
            obj.insert("wasDownloading".to_string(), json!(was_downloading));
            obj.insert("modelStatus".to_string(), st);
        }
        Ok(out)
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

    // 3. ocr.deleteScriptPack（同时清理根目录官方 .onnx 与历史 scripts/<id>）
    let dir_dsp = data_dir.clone();
    let cfg_dsp = root.config();
    let comp_dsp = root.compliance();
    root.register_host_fn("ocr.deleteScriptPack", move |req| {
        let id = req
            .payload
            .get("packId")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "invalid script pack 'id'"))?;
        let removed = delete_script_pack_files(&dir_dsp, id);
        comp_dsp.record_audit("ocr.deleteScriptPack", id, "ok", "L2");
        let st = build_ocr_model_status(&dir_dsp, Some(&cfg_dsp));
        Ok(json!({
            "success": true,
            "id": id,
            "packId": id,
            "removed": removed,
            "status": st,
            "modelStatus": st,
        }))
    })?;

    // 4. ocr.deleteServerModel（仅删除 Server 精修模型文件，绝不误删 Mobile 3 件套或小语种包）
    let dir_dsm = data_dir.clone();
    let cfg_dsm = root.config();
    let comp_dsm = root.compliance();
    root.register_host_fn("ocr.deleteServerModel", move |_req| {
        let deleted = delete_server_model_files(&dir_dsm);
        comp_dsm.record_audit("ocr.deleteServerModel", "ocr_server", "ok", "L2");
        let st = build_ocr_model_status(&dir_dsm, Some(&cfg_dsm));
        Ok(json!({
            "success": true,
            "deletedCount": deleted,
            "status": st,
            "modelStatus": st,
        }))
    })?;

    // 5. ocr.downloadModel（支持 tier="mobile"|"server" + 兼容 custom url/name/sha256，多镜像异步容灾）
    let comp_dm = root.compliance();
    let cfg_dm = root.config();
    let dir_dm = data_dir.clone();
    root.register_host_fn("ocr.downloadModel", move |req| {
        let tier = req
            .payload
            .get("tier")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("mobile");
        let is_server = tier.eq_ignore_ascii_case("server");
        let custom_url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let custom_name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\']))
            .map(str::to_string);

        let audit_url = custom_url
            .as_deref()
            .unwrap_or(if is_server {
                V6_SERVER_SPEC.mirrors[0].url
            } else {
                V6_BASE_SPECS[0].mirrors[0].url
            })
            .to_string();
        check_airgap(&comp_dm, &cfg_dm, "ocr.downloadModel", &audit_url)?;

        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let st = build_ocr_model_status(&dir_dm, Some(&cfg_dm));
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "tier": if is_server { "server" } else { "mobile" },
                "url": audit_url,
                "status": st,
                "modelStatus": st,
            }));
        }

        let specs: Vec<(String, u64, u64, Vec<String>)> = if let Some(url) = custom_url {
            let fname = custom_name.unwrap_or_else(|| {
                if is_server {
                    V6_SERVER_SPEC.file_name.to_string()
                } else {
                    V6_BASE_SPECS[2].file_name.to_string()
                }
            });
            vec![(fname, 16, 1024, vec![url])]
        } else if is_server {
            vec![(
                V6_SERVER_SPEC.file_name.to_string(),
                V6_SERVER_SPEC.min_valid_bytes,
                V6_SERVER_SPEC.estimated_bytes,
                V6_SERVER_SPEC.mirrors.iter().map(|m| m.url.to_string()).collect(),
            )]
        } else {
            V6_BASE_SPECS
                .iter()
                .map(|s| {
                    (
                        s.file_name.to_string(),
                        s.min_valid_bytes,
                        s.estimated_bytes,
                        s.mirrors.iter().map(|m| m.url.to_string()).collect(),
                    )
                })
                .collect()
        };

        let expected_sha = req
            .payload
            .get("sha256")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let sync_blocking = req
            .payload
            .get("syncForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        OcrDownloadManager::global()
            .start_download(
                dir_dm.clone(),
                specs,
                is_server,
                String::new(),
                expected_sha,
                configured_http_proxy(&cfg_dm),
                sync_blocking,
            )
            .map_err(|e| RpcError::new("OCR_DOWNLOAD_FAILED", e))?;

        comp_dm.record_audit("ocr.downloadModel", &audit_url, "ok", "L0");
        let st = build_ocr_model_status(&dir_dm, Some(&cfg_dm));
        Ok(json!({
            "success": true,
            "started": true,
            "tier": if is_server { "server" } else { "mobile" },
            "status": st,
            "modelStatus": st,
        }))
    })?;

    // 6. ocr.downloadScriptPack（4 官方小语种 korean/cyrillic/arabic/thai 或 "all"）
    let comp_ds = root.compliance();
    let cfg_ds = root.config();
    let dir_ds = data_dir.clone();
    root.register_host_fn("ocr.downloadScriptPack", move |req| {
        let raw_id = req
            .payload
            .get("packId")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\']))
            .unwrap_or("korean");
        let custom_url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let specs: Vec<(String, u64, u64, Vec<String>)> = if raw_id.eq_ignore_ascii_case("all") {
            OCR_SCRIPT_PACK_SPECS
                .iter()
                .map(|sp| {
                    (
                        sp.file.file_name.to_string(),
                        sp.file.min_valid_bytes,
                        sp.file.estimated_bytes,
                        sp.file.mirrors.iter().map(|m| m.url.to_string()).collect(),
                    )
                })
                .collect()
        } else if let Some(sp) = find_script_pack_spec(raw_id) {
            let urls = if let Some(u) = custom_url {
                vec![u]
            } else {
                sp.file.mirrors.iter().map(|m| m.url.to_string()).collect()
            };
            vec![(
                sp.file.file_name.to_string(),
                sp.file.min_valid_bytes,
                sp.file.estimated_bytes,
                urls,
            )]
        } else {
            return Err(RpcError::new(
                "INVALID_PARAMS",
                format!("unsupported OCR script pack '{raw_id}' (expected korean|cyrillic|arabic|thai|all)"),
            ));
        };

        let audit_url = specs
            .first()
            .and_then(|s| s.3.first())
            .map(String::as_str)
            .unwrap_or(raw_id);
        check_airgap(&comp_ds, &cfg_ds, "ocr.downloadScriptPack", audit_url)?;

        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let st = build_ocr_model_status(&dir_ds, Some(&cfg_ds));
            return Ok(json!({
                "success": true,
                "id": raw_id,
                "packId": raw_id,
                "dryRun": true,
                "status": st,
                "modelStatus": st,
            }));
        }

        let sync_blocking = req
            .payload
            .get("syncForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        OcrDownloadManager::global()
            .start_download(
                dir_ds.clone(),
                specs,
                false,
                raw_id.to_ascii_lowercase(),
                None,
                configured_http_proxy(&cfg_ds),
                sync_blocking,
            )
            .map_err(|e| RpcError::new("OCR_SCRIPT_DOWNLOAD_FAILED", e))?;

        comp_ds.record_audit("ocr.downloadScriptPack", raw_id, "ok", "L0");
        let st = build_ocr_model_status(&dir_ds, Some(&cfg_ds));
        Ok(json!({
            "success": true,
            "started": true,
            "id": raw_id,
            "packId": raw_id,
            "status": st,
            "modelStatus": st,
        }))
    })?;

    // 7. ocr.getModelStatus
    let dir_gms = data_dir.clone();
    let cfg_gms = root.config();
    root.register_host_fn("ocr.getModelStatus", move |_req| {
        Ok(build_ocr_model_status(&dir_gms, Some(&cfg_gms)))
    })?;

    // 8. ocr.importOfflinePack（支持多路径/目录/zip 解压校验；缺省时弹出 P4 ShellDialog 选择文件或文件夹）
    let dir_iop = data_dir.clone();
    let cfg_iop = root.config();
    let reg_iop = root.registry();
    let comp_iop = root.compliance();
    root.register_host_fn("ocr.importOfflinePack", move |req| {
        let mut sources: Vec<PathBuf> = Vec::new();
        if let Some(arr) = req.payload.get("paths").and_then(Value::as_array) {
            for v in arr {
                if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    sources.push(PathBuf::from(s));
                }
            }
        }
        if let Some(single) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            sources.push(PathBuf::from(single));
        }

        if sources.is_empty() {
            let pick_folder = req
                .payload
                .get("pickFolder")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let dlg = dispatch_p4_worker_job(
                &reg_iop,
                &dir_iop,
                WorkerMode::ShellDialog,
                json!({
                    "mode": if pick_folder { "pick_folder" } else { "open_files" },
                    "title": if pick_folder {
                        "Select Offline OCR Model Folder"
                    } else {
                        "Select Offline OCR Model Files (.onnx / .zip)"
                    },
                    "filters": [
                        { "label": "OCR Models (*.onnx;*.zip)", "pattern": "*.onnx;*.zip" },
                        { "label": "All Files (*.*)", "pattern": "*.*" }
                    ],
                }),
            );
            let cancelled = dlg.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
            if let Some(arr) = dlg.get("paths").and_then(Value::as_array) {
                for v in arr {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        sources.push(PathBuf::from(s));
                    }
                }
            }
            if let Some(p) = dlg
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && sources.is_empty()
            {
                sources.push(PathBuf::from(p));
            }
            if cancelled || sources.is_empty() {
                let st = build_ocr_model_status(&dir_iop, Some(&cfg_iop));
                return Ok(json!({
                    "success": false,
                    "cancelled": true,
                    "status": st,
                    "modelStatus": st,
                }));
            }
        }

        match import_offline_pack_sources(&dir_iop, &sources) {
            Ok((imported, summary)) => {
                comp_iop.record_audit("ocr.importOfflinePack", &summary, "ok", "L2");
                let st = build_ocr_model_status(&dir_iop, Some(&cfg_iop));
                Ok(json!({
                    "success": true,
                    "cancelled": false,
                    "importedCount": imported.len(),
                    "importedFiles": imported,
                    "summary": summary,
                    "status": st,
                    "modelStatus": st,
                }))
            }
            Err(err) => {
                let st = build_ocr_model_status(&dir_iop, Some(&cfg_iop));
                Ok(json!({
                    "success": false,
                    "cancelled": false,
                    "error": err,
                    "status": st,
                    "modelStatus": st,
                }))
            }
        }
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

    // 10. ocr.recognizeImageFile -> P4 WorkerMode::Ocr（完整透传 computeBackend / safeCpuMode / modelTier / scriptMode）
    let reg_rec = root.registry();
    let dir_rec = data_dir.clone();
    let cfg_rec = root.config();
    root.register_host_fn("ocr.recognizeImageFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("imagePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let model_dir = dir_rec.join("models").join("ocr").display().to_string();
        let language = req
            .payload
            .get("language")
            .cloned()
            .unwrap_or_else(|| json!("auto"));
        let compute_backend = req
            .payload
            .get("computeBackend")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| cfg_rec.get_or("/ocr/computeBackend", "auto".to_string()));
        let safe_cpu_mode = req
            .payload
            .get("safeCpuMode")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| cfg_rec.get_or("/ocr/safeCpuMode", false));
        let model_tier = req
            .payload
            .get("modelTier")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| cfg_rec.get_or("/ocr/modelTier", "mobile".to_string()));
        let script_mode = req
            .payload
            .get("scriptMode")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| cfg_rec.get_or("/ocr/scriptMode", "auto".to_string()));
        Ok(dispatch_p4_worker_job(
            &reg_rec,
            &dir_rec,
            WorkerMode::Ocr,
            json!({
                "imagePath": p.display().to_string(),
                "language": language,
                "modelDir": model_dir,
                "computeBackend": compute_backend,
                "safeCpuMode": safe_cpu_mode,
                "modelTier": model_tier,
                "scriptMode": script_mode,
            }),
        ))
    })?;

    // 11. ocr.recognizeVlm -> 真实 WinHTTP VLM Vision OCR，失败/推荐降级时自动无缝回退本地 P4 OCR
    let comp_vlm = root.compliance();
    let cfg_vlm = root.config();
    let reg_vlm = root.registry();
    let dir_vlm = data_dir.clone();
    root.register_host_fn("ocr.recognizeVlm", move |req| {
        let outcome = crate::translate_gateway::execute_vlm_recognize(
            &cfg_vlm,
            Some(&comp_vlm),
            &req.payload,
        );
        let explicit_fallback = req
            .payload
            .get("fallbackLocal")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if outcome.success {
            return serde_json::to_value(&outcome)
                .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()));
        }
        if matches!(
            outcome.error_code.as_str(),
            "E_AIRGAP_BLOCKED" | "airgap_blocked"
        ) && !explicit_fallback
        {
            return Err(RpcError::new("E_AIRGAP_BLOCKED", outcome.error_detail));
        }

        if outcome.fallback_recommended || explicit_fallback {
            let language = req
                .payload
                .get("language")
                .cloned()
                .unwrap_or_else(|| json!("auto"));
            let model_dir = dir_vlm.join("models").join("ocr").display().to_string();
            let compute_backend = cfg_vlm.get_or("/ocr/computeBackend", "auto".to_string());
            let safe_cpu_mode = cfg_vlm.get_or("/ocr/safeCpuMode", false);
            let model_tier = cfg_vlm.get_or("/ocr/modelTier", "mobile".to_string());
            let script_mode = cfg_vlm.get_or("/ocr/scriptMode", "auto".to_string());

            if let Some(raw_path) = req
                .payload
                .get("path")
                .or_else(|| req.payload.get("imagePath"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                let p = probe_local_path_nonblocking(raw_path)?;
                let mut local = dispatch_p4_worker_job(
                    &reg_vlm,
                    &dir_vlm,
                    WorkerMode::Ocr,
                    json!({
                        "imagePath": p.display().to_string(),
                        "language": language,
                        "modelDir": model_dir,
                        "computeBackend": compute_backend,
                        "safeCpuMode": safe_cpu_mode,
                        "modelTier": model_tier,
                        "scriptMode": script_mode,
                    }),
                );
                if let Some(obj) = local.as_object_mut() {
                    obj.insert("fallbackUsed".to_string(), json!(true));
                    obj.insert("fallbackReason".to_string(), json!(outcome.error_detail));
                    obj.insert("vlmErrorCode".to_string(), json!(outcome.error_code));
                }
                return Ok(local);
            }
            if let Some(b64_raw) = req.payload.get("imageBase64").and_then(Value::as_str)
                && let Some(bytes) = decode_base64_image_bytes(b64_raw)
            {
                let tmp_dir = dir_vlm.join("tmp_worker_jobs");
                let _ = std::fs::create_dir_all(&tmp_dir);
                let seq = VLM_FB_SEQ.fetch_add(1, Ordering::Relaxed);
                let tmp_path = tmp_dir.join(format!("vlm_fb_{}_{}.png", std::process::id(), seq));
                if std::fs::write(&tmp_path, &bytes).is_ok() {
                    let mut local = dispatch_p4_worker_job(
                        &reg_vlm,
                        &dir_vlm,
                        WorkerMode::Ocr,
                        json!({
                            "imagePath": tmp_path.display().to_string(),
                            "language": language,
                            "modelDir": model_dir,
                            "computeBackend": compute_backend,
                            "safeCpuMode": safe_cpu_mode,
                            "modelTier": model_tier,
                            "scriptMode": script_mode,
                        }),
                    );
                    let _ = std::fs::remove_file(&tmp_path);
                    if let Some(obj) = local.as_object_mut() {
                        obj.insert("fallbackUsed".to_string(), json!(true));
                        obj.insert("fallbackReason".to_string(), json!(outcome.error_detail));
                        obj.insert("vlmErrorCode".to_string(), json!(outcome.error_code));
                    }
                    return Ok(local);
                }
            }
        }

        serde_json::to_value(&outcome)
            .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    // 12. ocr.rescanModels
    let dir_res = data_dir.clone();
    let cfg_res = root.config();
    root.register_host_fn("ocr.rescanModels", move |_req| {
        let st = build_ocr_model_status(&dir_res, Some(&cfg_res));
        let mut out = st.clone();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("modelStatus".to_string(), st);
        }
        Ok(out)
    })?;

    // 13. ocr.resetSafeCpuMode（同步清理安全 CPU 冷却时间戳与 ocr_gpu_probe_cache.json 探针缓存）
    let cfg_cpu = root.config();
    let sync_cpu = root.domain_sync();
    let comp_cpu = root.compliance();
    let dir_cpu = data_dir;
    root.register_host_fn("ocr.resetSafeCpuMode", move |_req| {
        check_and_set_pointer(
            &comp_cpu,
            &cfg_cpu,
            &sync_cpu,
            "ocr.resetSafeCpuMode",
            "/ocr/safeCpuMode",
            json!(false),
        )?;
        let _ = cfg_cpu.set_value("/ocr/safeCpuCooldownUntilUnix", json!(0));
        let probe_cache = OcrProbeCache::default_cache_path(&dir_cpu);
        OcrProbeCache::invalidate(&probe_cache);
        let st = build_ocr_model_status(&dir_cpu, Some(&cfg_cpu));
        Ok(json!({
            "success": true,
            "safeCpuMode": false,
            "probeCacheInvalidated": true,
            "status": st,
            "modelStatus": st,
        }))
    })?;

    // 14. ocr.selectResultRange -> P3 OverlayHost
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

    // 15. ocr.testCustomVlm
    let comp_tv = root.compliance();
    let cfg_tv = root.config();
    root.register_host_fn("ocr.testCustomVlm", move |req| {
        let res = crate::translate_gateway::execute_vlm_test(&cfg_tv, Some(&comp_tv), &req.payload);
        if res.get("errorCode").and_then(Value::as_str) == Some("E_AIRGAP_BLOCKED") {
            return Err(RpcError::new(
                "E_AIRGAP_BLOCKED",
                res.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("airgap mode blocks outbound VLM test"),
            ));
        }
        Ok(res)
    })?;

    Ok(())
}

fn decode_base64_image_bytes(raw: &str) -> Option<Vec<u8>> {
    let payload = raw
        .trim()
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or_else(|| raw.trim());
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in payload.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}
