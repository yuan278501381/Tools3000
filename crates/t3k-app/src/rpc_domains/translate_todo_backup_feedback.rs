//! `translate.*` (15) / `todo.*` (10) / `backup.*` (6) / `history.*` (3) 补齐路由。
//! 注：`feedback.*` 宿主增强路由已独立拆分至 `feedback_ops.rs`；`feedback.submit` 由 `DiagnosticsService` + DIP `FeedbackRelaySubmitter` 闭环处理。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use t3k_extension_sdk::RpcError;
use t3k_system::fs_atomic::atomic_write_str;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::{
    check_airgap, copy_unicode_text_safely, dispatch_p4_worker_job, notify_resident,
    open_folder_or_select, open_whitelisted_url, probe_local_path_nonblocking,
};

/// 迁回官方 `data_dir/translate/{history,vocab}.json` 路径；若新路径不存在但旧根路径存在则自动平滑迁移。
fn resolve_and_migrate_translate_store_path(
    data_dir: &Path,
    new_file_name: &str,
    legacy_file_name: &str,
) -> PathBuf {
    let target_dir = data_dir.join("translate");
    let target_path = target_dir.join(new_file_name);
    let legacy_path = data_dir.join(legacy_file_name);
    if !target_path.exists() && legacy_path.is_file() {
        let _ = std::fs::create_dir_all(&target_dir);
        if std::fs::rename(&legacy_path, &target_path).is_err()
            && std::fs::copy(&legacy_path, &target_path).is_ok()
        {
            let _ = std::fs::remove_file(&legacy_path);
        }
    }
    target_path
}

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

fn csv_escape_cell(raw: &str) -> String {
    let sanitized = if raw.starts_with(['=', '+', '-', '@']) {
        format!("'{raw}")
    } else {
        raw.to_string()
    };
    if sanitized.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", sanitized.replace('"', "\"\""))
    } else {
        sanitized
    }
}

fn format_vocab_as_csv(items: &[Value]) -> String {
    let mut out = String::from("\u{FEFF}word,phonetic,translation,note,timestamp\r\n");
    for it in items {
        let word = it.get("word").and_then(Value::as_str).unwrap_or("");
        let phonetic = it.get("phonetic").and_then(Value::as_str).unwrap_or("");
        let translation = it.get("translation").and_then(Value::as_str).unwrap_or("");
        let note = it.get("note").and_then(Value::as_str).unwrap_or("");
        let ts = it.get("timestamp").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!(
            "{},{},{},{},{}\r\n",
            csv_escape_cell(word),
            csv_escape_cell(phonetic),
            csv_escape_cell(translation),
            csv_escape_cell(note),
            csv_escape_cell(ts),
        ));
    }
    out
}

