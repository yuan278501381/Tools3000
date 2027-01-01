//! `hotkey.*` (5) / `i18n.*` (6) / `stats.*` (3) 补齐路由。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_extension_sdk::RpcError;
use t3k_hooks::{HotkeyDef, HotkeyManager, HotkeySafetyLevel, ShortcutScope};
use t3k_i18n::{
    list_custom_language_packs, parse_language_tag, resolve_custom_pack_file_path_in_dir,
    validate_custom_language_pack_bytes,
};
use t3k_system::fs_atomic::atomic_write_str;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ManagedProcessRegistry, ResidentRole, WorkerMode};
use crate::settings_compat_rpc::{
    STATS_LEDGER_LOCK, StatsDayBucket, StatsLedger, clear_stats_all_in_ledger,
    clear_stats_today_in_ledger, current_local_date_ymd, day_bucket_to_json,
    ensure_stats_ledger_synced, get_domain_object,
};

use super::{check_and_set_pointer, dispatch_p4_worker_job, open_folder_or_select};

fn resolve_official_ui_bundle_name(lang: t3k_i18n::UiLanguage) -> &'static str {
    match lang {
        t3k_i18n::UiLanguage::ZhCN => "zh",
        t3k_i18n::UiLanguage::ZhTW => "zh-TW",
        t3k_i18n::UiLanguage::EnUS => "en",
        t3k_i18n::UiLanguage::JaJP => "ja",
        t3k_i18n::UiLanguage::KoKR => "ko",
        t3k_i18n::UiLanguage::RuRU => "ru",
        t3k_i18n::UiLanguage::PtBR => "pt-BR",
        t3k_i18n::UiLanguage::EsES => "es",
        t3k_i18n::UiLanguage::DeDE => "de",
        t3k_i18n::UiLanguage::FrFR => "fr",
        t3k_i18n::UiLanguage::PlPL => "pl",
        t3k_i18n::UiLanguage::TrTR => "tr",
        t3k_i18n::UiLanguage::ViVN => "vi",
        t3k_i18n::UiLanguage::ItIT => "it",
        t3k_i18n::UiLanguage::IdID => "id",
        t3k_i18n::UiLanguage::ArSA => "ar",
    }
}

fn load_export_ui_and_native_entries(
    base_lang: t3k_i18n::UiLanguage,
    ui_override: Option<&Value>,
) -> (Value, Value) {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let cwd = std::env::current_dir().unwrap_or_else(|_| manifest_root.clone());

    let ui_val = if let Some(Value::Object(m)) = ui_override
        && !m.is_empty()
    {
        Value::Object(m.clone())
    } else {
        let bundle = resolve_official_ui_bundle_name(base_lang);
        let ui_candidates = [
            exe_dir.as_ref().map(|d| d.join("resources").join("i18n").join("locales").join(format!("{bundle}.json"))),
            exe_dir.as_ref().map(|d| d.join("i18n").join("locales").join(format!("{bundle}.json"))),
            Some(manifest_root.join("i18n").join("locales").join(format!("{bundle}.json"))),
            Some(cwd.join("i18n").join("locales").join(format!("{bundle}.json"))),
        ];
        ui_candidates
            .into_iter()
            .flatten()
            .find_map(|p| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()))
            .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            .unwrap_or_else(|| json!({ "common": { "save": "Save", "cancel": "Cancel" } }))
    };

    let native_dir = t3k_i18n::resolve_native_locales_dir(
        exe_dir.as_deref(),
        &cwd,
        &[manifest_root.as_path(), cwd.as_path()],
    );
    let native_val = if let Some(nd) = native_dir {
        let file_tag = if base_lang == t3k_i18n::UiLanguage::EnUS {
            "zh-CN"
        } else {
            base_lang.canonical_tag()
        };
        let npath = nd.join(format!("{file_tag}.json"));
        if let Ok(raw) = std::fs::read_to_string(npath)
            && let Ok(Value::Object(raw_map)) = serde_json::from_str::<Value>(&raw)
            && !raw_map.is_empty()
        {
            if base_lang == t3k_i18n::UiLanguage::EnUS {
                let mut en_map = Map::new();
                for (k, _) in raw_map {
                    let en_text = k
                        .split_once(t3k_i18n::constants::NATIVE_COMPOSITE_KEY_SEP)
                        .map(|(_, e)| e.to_string())
                        .unwrap_or_else(|| k.clone());
                    if !en_text.is_empty() {
                        en_map.insert(k, json!(en_text));
                    }
                }
                Value::Object(en_map)
            } else {
                let mut clean_map = Map::new();
                for (k, v) in raw_map {
                    let Some(s) = v.as_str() else {
                        continue;
                    };
                    if s.is_empty() || t3k_logging::contains_native_emoji(s) {
                        continue;
                    }
                    let (built_in_zh, base_en) = match k.find(t3k_i18n::constants::NATIVE_COMPOSITE_KEY_SEP) {
                        Some(sep) => (&k[..sep], &k[sep + t3k_i18n::constants::NATIVE_COMPOSITE_KEY_SEP.len()..]),
                        None => ("", k.as_str()),
                    };
                    if t3k_i18n::is_untranslated_identity_native_overlay_entry(
                        base_lang, &k, s, built_in_zh, base_en,
                    ) {
                        continue;
                    }
                    if t3k_i18n::extract_positional_placeholders(base_en)
                        != t3k_i18n::extract_positional_placeholders(s)
                    {
                        continue;
                    }
                    let (bpf, _, _) = t3k_i18n::extract_printf_placeholders(base_en);
                    let (vpf, unsafe_n, dangling) = t3k_i18n::extract_printf_placeholders(s);
                    if unsafe_n || bpf != vpf || (!bpf.is_empty() && dangling) {
                        continue;
                    }
                    clean_map.insert(k, json!(s));
                }
                if clean_map.is_empty() {
                    json!({ "Save": "Save" })
                } else {
                    Value::Object(clean_map)
                }
            }
        } else {
            json!({ "Save": "Save" })
        }
    } else {
        json!({ "Save": "Save" })
    };

    (ui_val, native_val)
}

