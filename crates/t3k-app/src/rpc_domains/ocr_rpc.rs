//! `ocr.*` 15 条全量路由（P1 0 onnxruntime 链接；模型管理由 `ocr_models_mgr` 承载，推理委托 P4 `ocr` Worker，结果窗委托 P3）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_extension_sdk::RpcError;
use t3k_ocr::policy::probe_cache::OcrProbeCache;
use t3k_translate::{
    is_loopback_http_url, is_pure_mask_placeholder_secret, mask_api_key_for_ui,
    protect_secret_for_storage, unprotect_secret_from_storage,
};

use crate::compliance_guard::ComplianceGuard;
use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::translate_gateway::{extract_url_origin, migrate_legacy_vlm_api_key, resolve_vlm_config};

use super::ocr_models_mgr::{
    OCR_SCRIPT_PACK_SPECS, ORT_DML_NUPKG_SPEC, OcrDownloadManager, V6_BASE_SPECS, V6_SERVER_SPEC,
    build_ocr_model_status, delete_script_pack_files, delete_server_model_files,
    find_script_pack_spec, import_offline_pack_sources, is_v4_base_bundle_present,
    is_v6_base_bundle_present, ocr_model_dir, resolve_ocr_runtime_dll_path,
};
use super::{
    check_airgap, check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    notify_resident, probe_local_path_nonblocking,
};

static VLM_FB_SEQ: AtomicU64 = AtomicU64::new(1);

fn resolve_vlm_configured_flag(cfg: &ConfigStore) -> bool {
    let resolved = resolve_vlm_config(cfg, &json!({}));
    !resolved.base_url.trim().is_empty()
        && !resolved.model.trim().is_empty()
        && (!resolved.api_key.trim().is_empty()
            || is_loopback_http_url(&resolved.base_url)
            || resolved.reuse_translate_creds)
}

fn resolve_effective_ocr_engine(cfg: &ConfigStore, data_dir: &Path) -> &'static str {
    let engine_cfg = cfg
        .get_value("/ocr/engine")
        .and_then(|v| v.as_str().map(str::trim).map(str::to_ascii_lowercase))
        .unwrap_or_else(|| "auto".to_string());
    let custom_vlm_enabled = cfg.get_or("/ocr/customVlmEnabled", false);
    if (engine_cfg == "custom_vlm" || (engine_cfg != "windows" && custom_vlm_enabled))
        && resolve_vlm_configured_flag(cfg)
    {
        return "custom_vlm";
    }
    if engine_cfg == "windows" {
        return "windows";
    }
    let model_dir = ocr_model_dir(data_dir);
    let ort_ready =
        resolve_ocr_runtime_dll_path(&crate::supervisor::resolve_host_bin_dir(), &model_dir)
            .is_some();
    if ort_ready && is_v6_base_bundle_present(&model_dir) {
        "ppocr_v6"
    } else if ort_ready && is_v4_base_bundle_present(&model_dir) {
        "ppocr_v4"
    } else {
        "windows"
    }
}

