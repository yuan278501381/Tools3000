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
    notify_resident, open_folder_or_select, open_folder_or_select_with_config,
    probe_local_path_for_quicklook, probe_local_path_nonblocking,
};

fn build_quicklook_adapter_settings(cfg: &t3k_config::ConfigStore) -> t3k_dialog::QuickLookAdapterSettings {
    let ql_canon = cfg.get_value("/quicklook").unwrap_or_else(|| json!({}));
    let ql_legacy = cfg.get_value("/quickLook").unwrap_or_else(|| json!({}));
    let ad_canon = ql_canon.get("adapters").unwrap_or(&ql_canon);
    let ad_legacy = ql_legacy.get("adapters").unwrap_or(&ql_legacy);
    let read_flag = |k: &str| -> bool {
        ad_canon
            .get(k)
            .or_else(|| ql_canon.get(k))
            .or_else(|| ad_legacy.get(k))
            .or_else(|| ql_legacy.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    t3k_dialog::QuickLookAdapterSettings {
        total_commander: read_flag("totalCommander"),
        coodesker: read_flag("coodesker"),
        one_commander: read_flag("oneCommander"),
        arke: read_flag("arke"),
        directory_opus: read_flag("directoryOpus"),
        desktop360: read_flag("desktop360"),
        file_dialog: read_flag("fileDialog"),
        xyplorer: read_flag("xyplorer"),
    }
}

fn collect_ordered_sibling_files(current_path: &Path) -> Vec<String> {
    let Some(parent) = current_path.parent() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut items: Vec<(String, String)> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        items.push((name, p.display().to_string()));
        if items.len() >= 2048 {
            break;
        }
    }
    items.sort_by(|a, b| {
        t3k_overlays::QuickLookNavigation::compare_natural_ci(&a.0, &b.0)
            .then_with(|| a.1.cmp(&b.1))
    });
    items.into_iter().map(|(_, full)| full).collect()
}

fn build_quicklook_ocr_job_payload(
    cfg: &t3k_config::ConfigStore,
    data_dir: &Path,
    image_path: &Path,
    req_payload: &Value,
) -> Value {
    let model_dir = data_dir.join("models").join("ocr").display().to_string();
    let engine = req_payload
        .get("engine")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| cfg.get_or("/ocr/engine", "auto".to_string()));
    let language = req_payload
        .get("language")
        .cloned()
        .unwrap_or_else(|| json!(cfg.get_or("/ocr/language", "auto".to_string())));
    let model_tier = req_payload
        .get("modelTier")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| cfg.get_or("/ocr/modelTier", "mobile".to_string()));
    let compute_backend = req_payload
        .get("computeBackend")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| cfg.get_or("/ocr/computeBackend", "auto".to_string()));
    let safe_cpu_mode = req_payload
        .get("safeCpuMode")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| cfg.get_or("/ocr/safeCpuMode", false));
    let script_mode = req_payload
        .get("scriptMode")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| cfg.get_or("/ocr/scriptMode", "auto".to_string()));
    json!({
        "imagePath": image_path.display().to_string(),
        "modelDir": model_dir,
        "engine": engine,
        "language": language,
        "modelTier": model_tier,
        "computeBackend": compute_backend,
        "safeCpuMode": safe_cpu_mode,
        "scriptMode": script_mode,
    })
}

fn is_rich_preview_extension(ext: &str) -> bool {
    matches!(
        ext,
        "lnk"
            | "dwg"
            | "dwt"
            | "dws"
            | "dwf"
            | "dwfx"
            | "dxf"
            | "psd"
            | "psb"
            | "svg"
            | "ai"
            | "eps"
            | "cdr"
            | "stl"
            | "obj"
            | "zip"
            | "jar"
            | "apk"
            | "whl"
            | "nupkg"
            | "vsix"
            | "xpi"
            | "epub"
            | "tar"
            | "tgz"
            | "gz"
            | "7z"
            | "rar"
            | "ttf"
            | "otf"
            | "ttc"
            | "woff"
            | "woff2"
    )
}

