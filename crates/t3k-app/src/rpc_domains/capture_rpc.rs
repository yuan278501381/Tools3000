//! `capture.*` 36 条缺失路由补齐（P1 0 GPU，视觉交互委托 P3 `OverlayHost`，重型任务委托 P4 `Worker`）。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};
use t3k_capture_grab::history::REGION_HISTORY_ITEMS_CONFIG_KEY;
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_ocr::{OcrImage, OcrPixelFormat, detect_barcodes};
use t3k_system::fs_atomic::atomic_write_bytes;

use crate::composition::HostCompositionRoot;
use crate::http_client::DownloadCancelToken;
use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::settings_compat_rpc::query_inpaint_model_status_value;

use super::ocr_models_mgr::is_complete_onnx_model_proto;
use super::resilient_downloader::{
    MirrorEndpoint, MirrorRegion, ResilientDownloadOptions, atomic_move_part_to_dest,
    download_to_part_file, extract_url_host,
};
use super::{
    check_airgap, check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    notify_resident, open_folder_or_select, probe_local_path_nonblocking,
};

pub const INPAINT_MODEL_CANONICAL_FILE: &str = "migan_pipeline_v2.onnx";
pub const INPAINT_MODEL_EXPECTED_BYTES: u64 = 28_079_181;
pub const INPAINT_MODEL_MIN_VALID_BYTES: u64 = 10_000_000;
const INPAINT_MODEL_MAX_BYTES: u64 = 80 * 1024 * 1024;
const INPAINT_DL_USER_AGENT: &str = "Tools3000/1.7 (InpaintModelDownloader)";

pub const INPAINT_BUILTIN_MIRRORS: &[(&str, MirrorRegion, &str)] = &[
    (
        "https://hf-mirror.com/andraniksargsyan/migan/resolve/main/migan_pipeline_v2.onnx",
        MirrorRegion::China,
        "HF-Mirror CN",
    ),
    (
        "https://huggingface.co/andraniksargsyan/migan/resolve/main/migan_pipeline_v2.onnx",
        MirrorRegion::Global,
        "HuggingFace Global",
    ),
];

#[derive(Debug, Clone, Default)]
pub struct InpaintDownloadRuntimeState {
    pub downloading: bool,
    pub progress_percent: i64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub active_mirror_host: String,
    pub mirror_index: i64,
    pub mirror_total: i64,
    pub phase: String,
    pub error: String,
}

pub struct InpaintDownloadManager {
    state: Mutex<InpaintDownloadRuntimeState>,
    cancel_token: Arc<DownloadCancelToken>,
}

