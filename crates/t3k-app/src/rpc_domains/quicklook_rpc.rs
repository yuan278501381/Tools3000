//! `quicklook.*` 20 条缺失路由补齐（Office/PDF 委托 P4 `office-pdf`，视频探测委托 `media-probe`）。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::settings_compat_rpc::patch_domain_object;

use super::{
    copy_unicode_text_safely, dispatch_p4_worker_job, encode_base64_bytes, monotonic_now_ms,
    notify_resident, open_folder_or_select, probe_local_path_nonblocking,
};

fn enrich_quicklook_page_render_result(res: &mut Value, fallback_img: &Path, input_pdf: &Path) {
    let img_path = res
        .get("renderedImagePath")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| fallback_img.is_file().then(|| fallback_img.to_path_buf()));

    let mut data_uri = None;
    if let Some(ref p) = img_path
        && let Ok(bytes) = std::fs::read(p)
        && !bytes.is_empty()
    {
        data_uri = Some(format!("data:image/png;base64,{}", encode_base64_bytes(&bytes)));
        let _ = std::fs::remove_file(p);
    }

    if let Some(obj) = res.as_object_mut() {
        let total = obj.get("pageCount").and_then(Value::as_u64).unwrap_or(0);
        obj.entry("totalPageCount".to_string()).or_insert_with(|| json!(total));
        obj.entry("pdfPath".to_string())
            .or_insert_with(|| json!(input_pdf.display().to_string()));
        if let Some(uri) = data_uri {
            obj.insert("pageDataUri".to_string(), json!(uri));
            obj.entry("firstPageDataUri".to_string())
                .or_insert_with(|| json!(uri));
        }
    }
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 1. quicklook.copyImage
    root.register_host_fn("quicklook.copyImage", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        copy_unicode_text_safely(&p.display().to_string())
            .map_err(|e| RpcError::new("QUICKLOOK_COPY_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    // 2. quicklook.extractArchive -> P4 office-pdf / safe zip extract guard
    let reg_ea = root.registry();
    let dir_ea = data_dir.clone();
    root.register_host_fn("quicklook.extractArchive", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let out_dir = req
            .payload
            .get("targetDir")
            .or_else(|| req.payload.get("outputDir"))
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("archive");
                dir_ea.join("tmp").join(format!("extract_{stem}_{}", monotonic_now_ms()))
            });
        Ok(dispatch_p4_worker_job(
            &reg_ea,
            &dir_ea,
            WorkerMode::OfficePdf,
            json!({
                "action": "extract_archive",
                "inputPath": p.display().to_string(),
                "outputDir": out_dir.display().to_string(),
            }),
        ))
    })?;

    // 3. quicklook.inspect
    let br_ins = root.bridge();
    root.register_host_fn("quicklook.inspect", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let resp = br_ins.dispatch_sync(RpcRequest {
            method: "quicklook.preview".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": p.display().to_string() }),
        });
        let meta = std::fs::metadata(&p).ok();
        Ok(json!({
            "success": true,
            "path": p.display().to_string(),
            "sizeBytes": meta.as_ref().map(|m| m.len()).unwrap_or(0),
            "isDir": meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
            "preview": resp.data,
        }))
    })?;

    // 4. quicklook.ocrImage -> P4 WorkerMode::Ocr
    let reg_ocr = root.registry();
    let dir_ocr = data_dir.clone();
    root.register_host_fn("quicklook.ocrImage", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Ok(dispatch_p4_worker_job(
            &reg_ocr,
            &dir_ocr,
            WorkerMode::Ocr,
            json!({ "imagePath": p.display().to_string() }),
        ))
    })?;

    // 5-6. quicklook.open / quicklook.openWith
    root.register_host_fn("quicklook.open", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("QUICKLOOK_OPEN_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let reg_ow = root.registry();
    let dir_ow = data_dir.clone();
    root.register_host_fn("quicklook.openWith", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        if req.payload.get("dryRunForTest").and_then(Value::as_bool).unwrap_or(false) {
            return Ok(dispatch_p4_worker_job(
                &reg_ow,
                &dir_ow,
                WorkerMode::ShellMenu,
                json!({ "action": "context_menu", "path": p.display().to_string(), "dryRunForTest": true }),
            ));
        }
        Command::new("rundll32.exe")
            .args(["shell32.dll,OpenAs_RunDLL", &p.display().to_string()])
            .spawn()
            .map_err(|e| RpcError::new("OPEN_WITH_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    // 7. quicklook.previewFile -> P2 GpuiHost + quicklook.preview
    let br_pf = root.bridge();
    let reg_pf = root.registry();
    root.register_host_fn("quicklook.previewFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !raw.is_empty() {
            let _ = probe_local_path_nonblocking(&raw)?;
        }
        let prev = br_pf.dispatch_sync(RpcRequest {
            method: "quicklook.preview".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        let ui = notify_resident(
            &reg_pf,
            &br_pf,
            ResidentRole::GpuiHost,
            "quicklook",
            "previewFile",
            req.payload.clone(),
            false,
            true,
        );
        Ok(json!({ "success": true, "preview": prev.data, "ui": ui }))
    })?;

    // 8-10. quicklook.{probeVideo, renderOfficePdf, renderPdfPage} -> P4 Workers
    let reg_pv = root.registry();
    let dir_pv = data_dir.clone();
    root.register_host_fn("quicklook.probeVideo", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Ok(dispatch_p4_worker_job(
            &reg_pv,
            &dir_pv,
            WorkerMode::MediaProbe,
            json!({ "inputPath": p.display().to_string() }),
        ))
    })?;

    let reg_rop = root.registry();
    let dir_rop = data_dir.clone();
    root.register_host_fn("quicklook.renderOfficePdf", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let page = req.payload.get("pageIndex").and_then(Value::as_u64).unwrap_or(0);
        let tmp_dir = dir_rop.join("tmp");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let img_out = tmp_dir.join(format!("ql_{}_{}_{}.png", std::process::id(), page, monotonic_now_ms()));
        let mut res = dispatch_p4_worker_job(
            &reg_rop,
            &dir_rop,
            WorkerMode::OfficePdf,
            json!({
                "action": "render_page",
                "inputPath": p.display().to_string(),
                "outputImagePath": img_out.display().to_string(),
                "pageIndex": page,
            }),
        );
        enrich_quicklook_page_render_result(&mut res, &img_out, &p);
        Ok(res)
    })?;

    let reg_rpp = root.registry();
    let dir_rpp = data_dir;
    root.register_host_fn("quicklook.renderPdfPage", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let page = req.payload.get("pageIndex").and_then(Value::as_u64).unwrap_or(0);
        let tmp_dir = dir_rpp.join("tmp");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let img_out = tmp_dir.join(format!("ql_{}_{}_{}.png", std::process::id(), page, monotonic_now_ms()));
        let mut res = dispatch_p4_worker_job(
            &reg_rpp,
            &dir_rpp,
            WorkerMode::OfficePdf,
            json!({
                "action": "render_page",
                "inputPath": p.display().to_string(),
                "outputImagePath": img_out.display().to_string(),
                "pageIndex": page,
            }),
        );
        enrich_quicklook_page_render_result(&mut res, &img_out, &p);
        Ok(res)
    })?;

    // 11-20. Office view mode / folder / state sync / sibling / rect / settings / video
    let reg_ovm = root.registry();
    let br_ovm = root.bridge();
    root.register_host_fn("quicklook.setOfficeViewModeForHwnd", move |req| {
        Ok(notify_resident(
            &reg_ovm,
            &br_ovm,
            ResidentRole::OverlayHost,
            "quicklook",
            "setOfficeViewModeForHwnd",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    root.register_host_fn("quicklook.showInFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let is_file = Path::new(&p).is_file();
        open_folder_or_select(&p, is_file).map_err(|e| RpcError::new("SHOW_IN_FOLDER_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let cfg_ss = root.config();
    root.register_host_fn("quicklook.stateSync", move |req| {
        let visible = req.payload.get("visible").and_then(Value::as_bool).unwrap_or(false);
        let _ = cfg_ss.set_value("/quickLook/runtimeVisible", json!(visible));
        Ok(json!({ "success": true, "visible": visible }))
    })?;

    let br_step = root.bridge();
    root.register_host_fn("quicklook.stepSibling", move |req| {
        let resp = br_step.dispatch_sync(RpcRequest {
            method: "quicklook.stepOrderedSibling".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        if resp.ok {
            Ok(resp.data.unwrap_or_else(|| json!({ "success": true })))
        } else {
            Ok(json!({ "success": false, "error": resp.error.map(|e| e.message) }))
        }
    })?;

    let reg_rect = root.registry();
    let br_rect = root.bridge();
    root.register_host_fn("quicklook.syncNativeHostRect", move |req| {
        Ok(notify_resident(
            &reg_rect,
            &br_rect,
            ResidentRole::OverlayHost,
            "quicklook",
            "syncNativeHostRect",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    let reg_sss = root.registry();
    let br_sss = root.bridge();
    root.register_host_fn("quicklook.syncSearchState", move |req| {
        Ok(notify_resident(
            &reg_sss,
            &br_sss,
            ResidentRole::GpuiHost,
            "quicklook",
            "syncSearchState",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let comp_upd = root.compliance();
    root.register_host_fn("quicklook.updateSettings", move |req| {
        patch_domain_object(&comp_upd, &cfg_upd, &sync_upd, "/quickLook", &req.payload)
    })?;

    let reg_vc = root.registry();
    let br_vc = root.bridge();
    root.register_host_fn("quicklook.videoControl", move |req| {
        Ok(notify_resident(
            &reg_vc,
            &br_vc,
            ResidentRole::OverlayHost,
            "quicklook",
            "videoControl",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    let reg_vs = root.registry();
    let br_vs = root.bridge();
    root.register_host_fn("quicklook.videoStart", move |req| {
        Ok(notify_resident(
            &reg_vs,
            &br_vs,
            ResidentRole::OverlayHost,
            "quicklook",
            "videoStart",
            req.payload.clone(),
            true,
            true,
        ))
    })?;

    let cfg_vst = root.config();
    let reg_vst = root.registry();
    root.register_host_fn("quicklook.videoState", move |req| {
        if reg_vst.resident_pid(ResidentRole::OverlayHost).is_some()
            && let Ok(mut live) = reg_vst.request_resident_rpc(
                ResidentRole::OverlayHost,
                "quicklook",
                "videoState",
                req.payload.clone(),
                1500,
            )
        {
            if let Some(obj) = live.as_object_mut() {
                obj.entry("source".to_string())
                    .or_insert_with(|| json!("overlay_host_rpc"));
            }
            return Ok(live);
        }
        let playing = cfg_vst
            .get_value("/quickLook/videoPlaying")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(json!({
            "playing": playing,
            "positionMs": 0,
            "durationMs": 0,
            "muted": false,
            "source": "host_fallback",
        }))
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enrich_quicklook_page_render_result_emits_data_uri_and_cleans_temp_file() {
        let dir = std::env::temp_dir().join(format!("t3k_ql_uri_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("page0.png");
        let pdf = dir.join("sample.pdf");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nFAKEPNG").unwrap();
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();

        let mut val = json!({
            "success": true,
            "pageCount": 4,
            "renderedImagePath": png.display().to_string(),
        });
        enrich_quicklook_page_render_result(&mut val, &png, &pdf);
        assert_eq!(val["totalPageCount"], json!(4));
        assert_eq!(val["pdfPath"], json!(pdf.display().to_string()));
        assert!(val["pageDataUri"].as_str().unwrap_or("").starts_with("data:image/png;base64,"));
        assert_eq!(val["firstPageDataUri"], val["pageDataUri"]);
        assert!(!png.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
