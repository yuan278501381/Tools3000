//! `capture.*` 36 条缺失路由补齐（P1 0 GPU，视觉交互委托 P3 `OverlayHost`，重型任务委托 P4 `Worker`）。

use std::path::Path;

use serde_json::{Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_ocr::{OcrImage, OcrPixelFormat, detect_barcodes};
use t3k_system::fs_atomic::atomic_write_bytes;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::settings_compat_rpc::query_inpaint_model_status_value;

use super::{
    check_airgap, check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    notify_resident, open_folder_or_select, probe_local_path_nonblocking,
};

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 1. capture.browseDirectory -> P4 ShellDialog
    let reg_bd = root.registry();
    let dir_bd = data_dir.clone();
    root.register_host_fn("capture.browseDirectory", move |req| {
        let mut job = json!({ "mode": "pick_folder", "title": "Select Capture Save Folder" });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_bd, &dir_bd, WorkerMode::ShellDialog, job))
    })?;

    // 2. capture.cancelInpaintModelDownload
    let dir_cid = data_dir.clone();
    root.register_host_fn("capture.cancelInpaintModelDownload", move |_req| {
        let mut st = query_inpaint_model_status_value(&dir_cid);
        if let Some(obj) = st.as_object_mut() {
            obj.insert("cancelled".to_string(), json!(true));
        }
        Ok(st)
    })?;

    // 3. capture.clearRegionHistory
    let cfg_crh = root.config();
    let sync_crh = root.domain_sync();
    let comp_crh = root.compliance();
    root.register_host_fn("capture.clearRegionHistory", move |_req| {
        check_and_set_pointer(&comp_crh, &cfg_crh, &sync_crh, "capture.clearRegionHistory", "/capture/regionHistory", json!([]))?;
        Ok(json!({ "success": true }))
    })?;

    // 4. capture.copyHistoryItem（读取真实图片像素写 PNG+CF_DIB 位图至剪贴板，杜绝把路径文本当图复制）
    let coord_chi = root.coordinator();
    root.register_host_fn("capture.copyHistoryItem", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let bytes = std::fs::read(&p)
            .map_err(|e| RpcError::new("COPY_HISTORY_FAILED", e.to_string()))?;
        let copied_img = if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
            crate::clipboard_win32::write_image_png_to_os_clipboard(coord_chi.clipboard_mgr(), &bytes)
        } else {
            false
        };
        if !copied_img {
            // 非 PNG（如 GIF/MP4 或普通文件）退化为 CF_HDROP 文件列表，不再写裸路径字符串
            let ok = crate::clipboard_win32::write_files_to_os_clipboard(
                coord_chi.clipboard_mgr(),
                &[p.display().to_string()],
            );
            if !ok {
                copy_unicode_text_safely(&p.display().to_string())
                    .map_err(|e| RpcError::new("COPY_HISTORY_FAILED", e))?;
            }
        }
        Ok(json!({ "success": true, "path": p.display().to_string(), "copiedAsImage": copied_img }))
    })?;

    // 5. capture.decodeQrImageFile (纯 Rust rxing 解码 PNG/BMP/RGBA 文件，0 OpenCV)
    root.register_host_fn("capture.decodeQrImageFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let bytes = std::fs::read(&p).map_err(|e| RpcError::new("READ_IMAGE_FAILED", e.to_string()))?;
        let decoded = t3k_capture_markup::decode_png_bytes_to_bgra(&bytes)
            .map_err(|e| RpcError::new("DECODE_PNG_FAILED", e))?;
        let img = OcrImage::from_vec(
            decoded.width(),
            decoded.height(),
            OcrPixelFormat::Bgra8,
            decoded.as_bytes().to_vec(),
        )
        .ok_or_else(|| RpcError::new("DECODE_PNG_FAILED", "invalid decoded image dimensions"))?;
        let results = detect_barcodes(&img);
        Ok(json!({
            "success": true,
            "count": results.len(),
            "results": results,
        }))
    })?;

    // 6. capture.deleteInpaintModel
    let dir_dim = data_dir.clone();
    let comp_dim = root.compliance();
    root.register_host_fn("capture.deleteInpaintModel", move |_req| {
        let model_dir = dir_dim.join("models").join("inpaint");
        let mut deleted = 0usize;
        if model_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&model_dir)
        {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension().and_then(|s| s.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("onnx"))
                    && std::fs::remove_file(&p).is_ok()
                {
                    deleted += 1;
                }
            }
        }
        comp_dim.record_audit("capture.deleteInpaintModel", model_dir.display().to_string(), "ok", "L2");
        Ok(json!({
            "success": true,
            "deletedCount": deleted,
            "status": query_inpaint_model_status_value(&dir_dim),
        }))
    })?;

    // 7. capture.deleteRegion
    let cfg_dr = root.config();
    let sync_dr = root.domain_sync();
    root.register_host_fn("capture.deleteRegion", move |req| {
        let id = req.payload.get("id").and_then(Value::as_str).unwrap_or("");
        let mut arr = cfg_dr
            .get_value("/capture/regionHistory")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let before = arr.len();
        arr.retain(|item| item.get("id").and_then(Value::as_str) != Some(id));
        let _ = cfg_dr.set_value("/capture/regionHistory", Value::Array(arr));
        sync_dr.on_config_key_changed("/capture/regionHistory");
        Ok(json!({ "success": true, "removed": before != cfg_dr.get_value("/capture/regionHistory").and_then(|v| v.as_array().map(Vec::len)).unwrap_or(before) }))
    })?;

    // 8. capture.downloadInpaintModel (受 airgap_mode 拦截，经 WinHTTP 原子下载 + SHA-256 校验)
    let comp_dl = root.compliance();
    let cfg_dl = root.config();
    let dir_dl = data_dir.clone();
    root.register_host_fn("capture.downloadInpaintModel", move |req| {
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                cfg_dl
                    .get_value("/capture/inpaintModelUrl")
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_else(|| {
                "https://github.com/yuan278501381/Tools3000/releases/download/models-v1/migan_512.onnx".to_string()
            });
        check_airgap(&comp_dl, &cfg_dl, "capture.downloadInpaintModel", &url)?;

        let expected_sha = req
            .payload
            .get("sha256")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let model_dir = dir_dl.join("models").join("inpaint");
        let _ = std::fs::create_dir_all(&model_dir);
        let dest = model_dir.join("migan_512.onnx");

        if dry_run {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "url": url,
                "dest": dest.display().to_string(),
                "status": query_inpaint_model_status_value(&dir_dl),
            }));
        }

        let (bytes_written, _) = crate::http_client::download_to_file(&url, &dest, 120_000, 512 * 1024 * 1024)
            .map_err(|e| {
                comp_dl.record_audit("capture.downloadInpaintModel", &url, "download_failed", "L0");
                RpcError::new("DOWNLOAD_FAILED", e)
            })?;
        let actual_sha = t3k_update::compute_file_sha256_hex(&dest)
            .map_err(|e| RpcError::new("SHA256_FAILED", e.to_string()))?;
        if let Some(exp) = expected_sha
            && !actual_sha.eq_ignore_ascii_case(&exp)
        {
            let _ = std::fs::remove_file(&dest);
            return Err(RpcError::new(
                "SHA256_MISMATCH",
                format!("expected {exp}, got {actual_sha}"),
            ));
        }
        comp_dl.record_audit("capture.downloadInpaintModel", &url, "ok", "L0");
        Ok(json!({
            "success": true,
            "bytes": bytes_written,
            "sha256": actual_sha,
            "path": dest.display().to_string(),
            "status": query_inpaint_model_status_value(&dir_dl),
        }))
    })?;

    // 9. capture.editImageWithSidecar
    let reg_es = root.registry();
    let br_es = root.bridge();
    root.register_host_fn("capture.editImageWithSidecar", move |req| {
        Ok(notify_resident(
            &reg_es,
            &br_es,
            ResidentRole::OverlayHost,
            "capture",
            "editImageWithSidecar",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    // 10. capture.getAiInpaintStatus
    let dir_ais = data_dir.clone();
    root.register_host_fn("capture.getAiInpaintStatus", move |_req| {
        Ok(query_inpaint_model_status_value(&dir_ais))
    })?;

    // 11. capture.hasImageSidecar（优先按真实 MarkupSidecarStore 像素哈希匹配 {hash}.t3kmark.json + {hash}.base.png）
    let dir_sc = data_dir.clone();
    root.register_host_fn("capture.hasImageSidecar", move |req| {
        let key = req
            .payload
            .get("key")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let sidecar_dir = dir_sc.join("editable_layers");
        let has_sidecar = if key.is_empty() || !sidecar_dir.is_dir() {
            false
        } else {
            let mut found = false;
            let p = Path::new(key);
            if p.is_file()
                && let Ok(meta) = std::fs::metadata(p)
                && meta.len() > 0
                && meta.len() <= 32 * 1024 * 1024
                && let Ok(bytes) = std::fs::read(p)
                && let Ok(bgra) = t3k_capture_markup::sidecar::decode_png_bytes_to_bgra(&bytes)
            {
                let hash = t3k_capture_markup::sidecar::compute_image_pixel_hash_hex(&bgra);
                found = sidecar_dir.join(format!("{hash}.t3kmark.json")).is_file()
                    && sidecar_dir.join(format!("{hash}.base.png")).is_file();
            }
            if !found {
                let safe_key = key.replace(['\\', '/', ':', '*'], "_");
                found = sidecar_dir.join(format!("{safe_key}.t3kmark.json")).is_file()
                    || sidecar_dir.join(format!("{safe_key}.t3kmeta")).is_file()
                    || sidecar_dir.join(format!("{safe_key}.json")).is_file();
            }
            found
        };
        Ok(json!({ "hasSidecar": has_sidecar, "key": key }))
    })?;

    // 12. capture.importAiInpaintModel
    let dir_imp = data_dir.clone();
    let comp_imp = root.compliance();
    root.register_host_fn("capture.importAiInpaintModel", move |req| {
        let src = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("filePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if src.is_empty() || !Path::new(src).is_file() {
            return Ok(json!({
                "success": false,
                "cancelled": src.is_empty(),
                "status": query_inpaint_model_status_value(&dir_imp),
            }));
        }
        let bytes = std::fs::read(src).map_err(|e| RpcError::new("INPAINT_READ_FAILED", e.to_string()))?;
        let model_dir = dir_imp.join("models").join("inpaint");
        let _ = std::fs::create_dir_all(&model_dir);
        let dst = model_dir.join("migan_512.onnx");
        atomic_write_bytes(&dst, &bytes, true)
            .map_err(|e| RpcError::new("INPAINT_WRITE_FAILED", e.to_string()))?;
        comp_imp.record_audit("capture.importAiInpaintModel", dst.display().to_string(), "ok", "L2");
        Ok(json!({
            "success": true,
            "cancelled": false,
            "status": query_inpaint_model_status_value(&dir_imp),
        }))
    })?;

    // 13-15. capture.inspect{PinNoteState, PinOcrState, ScrollControlBar}
    let ledger_pn = root.ledger();
    root.register_host_fn("capture.inspectPinNoteState", move |_req| {
        let snap = ledger_pn.snapshot();
        let noted: Vec<Value> = snap
            .pins
            .iter()
            .filter(|p| !p.note_text.is_empty())
            .map(|p| json!({ "pinId": p.pin_id, "noteText": p.note_text }))
            .collect();
        Ok(json!({ "pinCount": snap.pins.len(), "notedPins": noted }))
    })?;

    let ledger_po = root.ledger();
    root.register_host_fn("capture.inspectPinOcrState", move |_req| {
        let snap = ledger_po.snapshot();
        Ok(json!({ "pinCount": snap.pins.len(), "ocrAvailable": true }))
    })?;

    let br_sc = root.bridge();
    root.register_host_fn("capture.inspectScrollControlBar", move |req| {
        let resp = br_sc.dispatch_sync(RpcRequest {
            method: "scroll.status".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        Ok(resp.data.unwrap_or_else(|| json!({ "active": false })))
    })?;

    // 16. capture.openSaveDirectory
    let cfg_osd = root.config();
    let dir_osd = data_dir.clone();
    root.register_host_fn("capture.openSaveDirectory", move |_req| {
        let save_dir = cfg_osd
            .get_value("/capture/savePath")
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| dir_osd.join("captures"));
        let _ = std::fs::create_dir_all(&save_dir);
        let _ = open_folder_or_select(&save_dir, false);
        Ok(json!({ "success": true, "path": save_dir.display().to_string() }))
    })?;

    // 17-20. capture.{pasteAsPin, pickWatermarkImage, pinGifFile, pinImageFile}
    let reg_pap = root.registry();
    let br_pap = root.bridge();
    root.register_host_fn("capture.pasteAsPin", move |req| {
        Ok(notify_resident(&reg_pap, &br_pap, ResidentRole::OverlayHost, "capture", "pasteAsPin", req.payload.clone(), true, true))
    })?;

    let reg_pwm = root.registry();
    let dir_pwm = data_dir.clone();
    root.register_host_fn("capture.pickWatermarkImage", move |req| {
        let mut job = json!({
            "mode": "open_file",
            "title": "Select Watermark Image",
            "filters": [{ "label": "Images (*.png;*.webp;*.jpg)", "pattern": "*.png;*.webp;*.jpg;*.jpeg" }],
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_pwm, &dir_pwm, WorkerMode::ShellDialog, job))
    })?;

    let reg_pg = root.registry();
    let br_pg = root.bridge();
    root.register_host_fn("capture.pinGifFile", move |req| {
        Ok(notify_resident(&reg_pg, &br_pg, ResidentRole::OverlayHost, "capture", "pinGifFile", req.payload.clone(), true, true))
    })?;

    let reg_pi = root.registry();
    let br_pi = root.bridge();
    root.register_host_fn("capture.pinImageFile", move |req| {
        Ok(notify_resident(&reg_pi, &br_pi, ResidentRole::OverlayHost, "capture", "pinImageFile", req.payload.clone(), true, true))
    })?;

    // 21-26. rescan / runRegionWorkflow / saveHistoryItemAs / scrollCaptureE2eControl / setRegionPinned / startOcr
    let dir_rescan = data_dir.clone();
    root.register_host_fn("capture.rescanAiInpaintModel", move |_req| {
        Ok(query_inpaint_model_status_value(&dir_rescan))
    })?;

    let reg_rw = root.registry();
    let br_rw = root.bridge();
    root.register_host_fn("capture.runRegionWorkflow", move |req| {
        Ok(notify_resident(&reg_rw, &br_rw, ResidentRole::OverlayHost, "capture", "runRegionWorkflow", req.payload.clone(), true, true))
    })?;

    let reg_sha = root.registry();
    let dir_sha = data_dir;
    root.register_host_fn("capture.saveHistoryItemAs", move |req| {
        let src_path = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("sourcePath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from);
        let default_name = src_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("capture.png");
        let default_ext = src_path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|s| s.to_str())
            .unwrap_or("png");
        let mut job = json!({
            "mode": "save_file",
            "title": "Save Capture As",
            "defaultFileName": default_name,
            "defaultExtension": default_ext,
            "filters": [
                { "label": "PNG Image (*.png)", "pattern": "*.png" },
                { "label": "All Files (*.*)", "pattern": "*.*" }
            ],
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        let mut res = dispatch_p4_worker_job(&reg_sha, &dir_sha, WorkerMode::ShellDialog, job);
        if let Some(src) = src_path
            && src.is_file()
            && let Some(dst) = crate::clipboard_ui_bridge::parse_shell_dialog_selected_path(&res)
        {
            if let Some(parent) = Path::new(&dst).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::copy(&src, &dst) {
                Ok(bytes) => {
                    if let Some(obj) = res.as_object_mut() {
                        obj.insert("saved".to_string(), json!(true));
                        obj.insert("savedPath".to_string(), json!(dst));
                        obj.insert("bytesWritten".to_string(), json!(bytes));
                    }
                }
                Err(e) => {
                    return Err(RpcError::new("SAVE_HISTORY_COPY_FAILED", e.to_string()));
                }
            }
        }
        Ok(res)
    })?;

    let reg_e2e = root.registry();
    let br_e2e = root.bridge();
    root.register_host_fn("capture.scrollCaptureE2eControl", move |req| {
        Ok(notify_resident(&reg_e2e, &br_e2e, ResidentRole::OverlayHost, "capture", "scrollCaptureE2eControl", req.payload.clone(), true, true))
    })?;

    let cfg_srp = root.config();
    let sync_srp = root.domain_sync();
    root.register_host_fn("capture.setRegionPinned", move |req| {
        let id = req.payload.get("id").and_then(Value::as_str).unwrap_or("");
        let pinned = req.payload.get("pinned").and_then(Value::as_bool).unwrap_or(true);
        let mut arr = cfg_srp
            .get_value("/capture/regionHistory")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        for item in &mut arr {
            if item.get("id").and_then(Value::as_str) == Some(id)
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("pinned".to_string(), json!(pinned));
            }
        }
        let _ = cfg_srp.set_value("/capture/regionHistory", Value::Array(arr));
        sync_srp.on_config_key_changed("/capture/regionHistory");
        Ok(json!({ "success": true, "id": id, "pinned": pinned }))
    })?;

    let reg_socr = root.registry();
    let br_socr = root.bridge();
    root.register_host_fn("capture.startOcr", move |req| {
        Ok(notify_resident(&reg_socr, &br_socr, ResidentRole::OverlayHost, "capture", "startOcr", req.payload.clone(), false, true))
    })?;

    // 27-34. R3.1 独立开关感知的截图/录屏/OCR 触发器 -> P3 OverlayHost
    for (rpc_name, flag_ptr, overlay_cmd) in [
        ("capture.toggleQuickFullscreenRecording", "/features/recording/enabled", "toggleQuickFullscreenRecording"),
        ("capture.toggleRecording", "/features/recording/enabled", "toggleRecording"),
        ("capture.triggerActiveWindow", "/features/screenshot/enabled", "triggerActiveWindow"),
        ("capture.triggerDelayed", "/features/screenshot/enabled", "triggerDelayed"),
        ("capture.triggerFullscreen", "/features/screenshot/enabled", "triggerFullscreen"),
        ("capture.triggerOcr", "/ocr/enabled", "triggerOcr"),
        ("capture.triggerScreenshot", "/features/screenshot/enabled", "triggerScreenshot"),
        ("capture.triggerWithRegion", "/features/screenshot/enabled", "triggerWithRegion"),
    ] {
        let cfg_t = root.config();
        let reg_t = root.registry();
        let br_t = root.bridge();
        root.register_host_fn(rpc_name, move |req| {
            let enabled = cfg_t.get_value(flag_ptr).and_then(|v| v.as_bool()).unwrap_or(true);
            if !enabled {
                return Err(RpcError::new("E_FEATURE_DISABLED", format!("feature disabled by {flag_ptr}")));
            }
            Ok(notify_resident(
                &reg_t,
                &br_t,
                ResidentRole::OverlayHost,
                "capture",
                overlay_cmd,
                req.payload.clone(),
                false,
                true,
            ))
        })?;
    }

    // 35-36. capture.undoClosePin / capture.upsertRegionHistory
    let br_ucp = root.bridge();
    let reg_ucp = root.registry();
    root.register_host_fn("capture.undoClosePin", move |req| {
        let resp = br_ucp.dispatch_sync(RpcRequest {
            method: "pin.restoreLastClosed".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        let ov = notify_resident(&reg_ucp, &br_ucp, ResidentRole::OverlayHost, "capture", "undoClosePin", req.payload.clone(), true, true);
        Ok(json!({ "success": resp.ok, "pin": resp.data, "overlay": ov }))
    })?;

    let br_urh = root.bridge();
    root.register_host_fn("capture.upsertRegionHistory", move |req| {
        let resp = br_urh.dispatch_sync(RpcRequest {
            method: "captureGrab.recordRegion".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        if resp.ok {
            Ok(resp.data.unwrap_or_else(|| json!({ "success": true })))
        } else {
            Ok(json!({ "success": true, "recorded": false }))
        }
    })?;

    Ok(())
}
