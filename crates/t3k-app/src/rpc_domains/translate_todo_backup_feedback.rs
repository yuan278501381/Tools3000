//! `translate.*` (11) / `todo.*` (10) / `backup.*` (6) / `feedback.*` (7) / `history.*` (3) 补齐路由。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_system::fs_atomic::atomic_write_str;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::{
    check_airgap, copy_unicode_text_safely, dispatch_p4_worker_job, notify_resident,
    open_folder_or_select, open_whitelisted_url, probe_local_path_nonblocking,
};

fn read_json_array_file(path: &PathBuf) -> Vec<Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn write_json_array_file(path: &Path, items: &[Value]) -> Result<(), RpcError> {
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let raw = serde_json::to_string_pretty(&Value::Array(items.to_vec()))
        .map_err(|e| RpcError::new("JSON_SERIALIZE_FAILED", e.to_string()))?;
    atomic_write_str(path, &raw).map_err(|e| RpcError::new("FILE_WRITE_FAILED", e.to_string()))
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // ── 1. translate.* (11 条) ───────────────────────────────────────────────
    let tr_hist_path = data_dir.join("translate_history.json");
    let tr_vocab_path = data_dir.join("translate_vocab.json");

    let p_ch = tr_hist_path.clone();
    root.register_host_fn("translate.clearHistory", move |_req| {
        write_json_array_file(&p_ch, &[])?;
        Ok(json!({ "success": true }))
    })?;

    let reg_cs = root.registry();
    let br_cs = root.bridge();
    root.register_host_fn("translate.convertChineseScript", move |req| {
        let text = req.payload.get("text").and_then(Value::as_str).unwrap_or("");
        let to_trad = req
            .payload
            .get("toTraditional")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let converted = crate::input_exec::convert_chinese_script_win32(text, to_trad);
        let copy_cb = req
            .payload
            .get("copyToClipboard")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if copy_cb && !converted.is_empty() {
            let _ = copy_unicode_text_safely(&converted);
        }
        let mut ui_payload = req.payload.clone();
        if let Some(obj) = ui_payload.as_object_mut() {
            obj.insert("convertedText".to_string(), json!(converted));
        }
        let ui = notify_resident(
            &reg_cs,
            &br_cs,
            ResidentRole::GpuiHost,
            "translate",
            "convertChineseScript",
            ui_payload,
            true,
            false,
        );
        Ok(json!({
            "success": true,
            "toTraditional": to_trad,
            "text": converted,
            "convertedText": converted,
            "ui": ui,
        }))
    })?;

    let p_ev = tr_vocab_path.clone();
    root.register_host_fn("translate.exportVocab", move |req| {
        let items = read_json_array_file(&p_ev);
        let out_path = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| p_ev.with_extension("export.json"));
        write_json_array_file(&out_path, &items)?;
        Ok(json!({ "success": true, "count": items.len(), "path": out_path.display().to_string() }))
    })?;

    let p_gh = tr_hist_path;
    root.register_host_fn("translate.getHistory", move |_req| {
        Ok(json!({ "items": read_json_array_file(&p_gh) }))
    })?;

    let p_gv = tr_vocab_path.clone();
    root.register_host_fn("translate.getVocab", move |_req| {
        Ok(json!({ "items": read_json_array_file(&p_gv) }))
    })?;

    let comp_lw = root.compliance();
    let cfg_lw = root.config();
    root.register_host_fn("translate.lookupWord", move |req| {
        let word = req
            .payload
            .get("word")
            .or_else(|| req.payload.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if word.is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'word'"));
        }
        let endpoint_ov = req
            .payload
            .get("endpointOverride")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let timeout_ms = req
            .payload
            .get("timeoutMs")
            .and_then(Value::as_i64)
            .unwrap_or(5_000) as i32;
        let result = crate::translate_gateway::execute_dictionary_lookup(
            &cfg_lw,
            Some(&comp_lw),
            word,
            endpoint_ov,
            timeout_ms,
        );
        if result.error == "E_AIRGAP_BLOCKED" {
            return Err(RpcError::new(
                "E_AIRGAP_BLOCKED",
                "airgap mode blocks dictionary lookup",
            ));
        }
        serde_json::to_value(&result)
            .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    let reg_ow = root.registry();
    let br_ow = root.bridge();
    root.register_host_fn("translate.openWindow", move |req| {
        Ok(notify_resident(
            &reg_ow,
            &br_ow,
            ResidentRole::GpuiHost,
            "translate",
            "openWindow",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    let tts_player = Arc::new(crate::tts_player::TtsPlayer::new(
        root.config(),
        Some(root.compliance()),
    ));
    let comp_tts = root.compliance();
    let cfg_tts = root.config();
    let tts_speak = Arc::clone(&tts_player);
    root.register_host_fn("translate.speakTts", move |req| {
        let online = req.payload.get("online").and_then(Value::as_bool).unwrap_or(false);
        if online {
            check_airgap(&comp_tts, &cfg_tts, "translate.speakTts", "tts_online")?;
        }
        let text = req
            .payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if text.is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'text'"));
        }
        let tts_req = crate::tts_player::TtsRequest {
            text,
            lang_hint: req
                .payload
                .get("langHint")
                .or_else(|| req.payload.get("lang"))
                .and_then(Value::as_str)
                .unwrap_or("auto")
                .to_string(),
            rate: req
                .payload
                .get("rate")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .clamp(-10, 10) as i32,
            online,
            provider: req
                .payload
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            endpoint_override: req
                .payload
                .get("endpointOverride")
                .and_then(Value::as_str)
                .map(str::to_string),
            timeout_ms: req
                .payload
                .get("timeoutMs")
                .and_then(Value::as_i64)
                .unwrap_or(8_000) as i32,
        };
        let outcome = tts_speak.speak(&tts_req);
        if outcome.error_code == "E_AIRGAP_BLOCKED" {
            return Err(RpcError::new("E_AIRGAP_BLOCKED", outcome.error_message));
        }
        serde_json::to_value(&outcome)
            .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    let tts_stop = Arc::clone(&tts_player);
    root.register_host_fn("translate.stopTts", move |_req| {
        tts_stop.stop();
        Ok(json!({ "success": true, "stopped": true }))
    })?;

    let comp_tc = root.compliance();
    let cfg_tc = root.config();
    root.register_host_fn("translate.testConnection", move |req| {
        let engine = req
            .payload
            .get("engine")
            .and_then(Value::as_str)
            .unwrap_or("builtin");
        check_airgap(&comp_tc, &cfg_tc, "translate.testConnection", engine)?;

        let explicit_url = req
            .payload
            .get("endpoint")
            .or_else(|| req.payload.get("baseUrl"))
            .or_else(|| req.payload.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                cfg_tc
                    .get_value("/translate/customBaseUrl")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .filter(|s| !s.trim().is_empty())
            });
        let probe_url = match explicit_url {
            Some(u) => u,
            None => match engine.to_ascii_lowercase().as_str() {
                "google" => "https://translate.googleapis.com/translate_a/single?client=gtx&sl=en&tl=zh-CN&dt=t&q=ok".to_string(),
                "bing" => "https://www.bing.com/translator".to_string(),
                "deepl" => "https://api-free.deepl.com/v2/usage".to_string(),
                "openai" | "llm" => "https://api.openai.com/v1/models".to_string(),
                _ => {
                    return Ok(json!({
                        "ok": true,
                        "engine": engine,
                        "mode": "local_ready",
                    }));
                }
            },
        };
        if !(probe_url.starts_with("http://") || probe_url.starts_with("https://")) {
            return Ok(json!({
                "ok": false,
                "engine": engine,
                "error": "invalid endpoint URL scheme",
            }));
        }

        let mut headers = Vec::new();
        let mut secrets = Vec::<&str>::new();
        if let Some(key) = req
            .payload
            .get("apiKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            headers.push(("Authorization".to_string(), format!("Bearer {key}")));
            secrets.push(key);
        }
        let header_refs: Vec<(&str, &str)> =
            headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let safe_url = t3k_translate::redact_sensitive_text(&probe_url, &secrets);
        let t0 = std::time::Instant::now();
        match crate::http_client::http_request("GET", &probe_url, &header_refs, None, 8_000, 1024 * 1024) {
            Ok(resp) => Ok(json!({
                "ok": resp.status_code < 500,
                "engine": engine,
                "url": safe_url,
                "status": resp.status_code,
                "elapsedMs": t0.elapsed().as_millis() as u64,
            })),
            Err(err) => Ok(json!({
                "ok": false,
                "engine": engine,
                "url": safe_url,
                "error": t3k_translate::redact_sensitive_text(&err, &secrets),
            })),
        }
    })?;

    let p_tv = tr_vocab_path;
    root.register_host_fn("translate.toggleVocab", move |req| {
        let word = req
            .payload
            .get("word")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'word'"))?;
        let mut items = read_json_array_file(&p_tv);
        let prev_len = items.len();
        items.retain(|v| v.get("word").and_then(Value::as_str) != Some(word));
        let added = items.len() == prev_len;
        if added {
            items.push(json!({ "word": word, "translation": req.payload.get("translation").cloned().unwrap_or(Value::Null) }));
        }
        write_json_array_file(&p_tv, &items)?;
        Ok(json!({ "success": true, "word": word, "saved": added }))
    })?;

    // ── 2. todo.* (10 条) ────────────────────────────────────────────────────
    for (method, title, mode, pattern) in [
        ("todo.browseAttachmentFiles", "Select Todo Attachments", WorkerMode::ShellDialog, "*.*"),
        ("todo.browseImportFile", "Import Todo File", WorkerMode::ShellDialog, "*.json;*.ics;*.md;*.csv"),
        ("todo.browseThemeImage", "Select Todo Theme Image", WorkerMode::ShellDialog, "*.png;*.jpg;*.jpeg;*.webp"),
    ] {
        let reg = root.registry();
        let dir = data_dir.clone();
        let dlg_mode = if method == "todo.browseAttachmentFiles" { "open_files" } else { "open_file" };
        root.register_host_fn(method, move |req| {
            let mut job = json!({
                "mode": dlg_mode,
                "title": title,
                "filters": [{ "label": "Supported Files", "pattern": pattern }],
            });
            if let Some(p) = req.payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            Ok(dispatch_p4_worker_job(&reg, &dir, mode, job))
        })?;
    }

    root.register_host_fn("todo.copyText", move |req| {
        let text = req
            .payload
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'text'"))?;
        copy_unicode_text_safely(text).map_err(|e| RpcError::new("TODO_COPY_FAILED", e))?;
        Ok(json!({ "success": true }))
    })?;

    root.register_host_fn("todo.openAttachment", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("OPEN_ATTACHMENT_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    root.register_host_fn("todo.openMailto", move |req| {
        let url = req
            .payload
            .get("url")
            .or_else(|| req.payload.get("address"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'url'"))?;
        let mailto = if url.to_ascii_lowercase().starts_with("mailto:") {
            url.to_string()
        } else {
            format!("mailto:{url}")
        };
        open_whitelisted_url(&mailto)?;
        Ok(json!({ "success": true }))
    })?;

    let reg_pls = root.registry();
    let br_pls = root.bridge();
    root.register_host_fn("todo.pinListShortcut", move |req| {
        Ok(notify_resident(
            &reg_pls,
            &br_pls,
            ResidentRole::GpuiHost,
            "todo",
            "pinListShortcut",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    let dir_pr = data_dir.clone();
    root.register_host_fn("todo.printHtml", move |req| {
        let html = req.payload.get("html").and_then(Value::as_str).unwrap_or("<html></html>");
        let out = dir_pr.join("tmp_worker_jobs").join("todo_print_preview.html");
        if let Some(p) = out.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        atomic_write_str(&out, html).map_err(|e| RpcError::new("PRINT_HTML_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "path": out.display().to_string() }))
    })?;

    root.register_host_fn("todo.revealAttachment", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, true).map_err(|e| RpcError::new("REVEAL_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let dir_sca = data_dir.clone();
    root.register_host_fn("todo.saveClipboardAttachment", move |req| {
        let att_dir = dir_sca.join("todo_attachments");
        let _ = std::fs::create_dir_all(&att_dir);
        let name = req
            .payload
            .get("fileName")
            .and_then(Value::as_str)
            .unwrap_or("clipboard_note.txt");
        let safe_name = name.replace(['\\', '/', ':', '*'], "_");
        let dst = att_dir.join(safe_name);
        let content = req.payload.get("text").and_then(Value::as_str).unwrap_or("");
        atomic_write_str(&dst, content).map_err(|e| RpcError::new("SAVE_ATTACHMENT_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "path": dst.display().to_string() }))
    })?;

    // ── 3. backup.* (6 条) ───────────────────────────────────────────────────
    for (method, title, dlg_mode, pat) in [
        ("backup.browseDirectory", "Select Backup Folder", "pick_folder", "*"),
        ("backup.chooseLocalExportPath", "Export Backup Package", "save_file", "*.t3kpack"),
        ("backup.chooseLocalImportFile", "Import Backup Package", "open_file", "*.t3kpack"),
    ] {
        let reg = root.registry();
        let dir = data_dir.clone();
        root.register_host_fn(method, move |req| {
            let mut job = json!({
                "mode": dlg_mode,
                "title": title,
                "filters": [{ "label": "Tools3000 Backup", "pattern": pat }],
            });
            if let Some(p) = req.payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            Ok(dispatch_p4_worker_job(&reg, &dir, WorkerMode::ShellDialog, job))
        })?;
    }

    let comp_bi = root.compliance();
    let cfg_bi = root.config();
    root.register_host_fn("backup.importLocalPackage", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        if !comp_bi.locked_pointers().is_empty() && !cfg_bi.is_airgap_mode_enabled() {
            comp_bi.record_audit("backup.importLocalPackage", p.display().to_string(), "gpo_checked", "L2");
        }
        Ok(json!({ "success": p.is_file(), "path": p.display().to_string() }))
    })?;

    root.register_host_fn("backup.inspectLocalFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        Ok(json!({ "valid": p.is_file(), "path": p.display().to_string(), "sizeBytes": size }))
    })?;

    let comp_bs = root.compliance();
    let cfg_bs = root.config();
    let br_bs = root.bridge();
    root.register_host_fn("backup.syncNow", move |req| {
        check_airgap(&comp_bs, &cfg_bs, "backup.syncNow", "backup_remote_sync")?;
        let resp = br_bs.dispatch_sync(RpcRequest {
            method: "backup.backupNow".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        Ok(resp.data.unwrap_or_else(|| json!({ "success": resp.ok })))
    })?;

    // ── 4. feedback.* (7 条) ─────────────────────────────────────────────────
    let comp_fc = root.compliance();
    root.register_host_fn("feedback.copyBundleFiles", move |req| {
        let path = req.payload.get("path").and_then(Value::as_str).unwrap_or("");
        if !path.is_empty() {
            copy_unicode_text_safely(path).map_err(|e| RpcError::new("COPY_BUNDLE_FAILED", e))?;
        }
        comp_fc.record_audit("feedback.copyBundleFiles", path, "ok", "L0");
        Ok(json!({ "success": true }))
    })?;

    let comp_fu = root.compliance();
    let cfg_fu = root.config();
    root.register_host_fn("feedback.openExternalUrl", move |req| {
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'url'"))?;
        check_airgap(&comp_fu, &cfg_fu, "feedback.openExternalUrl", url)?;
        open_whitelisted_url(url)?;
        Ok(json!({ "success": true }))
    })?;

    for (method, title, pat) in [
        ("feedback.pickImageFiles", "Select Feedback Images", "*.png;*.jpg;*.jpeg;*.webp"),
        ("feedback.pickMediaFiles", "Select Feedback Media", "*.png;*.jpg;*.mp4;*.mkv;*.log"),
    ] {
        let reg = root.registry();
        let dir = data_dir.clone();
        root.register_host_fn(method, move |req| {
            let mut job = json!({
                "mode": "open_files",
                "title": title,
                "filters": [{ "label": "Attachments", "pattern": pat }],
            });
            if let Some(p) = req.payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            Ok(dispatch_p4_worker_job(&reg, &dir, WorkerMode::ShellDialog, job))
        })?;
    }

    root.register_host_fn("feedback.readClipboardImage", move |_req| {
        if let Some(img) = crate::input_exec::read_clipboard_image_png() {
            let b64 = crate::input_exec::encode_base64_bytes(&img.png_bytes);
            let data_url = format!("data:image/png;base64,{b64}");
            Ok(json!({
                "hasImage": true,
                "width": img.width,
                "height": img.height,
                "mime": "image/png",
                "byteLen": img.png_bytes.len(),
                "base64": b64,
                "dataUrl": data_url,
            }))
        } else {
            Ok(json!({ "hasImage": false }))
        }
    })?;

    let br_fh = root.bridge();
    root.register_host_fn("feedback.refreshHistory", move |req| {
        let resp = br_fh.dispatch_sync(RpcRequest {
            method: "feedback.getHistory".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        Ok(resp.data.unwrap_or_else(|| json!({ "items": [] })))
    })?;

    let dir_fb = data_dir.clone();
    root.register_host_fn("feedback.revealBundle", move |req| {
        let target = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_fb.join("diagnostics"));
        let _ = std::fs::create_dir_all(&target);
        let _ = open_folder_or_select(&target, target.is_file());
        Ok(json!({ "success": true, "path": target.display().to_string() }))
    })?;

    // ── 5. history.* (3 条) ──────────────────────────────────────────────────
    let reg_he = root.registry();
    let br_he = root.bridge();
    root.register_host_fn("history.editMarkup", move |req| {
        Ok(notify_resident(
            &reg_he,
            &br_he,
            ResidentRole::OverlayHost,
            "capture",
            "editImageWithSidecar",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    root.register_host_fn("history.open", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("HISTORY_OPEN_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let hist_mem_path = data_dir.join("capture_memory_history.json");
    root.register_host_fn("history.pushMemoryEntry", move |req| {
        let mut items = read_json_array_file(&hist_mem_path);
        items.insert(0, req.payload.clone());
        items.truncate(200);
        write_json_array_file(&hist_mem_path, &items)?;
        Ok(json!({ "success": true, "count": items.len() }))
    })?;

    Ok(())
}