fn normalize_flat_inspect_payload(obj: &mut serde_json::Map<String, Value>, path: &Path) {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    obj.entry("success".to_string()).or_insert_with(|| json!(true));
    obj.entry("exists".to_string()).or_insert_with(|| json!(false));
    obj.entry("path".to_string())
        .or_insert_with(|| json!(path.display().to_string()));
    obj.entry("name".to_string()).or_insert_with(|| json!(name));
    obj.entry("extension".to_string()).or_insert_with(|| json!(ext));
    obj.entry("type".to_string()).or_insert_with(|| json!("binary"));
    obj.entry("isDirectory".to_string()).or_insert_with(|| json!(false));
    obj.entry("size".to_string()).or_insert_with(|| json!(0));
    obj.entry("formattedSize".to_string())
        .or_insert_with(|| json!("-"));
    obj.entry("modified".to_string()).or_insert_with(|| json!("-"));
    obj.entry("dataUri".to_string()).or_insert_with(|| json!(""));
    obj.entry("imageWidth".to_string()).or_insert_with(|| json!(0));
    obj.entry("imageHeight".to_string()).or_insert_with(|| json!(0));
    obj.entry("designMeta".to_string()).or_insert_with(|| json!(""));
    obj.entry("designFallback".to_string()).or_insert_with(|| json!(false));
    obj.entry("dxfData".to_string()).or_insert(Value::Null);
    obj.entry("meshData".to_string()).or_insert(Value::Null);
    obj.entry("archiveData".to_string()).or_insert(Value::Null);
    obj.entry("fontData".to_string()).or_insert(Value::Null);
    obj.entry("lnkInfo".to_string()).or_insert(Value::Null);
    obj.entry("error".to_string()).or_insert_with(|| json!(""));
}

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

    // 1. quicklook.copyImage（读取 PNG 位图写入 PNG+CF_DIB，非 PNG 图片写 CF_HDROP 绝不降级成路径文本）
    let coord_qlc = root.coordinator();
    root.register_host_fn("quicklook.copyImage", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let bytes = std::fs::read(&p)
            .map_err(|e| RpcError::new("QUICKLOOK_COPY_FAILED", e.to_string()))?;
        let copied_img = if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
            crate::clipboard_win32::write_image_png_to_os_clipboard(coord_qlc.clipboard_mgr(), &bytes)
        } else {
            false
        };
        if !copied_img {
            let ok = crate::clipboard_win32::write_files_to_os_clipboard(
                coord_qlc.clipboard_mgr(),
                &[p.display().to_string()],
            );
            if !ok {
                copy_unicode_text_safely(&p.display().to_string())
                    .map_err(|e| RpcError::new("QUICKLOOK_COPY_FAILED", e))?;
            }
        }
        Ok(json!({ "success": true, "path": p.display().to_string(), "copiedAsImage": copied_img }))
    })?;

    // 2. quicklook.extractArchive -> P4 WorkerMode::RichPreview (支持 ZIP/7z/RAR/TAR/TAR.GZ，保持 office_pdf 兼容)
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
        let entry_path = req
            .payload
            .get("entryPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut res = dispatch_p4_worker_job(
            &reg_ea,
            &dir_ea,
            WorkerMode::RichPreview,
            json!({
                "action": "extract_archive",
                "path": p.display().to_string(),
                "outputDir": out_dir.display().to_string(),
                "entryPath": entry_path,
                "traceId": req.trace_id,
            }),
        );
        if let Some(obj) = res.as_object_mut() {
            let ext_cloned = obj.get("extractResult").cloned();
            if let Some(Value::Object(er)) = ext_cloned {
                if let Some(v) = er.get("outputDir") {
                    obj.insert("outputDir".to_string(), v.clone());
                }
                if let Some(v) = er.get("extractedFiles") {
                    if let Some(first) = v.as_array().and_then(|a| a.first()) {
                        obj.entry("extractedFile".to_string())
                            .or_insert_with(|| first.clone());
                    }
                    obj.insert("extractedFiles".to_string(), v.clone());
                }
                for key in ["extractedCount", "format", "skippedEncrypted", "rejectedEntries"] {
                    if let Some(v) = er.get(key) {
                        obj.entry(key.to_string()).or_insert_with(|| v.clone());
                    }
                }
            }
            obj.entry("outputDir".to_string())
                .or_insert_with(|| json!(out_dir.display().to_string()));
        }
        Ok(res)
    })?;

    // 3. quicklook.inspect -> RichPreview(CAD/设计/3D/压缩包/字体/LNK) + quicklook.preview（顶层扁平对齐 GPUI）
    let br_ins = root.bridge();
    let reg_ins = root.registry();
    let dir_ins = data_dir.clone();
    let cfg_ins = root.config();
    root.register_host_fn("quicklook.inspect", move |req| {
        let mut raw_owned = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if raw_owned.is_none() {
            let sel_provider = t3k_dialog::QuickLookSelectionProvider::new();
            sel_provider.set_settings(build_quicklook_adapter_settings(&cfg_ins));
            let sel = sel_provider.resolve_selected_file_for_foreground();
            if sel.status == t3k_dialog::QuickLookResolveStatus::MatchedFile
                && !sel.file_path.trim().is_empty()
            {
                raw_owned = Some(sel.file_path);
            }
        }
        let raw = raw_owned.ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_for_quicklook(&raw)?;
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        if is_rich_preview_extension(&ext) {
            let mut rich_res = dispatch_p4_worker_job(
                &reg_ins,
                &dir_ins,
                WorkerMode::RichPreview,
                json!({
                    "action": "inspect",
                    "path": p.display().to_string(),
                    "traceId": req.trace_id,
                }),
            );
            if rich_res.get("exists").is_some()
                && let Some(obj) = rich_res.as_object_mut()
            {
                normalize_flat_inspect_payload(obj, &p);
                return Ok(rich_res);
            }
        }

        let resp = br_ins.dispatch_sync(RpcRequest {
            method: "quicklook.preview".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": p.display().to_string() }),
        });
        let mut flat_obj = match resp.data {
            Some(Value::Object(m)) => m,
            _ => serde_json::Map::new(),
        };
        normalize_flat_inspect_payload(&mut flat_obj, &p);
        Ok(Value::Object(flat_obj))
    })?;

    // 4. quicklook.ocrImage -> P4 WorkerMode::Ocr（完整透传 engine/language/modelTier/computeBackend/safeCpuMode/scriptMode）
    let reg_ocr = root.registry();
    let dir_ocr = data_dir.clone();
    let cfg_ocr = root.config();
    root.register_host_fn("quicklook.ocrImage", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("imagePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let job = build_quicklook_ocr_job_payload(&cfg_ocr, &dir_ocr, &p, &req.payload);
        Ok(dispatch_p4_worker_job(
            &reg_ocr,
            &dir_ocr,
            WorkerMode::Ocr,
            job,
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

    let cfg_sif = root.config();
    root.register_host_fn("quicklook.showInFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let is_file = Path::new(&p).is_file();
        open_folder_or_select_with_config(Some(&cfg_sif), &p, is_file)
            .map_err(|e| RpcError::new("SHOW_IN_FOLDER_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let cfg_ss = root.config();
    root.register_host_fn("quicklook.stateSync", move |req| {
        let visible = req.payload.get("visible").and_then(Value::as_bool).unwrap_or(false);
        let _ = cfg_ss.set_value("/quicklook/runtimeVisible", json!(visible));
        let _ = cfg_ss.set_value("/quickLook/runtimeVisible", json!(visible));
        Ok(json!({ "success": true, "visible": visible }))
    })?;

    let br_step = root.bridge();
    root.register_host_fn("quicklook.stepSibling", move |req| {
        let delta = req.payload.get("delta").and_then(Value::as_i64).unwrap_or(1) as i32;
        let current_raw = req
            .payload
            .get("currentPath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let mut forward = if req.payload.is_object() {
            req.payload.clone()
        } else {
            json!({})
        };
        let has_ordered = forward
            .get("orderedPaths")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if !has_ordered && !current_raw.is_empty() {
            let p = Path::new(&current_raw);
            let ordered = collect_ordered_sibling_files(p);
            if let Some(obj) = forward.as_object_mut() {
                obj.insert("orderedPaths".to_string(), json!(ordered));
                obj.insert("currentPath".to_string(), json!(current_raw));
                obj.insert("delta".to_string(), json!(delta));
            }
        }
        let resp = br_step.dispatch_sync(RpcRequest {
            method: "quicklook.stepOrderedSibling".to_string(),
            trace_id: req.trace_id.clone(),
            payload: forward,
        });
        if resp.ok {
            let mut out = resp.data.unwrap_or_else(|| json!({}));
            if let Some(obj) = out.as_object_mut() {
                obj.entry("success".to_string()).or_insert_with(|| json!(true));
                if !current_raw.is_empty() {
                    obj.entry("currentPath".to_string())
                        .or_insert_with(|| json!(current_raw));
                }
                obj.entry("delta".to_string()).or_insert_with(|| json!(delta));
            }
            Ok(out)
        } else {
            Ok(json!({ "success": false, "nextPath": Value::Null, "error": resp.error.map(|e| e.message) }))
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
    let ns_upd = root.namespace().clone();
    root.register_host_fn("quicklook.updateSettings", move |req| {
        let mut resp = patch_domain_object(&comp_upd, &cfg_upd, &sync_upd, "/quicklook", &req.payload)?;
        // 兼容同步旧 `/quickLook` 节点，确保新旧路径读端一致
        if let Some(canon_val) = cfg_upd.get_value("/quicklook") {
            let _ = cfg_upd.set_value("/quickLook", canon_val);
        }
        // 同时兼容顶层 `contextMenuPreview` 与嵌套 `/adapters/contextMenuPreview`
        let ctx_preview_req = req
            .payload
            .get("contextMenuPreview")
            .and_then(Value::as_bool)
            .or_else(|| {
                req.payload
                    .pointer("/adapters/contextMenuPreview")
                    .and_then(Value::as_bool)
            });
        if let Some(enabled) = ctx_preview_req {
            let _ = cfg_upd.set_value("/quicklook/contextMenuPreview", json!(enabled));
            let _ = cfg_upd.set_value("/quicklook/adapters/contextMenuPreview", json!(enabled));
            let _ = cfg_upd.set_value("/quickLook/contextMenuPreview", json!(enabled));
            let _ = cfg_upd.set_value("/quickLook/adapters/contextMenuPreview", json!(enabled));
            let _ = cfg_upd.set_value("/general/shellMenu/quickLookPreview", json!(enabled));
            sync_upd.on_config_key_changed("/quicklook/contextMenuPreview");
            let dry_run = req
                .payload
                .get("dryRunForTest")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Ok(report) = super::shell_menu_ops::sync_shell_integration_from_config(
                &cfg_upd,
                &ns_upd.prefix,
                dry_run,
            ) && let Some(obj) = resp.as_object_mut()
            {
                obj.insert("contextMenuPreview".to_string(), json!(enabled));
                obj.insert("shellSync".to_string(), json!(report));
            }
        }
        Ok(resp)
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

    #[test]
    fn quicklook_adapter_settings_reads_config_store_flags() {
        let cfg = t3k_config::ConfigStore::new();
        let _ = cfg.set_value(
            "/quickLook",
            json!({
                "adapters": {
                    "totalCommander": false,
                    "coodesker": false,
                    "oneCommander": true,
                    "arke": false,
                    "directoryOpus": false,
                    "desktop360": false,
                    "fileDialog": true,
                    "xyplorer": false,
                }
            }),
        );
        let s = build_quicklook_adapter_settings(&cfg);
        assert!(!s.total_commander);
        assert!(!s.coodesker);
        assert!(s.one_commander);
        assert!(!s.arke);
        assert!(!s.directory_opus);
        assert!(!s.desktop360);
        assert!(s.file_dialog);
        assert!(!s.xyplorer);
    }

    #[test]
    fn quicklook_context_menu_preview_adapter_roundtrips_with_shell_integration() {
        let root = crate::settings_compat_rpc::tests::make_test_root("QlCtxPreview");
        let upd = root.dispatch_rpc(RpcRequest {
            method: "quicklook.updateSettings".to_string(),
            trace_id: "ql-ctx-1".to_string(),
            payload: json!({
                "adapters": { "contextMenuPreview": true },
                "dryRunForTest": true,
            }),
        });
        assert!(upd.ok);
        let udata = upd.data.unwrap();
        assert_eq!(udata["contextMenuPreview"], json!(true));
        assert!(udata["shellSync"].is_object());
        assert_eq!(
            root.config().get_value("/general/shellMenu/quickLookPreview"),
            Some(json!(true))
        );

        let get_res = root.dispatch_rpc(RpcRequest {
            method: "quicklook.getSettings".to_string(),
            trace_id: "ql-ctx-2".to_string(),
            payload: json!({}),
        });
        assert!(get_res.ok);
        assert_eq!(
            get_res.data.unwrap().pointer("/adapters/contextMenuPreview"),
            Some(&json!(true))
        );
    }

    #[test]
    fn quicklook_step_sibling_auto_scans_directory_and_ocr_image_forwards_full_config() {
        let root = crate::settings_compat_rpc::tests::make_test_root("QlStepSiblingOcr");
        let dir = std::env::temp_dir().join(format!("t3k_ql_sib_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f1 = dir.join("img2.png");
        let f2 = dir.join("img10.png");
        let f3 = dir.join("img20.png");
        std::fs::write(&f1, b"a").unwrap();
        std::fs::write(&f2, b"b").unwrap();
        std::fs::write(&f3, b"c").unwrap();

        let next_resp = root.dispatch_rpc(RpcRequest {
            method: "quicklook.stepSibling".to_string(),
            trace_id: "ql-step-1".to_string(),
            payload: json!({ "path": f1.display().to_string(), "delta": 1 }),
        });
        assert!(next_resp.ok);
        let nd = next_resp.data.unwrap();
        assert_eq!(nd["nextPath"], json!(f2.display().to_string()));

        let prev_resp = root.dispatch_rpc(RpcRequest {
            method: "quicklook.stepSibling".to_string(),
            trace_id: "ql-step-2".to_string(),
            payload: json!({ "path": f1.display().to_string(), "delta": -1 }),
        });
        assert!(prev_resp.ok);
        assert_eq!(prev_resp.data.unwrap()["nextPath"], json!(f3.display().to_string()));

        let cfg = root.config();
        let _ = cfg.set_value(
            "/ocr",
            json!({
                "engine": "windows",
                "language": "ja",
                "modelTier": "server",
                "computeBackend": "cpu",
                "safeCpuMode": true,
                "scriptMode": "japanese"
            }),
        );
        let job = build_quicklook_ocr_job_payload(&cfg, &dir, &f1, &json!({}));
        assert_eq!(job["engine"], json!("windows"));
        assert_eq!(job["language"], json!("ja"));
        assert_eq!(job["modelTier"], json!("server"));
        assert_eq!(job["computeBackend"], json!("cpu"));
        assert_eq!(job["safeCpuMode"], json!(true));
        assert_eq!(job["scriptMode"], json!("japanese"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
