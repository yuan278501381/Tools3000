//! `hotkey.*` (5) / `i18n.*` (6) / `stats.*` (3) 补齐路由。

use std::path::PathBuf;

use serde_json::{Value, json};
use t3k_extension_sdk::RpcError;
use t3k_i18n::{list_custom_language_packs, parse_language_tag};
use t3k_system::fs_atomic::atomic_write_str;

use crate::composition::HostCompositionRoot;
use crate::settings_compat_rpc::{clear_stats_all_in_ledger, clear_stats_today_in_ledger};

use super::{check_and_set_pointer, open_folder_or_select};

fn sanitize_pack_id(raw: &str) -> Result<String, RpcError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(RpcError::new("INVALID_PACK_ID", "invalid custom language pack id"));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // ── 1. hotkey.* (5 条) ───────────────────────────────────────────────────
    let cfg_fs = root.config();
    root.register_host_fn("hotkey.getFullscreenPolicy", move |_req| {
        let enabled = cfg_fs
            .get_value("/hotkeys/fullscreenSuspendEnabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let exempt = cfg_fs
            .get_value("/hotkeys/fullscreenExempt")
            .unwrap_or_else(|| json!([]));
        Ok(json!({
            "fullscreenSuspendEnabled": enabled,
            "exemptHotkeys": exempt,
        }))
    })?;

    let cfg_fh = root.config();
    let sync_fh = root.domain_sync();
    let comp_fh = root.compliance();
    let hk_fh = root.hotkeys();
    root.register_host_fn("hotkey.setForceHook", move |req| {
        let name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing hotkey 'name'"))?;
        let force_hook = req
            .payload
            .get("forceHook")
            .or_else(|| req.payload.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ptr = format!("/hotkeys/forceHook/{name}");
        check_and_set_pointer(&comp_fh, &cfg_fh, &sync_fh, "hotkey.setForceHook", &ptr, json!(force_hook))?;
        hk_fh.sync_policies_from_config(&cfg_fh);
        Ok(json!({ "success": true, "name": name, "forceHook": force_hook }))
    })?;

    let cfg_fe = root.config();
    let sync_fe = root.domain_sync();
    let comp_fe = root.compliance();
    let hk_fe = root.hotkeys();
    root.register_host_fn("hotkey.setFullscreenExempt", move |req| {
        let list = req
            .payload
            .get("exemptHotkeys")
            .or_else(|| req.payload.get("names"))
            .cloned()
            .unwrap_or_else(|| req.payload.clone());
        check_and_set_pointer(
            &comp_fe,
            &cfg_fe,
            &sync_fe,
            "hotkey.setFullscreenExempt",
            "/hotkeys/fullscreenExempt",
            list.clone(),
        )?;
        hk_fe.sync_policies_from_config(&cfg_fe);
        Ok(json!({ "success": true, "exemptHotkeys": list }))
    })?;

    let cfg_ge = root.config();
    let sync_ge = root.domain_sync();
    let comp_ge = root.compliance();
    let hk_ge = root.hotkeys();
    root.register_host_fn("hotkey.setGlobalExclusions", move |req| {
        let procs = req
            .payload
            .get("excludedProcesses")
            .cloned()
            .unwrap_or_else(|| req.payload.clone());
        check_and_set_pointer(
            &comp_ge,
            &cfg_ge,
            &sync_ge,
            "hotkey.setGlobalExclusions",
            "/hotkeys/excludedProcesses",
            procs.clone(),
        )?;
        hk_ge.sync_policies_from_config(&cfg_ge);
        Ok(json!({ "success": true, "excludedProcesses": procs }))
    })?;

    let cfg_he = root.config();
    let sync_he = root.domain_sync();
    let comp_he = root.compliance();
    let hk_he = root.hotkeys();
    root.register_host_fn("hotkey.setHotkeyExclusions", move |req| {
        let name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing hotkey 'name'"))?;
        let procs = req
            .payload
            .get("excludedProcesses")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let ptr = format!("/hotkeys/perHotkeyExclusions/{name}");
        check_and_set_pointer(
            &comp_he,
            &cfg_he,
            &sync_he,
            "hotkey.setHotkeyExclusions",
            &ptr,
            procs.clone(),
        )?;
        hk_he.sync_policies_from_config(&cfg_he);
        Ok(json!({ "success": true, "name": name, "excludedProcesses": procs }))
    })?;

    // ── 2. i18n.* (6 条) ─────────────────────────────────────────────────────
    let locales_dir = data_dir.join("locales");

    let dir_exp = locales_dir.clone();
    root.register_host_fn("i18n.exportLanguagePack", move |req| {
        let lang = req
            .payload
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("en");
        let parsed = parse_language_tag(lang);
        let out_path = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_exp.join(format!("{}.custom.json", parsed.canonical_tag())));
        if let Some(p) = out_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let template = json!({
            "id": parsed.canonical_tag(),
            "name": parsed.canonical_tag(),
            "rtl": parsed.is_rtl(),
            "entries": {},
        });
        let raw = serde_json::to_string_pretty(&template)
            .map_err(|e| RpcError::new("EXPORT_PACK_FAILED", e.to_string()))?;
        atomic_write_str(&out_path, &raw)
            .map_err(|e| RpcError::new("EXPORT_PACK_WRITE_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "path": out_path.display().to_string() }))
    })?;

    let dir_pay = locales_dir.clone();
    root.register_host_fn("i18n.getCustomPackPayload", move |req| {
        let id = sanitize_pack_id(
            req.payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )?;
        let candidate = dir_pay.join(format!("{id}.json"));
        if !candidate.is_file() {
            return Err(RpcError::new("PACK_NOT_FOUND", format!("pack not found: {id}")));
        }
        let raw = std::fs::read_to_string(&candidate)
            .map_err(|e| RpcError::new("PACK_READ_FAILED", e.to_string()))?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| RpcError::new("PACK_INVALID_JSON", e.to_string()))?;
        Ok(json!({ "id": id, "payload": val }))
    })?;

    let dir_imp = locales_dir.clone();
    root.register_host_fn("i18n.importLanguagePack", move |req| {
        let _ = std::fs::create_dir_all(&dir_imp);
        let (id, val) = if let Some(path) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| RpcError::new("PACK_READ_FAILED", e.to_string()))?;
            let v: Value = serde_json::from_str(&raw)
                .map_err(|e| RpcError::new("PACK_INVALID_JSON", e.to_string()))?;
            let stem = PathBuf::from(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("custom")
                .to_string();
            let id = sanitize_pack_id(v.get("id").and_then(Value::as_str).unwrap_or(&stem))?;
            (id, v)
        } else {
            let id = sanitize_pack_id(
                req.payload
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("custom"),
            )?;
            let v = req
                .payload
                .get("payload")
                .cloned()
                .unwrap_or_else(|| req.payload.clone());
            (id, v)
        };
        let dst = dir_imp.join(format!("{id}.json"));
        let raw = serde_json::to_string_pretty(&val)
            .map_err(|e| RpcError::new("PACK_SERIALIZE_FAILED", e.to_string()))?;
        atomic_write_str(&dst, &raw)
            .map_err(|e| RpcError::new("PACK_WRITE_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "id": id, "path": dst.display().to_string() }))
    })?;

    let dir_open = locales_dir.clone();
    root.register_host_fn("i18n.openCustomPacksFolder", move |_req| {
        let _ = std::fs::create_dir_all(&dir_open);
        let _ = open_folder_or_select(&dir_open, false);
        Ok(json!({ "success": true, "path": dir_open.display().to_string() }))
    })?;

    let dir_rel = locales_dir.clone();
    root.register_host_fn("i18n.reloadCustomPacks", move |_req| {
        let packs = if dir_rel.is_dir() {
            list_custom_language_packs(&dir_rel)
        } else {
            Vec::new()
        };
        Ok(json!({ "success": true, "packs": packs }))
    })?;

    let dir_rm = locales_dir;
    root.register_host_fn("i18n.removeCustomPack", move |req| {
        let id = sanitize_pack_id(
            req.payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )?;
        let dst = dir_rm.join(format!("{id}.json"));
        let removed = if dst.is_file() {
            std::fs::remove_file(&dst).is_ok()
        } else {
            false
        };
        Ok(json!({ "success": true, "id": id, "removed": removed }))
    })?;

    // ── 3. stats.* (3 条) ────────────────────────────────────────────────────
    let dir_ca = data_dir.clone();
    let st_ca = root.stats();
    let comp_ca = root.compliance();
    root.register_host_fn("stats.clearAll", move |_req| {
        clear_stats_all_in_ledger(&dir_ca, &st_ca);
        comp_ca.record_audit("stats.clearAll", "input_stats", "ok", "L2");
        Ok(json!({ "success": true }))
    })?;

    let dir_ct = data_dir;
    let st_ct = root.stats();
    let comp_ct = root.compliance();
    root.register_host_fn("stats.clearToday", move |_req| {
        clear_stats_today_in_ledger(&dir_ct, &st_ct);
        comp_ct.record_audit("stats.clearToday", "input_stats_today", "ok", "L2");
        Ok(json!({ "success": true }))
    })?;

    let cfg_su = root.config();
    let sync_su = root.domain_sync();
    let comp_su = root.compliance();
    let st_su = root.stats();
    root.register_host_fn("stats.updateSettings", move |req| {
        if let Some(obj) = req.payload.as_object() {
            for (k, v) in obj {
                let ptr = format!("/stats/{k}");
                check_and_set_pointer(&comp_su, &cfg_su, &sync_su, "stats.updateSettings", &ptr, v.clone())?;
            }
            if let Some(b) = obj.get("enabled").and_then(Value::as_bool) {
                st_su.set_collection_enabled(b);
            }
            if let Some(b) = obj.get("countKeyRepeat").and_then(Value::as_bool) {
                st_su.set_count_key_repeat(b);
            }
        }
        Ok(json!({ "success": true }))
    })?;

    Ok(())
}
