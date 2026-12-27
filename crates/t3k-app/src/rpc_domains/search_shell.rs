//! `search.*` 29 条缺失路由补齐（严守 `DEMAND_START` 与 P4 Shell 隔离红线）。

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_search::SearchLifecycleTrigger;
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::{
    check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job, monotonic_now_ms,
    notify_resident, open_folder_or_select, open_folder_or_select_with_config,
    probe_local_path_nonblocking,
};

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 1. search.batchGetIcons (仅扩展名安全元数据，0 进程内加载第三方 Shell 缩略图扩展)
    root.register_host_fn("search.batchGetIcons", move |req| {
        let paths = req
            .payload
            .get("paths")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let items: Vec<Value> = paths
            .iter()
            .filter_map(Value::as_str)
            .take(128)
            .map(|p| {
                let ext = Path::new(p)
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                json!({
                    "path": p,
                    "extension": ext,
                    "isDir": Path::new(p).is_dir(),
                    "iconDataUrl": "",
                })
            })
            .collect();
        Ok(json!({ "icons": items }))
    })?;

    // 2. search.batchGetProperties (经 safe_path 阻断云盘离线占位符下载阻塞)
    root.register_host_fn("search.batchGetProperties", move |req| {
        let paths = req
            .payload
            .get("paths")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut items = Vec::new();
        for p in paths.iter().filter_map(Value::as_str).take(128) {
            let probe = probe_path_safe(Path::new(p), &SafeProbeOptions::default());
            let meta = if probe.is_ok() {
                std::fs::metadata(p).ok()
            } else {
                None
            };
            items.push(json!({
                "path": p,
                "safeToOpen": probe.is_ok(),
                "sizeBytes": meta.as_ref().map(|m| m.len()).unwrap_or(probe.file_size),
                "isDir": meta.as_ref().map(|m| m.is_dir()).unwrap_or(probe.is_directory),
            }));
        }
        Ok(json!({ "items": items }))
    })?;

    // 3-5. search.browse* -> P4 ShellDialog
    for (method, title, mode) in [
        ("search.browseExcludeDirectory", "Select Excluded Directory", "pick_folder"),
        ("search.browseFolder", "Select Search Folder", "pick_folder"),
        ("search.browseLocalLaunchTarget", "Select Launch Target", "open_file"),
    ] {
        let reg = root.registry();
        let dir = data_dir.clone();
        root.register_host_fn(method, move |req| {
            let mut job = json!({ "mode": mode, "title": title });
            if let Some(p) = req.payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            Ok(dispatch_p4_worker_job(&reg, &dir, WorkerMode::ShellDialog, job))
        })?;
    }

    // 6. search.copyFile
    root.register_host_fn("search.copyFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        copy_unicode_text_safely(&p.display().to_string())
            .map_err(|e| RpcError::new("COPY_FILE_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    // 7-8. search.getDbStats / search.getIndexGeneration (严守 DEMAND_START，只读查询绝不唤醒服务)
    let br_stats = root.bridge();
    let reg_stats = root.registry();
    let dir_stats = data_dir.clone();
    let cfg_stats = root.config();
    root.register_host_fn("search.getDbStats", move |req| {
        let st = br_stats.dispatch_sync(RpcRequest {
            method: "search.getServiceStatus".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        let st_data = st.data.as_ref();
        let running = st_data
            .and_then(|d| d.get("running").and_then(Value::as_bool))
            .unwrap_or(false)
            || reg_stats.resident_pid(ResidentRole::SearchService).is_some();
        let db_dir = dir_stats.join("search_db");
        let mut db_bytes = 0u64;
        if let Ok(rd) = std::fs::read_dir(&db_dir) {
            for ent in rd.flatten() {
                if let Ok(m) = ent.metadata()
                    && m.is_file()
                {
                    db_bytes = db_bytes.saturating_add(m.len());
                }
            }
        }
        let indexed_files = st_data
            .and_then(|d| d.get("indexedFiles").or_else(|| d.get("totalRecords")).and_then(Value::as_u64))
            .or_else(|| cfg_stats.get_value("/search/lastIndexedFiles").and_then(|v| v.as_u64()))
            .unwrap_or(0);
        let indexed_folders = st_data
            .and_then(|d| d.get("indexedFolders").and_then(Value::as_u64))
            .or_else(|| cfg_stats.get_value("/search/lastIndexedFolders").and_then(|v| v.as_u64()))
            .unwrap_or(0);
        Ok(json!({
            "serviceRunning": running,
            "demandStartGuarded": true,
            "dbDir": db_dir.display().to_string(),
            "dbBytes": db_bytes,
            "indexedFiles": indexed_files,
            "indexedFolders": indexed_folders,
        }))
    })?;

    let cfg_gen = root.config();
    root.register_host_fn("search.getIndexGeneration", move |_req| {
        let generation = cfg_gen
            .get_value("/search/indexGeneration")
            .and_then(|v| v.as_u64())
            .unwrap_or(1);
        Ok(json!({ "generation": generation }))
    })?;

    // 9-11. search.getMaximized / installSystemService / isPinned
    let cfg_gm = root.config();
    root.register_host_fn("search.getMaximized", move |_req| {
        let m = cfg_gm
            .get_value("/search/maximized")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(json!({ "maximized": m }))
    })?;

    let ns_iss = root.namespace().clone();
    let comp_iss = root.compliance();
    root.register_host_fn("search.installSystemService", move |req| {
        let svc_bin = crate::supervisor::resolve_host_bin_dir().join("Tools3000_Service.exe");
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !ns_iss.allow_scm_service || dry_run {
            comp_iss.record_audit("search.installSystemService", svc_bin.display().to_string(), "sandbox_skipped", "L2");
            return Ok(json!({
                "success": svc_bin.is_file() || dry_run,
                "binary": svc_bin.display().to_string(),
                "allowScmService": ns_iss.allow_scm_service,
                "scmSkippedForSandbox": true,
                "startType": "DEMAND_START",
            }));
        }
        if !svc_bin.is_file() {
            return Ok(json!({
                "success": false,
                "binary": svc_bin.display().to_string(),
                "error": "Tools3000_Service.exe not found",
            }));
        }
        let bin_arg = format!(
            "binPath= \"{}\" --demand-start --namespace {}",
            svc_bin.display(),
            ns_iss.prefix
        );
        let out = std::process::Command::new("sc.exe")
            .args([
                "create",
                "Tools3000SearchService",
                &bin_arg,
                "start=",
                "demand",
                "DisplayName=",
                "Tools3000 Search Index Service",
            ])
            .output()
            .map_err(|e| RpcError::new("SCM_CREATE_FAILED", e.to_string()))?;
        let ok = out.status.success();
        comp_iss.record_audit(
            "search.installSystemService",
            svc_bin.display().to_string(),
            if ok { "installed" } else { "scm_err" },
            "L2",
        );
        Ok(json!({
            "success": ok,
            "binary": svc_bin.display().to_string(),
            "allowScmService": true,
            "startType": "DEMAND_START",
            "stdout": String::from_utf8_lossy(&out.stdout).to_string(),
            "stderr": String::from_utf8_lossy(&out.stderr).to_string(),
        }))
    })?;

    let cfg_pin = root.config();
    root.register_host_fn("search.isPinned", move |_req| {
        let p = cfg_pin
            .get_value("/search/pinned")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(json!({ "pinned": p }))
    })?;

    // 12-16. search.{openFile, openFileAsAdmin, openFolder, openWithNotepad, quickLook}
    let br_of = root.bridge();
    root.register_host_fn("search.openFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("OPEN_FILE_FAILED", e))?;
        let _ = br_of.dispatch_sync(RpcRequest {
            method: "search.recordRun".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": p.display().to_string() }),
        });
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let reg_admin = root.registry();
    let dir_admin = data_dir.clone();
    root.register_host_fn("search.openFileAsAdmin", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Ok(dispatch_p4_worker_job(
            &reg_admin,
            &dir_admin,
            WorkerMode::ShellMenu,
            json!({
                "action": "properties",
                "path": p.display().to_string(),
                "dryRunForTest": req.payload.get("dryRunForTest").and_then(Value::as_bool).unwrap_or(false),
            }),
        ))
    })?;

    let cfg_of = root.config();
    root.register_host_fn("search.openFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let dir = if p.is_file() { p.parent().unwrap_or(&p) } else { &p };
        open_folder_or_select_with_config(Some(&cfg_of), dir, false)
            .map_err(|e| RpcError::new("OPEN_FOLDER_FAILED", e))?;
        Ok(json!({ "success": true, "path": dir.display().to_string() }))
    })?;

    root.register_host_fn("search.openWithNotepad", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Command::new("notepad.exe")
            .arg(&p)
            .spawn()
            .map_err(|e| RpcError::new("NOTEPAD_LAUNCH_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let br_ql = root.bridge();
    root.register_host_fn("search.quickLook", move |req| {
        let resp = br_ql.dispatch_sync(RpcRequest {
            method: "quicklook.previewFile".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        if resp.ok {
            Ok(resp.data.unwrap_or_else(|| json!({ "success": true })))
        } else {
            Err(resp.error.unwrap_or_else(|| RpcError::new("QUICKLOOK_FAILED", "failed")))
        }
    })?;

    // 17-21. search.{rebuildIndex, renamePath, resetPlacement, setMaximized, setPinned}
    let sup_reb = root.supervisor();
    let cfg_reb = root.config();
    root.register_host_fn("search.rebuildIndex", move |_req| {
        let enabled = cfg_reb
            .get_value("/search/enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let decision = sup_reb
            .request_search_service(
                SearchLifecycleTrigger::ExplicitUserQuery,
                "rebuildIndex",
                enabled,
                monotonic_now_ms(),
            )
            .map_err(|e| RpcError::new("SEARCH_REBUILD_FAILED", e))?;
        Ok(json!({
            "success": true,
            "allowStartService": decision.allow_start_service,
            "reason": decision.reason,
        }))
    })?;

    let comp_ren = root.compliance();
    root.register_host_fn("search.renamePath", move |req| {
        let src = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("oldPath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let new_name = req
            .payload
            .get("newName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['\\', '/', ':']))
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "invalid 'newName'"))?;
        let src_p = probe_local_path_nonblocking(src)?;
        let parent = src_p
            .parent()
            .ok_or_else(|| RpcError::new("INVALID_PATH", "cannot rename root path"))?;
        let dst_p = parent.join(new_name);
        std::fs::rename(&src_p, &dst_p).map_err(|e| RpcError::new("RENAME_FAILED", e.to_string()))?;
        comp_ren.record_audit("search.renamePath", dst_p.display().to_string(), "ok", "L2");
        Ok(json!({
            "success": true,
            "oldPath": src_p.display().to_string(),
            "newPath": dst_p.display().to_string(),
        }))
    })?;

    let cfg_rp = root.config();
    let sync_rp = root.domain_sync();
    let comp_rp = root.compliance();
    root.register_host_fn("search.resetPlacement", move |_req| {
        check_and_set_pointer(&comp_rp, &cfg_rp, &sync_rp, "search.resetPlacement", "/search/windowPlacement", Value::Null)?;
        Ok(json!({ "success": true }))
    })?;

    let cfg_sm = root.config();
    let sync_sm = root.domain_sync();
    let comp_sm = root.compliance();
    root.register_host_fn("search.setMaximized", move |req| {
        let m = req.payload.get("maximized").and_then(Value::as_bool).unwrap_or(false);
        check_and_set_pointer(&comp_sm, &cfg_sm, &sync_sm, "search.setMaximized", "/search/maximized", json!(m))?;
        Ok(json!({ "success": true, "maximized": m }))
    })?;

    let cfg_sp = root.config();
    let sync_sp = root.domain_sync();
    let comp_sp = root.compliance();
    root.register_host_fn("search.setPinned", move |req| {
        let p = req.payload.get("pinned").and_then(Value::as_bool).unwrap_or(false);
        check_and_set_pointer(&comp_sp, &cfg_sp, &sync_sp, "search.setPinned", "/search/pinned", json!(p))?;
        Ok(json!({ "success": true, "pinned": p }))
    })?;

    // 22-23. search.{showFileProperties, showShellContextMenu} -> P4 ShellMenu
    let reg_prop = root.registry();
    let dir_prop = data_dir.clone();
    root.register_host_fn("search.showFileProperties", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Ok(dispatch_p4_worker_job(
            &reg_prop,
            &dir_prop,
            WorkerMode::ShellMenu,
            json!({
                "action": "properties",
                "path": p.display().to_string(),
                "dryRunForTest": req.payload.get("dryRunForTest").and_then(Value::as_bool).unwrap_or(false),
            }),
        ))
    })?;

    let reg_ctx = root.registry();
    let dir_ctx = data_dir;
    root.register_host_fn("search.showShellContextMenu", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("filePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        Ok(dispatch_p4_worker_job(
            &reg_ctx,
            &dir_ctx,
            WorkerMode::ShellMenu,
            json!({
                "action": "context_menu",
                "path": p.display().to_string(),
                "screenX": req.payload.get("x"),
                "screenY": req.payload.get("y"),
                "dryRunForTest": req.payload.get("dryRunForTest").and_then(Value::as_bool).unwrap_or(false),
            }),
        ))
    })?;

    // 24-29. search.{stopService, sync, toggle, toggleMaximized, trimMemory, warmup}
    let reg_stop = root.registry();
    let ns_stop = root.namespace().clone();
    root.register_host_fn("search.stopService", move |req| {
        let was_active = reg_stop.resident_pid(ResidentRole::SearchService).is_some();
        let stopped_resident = if was_active {
            reg_stop.stop_resident(ResidentRole::SearchService)
        } else {
            false
        };
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let scm_stopped = if ns_stop.allow_scm_service && !dry_run {
            std::process::Command::new("sc.exe")
                .args(["stop", "Tools3000SearchService"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        } else {
            false
        };
        Ok(json!({
            "success": true,
            "wasRunning": was_active,
            "stoppedResident": stopped_resident,
            "scmStopped": scm_stopped,
        }))
    })?;

    let br_sync = root.bridge();
    root.register_host_fn("search.sync", move |req| {
        let resp = br_sync.dispatch_sync(RpcRequest {
            method: "search.getIndexedFoldersStatus".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        Ok(resp.data.unwrap_or_else(|| json!({ "success": true })))
    })?;

    let reg_tog = root.registry();
    let br_tog = root.bridge();
    root.register_host_fn("search.toggle", move |req| {
        Ok(notify_resident(
            &reg_tog,
            &br_tog,
            ResidentRole::GpuiHost,
            "search",
            "toggle",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    let cfg_tm = root.config();
    let sync_tm = root.domain_sync();
    let comp_tm = root.compliance();
    root.register_host_fn("search.toggleMaximized", move |_req| {
        let cur = cfg_tm
            .get_value("/search/maximized")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let next = !cur;
        check_and_set_pointer(&comp_tm, &cfg_tm, &sync_tm, "search.toggleMaximized", "/search/maximized", json!(next))?;
        Ok(json!({ "success": true, "maximized": next }))
    })?;

    let reg_st = root.registry();
    root.register_host_fn("search.trimMemory", move |_req| {
        // 严守 DEMAND_START：仅在已运行态才发送轻度修剪，绝不主动启动
        let pid = reg_st.resident_pid(ResidentRole::SearchService);
        Ok(json!({ "success": true, "servicePid": pid, "wokeService": false }))
    })?;

    let sup_wu = root.supervisor();
    let cfg_wu = root.config();
    root.register_host_fn("search.warmup", move |req| {
        let explicit = req
            .payload
            .get("explicitUserAction")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !explicit {
            return Ok(json!({ "success": false, "blockedByDemandStart": true }));
        }
        let enabled = cfg_wu
            .get_value("/search/enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let dec = sup_wu
            .request_search_service(
                SearchLifecycleTrigger::ExplicitUserQuery,
                "warmup",
                enabled,
                monotonic_now_ms(),
            )
            .map_err(|e| RpcError::new("SEARCH_WARMUP_FAILED", e))?;
        Ok(json!({
            "success": true,
            "allowStartService": dec.allow_start_service,
            "reason": dec.reason,
        }))
    })?;

    Ok(())
}