/// 读取脱敏后的 `/ocr` 配置快照（自动迁移旧明文密钥至 DPAPI `/ocr/customVlmApiKeyEnc`，绝不回传明文或密文）。
pub(crate) fn handle_ocr_get_settings(cfg: &ConfigStore, data_dir: &Path) -> Value {
    migrate_legacy_vlm_api_key(cfg);
    let mut map = match cfg.get_value("/ocr") {
        Some(Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    let enc = map
        .get("customVlmApiKeyEnc")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let plain_key = if enc.is_empty() {
        String::new()
    } else {
        unprotect_secret_from_storage(&enc)
    };
    map.remove("customVlmApiKey");
    map.remove("customVlmApiKeyEnc");

    map.entry("engine".to_string())
        .or_insert_with(|| json!("auto"));
    map.entry("modelTier".to_string())
        .or_insert_with(|| json!("mobile"));
    map.entry("scriptMode".to_string())
        .or_insert_with(|| json!("auto"));
    map.entry("computeBackend".to_string())
        .or_insert_with(|| json!("auto"));
    map.entry("safeCpuMode".to_string())
        .or_insert_with(|| json!(false));
    map.entry("language".to_string())
        .or_insert_with(|| json!("auto"));
    map.entry("capturePresentation".to_string())
        .or_insert_with(|| json!("workbench"));
    map.entry("lineBreakMode".to_string())
        .or_insert_with(|| json!("preserve"));
    map.entry("customVlmEnabled".to_string())
        .or_insert_with(|| json!(false));
    map.entry("customVlmReuseTranslateCreds".to_string())
        .or_insert_with(|| json!(false));
    map.entry("customVlmFallbackLocal".to_string())
        .or_insert_with(|| json!(true));
    map.entry("customVlmTimeoutMs".to_string())
        .or_insert_with(|| json!(30_000));

    let vlm_configured = resolve_vlm_configured_flag(cfg);
    let effective_engine = resolve_effective_ocr_engine(cfg, data_dir);
    map.insert(
        "hasCustomVlmApiKey".to_string(),
        json!(!plain_key.trim().is_empty()),
    );
    map.insert(
        "customVlmApiKeyMasked".to_string(),
        json!(mask_api_key_for_ui(&plain_key)),
    );
    map.insert("customVlmConfigured".to_string(), json!(vlm_configured));
    map.insert("effectiveEngine".to_string(), json!(effective_engine));
    Value::Object(map)
}

/// 更新 `/ocr` 配置（RFC 7396 Merge Patch + DPAPI 加密 VLM API Key + 禁止明文写 `/ocr/customVlmApiKey`）。
pub(crate) fn handle_ocr_update_settings(
    comp: &ComplianceGuard,
    cfg: &ConfigStore,
    sync: &ConfigDomainSyncBridge,
    payload: &Value,
    data_dir: &Path,
) -> Result<Value, RpcError> {
    if let Err(err) = comp.check_write_pointer("/ocr") {
        comp.record_audit("ocr.updateSettings", "/ocr", err.error_code(), "L2");
        return Err(RpcError::new(err.error_code(), err.to_string()));
    }
    let Some(req_obj) = payload.as_object() else {
        return Err(RpcError::new(
            "INVALID_PARAMS",
            "ocr.updateSettings payload must be an object",
        ));
    };
    for key in req_obj.keys() {
        let child_ptr = format!("/ocr/{key}");
        if let Err(err) = comp.check_write_pointer(&child_ptr) {
            comp.record_audit("ocr.updateSettings", &child_ptr, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
    }

    migrate_legacy_vlm_api_key(cfg);

    let prev_base_url = cfg.get_or("/ocr/customVlmBaseUrl", String::new());
    let prev_enc = cfg.get_or("/ocr/customVlmApiKeyEnc", String::new());
    let prev_plain = if prev_enc.is_empty() {
        String::new()
    } else {
        unprotect_secret_from_storage(&prev_enc)
    };
    let prev_masked = mask_api_key_for_ui(&prev_plain);

    let clear_key = req_obj
        .get("clearCustomVlmApiKey")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || req_obj
            .get("clearApiKey")
            .and_then(Value::as_bool)
            .unwrap_or(false);

    let new_plain_key = req_obj
        .get("customVlmApiKey")
        .or_else(|| req_obj.get("apiKey"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !is_pure_mask_placeholder_secret(s)
                && (prev_masked.is_empty() || *s != prev_masked)
        })
        .map(str::to_string);

    let mut clean_patch = req_obj.clone();
    clean_patch.remove("customVlmApiKey");
    clean_patch.remove("customVlmApiKeyEnc");
    clean_patch.remove("apiKey");
    clean_patch.remove("clearCustomVlmApiKey");
    clean_patch.remove("clearApiKey");

    if !clean_patch.is_empty() {
        cfg.merge_patch(&json!({ "ocr": Value::Object(clean_patch) }), "/ocr")
            .map_err(|e| RpcError::new("CONFIG_PATCH_FAILED", e))?;
    }

    if clear_key {
        let _ = cfg.remove("/ocr/customVlmApiKeyEnc");
        let _ = cfg.remove("/ocr/customVlmApiKey");
    } else if let Some(ref plain) = new_plain_key {
        let encrypted = protect_secret_for_storage(plain);
        if encrypted.is_empty() {
            return Err(RpcError::new(
                "DPAPI_PROTECT_FAILED",
                "failed to encrypt custom VLM API key",
            ));
        }
        cfg.set_value("/ocr/customVlmApiKeyEnc", json!(encrypted))
            .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
        let _ = cfg.remove("/ocr/customVlmApiKey");
    } else if let Some(new_base) = req_obj
        .get("customVlmBaseUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let prev_origin = extract_url_origin(&prev_base_url);
        let new_origin = extract_url_origin(new_base);
        if prev_origin != new_origin || new_origin.is_none() {
            let _ = cfg.remove("/ocr/customVlmApiKeyEnc");
            let _ = cfg.remove("/ocr/customVlmApiKey");
        }
    }
    let _ = cfg.remove("/ocr/customVlmApiKey");

    sync.on_config_key_changed("/ocr");
    comp.record_audit("ocr.updateSettings", "/ocr", "ok", "L2");

    let mut out = handle_ocr_get_settings(cfg, data_dir);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("ok".to_string(), json!(true));
        obj.insert("success".to_string(), json!(true));
    }
    Ok(out)
}

pub(crate) fn register_ocr_settings_routes(root: &HostCompositionRoot) -> Result<(), String> {
    let cfg_get = root.config();
    let dir_get = root.supervisor().data_dir().to_path_buf();
    root.register_host_fn("ocr.getSettings", move |_req| {
        Ok(handle_ocr_get_settings(&cfg_get, &dir_get))
    })?;

    let comp_upd = root.compliance();
    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let dir_upd = root.supervisor().data_dir().to_path_buf();
    root.register_host_fn("ocr.updateSettings", move |req| {
        handle_ocr_update_settings(&comp_upd, &cfg_upd, &sync_upd, &req.payload, &dir_upd)
    })?;
    Ok(())
}

fn maybe_push_ocr_result_to_overlay(
    reg: &std::sync::Arc<crate::managed_registry::ManagedChildRegistry>,
    br: &std::sync::Arc<t3k_ipc::MessageBridge>,
    cfg: &ConfigStore,
    req_payload: &Value,
    result: &Value,
) {
    let want_notify = req_payload
        .get("notifyResultWindow")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || req_payload.get("windowId").is_some()
        || req_payload.get("requestSeq").is_some();
    if !want_notify {
        return;
    }
    let mut evt_payload = result.clone();
    if let Some(obj) = evt_payload.as_object_mut() {
        for key in ["windowId", "requestSeq", "rect"] {
            if let Some(v) = req_payload.get(key) {
                obj.entry(key.to_string()).or_insert_with(|| v.clone());
            }
        }
        obj.entry("copyResult".to_string())
            .or_insert_with(|| json!(cfg.get_or("/ocr/copyResult", true)));
        obj.entry("capturePresentation".to_string()).or_insert_with(|| {
            json!(cfg.get_or("/ocr/capturePresentation", "workbench".to_string()))
        });
        obj.entry("engine".to_string())
            .or_insert_with(|| json!(cfg.get_or("/ocr/engine", "auto".to_string())));
        if let Some(style) = cfg.get_value("/ocr/inPlaceCanvasStyle") {
            obj.entry("inPlaceCanvasStyle".to_string())
                .or_insert(style);
        }
    }
    let _ = notify_resident(
        reg,
        br,
        ResidentRole::OverlayHost,
        "ocr",
        "resultReady",
        evt_payload,
        true,
        false,
    );
}

fn crop_png_bytes_optional(png_bytes: &[u8], rect_val: Option<&Value>) -> Option<Vec<u8>> {
    let rect = rect_val.and_then(Value::as_object)?;
    let rx = rect.get("x").and_then(Value::as_i64).unwrap_or(0).max(0) as u32;
    let ry = rect.get("y").and_then(Value::as_i64).unwrap_or(0).max(0) as u32;
    let rw = rect
        .get("width")
        .or_else(|| rect.get("w"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0) as u32;
    let rh = rect
        .get("height")
        .or_else(|| rect.get("h"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0) as u32;
    if rw == 0 || rh == 0 {
        return None;
    }
    let (w, h, rgba) = crate::clipboard_win32::decode_png_to_rgba(png_bytes)?;
    if rx >= w || ry >= h {
        return None;
    }
    let cw = rw.min(w - rx);
    let ch = rh.min(h - ry);
    if cw == 0 || ch == 0 {
        return None;
    }
    let mut cropped = vec![0u8; (cw as usize) * (ch as usize) * 4];
    for row in 0..ch {
        let src_off = (((ry + row) * w + rx) as usize) * 4;
        let dst_off = ((row * cw) as usize) * 4;
        let len = (cw as usize) * 4;
        cropped[dst_off..dst_off + len].copy_from_slice(&rgba[src_off..src_off + len]);
    }
    crate::clipboard_win32::encode_rgba_to_png(cw, ch, &cropped)
}

#[cfg(any(test, not(feature = "test-hooks")))]
fn validate_production_ocr_download_payload(payload: &Value) -> Result<(), RpcError> {
    let has_custom_url = payload
        .get("url")
        .is_some_and(|v| !v.is_null() && v.as_str().map(str::trim).is_none_or(|s| !s.is_empty()));
    if has_custom_url {
        return Err(RpcError::new(
            "E_FORBIDDEN_CUSTOM_OCR_URL",
            "custom 'url' override is forbidden in production OCR downloads",
        ));
    }
    let has_custom_sha = payload
        .get("sha256")
        .is_some_and(|v| !v.is_null() && v.as_str().map(str::trim).is_none_or(|s| !s.is_empty()));
    if has_custom_sha {
        return Err(RpcError::new(
            "E_FORBIDDEN_CUSTOM_OCR_URL",
            "custom 'sha256' override is forbidden in production OCR downloads",
        ));
    }
    Ok(())
}

fn configured_http_proxy(cfg: &t3k_config::ConfigStore) -> Option<String> {
    cfg.get_value("/network/proxyUrl")
        .or_else(|| cfg.get_value("/general/proxyUrl"))
        .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 当 settings_compat_rpc.rs 移除旧通用 ocr.{getSettings,updateSettings} 后由本域接管 DPAPI + effectiveEngine 实现
    if !root.bridge().has_method("ocr.getSettings") {
        register_ocr_settings_routes(root)?;
    }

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

    // 5. ocr.downloadModel（支持 tier="mobile"|"server"|"runtime" + 自动按需补齐 onnxruntime.dll 运行时；生产禁自定义 url/sha256）
    let comp_dm = root.compliance();
    let cfg_dm = root.config();
    let dir_dm = data_dir.clone();
    root.register_host_fn("ocr.downloadModel", move |req| {
        #[cfg(not(any(test, feature = "test-hooks")))]
        validate_production_ocr_download_payload(&req.payload)?;

        let tier = req
            .payload
            .get("tier")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("mobile");
        let is_runtime_only = tier.eq_ignore_ascii_case("runtime");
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
            .unwrap_or(if is_runtime_only {
                ORT_DML_NUPKG_SPEC.mirrors[0].url
            } else if is_server {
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
                "tier": if is_runtime_only { "runtime" } else if is_server { "server" } else { "mobile" },
                "url": audit_url,
                "status": st,
                "modelStatus": st,
            }));
        }

        let include_runtime = req
            .payload
            .get("includeRuntime")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let runtime_missing = resolve_ocr_runtime_dll_path(
            &crate::supervisor::resolve_host_bin_dir(),
            &ocr_model_dir(&dir_dm),
        )
        .is_none();

        let mut specs: Vec<(String, u64, u64, Vec<String>)> = if let Some(url) = custom_url {
            let fname = custom_name.unwrap_or_else(|| {
                if is_runtime_only {
                    ORT_DML_NUPKG_SPEC.file_name.to_string()
                } else if is_server {
                    V6_SERVER_SPEC.file_name.to_string()
                } else {
                    V6_BASE_SPECS[2].file_name.to_string()
                }
            });
            vec![(fname, 16, 1024, vec![url])]
        } else if is_runtime_only {
            vec![(
                ORT_DML_NUPKG_SPEC.file_name.to_string(),
                ORT_DML_NUPKG_SPEC.min_valid_bytes,
                ORT_DML_NUPKG_SPEC.estimated_bytes,
                ORT_DML_NUPKG_SPEC.mirrors.iter().map(|m| m.url.to_string()).collect(),
            )]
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

        if !is_runtime_only
            && include_runtime
            && runtime_missing
            && req.payload.get("url").is_none()
        {
            specs.push((
                ORT_DML_NUPKG_SPEC.file_name.to_string(),
                ORT_DML_NUPKG_SPEC.min_valid_bytes,
                ORT_DML_NUPKG_SPEC.estimated_bytes,
                ORT_DML_NUPKG_SPEC.mirrors.iter().map(|m| m.url.to_string()).collect(),
            ));
        }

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

    // 6. ocr.downloadScriptPack（4 官方小语种 korean/cyrillic/arabic/thai 或 "all"；生产禁自定义 url/sha256）
    let comp_ds = root.compliance();
    let cfg_ds = root.config();
    let dir_ds = data_dir.clone();
    root.register_host_fn("ocr.downloadScriptPack", move |req| {
        #[cfg(not(any(test, feature = "test-hooks")))]
        validate_production_ocr_download_payload(&req.payload)?;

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

    // 10. ocr.recognizeImageFile -> P4 WorkerMode::Ocr / VLM / WinRT (engine="windows") 全参数透传
    let reg_rec = root.registry();
    let br_rec = root.bridge();
    let dir_rec = data_dir.clone();
    let cfg_rec = root.config();
    let comp_rec = root.compliance();
    root.register_host_fn("ocr.recognizeImageFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("imagePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let engine = req
            .payload
            .get("engine")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| cfg_rec.get_or("/ocr/engine", "auto".to_string()).to_ascii_lowercase());
        let language = req
            .payload
            .get("language")
            .cloned()
            .unwrap_or_else(|| json!(cfg_rec.get_or("/ocr/language", "auto".to_string())));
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

        if engine != "windows"
            && (engine == "custom_vlm"
                || (engine == "auto"
                    && cfg_rec.get_or("/ocr/customVlmEnabled", false)
                    && resolve_vlm_configured_flag(&cfg_rec)))
        {
            let mut vlm_payload = req.payload.clone();
            if let Some(obj) = vlm_payload.as_object_mut() {
                obj.insert("imagePath".to_string(), json!(p.display().to_string()));
            }
            let outcome = crate::translate_gateway::execute_vlm_recognize(
                &cfg_rec,
                Some(&comp_rec),
                &vlm_payload,
            );
            if outcome.success {
                let val = serde_json::to_value(&outcome)
                    .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))?;
                maybe_push_ocr_result_to_overlay(&reg_rec, &br_rec, &cfg_rec, &req.payload, &val);
                return Ok(val);
            }
            if !outcome.fallback_recommended {
                return serde_json::to_value(&outcome)
                    .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()));
            }
        }

        let model_dir = if engine == "windows" {
            dir_rec
                .join("__winrt_only_no_models")
                .display()
                .to_string()
        } else {
            dir_rec.join("models").join("ocr").display().to_string()
        };
        let res = dispatch_p4_worker_job(
            &reg_rec,
            &dir_rec,
            WorkerMode::Ocr,
            json!({
                "imagePath": p.display().to_string(),
                "engine": engine,
                "language": language,
                "modelDir": model_dir,
                "computeBackend": compute_backend,
                "safeCpuMode": safe_cpu_mode,
                "modelTier": model_tier,
                "scriptMode": script_mode,
            }),
        );
        maybe_push_ocr_result_to_overlay(&reg_rec, &br_rec, &cfg_rec, &req.payload, &res);
        Ok(res)
    })?;

    // 10b. ocr.recognizeRegion -> 支持路径/Base64 + 可选 rect 裁切，经 VLM/WinRT/P4 WorkerMode::Ocr 识别并可回推 OCR 结果窗
    let reg_rgn = root.registry();
    let br_rgn = root.bridge();
    let dir_rgn = data_dir.clone();
    let cfg_rgn = root.config();
    let comp_rgn = root.compliance();
    root.register_host_fn("ocr.recognizeRegion", move |req| {
        let mut temp_file_to_clean: Option<PathBuf> = None;
        let image_path: PathBuf = if let Some(b64_raw) =
            req.payload.get("imageBase64").and_then(Value::as_str)
            && !b64_raw.trim().is_empty()
        {
            let raw_bytes = decode_base64_image_bytes(b64_raw)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "invalid 'imageBase64'"))?;
            let final_bytes = crop_png_bytes_optional(&raw_bytes, req.payload.get("rect"))
                .unwrap_or(raw_bytes);
            let tmp_dir = dir_rgn.join("tmp_worker_jobs");
            let _ = std::fs::create_dir_all(&tmp_dir);
            let seq = VLM_FB_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp = tmp_dir.join(format!("ocr_rgn_{}_{}.png", std::process::id(), seq));
            std::fs::write(&tmp, &final_bytes)
                .map_err(|e| RpcError::new("OCR_TMP_WRITE_FAILED", e.to_string()))?;
            temp_file_to_clean = Some(tmp.clone());
            tmp
        } else if let Some(raw_path) = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("imagePath"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let p = probe_local_path_nonblocking(raw_path)?;
            if req.payload.get("rect").is_some()
                && let Ok(bytes) = std::fs::read(&p)
                && let Some(cropped) = crop_png_bytes_optional(&bytes, req.payload.get("rect"))
            {
                let tmp_dir = dir_rgn.join("tmp_worker_jobs");
                let _ = std::fs::create_dir_all(&tmp_dir);
                let seq = VLM_FB_SEQ.fetch_add(1, Ordering::Relaxed);
                let tmp = tmp_dir.join(format!("ocr_rgn_{}_{}.png", std::process::id(), seq));
                std::fs::write(&tmp, &cropped)
                    .map_err(|e| RpcError::new("OCR_TMP_WRITE_FAILED", e.to_string()))?;
                temp_file_to_clean = Some(tmp.clone());
                tmp
            } else {
                p
            }
        } else {
            return Err(RpcError::new(
                "INVALID_PARAMS",
                "ocr.recognizeRegion requires 'path', 'imagePath', or 'imageBase64'",
            ));
        };

        let engine = req
            .payload
            .get("engine")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| cfg_rgn.get_or("/ocr/engine", "auto".to_string()).to_ascii_lowercase());
        let language = req
            .payload
            .get("language")
            .cloned()
            .unwrap_or_else(|| json!(cfg_rgn.get_or("/ocr/language", "auto".to_string())));
        let compute_backend = req
            .payload
            .get("computeBackend")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| cfg_rgn.get_or("/ocr/computeBackend", "auto".to_string()));
        let safe_cpu_mode = req
            .payload
            .get("safeCpuMode")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| cfg_rgn.get_or("/ocr/safeCpuMode", false));
        let model_tier = req
            .payload
            .get("modelTier")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| cfg_rgn.get_or("/ocr/modelTier", "mobile".to_string()));
        let script_mode = req
            .payload
            .get("scriptMode")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| cfg_rgn.get_or("/ocr/scriptMode", "auto".to_string()));

        if engine != "windows"
            && (engine == "custom_vlm"
                || (engine == "auto"
                    && cfg_rgn.get_or("/ocr/customVlmEnabled", false)
                    && resolve_vlm_configured_flag(&cfg_rgn)))
        {
            let mut vlm_payload = req.payload.clone();
            if let Some(obj) = vlm_payload.as_object_mut() {
                obj.insert("imagePath".to_string(), json!(image_path.display().to_string()));
            }
            let outcome = crate::translate_gateway::execute_vlm_recognize(
                &cfg_rgn,
                Some(&comp_rgn),
                &vlm_payload,
            );
            if outcome.success {
                if let Some(tmp) = temp_file_to_clean {
                    let _ = std::fs::remove_file(tmp);
                }
                let val = serde_json::to_value(&outcome)
                    .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))?;
                maybe_push_ocr_result_to_overlay(&reg_rgn, &br_rgn, &cfg_rgn, &req.payload, &val);
                return Ok(val);
            }
            if !outcome.fallback_recommended {
                if let Some(tmp) = temp_file_to_clean {
                    let _ = std::fs::remove_file(tmp);
                }
                return serde_json::to_value(&outcome)
                    .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()));
            }
        }

        let model_dir = if engine == "windows" {
            dir_rgn
                .join("__winrt_only_no_models")
                .display()
                .to_string()
        } else {
            dir_rgn.join("models").join("ocr").display().to_string()
        };
        let res = dispatch_p4_worker_job(
            &reg_rgn,
            &dir_rgn,
            WorkerMode::Ocr,
            json!({
                "imagePath": image_path.display().to_string(),
                "engine": engine,
                "language": language,
                "modelDir": model_dir,
                "computeBackend": compute_backend,
                "safeCpuMode": safe_cpu_mode,
                "modelTier": model_tier,
                "scriptMode": script_mode,
            }),
        );
        if let Some(tmp) = temp_file_to_clean {
            let _ = std::fs::remove_file(tmp);
        }
        maybe_push_ocr_result_to_overlay(&reg_rgn, &br_rgn, &cfg_rgn, &req.payload, &res);
        Ok(res)
    })?;

    // 11. ocr.recognizeVlm -> 真实 WinHTTP VLM Vision OCR，失败/推荐降级时自动无缝回退本地 P4 OCR，并支持回推结果窗
    let comp_vlm = root.compliance();
    let cfg_vlm = root.config();
    let reg_vlm = root.registry();
    let br_vlm = root.bridge();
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
            let val = serde_json::to_value(&outcome)
                .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))?;
            maybe_push_ocr_result_to_overlay(&reg_vlm, &br_vlm, &cfg_vlm, &req.payload, &val);
            return Ok(val);
        }
        if matches!(
            outcome.error_code.as_str(),
            "E_AIRGAP_BLOCKED" | "airgap_blocked"
        ) && !explicit_fallback
        {
            return Err(RpcError::new("E_AIRGAP_BLOCKED", outcome.error_detail));
        }

        if outcome.fallback_recommended || explicit_fallback {
            let engine = req
                .payload
                .get("engine")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .unwrap_or_else(|| {
                    cfg_vlm
                        .get_or("/ocr/engine", "auto".to_string())
                        .to_ascii_lowercase()
                });
            let language = req
                .payload
                .get("language")
                .cloned()
                .unwrap_or_else(|| json!(cfg_vlm.get_or("/ocr/language", "auto".to_string())));
            let model_dir = if engine == "windows" {
                dir_vlm
                    .join("__winrt_only_no_models")
                    .display()
                    .to_string()
            } else {
                dir_vlm.join("models").join("ocr").display().to_string()
            };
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
                        "engine": engine,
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
                maybe_push_ocr_result_to_overlay(&reg_vlm, &br_vlm, &cfg_vlm, &req.payload, &local);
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
                            "engine": engine,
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
                    maybe_push_ocr_result_to_overlay(&reg_vlm, &br_vlm, &cfg_vlm, &req.payload, &local);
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

    // 16. ocr.saveResultWindowGeometry -> 持久化 OCR 结果窗 DIP 尺寸与跨屏相对位置
    let cfg_geo = root.config();
    root.register_host_fn("ocr.saveResultWindowGeometry", move |req| {
        let p = &req.payload;
        if p.get("hasSize").and_then(Value::as_bool).unwrap_or(false) {
            if let Some(w) = p.get("widthDip").and_then(Value::as_i64)
                && w >= 420
            {
                let _ = cfg_geo.set_value("/ocr/resultWindowWidthDip", json!(w));
            }
            if let Some(h) = p.get("heightDip").and_then(Value::as_i64)
                && h >= 280
            {
                let _ = cfg_geo.set_value("/ocr/resultWindowHeightDip", json!(h));
            }
        }
        if p.get("hasPosition").and_then(Value::as_bool).unwrap_or(false) {
            let _ = cfg_geo.set_value("/ocr/resultWindowPosValid", json!(true));
            if let Some(xr) = p.get("posXRatio").and_then(Value::as_f64) {
                let _ = cfg_geo.set_value("/ocr/resultWindowPosXRatio", json!(xr));
            }
            if let Some(yr) = p.get("posYRatio").and_then(Value::as_f64) {
                let _ = cfg_geo.set_value("/ocr/resultWindowPosYRatio", json!(yr));
            }
            if let Some(mon) = p.get("monitorDevice").and_then(Value::as_str) {
                let _ = cfg_geo.set_value("/ocr/resultWindowMonitor", json!(mon));
            }
        }
        Ok(json!({ "ok": true }))
    })?;

    // 17. ocr.saveResultViewMode -> 持久化 OCR 结果窗视图模式 (inplace / split / text)
    let cfg_vm = root.config();
    root.register_host_fn("ocr.saveResultViewMode", move |req| {
        let mode = req
            .payload
            .get("viewMode")
            .and_then(Value::as_str)
            .unwrap_or("inplace")
            .trim()
            .to_ascii_lowercase();
        let canonical = match mode.as_str() {
            "split" | "text" | "inplace" => mode,
            _ => "inplace".to_string(),
        };
        let _ = cfg_vm.set_value("/ocr/resultViewMode", json!(canonical));
        Ok(json!({ "ok": true, "viewMode": canonical }))
    })?;

    // 18. ocr.dismissDeepGuide -> 持久化关闭 OCR 底栏离线高精度升级胶囊
    let cfg_dg = root.config();
    root.register_host_fn("ocr.dismissDeepGuide", move |req| {
        let dismissed = req
            .payload
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let _ = cfg_dg.set_value("/ocr/deepGuideDismissed", json!(dismissed));
        Ok(json!({ "ok": true, "dismissed": dismissed }))
    })?;

    // 19. ocr.resultReady -> 处理/转发 OCR 结果就绪信号至 P3 OverlayHost（按 /ocr/copyResult 自动复制）
    let reg_rr = root.registry();
    let br_rr = root.bridge();
    let cfg_rr = root.config();
    root.register_host_fn("ocr.resultReady", move |req| {
        let mut out = req.payload.clone();
        let copy_result = req
            .payload
            .get("copyResult")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| cfg_rr.get_or("/ocr/copyResult", true));
        let text = req
            .payload
            .get("mergedText")
            .or_else(|| req.payload.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut copied = false;
        if copy_result
            && !text.is_empty()
            && !req
                .payload
                .get("dryRunForTest")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            copied = copy_unicode_text_safely(text).is_ok();
        }
        if let Some(obj) = out.as_object_mut() {
            obj.entry("copyResult".to_string())
                .or_insert_with(|| json!(copy_result));
            obj.entry("capturePresentation".to_string()).or_insert_with(|| {
                json!(cfg_rr.get_or("/ocr/capturePresentation", "workbench".to_string()))
            });
            if let Some(style) = cfg_rr.get_value("/ocr/inPlaceCanvasStyle") {
                obj.entry("inPlaceCanvasStyle".to_string())
                    .or_insert(style);
            }
        }
        let notify = notify_resident(
            &reg_rr,
            &br_rr,
            ResidentRole::OverlayHost,
            "ocr",
            "resultReady",
            out,
            true,
            false,
        );
        Ok(json!({
            "success": true,
            "ok": true,
            "copied": copied,
            "notify": notify,
        }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_ocr_download_validator_blocks_custom_url_and_sha256() {
        let err_url = validate_production_ocr_download_payload(&json!({
            "tier": "mobile",
            "url": "https://attacker.example/evil.onnx",
        }))
        .unwrap_err();
        assert_eq!(err_url.code, "E_FORBIDDEN_CUSTOM_OCR_URL");

        let err_sha = validate_production_ocr_download_payload(&json!({
            "tier": "runtime",
            "sha256": "0123456789abcdef",
        }))
        .unwrap_err();
        assert_eq!(err_sha.code, "E_FORBIDDEN_CUSTOM_OCR_URL");

        let err_non_str = validate_production_ocr_download_payload(&json!({
            "packId": "korean",
            "url": 123,
        }))
        .unwrap_err();
        assert_eq!(err_non_str.code, "E_FORBIDDEN_CUSTOM_OCR_URL");

        assert!(validate_production_ocr_download_payload(&json!({ "tier": "mobile" })).is_ok());
        assert!(validate_production_ocr_download_payload(&json!({ "tier": "server" })).is_ok());
        assert!(validate_production_ocr_download_payload(&json!({ "tier": "runtime" })).is_ok());
        assert!(validate_production_ocr_download_payload(&json!({ "packId": "korean", "url": "" })).is_ok());
        assert!(validate_production_ocr_download_payload(&json!({ "tier": "mobile", "sha256": null })).is_ok());
    }

    #[test]
    fn ocr_settings_dpapi_encrypts_vlm_key_migrates_legacy_and_clears_ciphertext() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let data_dir = std::env::temp_dir().join(format!("t3k_ocr_dpapi_{nanos}"));
        std::fs::create_dir_all(&data_dir).unwrap();

        let cfg = ConfigStore::new();
        let sync = ConfigDomainSyncBridge::new();
        let comp = ComplianceGuard::open(None, true);

        // 1. Update with plaintext customVlmApiKey -> stored only in DPAPI customVlmApiKeyEnc, never in customVlmApiKey
        let upd = handle_ocr_update_settings(
            &comp,
            &cfg,
            &sync,
            &json!({
                "engine": "windows",
                "customVlmEnabled": true,
                "customVlmBaseUrl": "https://api.openai.com/v1",
                "customVlmModel": "gpt-4o-mini",
                "customVlmApiKey": "sk-secret-vlm-987654",
                "modelTier": "server",
                "scriptMode": "korean",
                "computeBackend": "cpu",
                "safeCpuMode": true,
                "language": "ko"
            }),
            &data_dir,
        )
        .unwrap();

        assert!(cfg.get_value("/ocr/customVlmApiKey").is_none());
        let stored_enc = cfg.get_or("/ocr/customVlmApiKeyEnc", String::new());
        assert!(stored_enc.starts_with("dpapi:"));
        assert!(!stored_enc.contains("sk-secret-vlm-987654"));

        assert_eq!(upd["hasCustomVlmApiKey"], json!(true));
        assert_eq!(upd["customVlmApiKeyMasked"], json!("sk-s****7654"));
        assert_eq!(upd["customVlmConfigured"], json!(true));
        assert_eq!(upd["effectiveEngine"], json!("windows"));
        assert!(upd.get("customVlmApiKey").is_none());
        assert!(upd.get("customVlmApiKeyEnc").is_none());

        // 2. Switching engine back to auto with VLM enabled & configured -> effectiveEngine = custom_vlm
        let upd2 = handle_ocr_update_settings(
            &comp,
            &cfg,
            &sync,
            &json!({ "engine": "auto" }),
            &data_dir,
        )
        .unwrap();
        assert_eq!(upd2["effectiveEngine"], json!("custom_vlm"));
        assert_eq!(upd2["hasCustomVlmApiKey"], json!(true));

        // 3. clearCustomVlmApiKey deletes stored ciphertext
        let cleared = handle_ocr_update_settings(
            &comp,
            &cfg,
            &sync,
            &json!({ "clearCustomVlmApiKey": true }),
            &data_dir,
        )
        .unwrap();
        assert!(cfg.get_value("/ocr/customVlmApiKeyEnc").is_none());
        assert!(cfg.get_value("/ocr/customVlmApiKey").is_none());
        assert_eq!(cleared["hasCustomVlmApiKey"], json!(false));
        assert_eq!(cleared["customVlmApiKeyMasked"], json!(""));
        assert_eq!(cleared["customVlmConfigured"], json!(false));
        assert_eq!(cleared["effectiveEngine"], json!("windows"));

        // 4. Legacy plaintext /ocr/customVlmApiKey is auto-migrated & encrypted on ocr.getSettings
        cfg.set_value("/ocr/customVlmApiKey", json!("sk-legacy-plain-123456"))
            .unwrap();
        let migrated = handle_ocr_get_settings(&cfg, &data_dir);
        assert!(cfg.get_value("/ocr/customVlmApiKey").is_none());
        assert!(cfg.get_or("/ocr/customVlmApiKeyEnc", String::new()).starts_with("dpapi:"));
        assert_eq!(migrated["hasCustomVlmApiKey"], json!(true));
        assert_eq!(migrated["customVlmApiKeyMasked"], json!("sk-l****3456"));
        assert!(migrated.get("customVlmApiKey").is_none());

        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