impl InpaintDownloadManager {
    pub fn global() -> &'static Self {
        static INST: OnceLock<InpaintDownloadManager> = OnceLock::new();
        INST.get_or_init(|| Self {
            state: Mutex::new(InpaintDownloadRuntimeState::default()),
            cancel_token: DownloadCancelToken::new(),
        })
    }

    pub fn snapshot(&self) -> InpaintDownloadRuntimeState {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn clear_error_if_idle(&self) {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if !st.downloading {
            st.error.clear();
        }
    }

    pub fn cancel(&self) -> bool {
        self.cancel_token.cancel();
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let was_dl = st.downloading;
        st.downloading = false;
        st.speed_bytes_per_sec = 0;
        st.phase.clear();
        st.error.clear();
        was_dl
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_download(
        &'static self,
        data_dir: PathBuf,
        custom_url: Option<String>,
        expected_sha256: Option<String>,
        proxy_url: Option<String>,
        sync_blocking: bool,
    ) -> Result<(), String> {
        let mirrors_initial: Vec<MirrorEndpoint> = if let Some(u) = custom_url {
            let low = u.to_ascii_lowercase();
            let reg = if low.contains("hf-mirror.com") || low.contains("modelscope.cn") {
                MirrorRegion::China
            } else if low.contains("huggingface.co") || low.contains("github.com") {
                MirrorRegion::Global
            } else {
                MirrorRegion::Auto
            };
            vec![MirrorEndpoint::new(u, reg, "custom")]
        } else {
            INPAINT_BUILTIN_MIRRORS
                .iter()
                .map(|(url, region, label)| MirrorEndpoint::new(*url, *region, *label))
                .collect()
        };
        let is_custom = mirrors_initial.len() == 1 && mirrors_initial[0].label == "custom";
        let min_valid_bytes = if is_custom { 16 } else { INPAINT_MODEL_MIN_VALID_BYTES };

        {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if st.downloading {
                return Ok(());
            }
            self.cancel_token.reset();
            *st = InpaintDownloadRuntimeState {
                downloading: true,
                progress_percent: 0,
                downloaded_bytes: 0,
                total_bytes: INPAINT_MODEL_EXPECTED_BYTES,
                speed_bytes_per_sec: 0,
                active_mirror_host: String::new(),
                mirror_index: 0,
                mirror_total: mirrors_initial.len() as i64,
                phase: "probing".to_string(),
                error: String::new(),
            };
        }

        let work = move || -> Result<(), String> {
            let model_dir = data_dir.join("models").join("inpaint");
            let _ = std::fs::create_dir_all(&model_dir);
            let dest_path = model_dir.join(INPAINT_MODEL_CANONICAL_FILE);
            let part_path = model_dir.join(format!("{INPAINT_MODEL_CANONICAL_FILE}.part"));

            let mut mirrors = mirrors_initial;
            let mut last_err = "all inpaint mirrors failed".to_string();
            let mut ok = false;

            while !mirrors.is_empty() {
                if self.cancel_token.is_cancelled() {
                    return Err("cancelled".to_string());
                }
                let dl_opts = ResilientDownloadOptions {
                    user_agent: INPAINT_DL_USER_AGENT.to_string(),
                    proxy_url: proxy_url.clone(),
                    max_file_bytes: INPAINT_MODEL_MAX_BYTES,
                    expected_file_bytes: INPAINT_MODEL_EXPECTED_BYTES,
                    ..Default::default()
                };

                let outcome = download_to_part_file(
                    &mirrors,
                    &part_path,
                    &dl_opts,
                    Some(&self.cancel_token),
                    |prog| {
                        let total_len = if prog.file_total_bytes >= min_valid_bytes {
                            prog.file_total_bytes
                        } else {
                            INPAINT_MODEL_EXPECTED_BYTES.max(prog.file_bytes_downloaded)
                        };
                        let pct = if total_len > 0 {
                            ((prog.file_bytes_downloaded as f64 / total_len as f64) * 100.0)
                                .round()
                                .clamp(0.0, 99.0) as i64
                        } else {
                            0
                        };
                        if let Ok(mut st) = self.state.try_lock() {
                            st.downloaded_bytes = prog.file_bytes_downloaded;
                            st.total_bytes = total_len;
                            st.progress_percent = pct;
                            st.speed_bytes_per_sec = prog.speed_bytes_per_sec.max(0.0) as u64;
                            st.phase = prog.phase.clone();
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

                let verified = if let Some(ref exp_sha) = expected_sha256 {
                    let actual_sha = t3k_update::compute_file_sha256_hex(&part_path)
                        .unwrap_or_default();
                    if !actual_sha.eq_ignore_ascii_case(exp_sha.trim()) {
                        last_err = format!("sha256_mismatch: expected {exp_sha}, got {actual_sha}");
                        false
                    } else {
                        true
                    }
                } else {
                    match std::fs::read(&part_path) {
                        Ok(bytes) if is_complete_onnx_model_proto(&bytes, min_valid_bytes as usize) => {
                            true
                        }
                        Ok(_) => {
                            last_err = "ONNX ModelProto integrity verification failed".to_string();
                            false
                        }
                        Err(e) => {
                            last_err = format!("read part failed: {e}");
                            false
                        }
                    }
                };

                if !verified {
                    t3k_warn!(
                        "[WARN] AI Inpaint 模型校验失败，剔除坏源重试: mirror={}, err={}",
                        outcome.active_mirror_host,
                        last_err
                    );
                    let _ = std::fs::remove_file(&part_path);
                    let bad_host = outcome.active_mirror_host;
                    let prev_len = mirrors.len();
                    mirrors.retain(|m| extract_url_host(&m.url) != bad_host);
                    if mirrors.len() == prev_len {
                        break;
                    }
                    continue;
                }

                atomic_move_part_to_dest(&part_path, &dest_path)?;
                ok = true;
                break;
            }

            if ok {
                t3k_info!("[OK] AI Inpaint MI-GAN 512 模型下载并校验安装完成");
                Ok(())
            } else {
                Err(last_err)
            }
        };

        let finish = move |res: Result<(), String>| {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            st.downloading = false;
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
                    t3k_warn!("[WARN] AI Inpaint 模型下载失败: {e}");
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
            .name("t3k-inpaint-model-dl".to_string())
            .spawn(move || {
                let r = work();
                finish(r);
            })
            .map_err(|e| format!("spawn inpaint download thread failed: {e}"))?;
        Ok(())
    }
}

pub(crate) fn build_inpaint_model_status_with_profile(
    data_dir: &Path,
    profile: &t3k_system::ResourceProfileSnapshot,
) -> Value {
    let model_dir = data_dir.join("models").join("inpaint");
    let mut model_file = String::new();
    let mut file_bytes = 0u64;
    for preferred in [
        INPAINT_MODEL_CANONICAL_FILE,
        "migan_512.onnx",
        "migan_512_places2.onnx",
    ] {
        let cand = model_dir.join(preferred);
        if cand.is_file()
            && let Ok(meta) = std::fs::metadata(&cand)
            && meta.len() >= 1024
        {
            file_bytes = meta.len();
            model_file = cand.display().to_string();
            break;
        }
    }
    if model_file.is_empty()
        && model_dir.is_dir()
        && let Ok(rd) = std::fs::read_dir(&model_dir)
    {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && let Some(ext) = p.extension().and_then(|s| s.to_str())
                && ext.eq_ignore_ascii_case("onnx")
                && let Ok(meta) = entry.metadata()
                && meta.len() >= 1024
            {
                file_bytes = meta.len();
                model_file = p.display().to_string();
                break;
            }
        }
    }
    let installed = !model_file.is_empty();
    if model_file.is_empty() {
        model_file = model_dir.join(INPAINT_MODEL_CANONICAL_FILE).display().to_string();
    }
    let worker_path = crate::supervisor::resolve_host_bin_dir().join(crate::constants::EXE_WORKER);
    let worker_available = worker_path.is_file();
    let dl_snap = InpaintDownloadManager::global().snapshot();
    let downloading = dl_snap.downloading;
    let progress_pct = if downloading {
        dl_snap.progress_percent
    } else if installed {
        100
    } else {
        0
    };
    let phase = if downloading {
        dl_snap.phase.as_str()
    } else if installed {
        "ready"
    } else {
        "fallback_telea"
    };
    let state = if downloading {
        "downloading"
    } else if installed {
        "installed"
    } else {
        "not_installed"
    };

    json!({
        "installed": installed,
        "downloading": downloading,
        "progressPercent": progress_pct,
        "downloadedBytes": if downloading { dl_snap.downloaded_bytes } else { file_bytes },
        "totalBytes": if downloading { dl_snap.total_bytes } else { file_bytes },
        "speedBytesPerSec": if downloading { dl_snap.speed_bytes_per_sec } else { 0 },
        "activeMirrorHost": dl_snap.active_mirror_host,
        "mirrorIndex": dl_snap.mirror_index,
        "mirrorTotal": dl_snap.mirror_total,
        "phase": phase,
        "state": state,
        "modelDir": model_dir.display().to_string(),
        "modelFile": model_file,
        "fileBytes": file_bytes,
        "engine": if installed { "migan_512_onnx_worker" } else { "pure_rust_fmm_telea" },
        "workerBinary": crate::constants::EXE_WORKER,
        "workerAvailable": worker_available,
        "usingGpu": profile.budgets.inpaint_use_directml_gpu,
        "maxInferSide": profile.budgets.inpaint_max_infer_side,
        "gpuClass": profile.hardware.gpu_class.as_str(),
        "idleUnloadSec": profile.budgets.inpaint_plan.idle_unload_timeout_ms / 1000,
        "downloadManifest": build_inpaint_download_manifest(&model_dir, installed),
        "error": if installed { String::new() } else { dl_snap.error },
    })
}

pub(crate) fn build_inpaint_download_manifest(model_dir: &Path, installed: bool) -> Value {
    let urls: Vec<Value> = INPAINT_BUILTIN_MIRRORS
        .iter()
        .map(|(url, region, label)| {
            json!({
                "label": label,
                "region": match region {
                    MirrorRegion::China => "china",
                    MirrorRegion::Global => "global",
                    MirrorRegion::Auto => "auto",
                },
                "host": extract_url_host(url),
                "url": url,
            })
        })
        .collect();
    json!({
        "packId": "ai_inpaint_migan_512",
        "packTitle": "MI-GAN 512 AI Inpaint",
        "targetDir": model_dir.display().to_string(),
        "installed": installed,
        "files": [{
            "fileName": INPAINT_MODEL_CANONICAL_FILE,
            "aliases": ["migan_512_places2.onnx", "migan_512.onnx"],
            "expectedBytes": INPAINT_MODEL_EXPECTED_BYTES,
            "minBytes": INPAINT_MODEL_MIN_VALID_BYTES,
            "installed": installed,
            "urls": urls,
        }]
    })
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 挂载 /capture/* 配置变更跨进程同步监听（实时向活跃 P3 广播 toolbarConfigChanged 并迁移历史 "shape"）
    crate::runtime_inbound::capture_sync::attach_capture_config_sync_watcher(
        root.config(),
        root.registry(),
        root.coordinator(),
    );

    // 挂载 `recording.startOverlay` DIP 转发钩子：
    // GPUI 3 模式硬件快录卡调用 `recording.startOverlay` 时，在更新 `CaptureRecordFeatureModule` 状态后
    // 真实向 P3 `ResidentRole::OverlayHost` 发送 `recording.startOverlay` 信封并透传 `scope` / `mode`。
    {
        let cfg_rec_ov = root.config();
        let cfg_rec_ov_check = root.config();
        let reg_rec_ov = root.registry();
        let br_rec_ov = root.bridge();
        t3k_capture_record::register_start_overlay_hook_for_config(
            &cfg_rec_ov,
            Arc::new(move |scope, raw_payload| {
                let enabled = cfg_rec_ov_check
                    .get_value("/features/recording/enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if !enabled {
                    return Err(
                        "E_FEATURE_DISABLED: feature disabled by /features/recording/enabled"
                            .to_string(),
                    );
                }
                let mut forward_payload = if raw_payload.is_object() {
                    raw_payload.clone()
                } else {
                    json!({})
                };
                if let Some(obj) = forward_payload.as_object_mut() {
                    obj.insert("scope".to_string(), json!(scope.as_str()));
                    obj.insert("mode".to_string(), json!(scope.as_str()));
                }
                Ok(notify_resident(
                    &reg_rec_ov,
                    &br_rec_ov,
                    ResidentRole::OverlayHost,
                    "recording",
                    "startOverlay",
                    forward_payload,
                    false,
                    true,
                ))
            }),
        );
    }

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

    // 2. capture.cancelInpaintModelDownload（句柄级即时中断下载）
    let dir_cid = data_dir.clone();
    root.register_host_fn("capture.cancelInpaintModelDownload", move |_req| {
        let was_downloading = InpaintDownloadManager::global().cancel();
        let mut st = query_inpaint_model_status_value(&dir_cid);
        if let Some(obj) = st.as_object_mut() {
            obj.insert("cancelled".to_string(), json!(true));
            obj.insert("wasDownloading".to_string(), json!(was_downloading));
        }
        Ok(st)
    })?;

    // 3. capture.clearRegionHistory
    let cfg_crh = root.config();
    let sync_crh = root.domain_sync();
    let comp_crh = root.compliance();
    root.register_host_fn("capture.clearRegionHistory", move |req| {
        let include_pinned = req
            .payload
            .get("includePinned")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let kept: Vec<Value> = if include_pinned {
            Vec::new()
        } else {
            read_region_history_items_with_legacy(&cfg_crh)
                .into_iter()
                .filter(|item| item.get("pinned").and_then(Value::as_bool).unwrap_or(false))
                .collect()
        };
        check_and_set_pointer(
            &comp_crh,
            &cfg_crh,
            &sync_crh,
            "capture.clearRegionHistory",
            REGION_HISTORY_ITEMS_CONFIG_KEY,
            Value::Array(kept),
        )?;
        let _ = cfg_crh.remove(LEGACY_REGION_HISTORY_KEY);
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

    // 6. capture.deleteInpaintModel（同时清理 .onnx 与残留 .part）
    let dir_dim = data_dir.clone();
    let comp_dim = root.compliance();
    root.register_host_fn("capture.deleteInpaintModel", move |_req| {
        let _ = InpaintDownloadManager::global().cancel();
        let model_dir = dir_dim.join("models").join("inpaint");
        let mut deleted = 0usize;
        if model_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&model_dir)
        {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("onnx") || e.eq_ignore_ascii_case("part"))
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
        let mut arr = read_region_history_items_with_legacy(&cfg_dr);
        let before = arr.len();
        arr.retain(|item| item.get("id").and_then(Value::as_str) != Some(id));
        let removed = before != arr.len();
        let _ = cfg_dr.set_value(REGION_HISTORY_ITEMS_CONFIG_KEY, Value::Array(arr));
        let _ = cfg_dr.remove(LEGACY_REGION_HISTORY_KEY);
        sync_dr.on_config_key_changed(REGION_HISTORY_ITEMS_CONFIG_KEY);
        Ok(json!({ "success": true, "removed": removed }))
    })?;

    // 8. capture.downloadInpaintModel（受 airgap 拦截，内置 China hf-mirror + Global huggingface 双镜像异步韧性下载 + ONNX 完整性校验）
    let comp_dl = root.compliance();
    let cfg_dl = root.config();
    let dir_dl = data_dir.clone();
    root.register_host_fn("capture.downloadInpaintModel", move |req| {
        let custom_url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                cfg_dl
                    .get_value("/capture/inpaintModelUrl")
                    .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
            });
        let audit_url = custom_url
            .as_deref()
            .unwrap_or(INPAINT_BUILTIN_MIRRORS[0].0)
            .to_string();
        check_airgap(&comp_dl, &cfg_dl, "capture.downloadInpaintModel", &audit_url)?;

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
        let sync_blocking = req
            .payload
            .get("syncForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let model_dir = dir_dl.join("models").join("inpaint");
        let _ = std::fs::create_dir_all(&model_dir);
        let dest = model_dir.join(INPAINT_MODEL_CANONICAL_FILE);

        if dry_run {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "url": audit_url,
                "dest": dest.display().to_string(),
                "status": query_inpaint_model_status_value(&dir_dl),
            }));
        }

        let proxy_url = cfg_dl
            .get_value("/network/proxyUrl")
            .or_else(|| cfg_dl.get_value("/general/proxyUrl"))
            .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));

        InpaintDownloadManager::global()
            .start_download(
                dir_dl.clone(),
                custom_url,
                expected_sha,
                proxy_url,
                sync_blocking,
            )
            .map_err(|e| {
                comp_dl.record_audit("capture.downloadInpaintModel", &audit_url, "download_failed", "L0");
                RpcError::new("DOWNLOAD_FAILED", e)
            })?;

        comp_dl.record_audit("capture.downloadInpaintModel", &audit_url, "ok", "L0");
        let st = query_inpaint_model_status_value(&dir_dl);
        Ok(json!({
            "success": true,
            "started": true,
            "path": dest.display().to_string(),
            "status": st,
        }))
    })?;

    // 9. capture.editImageWithSidecar（自动注入规范 capture_sidecars 目录；无 pinId 时强制 standalone=true 严禁建临时贴图）
    let reg_es = root.registry();
    let br_es = root.bridge();
    let cfg_es = root.config();
    let dir_es = data_dir.clone();
    root.register_host_fn("capture.editImageWithSidecar", move |req| {
        let normalized = normalize_edit_image_with_sidecar_payload(&dir_es, &cfg_es, &req.payload);
        Ok(notify_resident(
            &reg_es,
            &br_es,
            ResidentRole::OverlayHost,
            "capture",
            "editImageWithSidecar",
            normalized,
            false,
            true,
        ))
    })?;

    // 10. capture.getAiInpaintStatus
    let dir_ais = data_dir.clone();
    root.register_host_fn("capture.getAiInpaintStatus", move |_req| {
        Ok(query_inpaint_model_status_value(&dir_ais))
    })?;

    // 11. capture.hasImageSidecar（严格对齐 P3 capture_sidecars 规范目录，按标准化 BGRA 像素 SHA-256 探测）
    let dir_sc = data_dir.clone();
    root.register_host_fn("capture.hasImageSidecar", move |req| {
        let key = req
            .payload
            .get("key")
            .or_else(|| req.payload.get("path"))
            .or_else(|| req.payload.get("imagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let sidecar_dir = crate::clipboard_ui_bridge::sidecar_probe::resolve_canonical_sidecar_dir(&dir_sc);
        let has_sidecar = if key.is_empty() || !sidecar_dir.is_dir() {
            false
        } else {
            let p = Path::new(key);
            let mut found = p.is_file()
                && crate::clipboard_ui_bridge::sidecar_probe::sidecar_exists_for_image_path(&dir_sc, p);
            if !found {
                let safe_key = key.replace(['\\', '/', ':', '*'], "_");
                found = sidecar_dir.join(format!("{safe_key}.t3kmark.json")).is_file()
                    && sidecar_dir.join(format!("{safe_key}.base.png")).is_file();
            }
            found
        };
        Ok(json!({ "hasSidecar": has_sidecar, "key": key, "sidecarDir": sidecar_dir.display().to_string() }))
    })?;

    // 12. capture.importAiInpaintModel（校验 ONNX ModelProto 完整性并原子写入 migan_pipeline_v2.onnx）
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
        if bytes.len() as u64 > INPAINT_MODEL_MAX_BYTES
            || !is_complete_onnx_model_proto(&bytes, 16)
        {
            return Ok(json!({
                "success": false,
                "cancelled": false,
                "error": "Selected file failed ONNX ModelProto integrity verification.",
                "status": query_inpaint_model_status_value(&dir_imp),
            }));
        }
        let model_dir = dir_imp.join("models").join("inpaint");
        let _ = std::fs::create_dir_all(&model_dir);
        let dst = model_dir.join(INPAINT_MODEL_CANONICAL_FILE);
        atomic_write_bytes(&dst, &bytes, true)
            .map_err(|e| RpcError::new("INPAINT_WRITE_FAILED", e.to_string()))?;
        InpaintDownloadManager::global().clear_error_if_idle();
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
        InpaintDownloadManager::global().clear_error_if_idle();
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
        let mut arr = read_region_history_items_with_legacy(&cfg_srp);
        for item in &mut arr {
            if item.get("id").and_then(Value::as_str) == Some(id)
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("pinned".to_string(), json!(pinned));
            }
        }
        let _ = cfg_srp.set_value(REGION_HISTORY_ITEMS_CONFIG_KEY, Value::Array(arr));
        let _ = cfg_srp.remove(LEGACY_REGION_HISTORY_KEY);
        sync_srp.on_config_key_changed(REGION_HISTORY_ITEMS_CONFIG_KEY);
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

/// 归一化 `capture.editImageWithSidecar` 下行载荷：
/// - `sidecarDir` 缺省时统一补全为 `<data_dir>/capture_sidecars`（与 P3 `MarkupSidecarStore` 物理一致）；
/// - 同步对齐 `imagePath` 与 `path`；
/// - 若未传有效非零 `pinId`，清除空/`0` `pinId` 并补齐 `standalone: true`、`replaceSameBase`
///   以及可选 `baseGroupKey`，确保独立图片重标注绝不在桌面新建幽灵贴图。
pub(crate) fn normalize_edit_image_with_sidecar_payload(
    data_dir: &Path,
    cfg: &t3k_config::ConfigStore,
    raw: &Value,
) -> Value {
    let mut out = if raw.is_object() {
        raw.clone()
    } else {
        json!({})
    };
    let Some(obj) = out.as_object_mut() else {
        return out;
    };

    let image_path = obj
        .get("imagePath")
        .or_else(|| obj.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref ip) = image_path {
        obj.insert("imagePath".to_string(), json!(ip));
        obj.insert("path".to_string(), json!(ip));
    }

    let canonical_sidecar_dir =
        crate::clipboard_ui_bridge::sidecar_probe::resolve_canonical_sidecar_dir(data_dir);
    let has_valid_sidecar_dir = obj
        .get("sidecarDir")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if !has_valid_sidecar_dir {
        obj.insert(
            "sidecarDir".to_string(),
            json!(canonical_sidecar_dir.display().to_string()),
        );
    }

    let valid_pin_id = obj
        .get("pinId")
        .and_then(Value::as_u64)
        .filter(|&pid| pid != 0);
    if valid_pin_id.is_none() {
        obj.remove("pinId");
        obj.entry("standalone".to_string())
            .or_insert_with(|| json!(true));
        if !obj.contains_key("replaceSameBase") {
            let replace_same_base =
                crate::clipboard_ui_bridge::sidecar_probe::is_replace_base_reannotate_policy(cfg);
            obj.insert("replaceSameBase".to_string(), json!(replace_same_base));
        }
        let has_group_key = obj
            .get("baseGroupKey")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !has_group_key
            && let Some(ref ip) = image_path
            && let Some(bgk) =
                crate::clipboard_ui_bridge::sidecar_probe::probe_base_group_key_for_image_path(
                    data_dir,
                    Path::new(ip),
                )
        {
            obj.insert("baseGroupKey".to_string(), json!(bgk));
        }
    }

    out
}

const LEGACY_REGION_HISTORY_KEY: &str = "/capture/regionHistory";

fn read_region_history_items_with_legacy(cfg: &t3k_config::ConfigStore) -> Vec<Value> {
    if let Some(arr) = cfg
        .get_value(REGION_HISTORY_ITEMS_CONFIG_KEY)
        .and_then(|v| v.as_array().cloned())
    {
        return arr;
    }
    cfg.get_value(LEGACY_REGION_HISTORY_KEY)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use t3k_capture_grab::history::REGION_HISTORY_ITEMS_CONFIG_KEY;
    use t3k_extension_sdk::RpcRequest;

    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn hist_063_region_history_rpcs_use_ssot_items_key_and_migrate_legacy() {
        let root = make_test_root("RegionHistorySsot");
        let cfg = root.config();

        // 预置旧键 `/capture/regionHistory` 数据，验证读取回退 + 迁回 SSOT `/capture/regionHistoryItems`
        let _ = cfg.set_value(
            "/capture/regionHistory",
            json!([
                { "id": "reg-1", "l": 10, "t": 20, "r": 210, "b": 120, "name": "A", "pinned": false },
                { "id": "reg-2", "l": 30, "t": 40, "r": 330, "b": 240, "name": "B", "pinned": false }
            ]),
        );

        let r_pin = root.dispatch_rpc(RpcRequest {
            method: "capture.setRegionPinned".to_string(),
            trace_id: "rh-1".to_string(),
            payload: json!({ "id": "reg-1", "pinned": true }),
        });
        assert!(r_pin.ok);
        assert!(cfg.get_value("/capture/regionHistory").is_none());
        let items = cfg
            .get_value(REGION_HISTORY_ITEMS_CONFIG_KEY)
            .and_then(|v| v.as_array().cloned())
            .expect("migrated to /capture/regionHistoryItems");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["pinned"], json!(true));

        // clearRegionHistory(includePinned: false) 仅清除未置顶项，保留已置顶项
        let r_clear_unpinned = root.dispatch_rpc(RpcRequest {
            method: "capture.clearRegionHistory".to_string(),
            trace_id: "rh-2".to_string(),
            payload: json!({ "includePinned": false }),
        });
        assert!(r_clear_unpinned.ok);
        let after_clear = cfg
            .get_value(REGION_HISTORY_ITEMS_CONFIG_KEY)
            .and_then(|v| v.as_array().cloned())
            .unwrap();
        assert_eq!(after_clear.len(), 1);
        assert_eq!(after_clear[0]["id"], json!("reg-1"));

        // deleteRegion 删除剩余项
        let r_del = root.dispatch_rpc(RpcRequest {
            method: "capture.deleteRegion".to_string(),
            trace_id: "rh-3".to_string(),
            payload: json!({ "id": "reg-1" }),
        });
        assert!(r_del.ok);
        assert_eq!(r_del.data.unwrap()["removed"], json!(true));
        let empty = cfg
            .get_value(REGION_HISTORY_ITEMS_CONFIG_KEY)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_else(|| vec![Value::Null]);
        assert!(empty.is_empty());
    }
}