fn format_vocab_as_anki_tsv(items: &[Value]) -> String {
    let clean_tab = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    let mut out = String::new();
    for it in items {
        let word = clean_tab(it.get("word").and_then(Value::as_str).unwrap_or(""));
        let phonetic = clean_tab(it.get("phonetic").and_then(Value::as_str).unwrap_or(""));
        let translation = clean_tab(it.get("translation").and_then(Value::as_str).unwrap_or(""));
        let note = clean_tab(it.get("note").and_then(Value::as_str).unwrap_or(""));
        let front = if phonetic.is_empty() {
            word
        } else {
            format!("{word} {phonetic}")
        };
        let back = if note.is_empty() {
            translation
        } else {
            format!("{translation} ({note})")
        };
        out.push_str(&format!("{front}\t{back}\n"));
    }
    out
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // ── 1. translate.* (15 条) ───────────────────────────────────────────────
    let tr_hist_path =
        resolve_and_migrate_translate_store_path(&data_dir, "history.json", "translate_history.json");
    let tr_vocab_path =
        resolve_and_migrate_translate_store_path(&data_dir, "vocab.json", "translate_vocab.json");

    let tr_hist_lock = Arc::new(std::sync::Mutex::new(()));
    {
        let hist_path_rec = tr_hist_path.clone();
        let hist_lock_rec = Arc::clone(&tr_hist_lock);
        let reg_rec = root.registry();
        root.translate_service().set_history_recorder(Arc::new(move |rec| {
            let now_unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let entry_id = super::monotonic_now_ms();
            let _guard = hist_lock_rec.lock().unwrap_or_else(|p| p.into_inner());
            let mut items = read_json_array_file(&hist_path_rec);
            items.insert(
                0,
                json!({
                    "id": entry_id,
                    "sourceText": rec.source_text,
                    "translatedText": rec.translated_text,
                    "sourceLang": rec.source_lang,
                    "targetLang": rec.target_lang,
                    "providerId": rec.provider_id,
                    "promptPreset": rec.prompt_preset,
                    "timestamp": now_unix.to_string(),
                    "timestampUnix": now_unix,
                }),
            );
            items.truncate(200);
            let _ = write_json_array_file(&hist_path_rec, &items);
            let _ = reg_rec.send_resident_envelope(
                ResidentRole::GpuiHost,
                &t3k_ipc::HostEnvelope::event(
                    "translator",
                    "translate:historyChanged",
                    json!({ "action": "add", "id": entry_id }),
                ),
                t3k_ipc::OutboundPriority::Normal,
            );
        }));
    }

    let p_ch = tr_hist_path.clone();
    let hist_lock_ch = Arc::clone(&tr_hist_lock);
    let reg_ch = root.registry();
    root.register_host_fn("translate.clearHistory", move |_req| {
        {
            let _guard = hist_lock_ch.lock().unwrap_or_else(|p| p.into_inner());
            write_json_array_file(&p_ch, &[])?;
        }
        let _ = reg_ch.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "translator",
                "translate:historyChanged",
                json!({ "action": "clear" }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({ "success": true }))
    })?;

    let reg_cs = root.registry();
    let br_cs = root.bridge();
    let cfg_cs = root.config();
    root.register_host_fn("translate.convertChineseScript", move |req| {
        let text = req.payload.get("text").and_then(Value::as_str).unwrap_or("");
        // 优先尊重显式 `direction`（含 `"auto"`）；仅当未传 `direction` 且显式传了 `toTraditional` 时才按布尔强指方向
        let explicit_dir = req
            .payload
            .get("direction")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let direction = if let Some(dir_raw) = explicit_dir {
            crate::opencc::ChineseConvertDirection::parse(dir_raw)
        } else if let Some(explicit) = req.payload.get("toTraditional").and_then(Value::as_bool) {
            if explicit {
                crate::opencc::ChineseConvertDirection::ToTraditional
            } else {
                crate::opencc::ChineseConvertDirection::ToSimplified
            }
        } else {
            crate::opencc::ChineseConvertDirection::Auto
        };
        let profile_raw = req
            .payload
            .get("profile")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                cfg_cs
                    .get_value("/translate/zhConvertProfile")
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_else(|| "standard".to_string());
        let profile = crate::opencc::ChineseConvertProfile::parse(&profile_raw);
        let res = crate::opencc::convert_chinese_script(text, direction, profile);

        let copy_cb = req
            .payload
            .get("copyToClipboard")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if copy_cb && !res.text.is_empty() {
            let _ = copy_unicode_text_safely(&res.text);
        }
        let mut ui_payload = req.payload.clone();
        if let Some(obj) = ui_payload.as_object_mut() {
            obj.insert("convertedText".to_string(), json!(res.text));
            obj.insert("profile".to_string(), json!(res.profile.as_str()));
            obj.insert(
                "usedOpenCcDictionary".to_string(),
                json!(res.used_opencc_dictionary),
            );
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
            "toTraditional": res.to_traditional,
            "direction": if res.to_traditional { "s2t" } else { "t2s" },
            "sourceScript": res.detected_source.as_str(),
            "targetScript": res.target_script.as_str(),
            "profile": res.profile.as_str(),
            "usedOpenCcDictionary": res.used_opencc_dictionary,
            "changed": res.changed,
            "changedChars": res.changed_chars,
            "text": res.text,
            "convertedText": res.text,
            "ui": ui,
        }))
    })?;

    let p_ev = tr_vocab_path.clone();
    let reg_ev = root.registry();
    let dir_ev = data_dir.clone();
    root.register_host_fn("translate.exportVocab", move |req| {
        let items = read_json_array_file(&p_ev);
        let fmt = req
            .payload
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("csv")
            .trim()
            .to_ascii_lowercase();
        let is_anki = fmt == "anki" || fmt == "txt";
        let is_json = fmt == "json";

        let out_path = if let Some(explicit_p) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            PathBuf::from(explicit_p)
        } else {
            let dlg = dispatch_p4_worker_job(
                &reg_ev,
                &dir_ev,
                WorkerMode::ShellDialog,
                json!({
                    "mode": "save_file",
                    "title": if is_anki { "Export Vocabulary for Anki" } else { "Export Vocabulary as CSV" },
                    "defaultFileName": if is_anki { "Tools3000_Vocabulary_Anki.txt" } else { "Tools3000_Vocabulary.csv" },
                    "defaultExtension": if is_anki { "txt" } else { "csv" },
                    "filters": if is_anki {
                        json!([{ "label": "Anki Text (*.txt)", "pattern": "*.txt" }])
                    } else {
                        json!([{ "label": "CSV (*.csv)", "pattern": "*.csv" }])
                    },
                }),
            );
            let picked = dlg
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let cancelled = dlg
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(picked.is_none());
            if cancelled || picked.is_none() {
                return Ok(json!({
                    "success": true,
                    "cancelled": true,
                    "path": "",
                    "count": items.len(),
                }));
            }
            picked.unwrap()
        };

        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = if is_json {
            serde_json::to_string_pretty(&Value::Array(items.clone()))
                .map_err(|e| RpcError::new("JSON_SERIALIZE_FAILED", e.to_string()))?
        } else if is_anki {
            format_vocab_as_anki_tsv(&items)
        } else {
            format_vocab_as_csv(&items)
        };
        atomic_write_str(&out_path, &body)
            .map_err(|e| RpcError::new("FILE_WRITE_FAILED", e.to_string()))?;
        Ok(json!({
            "success": true,
            "cancelled": false,
            "count": items.len(),
            "path": out_path.display().to_string(),
            "error": "",
        }))
    })?;

    let p_gh = tr_hist_path;
    let hist_lock_gh = Arc::clone(&tr_hist_lock);
    root.register_host_fn("translate.getHistory", move |req| {
        let limit = req
            .payload
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let _guard = hist_lock_gh.lock().unwrap_or_else(|p| p.into_inner());
        let mut items = read_json_array_file(&p_gh);
        items.truncate(limit);
        Ok(json!({ "success": true, "items": items }))
    })?;

    let p_gv = tr_vocab_path.clone();
    root.register_host_fn("translate.getVocab", move |_req| {
        Ok(json!({ "success": true, "items": read_json_array_file(&p_gv) }))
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
        let mut val = serde_json::to_value(&result)
            .map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))?;
        if let Some(arr) = val.get_mut("meanings").and_then(Value::as_array_mut) {
            for m in arr {
                if let Some(obj) = m.as_object_mut()
                    && !obj.contains_key("pos")
                    && let Some(pos_val) = obj.get("partOfSpeech").cloned()
                {
                    obj.insert("pos".to_string(), pos_val);
                }
            }
        }
        Ok(val)
    })?;

    let reg_ow = root.registry();
    let br_ow = root.bridge();
    root.register_host_fn("translate.openWindow", move |req| {
        Ok(notify_resident(
            &reg_ow,
            &br_ow,
            ResidentRole::GpuiHost,
            "translator",
            "show",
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
    let tr_svc_tc = root.translate_service();
    root.register_host_fn("translate.testConnection", move |req| {
        let engine = req
            .payload
            .get("profileId")
            .or_else(|| req.payload.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("edge");
        check_airgap(&comp_tc, &cfg_tc, "translate.testConnection", engine)?;

        let mut candidate = tr_svc_tc.load_settings();
        if let Some(t) = req.payload.get("targetLang").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            candidate.target_lang = t.trim().to_string();
        }
        if let Some(s) = req.payload.get("secondaryTargetLang").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            candidate.secondary_target_lang = s.trim().to_string();
        }
        if let Some(sec) = req.payload.get("timeoutSec").and_then(Value::as_i64) {
            candidate.timeout_ms = (sec.clamp(2, 120) as i32) * 1000;
        } else if let Some(ms) = req.payload.get("timeoutMs").and_then(Value::as_i64) {
            candidate.timeout_ms = ms.clamp(2000, 120_000) as i32;
        }

        let mut target_profile_id = req
            .payload
            .get("profileId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_default();

        if let Some(draft) = req.payload.get("profile").filter(|v| v.is_object()) {
            let mut merged_list = serde_json::from_value::<Vec<Value>>(
                t3k_translate::serialize_profiles_for_ui_json(&candidate.profiles),
            )
            .unwrap_or_default();
            let draft_id = draft
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(if target_profile_id.is_empty() { engine } else { target_profile_id.as_str() })
                .to_string();
            let mut draft_obj = draft.clone();
            if let Some(m) = draft_obj.as_object_mut() {
                m.insert("id".to_string(), json!(draft_id));
            }
            if let Some(slot) = merged_list.iter_mut().find(|p| p.get("id").and_then(Value::as_str) == Some(draft_id.as_str())) {
                *slot = draft_obj;
            } else {
                merged_list.push(draft_obj);
            }
            target_profile_id = draft_id;
            match t3k_translate::merge_profiles_from_ui_json(&Value::Array(merged_list), &candidate.profiles) {
                Ok(merged) => candidate.profiles = merged,
                Err(err) => {
                    return Ok(json!({
                        "success": false,
                        "ok": false,
                        "errorCode": "invalid_params",
                        "errorMessage": err,
                        "error": err,
                    }));
                }
            }
        } else if let Some(explicit_url) = req
            .payload
            .get("endpoint")
            .or_else(|| req.payload.get("baseUrl"))
            .or_else(|| req.payload.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !(explicit_url.starts_with("http://") || explicit_url.starts_with("https://")) {
                return Ok(json!({
                    "success": false,
                    "ok": false,
                    "engine": engine,
                    "errorCode": "invalid_params",
                    "errorMessage": "invalid endpoint URL scheme",
                    "error": "invalid endpoint URL scheme",
                }));
            }
            if let Some(prof) = candidate.profiles.iter_mut().find(|p| p.id.eq_ignore_ascii_case(engine)) {
                prof.base_url = explicit_url.to_string();
                if let Some(k) = req.payload.get("apiKey").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    prof.api_key = k.to_string();
                }
                target_profile_id = prof.id.clone();
            }
        }

        if target_profile_id.is_empty() {
            target_profile_id = if !engine.is_empty() {
                engine.to_string()
            } else {
                candidate.active_profile_id.clone()
            };
        }
        candidate.active_profile_id = target_profile_id.clone();

        let ui_lang = cfg_tc
            .get_value("/general/language")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "zh-CN".to_string());
        let resolved_target = t3k_translate::resolve_effective_target_language(
            &["Hello, Tools3000!".to_string()],
            &candidate.target_lang,
            &candidate.secondary_target_lang,
            &ui_lang,
        );
        let exec = crate::translate_gateway::WinHttpSingleEngineExecutor::new(
            Arc::clone(&cfg_tc),
            Some(Arc::clone(&comp_tc)),
        );
        let res = exec.translate_single_with_options(
            &target_profile_id,
            "Hello, Tools3000!",
            "auto",
            &resolved_target,
            &candidate,
            true,
        );
        Ok(json!({
            "success": res.success,
            "ok": res.success,
            "engine": res.provider_id,
            "providerUsed": res.provider_id,
            "resolvedTargetLang": resolved_target,
            "elapsedMs": res.elapsed_ms,
            "sampleOutput": res.translated_text,
            "errorCode": res.error_code,
            "errorMessage": res.error_detail,
            "error": if res.error_detail.is_empty() { res.error_code } else { res.error_detail },
        }))
    })?;

    let p_tv = tr_vocab_path;
    let reg_tv = root.registry();
    root.register_host_fn("translate.toggleVocab", move |req| {
        let word = req
            .payload
            .get("word")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'word'"))?;
        let mut items = read_json_array_file(&p_tv);
        let prev_len = items.len();
        items.retain(|v| {
            !v.get("word")
                .and_then(Value::as_str)
                .is_some_and(|w| w.trim().eq_ignore_ascii_case(word))
        });
        let added = items.len() == prev_len;
        if added {
            let now_unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let entry_id = super::monotonic_now_ms();
            items.insert(
                0,
                json!({
                    "id": entry_id,
                    "word": word,
                    "phonetic": req.payload.get("phonetic").and_then(Value::as_str).unwrap_or(""),
                    "translation": req.payload.get("translation").cloned().unwrap_or(Value::Null),
                    "note": req.payload.get("note").and_then(Value::as_str).unwrap_or(""),
                    "timestamp": now_unix.to_string(),
                    "createdAtUnix": now_unix,
                }),
            );
        }
        write_json_array_file(&p_tv, &items)?;
        let count = items.len();
        let _ = reg_tv.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "translator",
                "translate:vocabChanged",
                json!({
                    "action": if added { "add" } else { "remove" },
                    "word": word,
                    "saved": added,
                    "count": count,
                }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({
            "success": true,
            "word": word,
            "saved": added,
            "count": count,
        }))
    })?;

    // 12. translate.getConfig -> 返回启用的 providers 列表与 primaryEngine，供 Overlay 划词译浮窗实时同步引擎下拉
    let tr_svc_gc = root.translate_service();
    let cfg_gc = root.config();
    root.register_host_fn("translate.getConfig", move |_req| {
        let settings = tr_svc_gc.load_settings();
        let primary = if !settings.active_profile_id.trim().is_empty() {
            settings.active_profile_id.clone()
        } else {
            cfg_gc.get_or("/translate/provider", "auto_free".to_string())
        };
        let mut providers: Vec<Value> = settings
            .profiles
            .iter()
            .filter(|p| p.enabled)
            .map(|p| {
                let detail = if !p.model.trim().is_empty() {
                    p.model.clone()
                } else {
                    p.display_name.clone()
                };
                json!({
                    "id": p.id,
                    "name": p.display_name,
                    "label": p.display_name,
                    "detail": detail,
                    "model": p.model,
                    "kind": p.kind,
                    "enabled": p.enabled,
                    "isFree": p.api_key.trim().is_empty(),
                })
            })
            .collect();
        if providers.is_empty() {
            providers = vec![
                json!({ "id": "edge_free", "name": "Microsoft Edge", "label": "Microsoft Edge", "detail": "Edge Free", "enabled": true, "isFree": true }),
                json!({ "id": "google_free", "name": "Google Translate", "label": "Google Translate", "detail": "Google Free", "enabled": true, "isFree": true }),
                json!({ "id": "bing_free", "name": "Bing Translate", "label": "Bing Translate", "detail": "Bing Free", "enabled": true, "isFree": true }),
                json!({ "id": "index_translate", "name": "Index-Translate", "label": "Index-Translate", "detail": "Bilibili Index", "enabled": true, "isFree": true }),
            ];
        }
        let zh_profile = cfg_gc.get_or("/translate/zhConvertProfile", "standard".to_string());
        Ok(json!({
            "success": true,
            "ok": true,
            "primaryEngine": primary,
            "engineId": primary,
            "provider": primary,
            "activeProfileId": settings.active_profile_id,
            "targetLang": settings.target_lang,
            "secondaryTargetLang": settings.secondary_target_lang,
            "zhConvertProfile": zh_profile,
            "providers": providers,
        }))
    })?;

    // 13. translate.replaceInPlace -> 归还前台焦点 + 经剪贴板 SelfWriteGuard 写入并模拟 Ctrl+V 原位替换
    let coord_rip = root.coordinator();
    root.register_host_fn("translate.replaceInPlace", move |req| {
        let text = req
            .payload
            .get("text")
            .or_else(|| req.payload.get("replacement"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if text.is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'text'"));
        }
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let delay_ms = req
            .payload
            .get("delayMs")
            .and_then(Value::as_u64)
            .unwrap_or(80)
            .clamp(10, 1000);
        let target_hwnd = req
            .payload
            .get("targetHwnd")
            .and_then(Value::as_i64)
            .unwrap_or(0) as isize;
        if dry_run {
            return Ok(json!({
                "success": true,
                "ok": true,
                "dryRun": true,
                "chars": text.chars().count(),
            }));
        }
        let wrote = crate::clipboard_win32::write_text_and_rich_to_os_clipboard(
            coord_rip.clipboard_mgr(),
            text,
            None,
            None,
        );
        if !wrote {
            return Err(RpcError::new(
                "CLIPBOARD_WRITE_FAILED",
                "failed to write replacement text to clipboard",
            ));
        }
        crate::clipboard_win32::schedule_synthetic_ctrl_v_paste(delay_ms, target_hwnd);
        Ok(json!({
            "success": true,
            "ok": true,
            "chars": text.chars().count(),
            "scheduledDelayMs": delay_ms,
        }))
    })?;

    // 14. translate.openSettings -> 通知 GPUI 设置中心打开并导航至翻译页
    let reg_os = root.registry();
    let br_os = root.bridge();
    root.register_host_fn("translate.openSettings", move |_req| {
        Ok(notify_resident(
            &reg_os,
            &br_os,
            ResidentRole::GpuiHost,
            "settings",
            "navigate",
            json!({
                "section": "translate",
                "tab": "translate",
                "page": "translate",
            }),
            false,
            true,
        ))
    })?;

    // 15. translate.orbRectChanged -> 接收划词翻译浮球屏幕矩形同步（避免未知方法报错）
    root.register_host_fn("translate.orbRectChanged", move |req| {
        Ok(json!({
            "success": true,
            "ok": true,
            "visible": req.payload.get("visible").and_then(Value::as_bool).unwrap_or(false),
        }))
    })?;

    // ── 2. todo.* (10 条) ────────────────────────────────────────────────────
    for (method, title, mode, pattern) in [
        ("todo.browseAttachmentFiles", "Select Todo Attachments", WorkerMode::ShellDialog, "*.*"),
        ("todo.browseImportFile", "Import Todo File", WorkerMode::ShellDialog, "*.json;*.ics;*.md;*.csv;*.db;*.sqlite"),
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
        let raw_url = req
            .payload
            .get("url")
            .or_else(|| req.payload.get("address"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let subject = req.payload.get("subject").and_then(Value::as_str).unwrap_or("");
        let body = req.payload.get("body").and_then(Value::as_str).unwrap_or("");
        let mut truncated_copied = false;

        let mailto = if !raw_url.is_empty() && subject.is_empty() && body.is_empty() {
            if raw_url.to_ascii_lowercase().starts_with("mailto:") {
                raw_url.to_string()
            } else {
                format!("mailto:{raw_url}")
            }
        } else {
            let addr = raw_url
                .strip_prefix("mailto:")
                .or_else(|| raw_url.strip_prefix("MAILTO:"))
                .unwrap_or(raw_url);
            let enc_sub = t3k_actions::text_transforms::url_encode_utf8(subject);
            let enc_body = t3k_actions::text_transforms::url_encode_utf8(body);
            let full = format!("mailto:{addr}?subject={enc_sub}&body={enc_body}");
            if full.len() > 1850 {
                // 超出 Windows ShellExecute mailto URL 长度上限时将完整正文写入剪贴板并回退简短邮件头
                let clip_payload = if subject.is_empty() {
                    body.to_string()
                } else {
                    format!("{subject}\r\n\r\n{body}")
                };
                let _ = copy_unicode_text_safely(&clip_payload);
                truncated_copied = true;
                format!("mailto:{addr}?subject={enc_sub}")
            } else {
                full
            }
        };
        open_whitelisted_url(&mailto)?;
        Ok(json!({
            "success": true,
            "truncatedCopied": truncated_copied,
        }))
    })?;

    root.register_host_fn("todo.pinListShortcut", move |req| {
        let list_id = req
            .payload
            .get("listId")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'listId'"))?;
        let raw_name = req
            .payload
            .get("listName")
            .or_else(|| req.payload.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(list_id);
        let safe_name = raw_name.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        let target_dir = req
            .payload
            .get("targetDir")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let place = req
                    .payload
                    .get("location")
                    .and_then(Value::as_str)
                    .unwrap_or("desktop");
                if place.eq_ignore_ascii_case("start_menu") {
                    crate::todo_reminder_daemon::resolve_start_menu_programs_dir()
                        .map(|d| d.join("Tools3000"))
                        .unwrap_or_else(std::env::temp_dir)
                } else {
                    std::env::var_os("USERPROFILE")
                        .map(|d| PathBuf::from(d).join("Desktop"))
                        .unwrap_or_else(std::env::temp_dir)
                }
            });
        let lnk_path = target_dir.join(format!("Tools3000 To Do - {safe_name}.lnk"));
        let host_exe = crate::supervisor::resolve_host_bin_dir().join(crate::constants::EXE_HOST_CORE);
        let args = format!("--todo-list={list_id}");
        crate::todo_reminder_daemon::create_windows_shell_shortcut_lnk(
            &lnk_path,
            &host_exe,
            &args,
            &format!("Tools3000 To Do - {raw_name}"),
            Some(&host_exe),
            Some("Yy1.Tools3000"),
        )
        .map_err(|e| RpcError::new("PIN_LIST_SHORTCUT_FAILED", e))?;
        let reveal = req
            .payload
            .get("reveal")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if reveal && req.payload.get("targetDir").is_none() {
            let _ = open_folder_or_select(&lnk_path, true);
        }
        Ok(json!({
            "success": true,
            "listId": list_id,
            "path": lnk_path.display().to_string(),
        }))
    })?;

    let dir_pr = data_dir.clone();
    root.register_host_fn("todo.printHtml", move |req| {
        let html = req
            .payload
            .get("html")
            .and_then(Value::as_str)
            .unwrap_or("<html><body></body></html>");
        let ts = super::monotonic_now_ms();
        let out = dir_pr
            .join("tmp_worker_jobs")
            .join(format!("todo_print_{ts}.html"));
        if let Some(p) = out.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let with_bom = if html.starts_with('\u{FEFF}') {
            html.to_string()
        } else {
            format!("\u{FEFF}{html}")
        };
        atomic_write_str(&out, &with_bom)
            .map_err(|e| RpcError::new("PRINT_HTML_FAILED", e.to_string()))?;
        let open_browser = req
            .payload
            .get("openBrowser")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if open_browser {
            let _ = open_folder_or_select(&out, false);
        }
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
        let att_dir = dir_sca.join("todo").join("attachments");
        let _ = std::fs::create_dir_all(&att_dir);

        // 1. 优先检测系统剪贴板 CF_HDROP 文件列表
        let clip_files = read_clipboard_hdrop_paths();
        if !clip_files.is_empty() {
            return Ok(json!({
                "success": true,
                "kind": "files",
                "paths": clip_files,
                "path": clip_files.first().cloned().unwrap_or_default(),
            }));
        }

        // 2. 其次检测剪贴板位图并存为托管 PNG 附件
        if let Some(img) = crate::input_exec::read_clipboard_image_png() {
            let ts = super::monotonic_now_ms();
            let dst = att_dir.join(format!("clip_{ts}.png"));
            t3k_system::fs_atomic::atomic_write_bytes(&dst, &img.png_bytes, true)
                .map_err(|e| RpcError::new("SAVE_ATTACHMENT_FAILED", e.to_string()))?;
            let path_s = dst.display().to_string();
            return Ok(json!({
                "success": true,
                "kind": "image",
                "width": img.width,
                "height": img.height,
                "paths": [path_s.clone()],
                "path": path_s,
            }));
        }

        // 3. 显式文本参数兜底（兼容旧调用与单测）
        if let Some(content) = req
            .payload
            .get("text")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let name = req
                .payload
                .get("fileName")
                .and_then(Value::as_str)
                .unwrap_or("clipboard_note.txt");
            let safe_name = name.replace(['\\', '/', ':', '*'], "_");
            let dst = att_dir.join(safe_name);
            atomic_write_str(&dst, content)
                .map_err(|e| RpcError::new("SAVE_ATTACHMENT_FAILED", e.to_string()))?;
            let path_s = dst.display().to_string();
            return Ok(json!({
                "success": true,
                "kind": "text",
                "paths": [path_s.clone()],
                "path": path_s,
            }));
        }

        Ok(json!({
            "success": false,
            "kind": "none",
            "paths": [],
            "error": "clipboard_has_no_file_or_image",
        }))
    })?;

    // ── 3. backup.* (6 条) ───────────────────────────────────────────────────
    for (method, title, dlg_mode, pat) in [
        ("backup.browseDirectory", "Select Backup Folder", "pick_folder", "*"),
        (
            "backup.chooseLocalExportPath",
            "Export Backup Package",
            "save_file",
            "*.t3kpack;*.enc.t3kpack",
        ),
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

    // backup.chooseLocalImportFile: 补全 .enc.t3kpack/.t3kbak/.json 过滤器并在选中后立即 inspect
    let reg_bci = root.registry();
    let dir_bci = data_dir.clone();
    let bkp_bci = root.backup_service();
    root.register_host_fn("backup.chooseLocalImportFile", move |req| {
        let passphrase = req
            .payload
            .get("passphrase")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut job = json!({
            "mode": "open_file",
            "title": "Import Backup Package",
            "filters": [
                {
                    "label": "Tools3000 Backup (*.t3kpack;*.enc.t3kpack;*.t3kbak;*.json)",
                    "pattern": "*.t3kpack;*.enc.t3kpack;*.t3kbak;*.json"
                },
                { "label": "All Files (*.*)", "pattern": "*.*" }
            ],
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        let mut dlg = dispatch_p4_worker_job(&reg_bci, &dir_bci, WorkerMode::ShellDialog, job);
        let picked = dlg
            .get("path")
            .and_then(Value::as_str)
            .or_else(|| {
                dlg.get("paths")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(picked_str) = picked {
            let p = PathBuf::from(&picked_str);
            if p.is_file() {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                if let Some(obj) = dlg.as_object_mut() {
                    obj.insert("path".to_string(), json!(picked_str));
                    obj.insert("sizeBytes".to_string(), json!(size));
                    match bkp_bci.inspect_local_file(&p, passphrase) {
                        Ok(summary) => {
                            let summary_val =
                                serde_json::to_value(&summary).unwrap_or_else(|_| json!({}));
                            obj.insert("valid".to_string(), json!(true));
                            obj.insert("summary".to_string(), summary_val.clone());
                            obj.insert("inspect".to_string(), summary_val);
                        }
                        Err(err) => {
                            obj.insert("valid".to_string(), json!(false));
                            obj.insert("inspectError".to_string(), json!(err));
                        }
                    }
                }
            }
        }
        Ok(dlg)
    })?;

    let comp_bi = root.compliance();
    let cfg_bi = root.config();
    let bkp_bi = root.backup_service();
    let sync_bi = root.domain_sync();
    let coord_bi = root.coordinator();
    root.register_host_fn("backup.importLocalPackage", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let passphrase = req
            .payload
            .get("passphrase")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let scope_override = req
            .payload
            .get("scope")
            .and_then(|v| serde_json::from_value::<t3k_backup::BackupScope>(v.clone()).ok());
        let p = probe_local_path_nonblocking(raw)?;
        if !comp_bi.locked_pointers().is_empty() && !cfg_bi.is_airgap_mode_enabled() {
            comp_bi.record_audit("backup.importLocalPackage", p.display().to_string(), "gpo_checked", "L2");
        }
        let res = bkp_bi
            .import_local_package_with_scope(&p, passphrase, scope_override.as_ref())
            .map_err(|e| RpcError::new("BACKUP_IMPORT_FAILED", e))?;
        sync_bi.on_config_key_changed("/");
        sync_bi.flush_pending();
        coord_bi.publish_visual_snapshot_and_broadcast();
        comp_bi.record_audit("backup.importLocalPackage", p.display().to_string(), "ok", "L2");
        Ok(res)
    })?;

    let bkp_il = root.backup_service();
    root.register_host_fn("backup.inspectLocalFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let passphrase = req
            .payload
            .get("passphrase")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let p = probe_local_path_nonblocking(raw)?;
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        match bkp_il.inspect_local_file(&p, passphrase) {
            Ok(summary) => Ok(json!({
                "valid": true,
                "success": true,
                "path": p.display().to_string(),
                "sizeBytes": size,
                "summary": summary,
            })),
            Err(err) => Ok(json!({
                "valid": false,
                "success": false,
                "path": p.display().to_string(),
                "sizeBytes": size,
                "error": err,
            })),
        }
    })?;

    let comp_bs = root.compliance();
    let cfg_bs = root.config();
    let bkp_bs = root.backup_service();
    let sync_bs = root.domain_sync();
    let coord_bs = root.coordinator();
    root.register_host_fn("backup.syncNow", move |req| {
        check_airgap(&comp_bs, &cfg_bs, "backup.syncNow", "backup_remote_sync")?;
        let direction = req
            .payload
            .get("direction")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("auto");
        let passphrase = req
            .payload
            .get("passphrase")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let draft = req
            .payload
            .get("draft")
            .or_else(|| req.payload.get("settings"))
            .filter(|v| v.is_object());
        let force_upload = req
            .payload
            .get("forceUpload")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let res = bkp_bs
            .sync_now_with_options(direction, passphrase, draft, force_upload)
            .map_err(|e| RpcError::new("BACKUP_SYNC_FAILED", e))?;
        let pulled_or_restored = res
            .get("restored")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || res
                .get("action")
                .and_then(Value::as_str)
                .is_some_and(|a| {
                    matches!(
                        a,
                        "downloaded" | "restored" | "pulled" | "pull" | "restore"
                    )
                })
            || direction.eq_ignore_ascii_case("pull")
            || direction.eq_ignore_ascii_case("download");
        if pulled_or_restored {
            sync_bs.on_config_key_changed("/");
            sync_bs.flush_pending();
            coord_bs.publish_visual_snapshot_and_broadcast();
        }
        Ok(res)
    })?;

    // ── 4. history.* (3 条；feedback.* 已独立由 feedback_ops.rs 注册，避免重复路由) ──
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

fn read_clipboard_hdrop_paths() -> Vec<String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetClipboardData(u_format: u32) -> *mut c_void;
        }
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn DragQueryFileW(
                h_drop: *mut c_void,
                i_file: u32,
                lpsz_file: *mut u16,
                cch: u32,
            ) -> u32;
        }
        const CF_HDROP: u32 = 15;
        let mut sess = t3k_clipboard::ScopedClipboardSession::new_win32();
        if !sess.open(0, 2, 10, None) {
            return Vec::new();
        }
        unsafe {
            let h = GetClipboardData(CF_HDROP);
            if h.is_null() {
                return Vec::new();
            }
            let count = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
            let mut paths = Vec::with_capacity(count.min(128) as usize);
            for i in 0..count.min(128) {
                let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0);
                if len == 0 || len > 4096 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let got = DragQueryFileW(h, i, buf.as_mut_ptr(), len + 1);
                if got > 0 {
                    paths.push(String::from_utf16_lossy(&buf[..got as usize]));
                }
            }
            paths
        }
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use t3k_extension_sdk::RpcRequest;

    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn translate_vocab_csv_anki_export_and_history_work() {
        let root = make_test_root("TranslateRpc");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_dir = std::env::temp_dir().join(format!(
            "t3k_tr_export_{}_{}",
            std::process::id(),
            nanos
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let _ = std::fs::create_dir_all(&tmp_dir);

        let tv = root.dispatch_rpc(RpcRequest {
            method: "translate.toggleVocab".to_string(),
            trace_id: "tr-v1".to_string(),
            payload: json!({
                "word": "ephemeral",
                "phonetic": "/ɪˈfɛmərəl/",
                "translation": "短暂的",
                "note": "=test_formula"
            }),
        });
        assert!(tv.ok);
        let tv_data = tv.data.unwrap();
        assert_eq!(tv_data["saved"], json!(true));
        assert_eq!(tv_data["count"], json!(1));

        let gv = root.dispatch_rpc(RpcRequest {
            method: "translate.getVocab".to_string(),
            trace_id: "tr-v2".to_string(),
            payload: json!({}),
        });
        assert!(gv.ok);
        assert_eq!(gv.data.unwrap()["items"][0]["phonetic"], json!("/ɪˈfɛmərəl/"));

        let csv_path = tmp_dir.join("vocab.csv");
        let exp_csv = root.dispatch_rpc(RpcRequest {
            method: "translate.exportVocab".to_string(),
            trace_id: "tr-v3".to_string(),
            payload: json!({ "format": "csv", "path": csv_path.display().to_string() }),
        });
        assert!(exp_csv.ok);
        let csv_bytes = std::fs::read(&csv_path).unwrap();
        assert!(csv_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let csv_text = String::from_utf8_lossy(&csv_bytes);
        assert!(csv_text.contains("ephemeral"));
        assert!(csv_text.contains("'=test_formula"));

        let anki_path = tmp_dir.join("vocab.txt");
        let exp_anki = root.dispatch_rpc(RpcRequest {
            method: "translate.exportVocab".to_string(),
            trace_id: "tr-v4".to_string(),
            payload: json!({ "format": "anki", "path": anki_path.display().to_string() }),
        });
        assert!(exp_anki.ok);
        let anki_text = std::fs::read_to_string(&anki_path).unwrap();
        assert!(anki_text.contains("ephemeral /ɪˈfɛmərəl/\t短暂的 (=test_formula)"));

        let clr = root.dispatch_rpc(RpcRequest {
            method: "translate.clearHistory".to_string(),
            trace_id: "tr-h1".to_string(),
            payload: json!({}),
        });
        assert!(clr.ok);
        let gh = root.dispatch_rpc(RpcRequest {
            method: "translate.getHistory".to_string(),
            trace_id: "tr-h2".to_string(),
            payload: json!({}),
        });
        assert!(gh.ok);
        assert_eq!(gh.data.unwrap()["items"], json!([]));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn convert_chinese_script_supports_auto_s2t_t2s_and_returns_script_stats() {
        let root = make_test_root("ConvertZhScript");

        let auto_s2t = root.dispatch_rpc(RpcRequest {
            method: "translate.convertChineseScript".to_string(),
            trace_id: "zh-1".to_string(),
            payload: json!({ "text": "简体中文软件设置", "direction": "auto" }),
        });
        assert!(auto_s2t.ok);
        let d1 = auto_s2t.data.unwrap();
        assert_eq!(d1["toTraditional"], json!(true));
        assert_eq!(d1["sourceScript"], json!("simplified"));
        assert_eq!(d1["targetScript"], json!("traditional"));
        assert_eq!(d1["changed"], json!(true));
        assert!(d1["changedChars"].as_u64().unwrap_or(0) > 0);
        assert_eq!(d1["text"], json!("簡體中文軟件設置"));

        let auto_t2s = root.dispatch_rpc(RpcRequest {
            method: "translate.convertChineseScript".to_string(),
            trace_id: "zh-2".to_string(),
            payload: json!({ "text": "簡體中文軟件設置", "direction": "auto" }),
        });
        assert!(auto_t2s.ok);
        let d2 = auto_t2s.data.unwrap();
        assert_eq!(d2["toTraditional"], json!(false));
        assert_eq!(d2["sourceScript"], json!("traditional"));
        assert_eq!(d2["targetScript"], json!("simplified"));
        assert_eq!(d2["changed"], json!(true));
        assert_eq!(d2["text"], json!("简体中文软件设置"));

        let explicit_t2s = root.dispatch_rpc(RpcRequest {
            method: "translate.convertChineseScript".to_string(),
            trace_id: "zh-3".to_string(),
            payload: json!({ "text": "軟體設定", "direction": "t2s" }),
        });
        assert!(explicit_t2s.ok);
        assert_eq!(explicit_t2s.data.unwrap()["toTraditional"], json!(false));
    }
}
