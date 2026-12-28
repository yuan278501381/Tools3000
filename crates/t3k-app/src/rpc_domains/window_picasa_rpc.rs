//! `window.*` (2) / `windowManager.*` (9) / `picasaViewer.*` (5) / `remote.*` (2) /
//! `screenAnnotator.clear` / `spotlight.resetDefaults` / `superPanel.show` /
//! `superpanel.showQuickTranslate` / `workflow.setHotkey` 及 R3 新增
//! `clipboard.startOleDrag` / `workflow.{approveDraft,rejectDraft,approvalStatus}` 路由。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_hooks::build_emergency_flush_plan;
use t3k_ipc::resolve_action_code;
use t3k_system::fs_atomic::atomic_write_str;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};
use crate::settings_compat_rpc::{
    enumerate_open_windows, enumerate_system_monitors, query_virtual_desktops,
};

use super::{
    check_and_set_pointer, dispatch_p4_worker_job, l3_approval_queue, monotonic_now_ms,
    notify_resident, open_whitelisted_url, submit_l3_approval_draft,
};

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 注入 keyboardRemapper.browseProgram 的 P4 ShellDialog 处理回调
    let reg_kbd_browse = root.registry();
    let dir_kbd_browse = data_dir.clone();
    root.coordinator()
        .kbd_remapper()
        .set_browse_program_handler(Arc::new(move |payload| {
            let mut job = json!({
                "mode": "open_file",
                "title": "Select Application Executable",
                "filters": [{ "label": "Executables (*.exe;*.lnk;*.bat;*.cmd)", "pattern": "*.exe;*.lnk;*.bat;*.cmd" }],
            });
            if let Some(p) = payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            dispatch_p4_worker_job(&reg_kbd_browse, &dir_kbd_browse, WorkerMode::ShellDialog, job)
        }));

    // ── 1. window.* (2 条) ───────────────────────────────────────────────────
    let coord_csp = root.coordinator();
    let reg_csp = root.registry();
    let br_csp = root.bridge();
    root.register_host_fn("window.cancelScreenPick", move |req| {
        coord_csp
            .arbitrator()
            .set_context_bit(t3k_hooks::input_context_bits::WINDOW_PICKER_MODAL, false);
        Ok(notify_resident(
            &reg_csp,
            &br_csp,
            ResidentRole::OverlayHost,
            "window",
            "cancelScreenPick",
            req.payload.clone(),
            true,
            false,
        ))
    })?;

    let coord_ssp = root.coordinator();
    let reg_ssp = root.registry();
    let br_ssp = root.bridge();
    root.register_host_fn("window.startScreenPick", move |req| {
        coord_ssp
            .arbitrator()
            .set_context_bit(t3k_hooks::input_context_bits::WINDOW_PICKER_MODAL, true);
        Ok(notify_resident(
            &reg_ssp,
            &br_ssp,
            ResidentRole::OverlayHost,
            "window",
            "startScreenPick",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    // ── 2. windowManager.* (9 条) ────────────────────────────────────────────
    let reg_be = root.registry();
    let dir_be = data_dir.clone();
    root.register_host_fn("windowManager.browseExecutable", move |req| {
        let mut job = json!({
            "mode": "open_file",
            "title": "Select Application Executable",
            "filters": [{ "label": "Executables (*.exe)", "pattern": "*.exe" }],
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_be, &dir_be, WorkerMode::ShellDialog, job))
    })?;

    let reg_bf = root.registry();
    let dir_bf = data_dir.clone();
    root.register_host_fn("windowManager.browseFolder", move |req| {
        let mut job = json!({
            "mode": "pick_folder",
            "title": "Select Workspace Folder",
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_bf, &dir_bf, WorkerMode::ShellDialog, job))
    })?;

    let cfg_cw = root.config();
    let sync_cw = root.domain_sync();
    root.register_host_fn("windowManager.captureWorkspace", move |req| {
        let name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Workspace")
            .trim()
            .to_string();
        let windows = enumerate_open_windows();
        let id = format!("ws_{}", monotonic_now_ms());
        let workspace = json!({
            "id": id,
            "name": name,
            "capturedAtMs": monotonic_now_ms(),
            "apps": windows,
        });
        let mut items = cfg_cw
            .get_value("/windowManager/workspaces/items")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        items.push(workspace.clone());
        let _ = cfg_cw.set_value("/windowManager/workspaces/items", Value::Array(items));
        sync_cw.on_config_key_changed("/windowManager/workspaces/items");
        Ok(json!({ "success": true, "workspace": workspace }))
    })?;

    let cfg_csb = root.config();
    let sync_csb = root.domain_sync();
    root.register_host_fn("windowManager.cleanStaleBindings", move |req| {
        let clean_mon = req
            .payload
            .get("cleanOfflineMonitors")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let clean_vd = req
            .payload
            .get("cleanRemovedDesktops")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let active_mons: BTreeSet<String> = enumerate_system_monitors()
            .into_iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
            .collect();
        let active_vds: BTreeSet<String> = query_virtual_desktops()
            .get("desktops")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|d| d.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();

        let mut removed_mons = 0usize;
        if clean_mon
            && let Some(Value::Object(mut map)) = cfg_csb.get_value("/windowManager/snapZones/monitorBindings")
        {
            let before = map.len();
            map.retain(|k, _| active_mons.contains(&k.to_ascii_lowercase()));
            removed_mons = before.saturating_sub(map.len());
            let _ = cfg_csb.set_value("/windowManager/snapZones/monitorBindings", Value::Object(map));
            sync_csb.on_config_key_changed("/windowManager/snapZones/monitorBindings");
        }

        let mut removed_vds = 0usize;
        if clean_vd
            && let Some(Value::Object(mut map)) = cfg_csb.get_value("/windowManager/snapZones/desktopBindings")
        {
            let before = map.len();
            map.retain(|k, _| {
                let vd = k.split('|').next_back().unwrap_or(k);
                active_vds.contains(&vd.to_ascii_lowercase())
            });
            removed_vds = before.saturating_sub(map.len());
            let _ = cfg_csb.set_value("/windowManager/snapZones/desktopBindings", Value::Object(map));
            sync_csb.on_config_key_changed("/windowManager/snapZones/desktopBindings");
        }

        Ok(json!({
            "success": true,
            "removedMonitors": removed_mons,
            "removedDesktops": removed_vds,
        }))
    })?;

    let dir_cws = data_dir.clone();
    root.register_host_fn("windowManager.createWorkspaceShortcut", move |req| {
        let ws_id = req.payload.get("workspaceId").and_then(Value::as_str).unwrap_or("ws");
        let name = req.payload.get("name").and_then(Value::as_str).unwrap_or(ws_id);
        let safe_name = name.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        let out_dir = dir_cws.join("workspace_shortcuts");
        let _ = std::fs::create_dir_all(&out_dir);
        let shortcut_path = out_dir.join(format!("{safe_name}.url"));
        let content = format!("[InternetShortcut]\r\nURL=tools3000://workspace/{ws_id}\r\n");
        atomic_write_str(&shortcut_path, &content)
            .map_err(|e| RpcError::new("SHORTCUT_CREATE_FAILED", e.to_string()))?;
        Ok(json!({ "success": true, "path": shortcut_path.display().to_string() }))
    })?;

    let reg_wm_act = root.registry();
    let br_wm_act = root.bridge();
    root.register_host_fn("windowManager.execAction", move |req| {
        let action = req
            .payload
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'action'"))?;
        let code = resolve_action_code(action).unwrap_or(0);
        let ov = notify_resident(
            &reg_wm_act,
            &br_wm_act,
            ResidentRole::OverlayHost,
            "windowManager",
            "execAction",
            req.payload.clone(),
            true,
            true,
        );
        Ok(json!({ "success": true, "action": action, "actionCode": code, "overlay": ov }))
    })?;

    let cfg_pt = root.config();
    let sync_pt = root.domain_sync();
    root.register_host_fn("windowManager.importPowerToysLayouts", move |req| {
        let src = req
            .payload
            .get("sourcePath")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let local_app = std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_default();
                local_app.join("Microsoft").join("PowerToys").join("FancyZones").join("custom-layouts.json")
            });
        if !src.is_file() {
            return Ok(json!({ "success": false, "importedCount": 0, "path": src.display().to_string() }));
        }
        let raw = std::fs::read_to_string(&src)
            .map_err(|e| RpcError::new("POWERTOYS_READ_FAILED", e.to_string()))?;
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| RpcError::new("POWERTOYS_INVALID_JSON", e.to_string()))?;
        let imported = parsed
            .get("custom-layouts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let count = imported.len();
        let mut existing = cfg_pt
            .get_value("/windowManager/snapZones/layouts")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        existing.extend(imported);
        let _ = cfg_pt.set_value("/windowManager/snapZones/layouts", Value::Array(existing));
        sync_pt.on_config_key_changed("/windowManager/snapZones/layouts");
        Ok(json!({ "success": true, "importedCount": count }))
    })?;

    let reg_pbs = root.registry();
    let br_pbs = root.bridge();
    root.register_host_fn("windowManager.previewBorderStyle", move |req| {
        Ok(notify_resident(
            &reg_pbs,
            &br_pbs,
            ResidentRole::OverlayHost,
            "windowManager",
            "previewBorderStyle",
            req.payload.clone(),
            true,
            true,
        ))
    })?;

    let reg_swc = root.registry();
    let br_swc = root.bridge();
    root.register_host_fn("windowManager.startWorkspaceCapture", move |req| {
        Ok(notify_resident(
            &reg_swc,
            &br_swc,
            ResidentRole::OverlayHost,
            "windowManager",
            "startWorkspaceCapture",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    // ── 3. picasaViewer.* (5 条) ─────────────────────────────────────────────
    let reg_aa = root.registry();
    let cfg_aa = root.config();
    let sync_aa = root.domain_sync();
    let comp_aa = root.compliance();
    let ns_aa = root.namespace().clone();
    root.register_host_fn("picasaViewer.associateAll", move |req| {
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || ns_aa.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        let viewer_exe =
            crate::supervisor::resolve_host_bin_dir().join(crate::managed_registry::EXE_VIEWER);
        let assoc = t3k_system::ShellIntegrationManager::associate_picasa_viewer(
            &viewer_exe,
            None,
            dry_run,
        );
        let spawned = if !dry_run && viewer_exe.is_file() {
            reg_aa.spawn_viewer_demoted(&["--register-silent".to_string()]).ok()
        } else {
            None
        };
        let _ = check_and_set_pointer(&comp_aa, &cfg_aa, &sync_aa, "picasaViewer.associateAll", "/picasa_viewer/enabled", json!(true));
        Ok(json!({
            "success": assoc.is_ok(),
            "dryRun": dry_run,
            "pid": spawned.as_ref().map(|o| o.pid),
            "report": assoc.ok(),
        }))
    })?;

    let reg_lv = root.registry();
    root.register_host_fn("picasaViewer.launchViewer", move |req| {
        let mut args = Vec::new();
        if let Some(p) = req.payload.get("path").and_then(Value::as_str)
            && !p.trim().is_empty()
        {
            args.push(p.to_string());
        }
        let outcome = reg_lv
            .spawn_viewer_demoted(&args)
            .map_err(|e| RpcError::new("VIEWER_LAUNCH_FAILED", e))?;
        Ok(json!({ "success": true, "pid": outcome.pid, "demotedMediumIl": outcome.launched_demoted_medium_il }))
    })?;

    root.register_host_fn("picasaViewer.openDefaultApps", move |_req| {
        open_whitelisted_url("ms-settings:defaultapps?registeredAppUser=Tools3000%20Picasa%20Viewer")?;
        Ok(json!({ "success": true }))
    })?;

    let reg_ofc = root.registry();
    root.register_host_fn("picasaViewer.openFormatConfig", move |_req| {
        let outcome = reg_ofc
            .spawn_viewer_demoted(&["--config".to_string()])
            .map_err(|e| RpcError::new("VIEWER_CONFIG_FAILED", e))?;
        Ok(json!({ "success": true, "pid": outcome.pid }))
    })?;

    let reg_ua = root.registry();
    let cfg_ua = root.config();
    let sync_ua = root.domain_sync();
    let comp_ua = root.compliance();
    let ns_ua = root.namespace().clone();
    root.register_host_fn("picasaViewer.unassociateAll", move |req| {
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || ns_ua.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        let viewer_exe =
            crate::supervisor::resolve_host_bin_dir().join(crate::managed_registry::EXE_VIEWER);
        let unassoc =
            t3k_system::ShellIntegrationManager::unassociate_picasa_viewer(None, dry_run);
        let spawned = if !dry_run && viewer_exe.is_file() {
            reg_ua.spawn_viewer_demoted(&["--unregister-silent".to_string()]).ok()
        } else {
            None
        };
        let _ = check_and_set_pointer(&comp_ua, &cfg_ua, &sync_ua, "picasaViewer.unassociateAll", "/picasa_viewer/enabled", json!(false));
        Ok(json!({
            "success": unassoc.is_ok(),
            "dryRun": dry_run,
            "pid": spawned.as_ref().map(|o| o.pid),
            "report": unassoc.ok(),
        }))
    })?;

    // ── 4. remote.* (2 条) ───────────────────────────────────────────────────
    let coord_ef = root.coordinator();
    root.register_host_fn("remote.emergencyFlush", move |_req| {
        let plan = build_emergency_flush_plan();
        coord_ef
            .arbitrator()
            .set_context_bit(t3k_hooks::input_context_bits::REMOTE_SESSION, false);
        Ok(json!({ "success": true, "flushedKeys": plan.len() }))
    })?;

    let cfg_rr = root.config();
    let sync_rr = root.domain_sync();
    let comp_rr = root.compliance();
    root.register_host_fn("remote.resetDefaults", move |_req| {
        check_and_set_pointer(&comp_rr, &cfg_rr, &sync_rr, "remote.resetDefaults", "/remote_boost", json!({}))?;
        Ok(json!({ "success": true }))
    })?;

    // ── 5. screenAnnotator.clear / spotlight.resetDefaults / superPanel.* / workflow.setHotkey ──
    let reg_sac = root.registry();
    let br_sac = root.bridge();
    root.register_host_fn("screenAnnotator.clear", move |_req| {
        Ok(notify_resident(
            &reg_sac,
            &br_sac,
            ResidentRole::OverlayHost,
            "screenAnnotator",
            "clear",
            json!({}),
            true,
            false,
        ))
    })?;

    let cfg_srd = root.config();
    let sync_srd = root.domain_sync();
    let comp_srd = root.compliance();
    root.register_host_fn("spotlight.resetDefaults", move |_req| {
        check_and_set_pointer(&comp_srd, &cfg_srd, &sync_srd, "spotlight.resetDefaults", "/spotlight", json!({}))?;
        Ok(json!({ "success": true }))
    })?;

    let reg_sps = root.registry();
    let br_sps = root.bridge();
    root.register_host_fn("superPanel.show", move |req| {
        Ok(notify_resident(
            &reg_sps,
            &br_sps,
            ResidentRole::GpuiHost,
            "superPanel",
            "show",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    let reg_sqt = root.registry();
    let br_sqt = root.bridge();
    root.register_host_fn("superpanel.showQuickTranslate", move |req| {
        Ok(notify_resident(
            &reg_sqt,
            &br_sqt,
            ResidentRole::GpuiHost,
            "superpanel",
            "showQuickTranslate",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    let cfg_wfh = root.config();
    let sync_wfh = root.domain_sync();
    let comp_wfh = root.compliance();
    let coord_wfh = root.coordinator();
    root.register_host_fn("workflow.setHotkey", move |req| {
        let id = req
            .payload
            .get("id")
            .or_else(|| req.payload.get("workflowId"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing workflow 'id'"))?;
        let shortcut = req
            .payload
            .get("hotkey")
            .or_else(|| req.payload.get("shortcut"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let ptr = format!("/hotkeys/workflow_{id}");
        check_and_set_pointer(&comp_wfh, &cfg_wfh, &sync_wfh, "workflow.setHotkey", &ptr, json!(shortcut))?;
        coord_wfh.sync_workflow_hotkeys_from_config();
        coord_wfh.sync_hotkeys_from_config();
        Ok(json!({ "success": true, "id": id, "hotkey": shortcut }))
    })?;

    // ── 6. R3 新增：clipboard.startOleDrag & L3 workflow 审批流 (6 条) ───────
    let reg_ole = root.registry();
    let dir_ole = data_dir;
    root.register_host_fn("clipboard.startOleDrag", move |req| {
        Ok(dispatch_p4_worker_job(&reg_ole, &dir_ole, WorkerMode::OleDrag, req.payload.clone()))
    })?;

    let reg_prop = root.registry();
    let br_prop = root.bridge();
    let comp_prop = root.compliance();
    root.register_host_fn("workflow.proposeDraft", move |req| {
        let summary = req
            .payload
            .get("summary")
            .or_else(|| req.payload.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                req.payload
                    .get("workflowId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'summary'"))?;
        let raw_actions = req
            .payload
            .get("actions")
            .or_else(|| req.payload.get("steps"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if raw_actions.is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "workflow.proposeDraft requires non-empty 'actions'"));
        }
        let actions: Vec<t3k_protocol::ProposedAction> = raw_actions
            .into_iter()
            .map(|a| {
                if let Some(s) = a.as_str() {
                    t3k_protocol::ProposedAction {
                        kind: "action".to_string(),
                        target: s.to_string(),
                        command_preview: s.to_string(),
                        risk_note: "external workflow draft".to_string(),
                    }
                } else {
                    t3k_protocol::ProposedAction {
                        kind: a
                            .get("kind")
                            .or_else(|| a.get("type"))
                            .and_then(Value::as_str)
                            .unwrap_or("action")
                            .to_string(),
                        target: a
                            .get("target")
                            .or_else(|| a.get("id"))
                            .and_then(Value::as_str)
                            .unwrap_or("workflow")
                            .to_string(),
                        command_preview: a
                            .get("commandPreview")
                            .or_else(|| a.get("command"))
                            .or_else(|| a.get("param"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        risk_note: a
                            .get("riskNote")
                            .or_else(|| a.get("reason"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    }
                }
            })
            .collect();
        comp_prop.record_audit("workflow.proposeDraft", summary, "queued", "L3");
        submit_l3_approval_draft(&reg_prop, &br_prop, summary, actions, &req.trace_id)
    })?;

    let br_app = root.bridge();
    let comp_app = root.compliance();
    root.register_host_fn("workflow.approveDraft", move |req| {
        let draft_id = req
            .payload
            .get("draftId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'draftId'"))?;
        let now = monotonic_now_ms();
        let approved_summary = {
            let mut q = l3_approval_queue().lock().unwrap_or_else(|p| p.into_inner());
            let draft = q
                .approve(draft_id, now)
                .map_err(|e| RpcError::new(e.code.as_str(), e.message))?;
            draft.summary.clone()
        };
        comp_app.record_audit("workflow.approveDraft", draft_id, "approved", "L3");
        let mut out = Map::new();
        out.insert("success".to_string(), json!(true));
        out.insert("draftId".to_string(), json!(draft_id));
        out.insert("status".to_string(), json!("approved"));
        out.insert("summary".to_string(), json!(approved_summary));
        if let Some(wf_id) = req.payload.get("workflowId").and_then(Value::as_str) {
            let exec_resp = br_app.dispatch_sync(RpcRequest {
                method: "workflow.execute".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "id": wf_id, "approvedDraftId": draft_id }),
            });
            out.insert("executionOk".to_string(), json!(exec_resp.ok));
        }
        Ok(Value::Object(out))
    })?;

    let comp_rej = root.compliance();
    root.register_host_fn("workflow.rejectDraft", move |req| {
        let draft_id = req
            .payload
            .get("draftId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'draftId'"))?;
        let now = monotonic_now_ms();
        {
            let mut q = l3_approval_queue().lock().unwrap_or_else(|p| p.into_inner());
            q.reject(draft_id, now)
                .map_err(|e| RpcError::new(e.code.as_str(), e.message))?;
        }
        comp_rej.record_audit("workflow.rejectDraft", draft_id, "rejected", "L3");
        Ok(json!({ "success": true, "draftId": draft_id, "status": "rejected" }))
    })?;

    for status_method in ["workflow.approvalStatus", "workflow.getApprovalStatus"] {
        root.register_host_fn(status_method, move |req| {
            let draft_id = req
                .payload
                .get("draftId")
                .or_else(|| req.payload.get("draft_id"))
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'draftId'"))?;
            let now = monotonic_now_ms();
            let mut q = l3_approval_queue().lock().unwrap_or_else(|p| p.into_inner());
            match q.status_of(draft_id, now) {
                Some(d) => Ok(json!({
                    "found": true,
                    "draftId": d.draft_id,
                    "status": d.status.as_str(),
                    "summary": d.summary,
                    "expiresAtMs": d.expires_at_ms,
                    "calmdownRemainingMs": d.calmdown_until_ms.saturating_sub(now),
                })),
                None => Ok(json!({
                    "found": false,
                    "draftId": draft_id,
                    "status": "not_found",
                })),
            }
        })?;
    }

    Ok(())
}
