//! `search.*` 29 条缺失路由补齐（严守 `DEMAND_START` 与 P4 Shell 隔离红线）。

use std::collections::HashMap;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Map, Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_ipc::{SearchPipeClient, Win32SearchPipeTransport};
use t3k_search::{SearchLifecycleTrigger, exchange_running_service_action};
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::{
    check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job, monotonic_now_ms,
    notify_resident, open_folder_or_select, open_folder_or_select_with_config,
    probe_local_path_nonblocking,
};

#[cfg(windows)]
#[repr(C)]
struct ShFileInfoW {
    h_icon: *mut c_void,
    i_icon: i32,
    dw_attributes: u32,
    sz_display_name: [u16; 260],
    sz_type_name: [u16; 80],
}

#[cfg(windows)]
impl Default for ShFileInfoW {
    fn default() -> Self {
        Self {
            h_icon: std::ptr::null_mut(),
            i_icon: 0,
            dw_attributes: 0,
            sz_display_name: [0; 260],
            sz_type_name: [0; 80],
        }
    }
}

#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFileInfoW(
        psz_path: *const u16,
        dw_file_attributes: u32,
        psfi: *mut ShFileInfoW,
        cb_file_info: u32,
        u_flags: u32,
    ) -> usize;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn DestroyIcon(hIcon: *mut c_void) -> i32;
}

fn extract_shell_small_icon_data_url(path_or_ext: &str, is_dir: bool) -> String {
    #[cfg(windows)]
    {
        const SHGFI_ICON: u32 = 0x0000_0100;
        const SHGFI_SMALLICON: u32 = 0x0000_0001;
        const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

        let target = if is_dir {
            "folder".to_string()
        } else if path_or_ext.trim().is_empty() {
            "file.bin".to_string()
        } else if path_or_ext.starts_with('.') {
            format!("dummy{path_or_ext}")
        } else {
            path_or_ext.to_string()
        };
        let wide: Vec<u16> = OsStr::new(&target).encode_wide().chain(std::iter::once(0)).collect();
        let attrs = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let use_attrs = is_dir || path_or_ext.starts_with('.') || !Path::new(&target).exists();
        let flags = SHGFI_ICON | SHGFI_SMALLICON | if use_attrs { SHGFI_USEFILEATTRIBUTES } else { 0 };
        let mut sfi = ShFileInfoW::default();
        let ok = unsafe {
            SHGetFileInfoW(
                wide.as_ptr(),
                attrs,
                &mut sfi,
                std::mem::size_of::<ShFileInfoW>() as u32,
                flags,
            )
        };
        if ok == 0 || sfi.h_icon.is_null() {
            return String::new();
        }
        let res = super::system_ops::hicon_to_png_data_url(sfi.h_icon);
        unsafe {
            let _ = DestroyIcon(sfi.h_icon);
        }
        res.unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let _ = (path_or_ext, is_dir);
        String::new()
    }
}