fn dispatch_i18n_set_language_via_bridge(
    bridge: &t3k_ipc::MessageBridge,
    trace_id: &str,
    language: &str,
) -> Option<String> {
    let resp = bridge.dispatch_sync(t3k_extension_sdk::RpcRequest {
        method: "i18n.setLanguage".to_string(),
        trace_id: trace_id.to_string(),
        payload: json!({ "language": language }),
    });
    resp.data
        .and_then(|d| d.get("language").and_then(Value::as_str).map(str::to_string))
}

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
    let hk_fs = root.hotkeys();
    root.register_host_fn("hotkey.getFullscreenPolicy", move |_req| {
        let mode = cfg_fs
            .get_value("/general/fullscreenMode")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "smart".to_string());
        let suspend_scope = hk_fs.fullscreen_suspend_scope() as u8;
        let fullscreen_suspended = suspend_scope != 0;
        let capture_auto_bypass = cfg_fs
            .get_value("/capture/autoBypassFullscreen")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let enabled = cfg_fs
            .get_value("/hotkeys/fullscreenSuspendEnabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(mode != "off");
        let user_exempt: Vec<String> = cfg_fs
            .get_value(t3k_hooks::constants::USER_FULLSCREEN_EXEMPT_CONFIG_KEY)
            .and_then(|v| v.as_array().cloned())
            .map(|arr| {
                arr.into_iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut eff_exempt: Vec<String> = hk_fs
            .snapshot_all()
            .into_iter()
            .filter(|e| e.fullscreen_exempt)
            .map(|e| e.name)
            .collect();
        eff_exempt.sort();
        eff_exempt.dedup();
        Ok(json!({
            "fullscreenMode": mode,
            "suspendScope": suspend_scope,
            "fullscreenSuspended": fullscreen_suspended,
            "captureAutoBypassFullscreen": capture_auto_bypass,
            "fullscreenSuspendEnabled": enabled,
            "exemptHotkeys": user_exempt,
            "effectiveExemptHotkeys": eff_exempt,
        }))
    })?;

    let cfg_fh = root.config();
    let sync_fh = root.domain_sync();
    let comp_fh = root.compliance();
    let hk_fh = root.hotkeys();
    let reg_fh = root.registry();
    root.register_host_fn("hotkey.setForceHook", move |req| {
        let name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing hotkey 'name'"))?;
        let force_hook = req
            .payload
            .get("enabled")
            .or_else(|| req.payload.get("forceHook"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ptr = t3k_hooks::constants::FORCE_HOOK_HOTKEYS_CONFIG_KEY;
        if let Err(err) = comp_fh.check_write_pointer(ptr) {
            comp_fh.record_audit("hotkey.setForceHook", ptr, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        if !hk_fh.set_force_hook_hotkey(name, force_hook) {
            return Ok(json!({
                "success": false,
                "error": "hotkey_cannot_force_hook",
                "name": name,
            }));
        }
        let mut list: Vec<String> = cfg_fh
            .get_value(ptr)
            .and_then(|v| v.as_array().cloned())
            .map(|arr| {
                arr.into_iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .filter(|s| !s.trim().is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if force_hook {
            if !list.iter().any(|x| x == name) {
                list.push(name.to_string());
            }
        } else {
            list.retain(|x| x != name);
        }
        list.sort();
        list.dedup();
        check_and_set_pointer(&comp_fh, &cfg_fh, &sync_fh, "hotkey.setForceHook", ptr, json!(list))?;
        hk_fh.sync_policies_from_config(&cfg_fh);
        let snap = hk_fh.snapshot_entry(name);
        let registered = snap.as_ref().is_some_and(|s| s.registered);
        let conflict = snap
            .as_ref()
            .is_some_and(|s| !s.registered && !s.def.is_empty() && s.armed);
        let _ = reg_fh.send_resident_envelope(
            crate::managed_registry::ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "settings",
                "hotkeys:changed",
                json!({ "name": name, "forceHook": force_hook, "forceHookHotkeys": list }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({
            "success": true,
            "name": name,
            "forceHook": force_hook,
            "registered": registered,
            "conflict": conflict,
            "conflictType": if conflict { "external" } else { "none" },
            "forceHookHotkeys": list,
        }))
    })?;

    let cfg_fe = root.config();
    let sync_fe = root.domain_sync();
    let comp_fe = root.compliance();
    let hk_fe = root.hotkeys();
    let reg_fe = root.registry();
    root.register_host_fn("hotkey.setFullscreenExempt", move |req| {
        let ptr = t3k_hooks::constants::USER_FULLSCREEN_EXEMPT_CONFIG_KEY;
        let mut list: Vec<String> = cfg_fe
            .get_value(ptr)
            .and_then(|v| v.as_array().cloned())
            .map(|arr| {
                arr.into_iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .filter(|s| !s.trim().is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let single_name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let single_exempt = req.payload.get("exempt").and_then(Value::as_bool);

        if let (Some(name), Some(exempt)) = (single_name, single_exempt) {
            if exempt {
                if !list.iter().any(|x| x == name) {
                    list.push(name.to_string());
                }
            } else {
                list.retain(|x| x != name);
            }
            list.sort();
            list.dedup();
            check_and_set_pointer(&comp_fe, &cfg_fe, &sync_fe, "hotkey.setFullscreenExempt", ptr, json!(list))?;
            hk_fe.sync_policies_from_config(&cfg_fe);
            let eff = hk_fe
                .snapshot_entry(name)
                .map(|s| s.fullscreen_exempt)
                .unwrap_or(exempt);
            let _ = reg_fe.send_resident_envelope(
                crate::managed_registry::ResidentRole::GpuiHost,
                &t3k_ipc::HostEnvelope::event(
                    "settings",
                    "hotkeys:changed",
                    json!({ "name": name, "fullscreenExempt": eff, "userFullscreenExempt": exempt, "exemptHotkeys": list }),
                ),
                t3k_ipc::OutboundPriority::Normal,
            );
            return Ok(json!({
                "success": true,
                "name": name,
                "fullscreenExempt": eff,
                "userFullscreenExempt": exempt,
                "exemptHotkeys": list,
            }));
        }

        let arr = req
            .payload
            .get("exemptHotkeys")
            .or_else(|| req.payload.get("names"))
            .and_then(Value::as_array)
            .or_else(|| req.payload.as_array())
            .cloned()
            .unwrap_or_default();
        list = arr
            .into_iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .collect();
        list.sort();
        list.dedup();
        check_and_set_pointer(&comp_fe, &cfg_fe, &sync_fe, "hotkey.setFullscreenExempt", ptr, json!(list))?;
        hk_fe.sync_policies_from_config(&cfg_fe);
        Ok(json!({ "success": true, "exemptHotkeys": list }))
    })?;

    let cfg_ge = root.config();
    let sync_ge = root.domain_sync();
    let comp_ge = root.compliance();
    let hk_ge = root.hotkeys();
    root.register_host_fn("hotkey.setGlobalExclusions", move |req| {
        let apps: Vec<String> = req
            .payload
            .get("apps")
            .or_else(|| req.payload.get("excludedProcesses"))
            .and_then(Value::as_array)
            .or_else(|| req.payload.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        check_and_set_pointer(
            &comp_ge,
            &cfg_ge,
            &sync_ge,
            "hotkey.setGlobalExclusions",
            "/hotkeys/globalExcludedApps",
            json!(apps),
        )?;
        let _ = cfg_ge.set_value("/hotkeys/excludedProcesses", json!(apps));
        hk_ge.sync_policies_from_config(&cfg_ge);
        Ok(json!({ "success": true, "apps": apps, "excludedProcesses": apps }))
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
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing hotkey 'name'"))?;
        let apps: Vec<String> = req
            .payload
            .get("apps")
            .or_else(|| req.payload.get("excludedProcesses"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let ptr = format!("/hotkeys/perHotkeyExcludedApps/{name}");
        check_and_set_pointer(
            &comp_he,
            &cfg_he,
            &sync_he,
            "hotkey.setHotkeyExclusions",
            &ptr,
            json!(apps),
        )?;
        hk_he.sync_policies_from_config(&cfg_he);
        Ok(json!({ "success": true, "name": name, "apps": apps, "excludedProcesses": apps }))
    })?;

    // ── 2. i18n.* (6 条) ─────────────────────────────────────────────────────
    let locales_dir = data_dir.join("locales");

    let dir_exp = locales_dir.clone();
    let reg_exp = root.registry();
    let data_dir_exp = data_dir.clone();
    root.register_host_fn("i18n.exportLanguagePack", move |req| {
        let lang = req
            .payload
            .get("baseLang")
            .or_else(|| req.payload.get("language"))
            .and_then(Value::as_str)
            .unwrap_or("zh-CN");
        let parsed = parse_language_tag(lang);
        let mode = req
            .payload
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("current");
        let is_template = matches!(mode, "template" | "new-language");
        let pack_id = req
            .payload
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| t3k_i18n::is_valid_custom_pack_id(s))
            .map(str::to_string)
            .unwrap_or_else(|| {
                if is_template {
                    format!("custom_{}", parsed.canonical_tag().to_ascii_lowercase().replace('-', "_"))
                } else {
                    parsed.canonical_tag().to_string()
                }
            });

        let explicit_path = req
            .payload
            .get("filePath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let out_path = if let Some(p) = explicit_path {
            p
        } else if req.payload.get("dryRunForTest").and_then(Value::as_bool) == Some(true) {
            dir_exp.join(format!("{pack_id}.t3klang.json"))
        } else {
            let _ = std::fs::create_dir_all(&dir_exp);
            let dlg = dispatch_p4_worker_job(
                &reg_exp,
                &data_dir_exp,
                WorkerMode::ShellDialog,
                json!({
                    "mode": "save_file",
                    "title": "Export Tools3000 Language Pack",
                    "defaultFileName": format!("{pack_id}.t3klang.json"),
                    "initialDirectory": dir_exp.display().to_string(),
                    "filters": [{ "label": "Tools3000 Language Pack (*.t3klang.json;*.json)", "pattern": "*.t3klang.json;*.json" }],
                }),
            );
            if dlg.get("cancelled").and_then(Value::as_bool) == Some(true) {
                return Ok(json!({ "success": false, "cancelled": true }));
            }
            let Some(sel) = dlg
                .get("selectedPath")
                .or_else(|| dlg.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(json!({
                    "success": false,
                    "cancelled": true,
                    "error": dlg.get("error").cloned().unwrap_or(json!("save_dialog_unavailable")),
                }));
            };
            PathBuf::from(sel)
        };

        if let Some(p) = out_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let (ui_val, native_val) =
            load_export_ui_and_native_entries(parsed, req.payload.get("uiEntries"));
        let template = json!({
            "schemaVersion": t3k_i18n::constants::CUSTOM_LANGUAGE_PACK_SCHEMA_VERSION,
            "meta": {
                "id": pack_id,
                "name": if is_template { format!("Custom ({})", parsed.english_name()) } else { parsed.english_name().to_string() },
                "nativeName": if is_template { format!("Custom ({})", parsed.native_name()) } else { parsed.native_name().to_string() },
                "baseLocale": parsed.canonical_tag(),
                "dir": if parsed.is_rtl() { "rtl" } else { "ltr" },
                "appVersion": crate::constants::APP_VERSION,
            },
            "ui": ui_val,
            "native": native_val,
        });
        let raw = serde_json::to_string_pretty(&template)
            .map_err(|e| RpcError::new("EXPORT_PACK_FAILED", e.to_string()))?;
        atomic_write_str(&out_path, &raw)
            .map_err(|e| RpcError::new("EXPORT_PACK_WRITE_FAILED", e.to_string()))?;
        let out_str = out_path.display().to_string();
        Ok(json!({
            "success": true,
            "id": pack_id,
            "mode": mode,
            "baseLocale": parsed.canonical_tag(),
            "path": out_str,
            "filePath": out_str,
            "uiEntryCount": template["ui"].as_object().map(|m| m.len()).unwrap_or(0),
            "nativeEntryCount": template["native"].as_object().map(|m| m.len()).unwrap_or(0),
        }))
    })?;

    let dir_pay = locales_dir.clone();
    root.register_host_fn("i18n.getCustomPackPayload", move |req| {
        let id = sanitize_pack_id(
            req.payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )?;
        let t3k_path = resolve_custom_pack_file_path_in_dir(&dir_pay, &id);
        let legacy_path = dir_pay.join(format!("{id}.json"));
        let candidate = t3k_path
            .filter(|p| p.is_file())
            .or_else(|| legacy_path.is_file().then_some(legacy_path))
            .ok_or_else(|| RpcError::new("PACK_NOT_FOUND", format!("pack not found: {id}")))?;
        let raw = std::fs::read_to_string(&candidate)
            .map_err(|e| RpcError::new("PACK_READ_FAILED", e.to_string()))?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| RpcError::new("PACK_INVALID_JSON", e.to_string()))?;
        Ok(json!({ "id": id, "payload": val }))
    })?;

    let dir_imp = locales_dir.clone();
    let reg_imp = root.registry();
    let cfg_imp = root.config();
    let br_imp = root.bridge();
    let data_dir_imp = data_dir.clone();
    root.register_host_fn("i18n.importLanguagePack", move |req| {
        let _ = std::fs::create_dir_all(&dir_imp);
        let explicit_path = req
            .payload
            .get("filePath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let activate = req
            .payload
            .get("activate")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let raw_bytes: Vec<u8> = if let Some(src_path) = explicit_path {
            std::fs::read(&src_path)
                .map_err(|e| RpcError::new("PACK_READ_FAILED", e.to_string()))?
        } else if let Some(explicit_pack) = req
            .payload
            .get("payload")
            .or_else(|| req.payload.get("pack"))
            .filter(|v| v.get("schemaVersion").is_some() && v.get("meta").is_some())
        {
            serde_json::to_vec_pretty(explicit_pack)
                .map_err(|e| RpcError::new("PACK_SERIALIZE_FAILED", e.to_string()))?
        } else if req.payload.get("dryRunForTest").and_then(Value::as_bool) == Some(true) {
            return Ok(json!({ "success": false, "error": "missing_file_path" }));
        } else {
            let dlg = dispatch_p4_worker_job(
                &reg_imp,
                &data_dir_imp,
                WorkerMode::ShellDialog,
                json!({
                    "mode": "open_file",
                    "title": "Import Tools3000 Language Pack",
                    "initialDirectory": dir_imp.display().to_string(),
                    "filters": [{ "label": "Tools3000 Language Pack (*.t3klang.json;*.json)", "pattern": "*.t3klang.json;*.json" }],
                }),
            );
            if dlg.get("cancelled").and_then(Value::as_bool) == Some(true) {
                return Ok(json!({ "success": false, "cancelled": true }));
            }
            let Some(sel) = dlg
                .get("selectedPath")
                .or_else(|| dlg.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(json!({
                    "success": false,
                    "error": dlg.get("error").cloned().unwrap_or(json!("missing_file_path")),
                }));
            };
            std::fs::read(sel)
                .map_err(|e| RpcError::new("PACK_READ_FAILED", e.to_string()))?
        };

        let validation = validate_custom_language_pack_bytes(&raw_bytes);
        if !validation.valid {
            return Ok(json!({
                "success": false,
                "errors": validation.errors,
                "warnings": validation.warnings,
                "error": validation.errors.join("; "),
            }));
        }

        let id = validation.meta.id.clone();
        let dst = resolve_custom_pack_file_path_in_dir(&dir_imp, &id)
            .ok_or_else(|| RpcError::new("INVALID_PACK_ID", "invalid custom language pack id"))?;
        let text = String::from_utf8(
            raw_bytes
                .strip_prefix(&[0xEF, 0xBB, 0xBF])
                .unwrap_or(&raw_bytes)
                .to_vec(),
        )
        .map_err(|e| RpcError::new("PACK_INVALID_UTF8", e.to_string()))?;
        atomic_write_str(&dst, &text)
            .map_err(|e| RpcError::new("PACK_WRITE_FAILED", e.to_string()))?;

        let target_lang = if validation.is_official_override && !validation.official_tag.is_empty() {
            validation.official_tag.clone()
        } else {
            format!("{}{}", t3k_i18n::constants::CUSTOM_LANGUAGE_SETTING_PREFIX, id)
        };
        let active_locale = if activate {
            dispatch_i18n_set_language_via_bridge(&br_imp, &req.trace_id, &target_lang)
                .unwrap_or_else(|| target_lang.clone())
        } else {
            let current_lang = cfg_imp.get_or("/general/language", "auto".to_string());
            let _ = dispatch_i18n_set_language_via_bridge(&br_imp, &req.trace_id, &current_lang);
            current_lang
        };

        let packs = list_custom_language_packs(&dir_imp);
        let _ = reg_imp.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "i18n",
                "i18n:customPacksChanged",
                json!({ "packs": packs, "activeLocale": active_locale }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        let dst_str = dst.display().to_string();
        Ok(json!({
            "success": true,
            "id": id,
            "path": dst_str,
            "filePath": dst_str,
            "activated": activate,
            "activeLocale": if activate { Some(active_locale) } else { None },
            "warnings": validation.warnings,
            "packs": packs,
        }))
    })?;

    let dir_open = locales_dir.clone();
    root.register_host_fn("i18n.openCustomPacksFolder", move |_req| {
        let _ = std::fs::create_dir_all(&dir_open);
        let _ = open_folder_or_select(&dir_open, false);
        Ok(json!({ "success": true, "path": dir_open.display().to_string() }))
    })?;

    let dir_rel = locales_dir.clone();
    let cfg_rel = root.config();
    let br_rel = root.bridge();
    let reg_rel = root.registry();
    root.register_host_fn("i18n.reloadCustomPacks", move |req| {
        let packs = if dir_rel.is_dir() {
            list_custom_language_packs(&dir_rel)
        } else {
            Vec::new()
        };
        let mut current_lang = cfg_rel.get_or("/general/language", "auto".to_string());
        if let Some(active_id) = t3k_i18n::extract_custom_pack_id(&current_lang)
            && !packs.iter().any(|p| p.meta.id.eq_ignore_ascii_case(&active_id))
        {
            current_lang = "auto".to_string();
        }
        let resolved = dispatch_i18n_set_language_via_bridge(&br_rel, &req.trace_id, &current_lang)
            .unwrap_or_else(|| current_lang.clone());
        let _ = reg_rel.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "i18n",
                "i18n:customPacksChanged",
                json!({ "packs": packs, "activeLocale": resolved }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({ "success": true, "packs": packs, "activeLocale": resolved }))
    })?;

    let dir_rm = locales_dir;
    let cfg_rm = root.config();
    let br_rm = root.bridge();
    let reg_rm = root.registry();
    root.register_host_fn("i18n.removeCustomPack", move |req| {
        let id = sanitize_pack_id(
            req.payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(""),
        )?;
        let mut removed_base_locale: Option<String> = None;
        let mut removed = false;
        if let Some(t3k_path) = resolve_custom_pack_file_path_in_dir(&dir_rm, &id)
            && t3k_path.is_file()
        {
            if let Some((meta, ..)) = t3k_i18n::load_custom_pack_meta_from_file(&t3k_path) {
                removed_base_locale = Some(meta.base_locale);
            }
            removed |= std::fs::remove_file(&t3k_path).is_ok();
        }
        let legacy_path = dir_rm.join(format!("{id}.json"));
        if legacy_path.is_file() {
            removed |= std::fs::remove_file(&legacy_path).is_ok();
        }

        let current_lang = cfg_rm.get_or("/general/language", "auto".to_string());
        let was_active_custom = t3k_i18n::extract_custom_pack_id(&current_lang)
            .is_some_and(|active_id| active_id.eq_ignore_ascii_case(&id));
        let was_official_override = t3k_i18n::try_parse_official_language_tag(&id).is_some_and(|tag| {
            let eff = parse_language_tag(&current_lang);
            current_lang == "auto" || eff == tag
        });
        let mut fallback_locale: Option<String> = None;
        if removed && was_active_custom {
            let fb = removed_base_locale
                .filter(|b| t3k_i18n::try_parse_official_language_tag(b).is_some())
                .unwrap_or_else(|| "auto".to_string());
            let resolved = dispatch_i18n_set_language_via_bridge(&br_rm, &req.trace_id, &fb)
                .unwrap_or(fb);
            fallback_locale = Some(resolved);
        } else if removed && was_official_override {
            let resolved =
                dispatch_i18n_set_language_via_bridge(&br_rm, &req.trace_id, &current_lang)
                    .unwrap_or_else(|| current_lang.clone());
            fallback_locale = Some(resolved);
        }

        let packs = if dir_rm.is_dir() {
            list_custom_language_packs(&dir_rm)
        } else {
            Vec::new()
        };
        let _ = reg_rm.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "i18n",
                "i18n:customPacksChanged",
                json!({ "packs": packs, "fallbackLocale": fallback_locale }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({
            "success": true,
            "id": id,
            "removed": removed,
            "packs": packs,
            "fallbackLocale": fallback_locale,
        }))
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

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetKeyState(n_virt_key: i32) -> i16;
}

const STATS_HISTORY_MIN_DAYS: usize = 1;
const STATS_HISTORY_MAX_DAYS: usize = 3660;
const STATS_HISTORY_DEFAULT_DAYS: usize = 366;

pub(crate) fn clamp_stats_history_days(payload: &Value) -> usize {
    match payload.get("days") {
        Some(v) if v.is_i64() => {
            let raw = v.as_i64().unwrap_or(STATS_HISTORY_DEFAULT_DAYS as i64);
            raw.clamp(STATS_HISTORY_MIN_DAYS as i64, STATS_HISTORY_MAX_DAYS as i64) as usize
        }
        Some(v) if v.is_u64() => {
            let raw = v.as_u64().unwrap_or(STATS_HISTORY_DEFAULT_DAYS as u64);
            raw.clamp(STATS_HISTORY_MIN_DAYS as u64, STATS_HISTORY_MAX_DAYS as u64) as usize
        }
        _ => STATS_HISTORY_DEFAULT_DAYS,
    }
}

pub(crate) fn register_stats_read_routes(root: &HostCompositionRoot) -> Result<(), String> {
    let cfg = root.config();
    root.register_host_fn("stats.getSettings", move |_req| {
        Ok(get_domain_object(&cfg, "/stats"))
    })?;

    let stats_today = root.stats();
    let dir_today = root.supervisor().data_dir().to_path_buf();
    root.register_host_fn("stats.getToday", move |_req| {
        let lock = STATS_LEDGER_LOCK.get_or_init(|| Mutex::new(StatsLedger::default()));
        let mut ledger = lock.lock().unwrap_or_else(|p| p.into_inner());
        ensure_stats_ledger_synced(&mut ledger, &dir_today, &stats_today);
        let today = current_local_date_ymd();
        let mut out = ledger
            .days
            .get(&today)
            .map(|b| day_bucket_to_json(&today, b))
            .unwrap_or_else(|| day_bucket_to_json(&today, &StatsDayBucket::default()));
        if let Some(obj) = out.as_object_mut() {
            obj.insert("collectionEnabled".to_string(), json!(stats_today.is_collection_enabled()));
            obj.insert("countKeyRepeat".to_string(), json!(stats_today.is_count_key_repeat()));
        }
        Ok(out)
    })?;

    let stats_hist = root.stats();
    let dir_hist = root.supervisor().data_dir().to_path_buf();
    root.register_host_fn("stats.getHistory", move |req| {
        let max_days = clamp_stats_history_days(&req.payload);
        let lock = STATS_LEDGER_LOCK.get_or_init(|| Mutex::new(StatsLedger::default()));
        let mut ledger = lock.lock().unwrap_or_else(|p| p.into_inner());
        ensure_stats_ledger_synced(&mut ledger, &dir_hist, &stats_hist);
        let skip = ledger.days.len().saturating_sub(max_days);
        let mut result_map = Map::new();
        for (date, bucket) in ledger.days.iter().skip(skip) {
            result_map.insert(date.clone(), day_bucket_to_json(date, bucket));
        }
        Ok(Value::Object(result_map))
    })?;

    let stats_total = root.stats();
    let dir_total = root.supervisor().data_dir().to_path_buf();
    root.register_host_fn("stats.getTotal", move |_req| {
        let lock = STATS_LEDGER_LOCK.get_or_init(|| Mutex::new(StatsLedger::default()));
        let mut ledger = lock.lock().unwrap_or_else(|p| p.into_inner());
        ensure_stats_ledger_synced(&mut ledger, &dir_total, &stats_total);
        let (mut total_keys, mut left_clicks, mut right_clicks, mut scrolls, mut mouse_distance) =
            (0u64, 0u64, 0u64, 0u64, 0.0f64);
        let mut merged_km: BTreeMap<String, u64> = BTreeMap::new();
        for b in ledger.days.values() {
            total_keys = total_keys.saturating_add(b.total_keys);
            left_clicks = left_clicks.saturating_add(b.left_clicks);
            right_clicks = right_clicks.saturating_add(b.right_clicks);
            scrolls = scrolls.saturating_add(b.scrolls);
            mouse_distance += b.mouse_distance;
            for (k, v) in &b.key_map {
                let c = merged_km.entry(k.clone()).or_insert(0);
                *c = c.saturating_add(*v);
            }
        }
        let km_json: Map<String, Value> = merged_km.into_iter().map(|(k, v)| (k, json!(v))).collect();
        Ok(json!({
            "collectionEnabled": stats_total.is_collection_enabled(),
            "totalKeyPresses": total_keys,
            "totalKeys": total_keys,
            "leftClicks": left_clicks,
            "rightClicks": right_clicks,
            "totalClicks": left_clicks.saturating_add(right_clicks),
            "scrolls": scrolls,
            "totalMouseDistancePx": mouse_distance,
            "mouseDistance": mouse_distance,
            "daysRecorded": ledger.days.len(),
            "keyMap": Value::Object(km_json),
        }))
    })?;

    root.register_host_fn("stats.getKeyboardLockStates", move |_req| {
        #[cfg(windows)]
        let (caps, num, scroll) = unsafe {
            (
                (GetKeyState(0x14) & 1) != 0,
                (GetKeyState(0x90) & 1) != 0,
                (GetKeyState(0x91) & 1) != 0,
            )
        };
        #[cfg(not(windows))]
        let (caps, num, scroll) = (false, false, false);
        Ok(json!({
            "capsLock": caps,
            "numLock": num,
            "scrollLock": scroll,
        }))
    })?;

    Ok(())
}

fn safety_level_to_str(level: HotkeySafetyLevel) -> &'static str {
    match level {
        HotkeySafetyLevel::Safe => "safe",
        HotkeySafetyLevel::DangerousCommon => "dangerous_common",
        HotkeySafetyLevel::HardBlocked => "hard_blocked",
    }
}

fn sync_domain_hotkey_mirror(
    cfg: &Arc<ConfigStore>,
    sync: &Arc<ConfigDomainSyncBridge>,
    reg: &Arc<ManagedProcessRegistry>,
    hk: &Arc<HotkeyManager>,
    name: &str,
    shortcut: &str,
) {

    let push = |domain: &str, ev: &str, payload: Value| {
        let _ = reg.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(domain, ev, payload),
            t3k_ipc::OutboundPriority::Normal,
        );
    };

    match name {
        "Dialog Quick Jump" => {
            let _ = cfg.set_value("/dialog/quickJumpHotkey", json!(shortcut));
            sync.on_config_key_changed("/dialog/quickJumpHotkey");
            push("dialog", "dialog:configChanged", json!({ "quickJumpHotkey": shortcut }));
        }
        "Dialog Inline Search" => {
            let _ = cfg.set_value("/dialog/inlineSearchHotkey", json!(shortcut));
            sync.on_config_key_changed("/dialog/inlineSearchHotkey");
            push("dialog", "dialog:configChanged", json!({ "inlineSearchHotkey": shortcut }));
        }
        "Toggle Spotlight" => {
            let has_hk = !shortcut.is_empty();
            let _ = cfg.set_value("/spotlight/triggerHotkey", json!(shortcut));
            let _ = cfg.set_value("/spotlight/triggerDoubleCtrl", json!(has_hk));
            sync.on_config_key_changed("/spotlight/triggerHotkey");
            push(
                "spotlight",
                "spotlight:stateChanged",
                json!({ "triggerHotkey": shortcut, "triggerDoubleCtrl": has_hk }),
            );
        }
        "Toggle Screen Annotator" | "Screen Annotator" => {
            let annot_enabled = cfg
                .get_value("/screenAnnotator/enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let _ = hk.set_hotkey_armed(name, annot_enabled && !shortcut.is_empty());
            push(
                "screenAnnotator",
                "screenAnnotator:stateChanged",
                json!({ "triggerHotkey": shortcut }),
            );
        }
        "Toggle Search" => {
            let takeover = cfg
                .get_value("/search/takeoverWinS")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let is_win_s = HotkeyDef::from_str_def(shortcut)
                .is_some_and(|d| !d.is_double_tap() && d.virtual_key == b'S' as u32 && d.modifiers.bits() == t3k_hooks::constants::WIN_MOD_WIN);
            if takeover
                && !is_win_s
                && let Some(win_s_def) = HotkeyDef::from_str_def("Win+S")
                && hk
                    .snapshot_entry("Takeover Win+S Search")
                    .is_some_and(|s| s.def.is_empty())
            {
                let _ = hk.rebind_hotkey("Takeover Win+S Search", win_s_def, false);
            }
            push("search", "search:settingsChanged", json!({ "hotkey": shortcut }));
        }
        "Takeover Win+S Search" => {
            let active = !shortcut.is_empty();
            let _ = cfg.set_value("/search/takeoverWinS", json!(active));
            sync.on_config_key_changed("/search/takeoverWinS");
            push("search", "search:settingsChanged", json!({ "takeoverWinS": active }));
        }
        "Toggle Clipboard" => {
            let _ = cfg.set_value("/clipboard/hotkey", json!(shortcut));
            sync.on_config_key_changed("/clipboard/hotkey");
            push("clipboard", "clipboard:settingsChanged", json!({ "hotkey": shortcut }));
        }
        "Paste Queue Next" => {
            let _ = cfg.set_value("/clipboard/pasteQueuePasteHotkey", json!(shortcut));
            sync.on_config_key_changed("/clipboard/pasteQueuePasteHotkey");
            push(
                "clipboard",
                "clipboard:settingsChanged",
                json!({ "pasteQueuePasteHotkey": shortcut }),
            );
        }
        "Toggle Paste Queue Recording" => {
            let _ = cfg.set_value("/clipboard/pasteQueueRecordHotkey", json!(shortcut));
            sync.on_config_key_changed("/clipboard/pasteQueueRecordHotkey");
            push(
                "clipboard",
                "clipboard:settingsChanged",
                json!({ "pasteQueueRecordHotkey": shortcut }),
            );
        }
        "Paste Queue Auto-Fill Tab" => {
            let _ = cfg.set_value("/clipboard/pasteQueueAutoFillHotkey", json!(shortcut));
            sync.on_config_key_changed("/clipboard/pasteQueueAutoFillHotkey");
            push(
                "clipboard",
                "clipboard:settingsChanged",
                json!({ "pasteQueueAutoFillHotkey": shortcut }),
            );
        }
        other => {
            if let Some(cfg_key) = crate::window_manager_ctrl::map_wm_hotkey_name_to_config_key(other)
            {
                let (en, mut settings) = crate::window_manager_ctrl::load_normalized_wm_state(cfg);
                if let Some(hobj) = settings.get_mut("hotkeys").and_then(Value::as_object_mut) {
                    hobj.insert(cfg_key.to_string(), json!(shortcut));
                }
                let _ = crate::window_manager_ctrl::persist_normalized_wm_state(
                    cfg,
                    Some(sync),
                    en,
                    &settings,
                );
                push(
                    "settings",
                    "windowManager:stateChanged",
                    json!({ "enabled": en, "settings": settings }),
                );
            }
        }
    }

    push("settings", "hotkeys:changed", json!({ "name": name, "shortcut": shortcut }));
}

/// 1:1 对齐 `main:MessageBridgeConfigHandlers.cpp::hotkey.rebind`：
/// 先解析校验与内外冲突检测，失败绝不写盘污染配置，成功后再落盘并同步域配置镜像。
pub(crate) fn register_hotkey_rebind(root: &HostCompositionRoot) -> Result<(), String> {
    let cfg = root.config();
    let sync = root.domain_sync();
    let hk = root.hotkeys();
    let comp_hk = root.compliance();
    let reg = root.registry();
    root.register_host_fn("hotkey.rebind", move |req| {
        let name = req
            .payload
            .get("name")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let raw_shortcut = req
            .payload
            .get("hotkey")
            .or_else(|| req.payload.get("shortcut"))
            .or_else(|| req.payload.get("value"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let allow_dangerous_common = req
            .payload
            .get("allowDangerousCommon")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if name.is_empty() {
            return Ok(json!({ "ok": false, "success": false, "error": "invalid hotkey" }));
        }

        let ptr = format!("/hotkeys/{name}");
        if let Err(err) = comp_hk.check_write_pointer(&ptr) {
            comp_hk.record_audit("hotkey.rebind", &ptr, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }

        let prev_snap = hk.snapshot_entry(name);
        let prev_shortcut = prev_snap
            .as_ref()
            .map(|s| s.def.to_display_string())
            .or_else(|| {
                cfg.get_value(&ptr)
                    .and_then(|v| v.as_str().map(str::to_string))
            })
            .unwrap_or_default();

        if raw_shortcut.is_empty() {
            if prev_snap.is_some() && !hk.rebind_hotkey(name, HotkeyDef::default(), false) {
                return Ok(json!({
                    "ok": false,
                    "success": false,
                    "error": "could not disable hotkey",
                    "name": name,
                    "shortcut": prev_shortcut,
                }));
            }
            if let Err(e) = cfg.set_value(&ptr, json!("")) {
                if let Some(ref prev) = prev_snap
                    && !prev.def.is_empty()
                {
                    let prev_dangerous =
                        prev.def.safety_level() == HotkeySafetyLevel::DangerousCommon;
                    let _ = hk.rebind_hotkey(name, prev.def, prev_dangerous);
                }
                return Ok(json!({
                    "ok": false,
                    "success": false,
                    "error": format!("failed to persist hotkey: {e}"),
                    "name": name,
                    "shortcut": prev_shortcut,
                }));
            }
            sync.on_config_key_changed(&ptr);
            comp_hk.record_audit("hotkey.rebind", &ptr, "ok", "L2");
            sync_domain_hotkey_mirror(&cfg, &sync, &reg, &hk, name, "");
            return Ok(json!({
                "ok": true,
                "success": true,
                "name": name,
                "shortcut": "",
                "hotkey": "",
            }));
        }

        let Some(parsed) = HotkeyDef::from_str_def(raw_shortcut) else {
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": "invalid hotkey",
                "conflictType": "unsafe",
                "hotkey": raw_shortcut,
                "name": name,
                "shortcut": prev_shortcut,
            }));
        };

        let safety = parsed.safety_level();
        let safety_str = safety_level_to_str(safety);
        if safety == HotkeySafetyLevel::HardBlocked {
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": "system_reserved_hotkey",
                "conflictType": "unsafe",
                "conflictWith": "system_reserved_hotkey",
                "safetyLevel": "hard_blocked",
                "hotkey": raw_shortcut,
                "name": name,
                "shortcut": prev_shortcut,
            }));
        }
        if !parsed.is_safe(true) {
            let unsafe_reason =
                "Letter, digit, and symbol keys cannot be bound alone; combine with Ctrl, Alt, Win, or Shift";
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": unsafe_reason,
                "conflictType": "unsafe",
                "conflictWith": unsafe_reason,
                "safetyLevel": "hard_blocked",
                "hotkey": raw_shortcut,
                "name": name,
                "shortcut": prev_shortcut,
            }));
        }
        if safety == HotkeySafetyLevel::DangerousCommon && !allow_dangerous_common {
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": "dangerous_common_hotkey",
                "conflictType": "unsafe",
                "conflictWith": "dangerous_common_requires_confirmation",
                "safetyLevel": "dangerous_common",
                "dangerousCommon": true,
                "hotkey": raw_shortcut,
                "name": name,
                "shortcut": prev_shortcut,
            }));
        }

        let is_win_s = !parsed.is_double_tap()
            && parsed.virtual_key == b'S' as u32
            && parsed.modifiers.bits() == t3k_hooks::constants::WIN_MOD_WIN;
        let mut released_takeover_win_s = false;
        if name == "Toggle Search"
            && is_win_s
            && let Some(takeover_snap) = hk.snapshot_entry("Takeover Win+S Search")
            && !takeover_snap.def.is_empty()
            && !takeover_snap.def.is_double_tap()
            && takeover_snap.def.virtual_key == b'S' as u32
            && takeover_snap.def.modifiers.bits() == t3k_hooks::constants::WIN_MOD_WIN
        {
            released_takeover_win_s =
                hk.rebind_hotkey("Takeover Win+S Search", HotkeyDef::default(), false);
        }
        let restore_takeover = |released: bool| {
            if released && let Some(win_s_def) = HotkeyDef::from_str_def("Win+S") {
                let _ = hk.rebind_hotkey("Takeover Win+S Search", win_s_def, false);
            }
        };

        let candidate_scope = prev_snap
            .as_ref()
            .map(|s| match s.scope.as_str() {
                "recording" => ShortcutScope::RecordingActive,
                "dialog" => ShortcutScope::DialogModal,
                _ => ShortcutScope::Global,
            })
            .unwrap_or(ShortcutScope::Global);

        let pre_conflict = hk.check_conflict(&parsed, name, candidate_scope, allow_dangerous_common);
        if pre_conflict.has_conflict {
            restore_takeover(released_takeover_win_s);
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": pre_conflict.conflict_with,
                "conflictType": pre_conflict.conflict_type,
                "conflictWith": pre_conflict.conflict_with,
                "safetyLevel": safety_str,
                "hotkey": raw_shortcut,
                "name": name,
                "shortcut": prev_shortcut,
            }));
        }

        if prev_snap.is_some() && !hk.rebind_hotkey(name, parsed, allow_dangerous_common) {
            let post_conflict =
                hk.check_conflict(&parsed, name, candidate_scope, allow_dangerous_common);
            if let Some(ref prev) = prev_snap {
                let prev_dangerous =
                    prev.def.safety_level() == HotkeySafetyLevel::DangerousCommon;
                let _ = hk.rebind_hotkey(name, prev.def, prev_dangerous);
            }
            restore_takeover(released_takeover_win_s);
            let ctype = if post_conflict.has_conflict {
                post_conflict.conflict_type
            } else {
                "external"
            };
            let cwith = if post_conflict.has_conflict && !post_conflict.conflict_with.is_empty() {
                post_conflict.conflict_with
            } else {
                "external_application".to_string()
            };
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": cwith,
                "conflictType": ctype,
                "conflictWith": cwith,
                "safetyLevel": safety_str,
                "hotkey": raw_shortcut,
                "name": name,
                "shortcut": prev_shortcut,
            }));
        }

        let canonical_str = parsed.to_display_string();
        let final_shortcut = if canonical_str.is_empty() {
            raw_shortcut.to_string()
        } else {
            canonical_str
        };

        if let Err(e) = cfg.set_value(&ptr, json!(final_shortcut)) {
            if let Some(ref prev) = prev_snap {
                let prev_dangerous =
                    prev.def.safety_level() == HotkeySafetyLevel::DangerousCommon;
                let _ = hk.rebind_hotkey(name, prev.def, prev_dangerous);
            }
            restore_takeover(released_takeover_win_s);
            return Ok(json!({
                "ok": false,
                "success": false,
                "error": format!("failed to persist hotkey: {e}"),
                "name": name,
                "shortcut": prev_shortcut,
            }));
        }

        sync.on_config_key_changed(&ptr);
        comp_hk.record_audit("hotkey.rebind", &ptr, "ok", "L2");
        sync_domain_hotkey_mirror(&cfg, &sync, &reg, &hk, name, &final_shortcut);

        let override_system_hotkey = !parsed.is_double_tap()
            && (parsed.modifiers.bits() & t3k_hooks::constants::WIN_MOD_WIN) != 0;
        Ok(json!({
            "ok": true,
            "success": true,
            "name": name,
            "shortcut": final_shortcut,
            "hotkey": final_shortcut,
            "safetyLevel": safety_str,
            "overrideSystemHotkey": override_system_hotkey,
        }))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use t3k_extension_sdk::RpcRequest;

    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn hotkey_policy_force_hook_fullscreen_exempt_and_exclusions_roundtrip() {
        let root = make_test_root("HotkeyPolicy");

        let fh = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setForceHook".to_string(),
            trace_id: "hk-1".to_string(),
            payload: json!({ "name": "Screenshot", "forceHook": true }),
        });
        assert!(fh.ok);
        assert_eq!(
            root.config().get_value("/hotkeys/forceHookHotkeys"),
            Some(json!(["Screenshot"]))
        );

        let fe = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setFullscreenExempt".to_string(),
            trace_id: "hk-2".to_string(),
            payload: json!({ "name": "Screenshot", "exempt": true }),
        });
        assert!(fe.ok);
        let fe_data = fe.data.unwrap();
        assert_eq!(fe_data["fullscreenExempt"], json!(true));
        assert_eq!(fe_data["exemptHotkeys"], json!(["Screenshot"]));

        let ge = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setGlobalExclusions".to_string(),
            trace_id: "hk-3".to_string(),
            payload: json!({ "apps": ["game.exe", "player.exe"] }),
        });
        assert!(ge.ok);
        assert_eq!(
            root.config().get_value("/hotkeys/globalExcludedApps"),
            Some(json!(["game.exe", "player.exe"]))
        );

        let pe = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setHotkeyExclusions".to_string(),
            trace_id: "hk-4".to_string(),
            payload: json!({ "name": "Screenshot", "apps": ["vm.exe"] }),
        });
        assert!(pe.ok);
        assert_eq!(
            root.config()
                .get_value("/hotkeys/perHotkeyExcludedApps/Screenshot"),
            Some(json!(["vm.exe"]))
        );

        let all = root.dispatch_rpc(RpcRequest {
            method: "hotkey.getAll".to_string(),
            trace_id: "hk-5".to_string(),
            payload: json!({}),
        });
        assert!(all.ok);
        let arr = all.data.unwrap();
        let ss = arr
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "Screenshot")
            .expect("Screenshot hotkey entry");
        assert_eq!(ss["forceHook"], json!(true));
        assert_eq!(ss["fullscreenExempt"], json!(true));
        assert_eq!(ss["excludedApps"], json!(["vm.exe"]));

        let fp = root.dispatch_rpc(RpcRequest {
            method: "hotkey.getFullscreenPolicy".to_string(),
            trace_id: "hk-6".to_string(),
            payload: json!({}),
        });
        assert!(fp.ok);
        let pol = fp.data.unwrap();
        assert!(pol.get("fullscreenMode").is_some());
        assert!(pol.get("suspendScope").is_some());
        assert!(pol.get("fullscreenSuspended").and_then(Value::as_bool).is_some());
        assert!(pol.get("effectiveExemptHotkeys").and_then(Value::as_array).is_some());
    }

    #[test]
    fn hotkey_rebind_validates_before_persisting_supports_allow_dangerous_and_syncs_mirrors() {
        let root = make_test_root("HotkeyRebindParity");

        // 1. 先绑为安全热键 Ctrl+Alt+Shift+F9 建立真值基线
        let ok_bind = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-1".to_string(),
            payload: json!({ "name": "Screenshot", "hotkey": "Ctrl+Alt+Shift+F9" }),
        });
        assert!(ok_bind.ok);
        assert_eq!(ok_bind.data.as_ref().unwrap()["success"], json!(true));
        assert_eq!(
            root.config().get_value("/hotkeys/Screenshot"),
            Some(json!("Ctrl+Alt+Shift+F9"))
        );

        // 2. 无效 / 系统保留 / 未确认高频键绝不污染 /hotkeys/Screenshot
        let invalid = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-2".to_string(),
            payload: json!({ "name": "Screenshot", "hotkey": "Invalid+Key+XYZ" }),
        });
        assert!(invalid.ok);
        assert_eq!(invalid.data.as_ref().unwrap()["success"], json!(false));
        assert_eq!(
            root.config().get_value("/hotkeys/Screenshot"),
            Some(json!("Ctrl+Alt+Shift+F9"))
        );

        let hard_blocked = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-3".to_string(),
            payload: json!({ "name": "Screenshot", "hotkey": "Ctrl+Alt+Delete" }),
        });
        assert!(hard_blocked.ok);
        let hb = hard_blocked.data.unwrap();
        assert_eq!(hb["success"], json!(false));
        assert_eq!(hb["safetyLevel"], json!("hard_blocked"));
        assert_eq!(
            root.config().get_value("/hotkeys/Screenshot"),
            Some(json!("Ctrl+Alt+Shift+F9"))
        );

        let dangerous_denied = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-4".to_string(),
            payload: json!({ "name": "Screenshot", "hotkey": "Ctrl+C", "allowDangerousCommon": false }),
        });
        assert!(dangerous_denied.ok);
        let dd = dangerous_denied.data.unwrap();
        assert_eq!(dd["success"], json!(false));
        assert_eq!(dd["safetyLevel"], json!("dangerous_common"));
        assert_eq!(dd["dangerousCommon"], json!(true));
        assert_eq!(
            root.config().get_value("/hotkeys/Screenshot"),
            Some(json!("Ctrl+Alt+Shift+F9"))
        );

        // 3. 内部冲突返回 conflictType="internal" + conflictWith 且绝不写盘
        let conflict = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-5".to_string(),
            payload: json!({ "name": "Toggle Search", "hotkey": "Ctrl+Alt+Shift+F9" }),
        });
        assert!(conflict.ok);
        let cf = conflict.data.unwrap();
        assert_eq!(cf["success"], json!(false));
        assert_eq!(cf["conflictType"], json!("internal"));
        assert_eq!(cf["conflictWith"], json!("Screenshot"));

        // 4. allowDangerousCommon=true 允许高危常用键
        let dangerous_ok = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-6".to_string(),
            payload: json!({ "name": "Screenshot", "hotkey": "Ctrl+Alt+Shift+F8", "allowDangerousCommon": true }),
        });
        assert!(dangerous_ok.ok);
        assert_eq!(dangerous_ok.data.unwrap()["success"], json!(true));

        // 5. 同步域配置镜像（Dialog Quick Jump / Dialog Inline Search / Toggle Spotlight / Takeover Win+S Search）
        let dqj = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-7".to_string(),
            payload: json!({ "name": "Dialog Quick Jump", "hotkey": "Ctrl+Alt+Shift+J" }),
        });
        assert_eq!(dqj.data.unwrap()["success"], json!(true));
        assert_eq!(
            root.config().get_value("/dialog/quickJumpHotkey"),
            Some(json!("Ctrl+Alt+Shift+J"))
        );

        let dis = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-8".to_string(),
            payload: json!({ "name": "Dialog Inline Search", "hotkey": "Ctrl+Alt+Shift+K" }),
        });
        assert_eq!(dis.data.unwrap()["success"], json!(true));
        assert_eq!(
            root.config().get_value("/dialog/inlineSearchHotkey"),
            Some(json!("Ctrl+Alt+Shift+K"))
        );

        let spot = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-9".to_string(),
            payload: json!({ "name": "Toggle Spotlight", "hotkey": "Ctrl+Alt+Shift+L" }),
        });
        assert_eq!(spot.data.unwrap()["success"], json!(true));
        assert_eq!(
            root.config().get_value("/spotlight/triggerHotkey"),
            Some(json!("Ctrl+Alt+Shift+L"))
        );

        let clr_win_s = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "hkr-10".to_string(),
            payload: json!({ "name": "Takeover Win+S Search", "hotkey": "" }),
        });
        assert_eq!(clr_win_s.data.unwrap()["success"], json!(true));
        assert_eq!(root.config().get_value("/search/takeoverWinS"), Some(json!(false)));
    }

    #[test]
    fn stats_get_history_clamps_days_within_1_to_3660_bounds() {
        assert_eq!(super::clamp_stats_history_days(&json!({})), 366);
        assert_eq!(super::clamp_stats_history_days(&json!({ "days": 0 })), 1);
        assert_eq!(super::clamp_stats_history_days(&json!({ "days": -42 })), 1);
        assert_eq!(super::clamp_stats_history_days(&json!({ "days": 1 })), 1);
        assert_eq!(super::clamp_stats_history_days(&json!({ "days": 30 })), 30);
        assert_eq!(super::clamp_stats_history_days(&json!({ "days": 999_999 })), 3660);
        assert_eq!(super::clamp_stats_history_days(&json!({ "days": u64::MAX })), 3660);

        let root = make_test_root("StatsHistoryBounds");
        let r0 = root.dispatch_rpc(RpcRequest {
            method: "stats.getHistory".to_string(),
            trace_id: "sh-0".to_string(),
            payload: json!({ "days": 0 }),
        });
        assert!(r0.ok);
        assert!(r0.data.unwrap().is_object());

        let r_max = root.dispatch_rpc(RpcRequest {
            method: "stats.getHistory".to_string(),
            trace_id: "sh-max".to_string(),
            payload: json!({ "days": 999_999 }),
        });
        assert!(r_max.ok);
        assert!(r_max.data.unwrap().is_object());
    }

    #[test]
    fn i18n_export_import_reload_and_remove_pack_lifecycle() {
        let mut ns = t3k_isolation::RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kI18nPackTest_{}", std::process::id());
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        let _ = std::fs::remove_dir_all(&data_dir);
        let mut boot = crate::composition::HostBootConfig::for_probe(ns, data_dir.clone());
        boot.probe_mode = false;
        let root = crate::composition::HostCompositionRoot::bootstrap(boot).expect("bootstrap");
        let tmp_export = root
            .supervisor()
            .data_dir()
            .join("exported_pack.t3klang.json");

        // 1. exportLanguagePack writes non-empty schemaVersion 1 pack
        let exp = root.dispatch_rpc(RpcRequest {
            method: "i18n.exportLanguagePack".to_string(),
            trace_id: "i18n-exp-1".to_string(),
            payload: json!({
                "baseLang": "ja-JP",
                "mode": "template",
                "id": "custom_ja",
                "filePath": tmp_export.display().to_string(),
                "uiEntries": { "app": { "title": "Tools3000 JP" } }
            }),
        });
        assert!(exp.ok, "{exp:?}");
        let exp_data = exp.data.unwrap();
        assert_eq!(exp_data["success"], json!(true));
        let exported_raw = std::fs::read_to_string(&tmp_export).unwrap();
        let exported_json: Value = serde_json::from_str(&exported_raw).unwrap();
        assert_eq!(exported_json["schemaVersion"], json!(1));
        assert!(!exported_json["ui"].as_object().unwrap().is_empty());
        assert!(!exported_json["native"].as_object().unwrap().is_empty());

        // 2. importLanguagePack with missing path & dryRunForTest MUST NOT write custom.json
        let no_path = root.dispatch_rpc(RpcRequest {
            method: "i18n.importLanguagePack".to_string(),
            trace_id: "i18n-imp-none".to_string(),
            payload: json!({ "activate": true, "dryRunForTest": true }),
        });
        assert!(no_path.ok);
        assert_eq!(no_path.data.unwrap()["success"], json!(false));
        assert!(!root.supervisor().data_dir().join("locales").join("custom.json").exists());

        // 3. importLanguagePack with filePath + activate: true validates, writes .t3klang.json & activates
        let imp = root.dispatch_rpc(RpcRequest {
            method: "i18n.importLanguagePack".to_string(),
            trace_id: "i18n-imp-1".to_string(),
            payload: json!({
                "filePath": tmp_export.display().to_string(),
                "activate": true
            }),
        });
        assert!(imp.ok, "{imp:?}");
        let imp_data = imp.data.unwrap();
        assert_eq!(imp_data["success"], json!(true), "import failed: {imp_data:?}");
        assert_eq!(imp_data["id"], json!("custom_ja"));
        assert_eq!(imp_data["activeLocale"], json!("ja-JP"));
        assert_eq!(root.config().get_value("/general/language"), Some(json!("custom:custom_ja")));
        assert!(root.supervisor().data_dir().join("locales").join("custom_ja.t3klang.json").is_file());

        // 4. reloadCustomPacks refreshes packs and keeps active language
        let rel = root.dispatch_rpc(RpcRequest {
            method: "i18n.reloadCustomPacks".to_string(),
            trace_id: "i18n-rel-1".to_string(),
            payload: json!({}),
        });
        assert!(rel.ok);
        let rel_data = rel.data.unwrap();
        assert_eq!(rel_data["packs"].as_array().unwrap().len(), 1);

        // 5. removeCustomPack deletes active pack and falls back safely
        let rm = root.dispatch_rpc(RpcRequest {
            method: "i18n.removeCustomPack".to_string(),
            trace_id: "i18n-rm-1".to_string(),
            payload: json!({ "id": "custom_ja" }),
        });
        assert!(rm.ok);
        let rm_data = rm.data.unwrap();
        assert_eq!(rm_data["removed"], json!(true));
        assert_eq!(rm_data["fallbackLocale"], json!("ja-JP"));
        assert_ne!(root.config().get_value("/general/language"), Some(json!("custom:custom_ja")));
        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