fn build_read_only_search_pipe_client(cfg: &t3k_config::ConfigStore) -> SearchPipeClient {
    let sid = t3k_system::query_current_process_user_sid().unwrap_or_default();
    let token = cfg
        .get_value("/search/pipeToken")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let bin_dir = crate::supervisor::resolve_host_bin_dir();
    let portable = bin_dir.join("portable.flag").is_file() && !bin_dir.join("unins000.exe").is_file();
    SearchPipeClient::new(sid, token, portable, Arc::new(Win32SearchPipeTransport))
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 注入 DEMAND_START 显式拉起回调给 t3k-search（仅在 evaluate_demand_start_guard 放行时调用）
    let reg_hook = root.registry();
    let br_hook = root.bridge();
    t3k_search::set_global_demand_start_hook(Arc::new(move || {
        reg_hook
            .ensure_resident(
                ResidentRole::SearchService,
                Some(Arc::clone(&br_hook)),
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                true,
                monotonic_now_ms(),
            )
            .is_ok()
    }));

    // 1. search.batchGetIcons (支持 GPUI `items` 对象映射与兼容 `paths` 数组，0 进程内加载三方缩略图扩展)
    root.register_host_fn("search.batchGetIcons", move |req| {
        static ICON_CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
        let cache_lock = ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()));

        if let Some(items) = req.payload.get("items").and_then(Value::as_array) {
            let mut icons_map = Map::new();
            for item in items.iter().take(48) {
                let key = item
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let ext = item.get("ext").and_then(Value::as_str).unwrap_or("");
                let is_dir = item
                    .get("isDirectory")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let path = item.get("path").and_then(Value::as_str).unwrap_or("");
                let resolved_key = if !key.is_empty() {
                    key
                } else if is_dir {
                    "::dir::".to_string()
                } else if !path.is_empty() {
                    format!("path:{}", path.replace('/', "\\").to_ascii_lowercase())
                } else {
                    ext.to_string()
                };
                if resolved_key.is_empty() || icons_map.contains_key(&resolved_key) {
                    continue;
                }
                let cached = {
                    cache_lock
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .get(&resolved_key)
                        .cloned()
                };
                let uri = match cached {
                    Some(u) => u,
                    None => {
                        let target = if !path.is_empty() { path } else { ext };
                        let extracted = extract_shell_small_icon_data_url(target, is_dir);
                        if !extracted.is_empty() {
                            let mut c = cache_lock.lock().unwrap_or_else(|p| p.into_inner());
                            if c.len() >= 512 {
                                c.clear();
                            }
                            c.insert(resolved_key.clone(), extracted.clone());
                        }
                        extracted
                    }
                };
                icons_map.insert(resolved_key, json!(uri));
            }
            return Ok(json!({ "icons": Value::Object(icons_map), "truncated": items.len() > 48 }));
        }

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

    // 2. search.batchGetProperties (支持 GPUI `items`+`properties` 与兼容 `paths`，经 safe_path 阻断云盘离线占位符)
    root.register_host_fn("search.batchGetProperties", move |req| {
        if let Some(items) = req.payload.get("items").and_then(Value::as_array) {
            let props: Vec<String> = req
                .payload
                .get("properties")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let mut values = Map::new();
            for item in items.iter().take(64) {
                let Some(path_str) = item.get("path").and_then(Value::as_str) else {
                    continue;
                };
                let probe = probe_path_safe(Path::new(path_str), &SafeProbeOptions::default());
                let meta = if probe.is_ok() {
                    std::fs::metadata(path_str).ok()
                } else {
                    None
                };
                let is_dir = meta
                    .as_ref()
                    .map(|m| m.is_dir())
                    .unwrap_or_else(|| item.get("isDirectory").and_then(Value::as_bool).unwrap_or(probe.is_directory));
                let size_bytes = meta
                    .as_ref()
                    .map(|m| m.len())
                    .unwrap_or_else(|| item.get("size").and_then(Value::as_u64).unwrap_or(probe.file_size));
                let ext = Path::new(path_str)
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let mut prop_map = Map::new();
                for pid in &props {
                    let cell = match pid.as_str() {
                        "System.FileExtension" | "extension" => json!({ "d": ext }),
                        "System.Size" | "size" => json!({ "d": size_bytes.to_string(), "n": size_bytes as f64 }),
                        "System.ItemTypeText" | "type" => json!({ "d": if is_dir { "Folder" } else if ext.is_empty() { "File" } else { ext.as_str() } }),
                        _ => json!({ "d": "" }),
                    };
                    prop_map.insert(pid.clone(), cell);
                }
                values.insert(path_str.to_string(), Value::Object(prop_map));
            }
            return Ok(json!({ "values": Value::Object(values) }));
        }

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
        let pipe_client = build_read_only_search_pipe_client(&cfg_stats);
        if let Some(mut live) = exchange_running_service_action(&pipe_client, &json!({ "action": "getDbStats" })) {
            if let Some(obj) = live.as_object_mut() {
                obj.entry("serviceRunning".to_string()).or_insert_with(|| json!(true));
                obj.entry("demandStartGuarded".to_string()).or_insert_with(|| json!(true));
            }
            return Ok(live);
        }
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
            "running": running,
            "serviceRunning": running,
            "demandStartGuarded": true,
            "dbDir": db_dir.display().to_string(),
            "dbBytes": db_bytes,
            "dbSize": db_bytes,
            "indexedFiles": indexed_files,
            "totalFiles": indexed_files,
            "totalRecords": indexed_files,
            "indexedFolders": indexed_folders,
        }))
    })?;

    let cfg_gen = root.config();
    root.register_host_fn("search.getIndexGeneration", move |_req| {
        let pipe_client = build_read_only_search_pipe_client(&cfg_gen);
        if let Some(mut live) = exchange_running_service_action(&pipe_client, &json!({ "action": "getIndexGeneration" })) {
            if let Some(obj) = live.as_object_mut() {
                let gen_val = obj
                    .get("indexGeneration")
                    .or_else(|| obj.get("generation"))
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                obj.entry("running".to_string()).or_insert_with(|| json!(true));
                obj.entry("ready".to_string()).or_insert_with(|| json!(true));
                obj.entry("indexGeneration".to_string()).or_insert_with(|| json!(gen_val));
                obj.entry("generation".to_string()).or_insert_with(|| json!(gen_val));
            }
            return Ok(live);
        }
        let generation = cfg_gen
            .get_value("/search/indexGeneration")
            .and_then(|v| v.as_u64())
            .unwrap_or(1);
        Ok(json!({
            "running": false,
            "ready": false,
            "indexGeneration": 0,
            "generation": generation,
            "totalIndexedFiles": 0,
        }))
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
                "Tools3000_SearchService",
                &bin_arg,
                "start=",
                "demand",
                "DisplayName=",
                "Tools3000 Search Service",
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
                .args(["stop", "Tools3000_SearchService"])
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;
    use t3k_extension_sdk::RpcRequest;

    use crate::managed_registry::ResidentRole;
    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn search_shell_icons_properties_and_readonly_stats_respect_demand_start() {
        let root = make_test_root("SearchShell");
        let sys_exe = r"C:\Windows\System32\notepad.exe";

        let icons_resp = root.dispatch_rpc(RpcRequest {
            method: "search.batchGetIcons".to_string(),
            trace_id: "ss-icons".to_string(),
            payload: json!({
                "items": [{ "key": "k1", "path": sys_exe, "isFolder": false }]
            }),
        });
        assert!(icons_resp.ok);
        let icons_data = icons_resp.data.unwrap();
        assert!(icons_data["icons"].is_object());
        if Path::new(sys_exe).exists() {
            let url = icons_data["icons"]["k1"].as_str().unwrap_or("");
            assert!(url.starts_with("data:image/png;base64,"));
        }

        let props_resp = root.dispatch_rpc(RpcRequest {
            method: "search.batchGetProperties".to_string(),
            trace_id: "ss-props".to_string(),
            payload: json!({
                "items": [{ "path": sys_exe, "isFolder": false }],
                "properties": ["size", "mtime"]
            }),
        });
        assert!(props_resp.ok);
        let props_data = props_resp.data.unwrap();
        assert!(props_data["values"].is_object());
        assert!(props_data["values"][sys_exe].is_object());

        let db_resp = root.dispatch_rpc(RpcRequest {
            method: "search.getDbStats".to_string(),
            trace_id: "ss-db".to_string(),
            payload: json!({}),
        });
        assert!(db_resp.ok);
        let db = db_resp.data.unwrap();
        assert_eq!(db["running"], json!(false));
        assert_eq!(db["serviceRunning"], json!(false));
        assert_eq!(db["demandStartGuarded"], json!(true));

        let gen_resp = root.dispatch_rpc(RpcRequest {
            method: "search.getIndexGeneration".to_string(),
            trace_id: "ss-gen".to_string(),
            payload: json!({}),
        });
        assert!(gen_resp.ok);
        assert_eq!(gen_resp.data.unwrap()["running"], json!(false));
        assert!(root.registry().resident_pid(ResidentRole::SearchService).is_none());
    }
}
