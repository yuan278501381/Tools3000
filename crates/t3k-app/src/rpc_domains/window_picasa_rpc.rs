//! `window.*` (2) / `windowManager.*` (9) / `picasaViewer.*` (5) / `remote.*` (2) /
//! `screenAnnotator.clear` / `spotlight.resetDefaults` / `superPanel.show` /
//! `superpanel.showQuickTranslate` / `workflow.setHotkey` 及 R3 新增
//! `clipboard.startOleDrag` / `workflow.{approveDraft,rejectDraft,approvalStatus}` 路由。

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_hooks::build_emergency_flush_plan;

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::{
    check_and_set_pointer, compute_l3_workflow_payload_hash, dispatch_p4_worker_job,
    l3_approval_queue, monotonic_now_ms, notify_resident, open_whitelisted_url,
    submit_l3_approval_draft_with_binding,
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

    let coord_cw = root.coordinator();
    root.register_host_fn("windowManager.captureWorkspace", move |req| {
        let name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        crate::window_manager_ctrl::capture_workspace_snapshot(&coord_cw, name)
    })?;

    let coord_csb = root.coordinator();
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
        Ok(crate::window_manager_ctrl::clean_stale_window_manager_bindings(
            &coord_csb,
            clean_mon,
            clean_vd,
        ))
    })?;

    let dir_cws = data_dir.clone();
    root.register_host_fn("windowManager.createWorkspaceShortcut", move |req| {
        let ws_id = req
            .payload
            .get("workspaceId")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ws");
        let name = req
            .payload
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ws_id);
        let safe_name = name.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        let out_dir = req
            .payload
            .get("targetDir")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|p| PathBuf::from(p).join("Desktop"))
                    .unwrap_or_else(|| dir_cws.join("workspace_shortcuts"))
            });
        let shortcut_path = out_dir.join(format!("Tools3000 - {safe_name}.lnk"));
        let host_exe = crate::supervisor::resolve_host_bin_dir().join(crate::constants::EXE_HOST_CORE);
        let args = format!("--launch-workspace \"{ws_id}\"");
        crate::todo_reminder_daemon::create_windows_shell_shortcut_lnk(
            &shortcut_path,
            &host_exe,
            &args,
            &format!("Launch Tools3000 Workspace: {name}"),
            Some(&host_exe),
            Some("Yy1.Tools3000"),
        )
        .map_err(|e| RpcError::new("SHORTCUT_CREATE_FAILED", e))?;
        Ok(json!({
            "success": true,
            "workspaceId": ws_id,
            "path": shortcut_path.display().to_string(),
        }))
    })?;

    let coord_wm_act = root.coordinator();
    root.register_host_fn("windowManager.execAction", move |req| {
        let action = req
            .payload
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'action'"))?;
        crate::window_manager_ctrl::exec_window_manager_action(
            &coord_wm_act,
            action,
            req.payload.clone(),
            true,
        )
    })?;

    let coord_lws = root.coordinator();
    root.register_host_fn("windowManager.launchWorkspace", move |req| {
        let ws_id = req
            .payload
            .get("workspaceId")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'workspaceId'"))?;
        crate::window_manager_ctrl::exec_window_manager_action(
            &coord_lws,
            "launch_workspace",
            json!({ "workspaceId": ws_id }),
            true,
        )
    })?;

    let coord_pt = root.coordinator();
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
                local_app
                    .join("Microsoft")
                    .join("PowerToys")
                    .join("FancyZones")
                    .join("custom-layouts.json")
            });
        if !src.is_file() {
            return Ok(json!({ "success": false, "importedCount": 0, "path": src.display().to_string() }));
        }
        let raw = std::fs::read_to_string(&src)
            .map_err(|e| RpcError::new("POWERTOYS_READ_FAILED", e.to_string()))?;
        let converted = convert_powertoys_fancyzones_layouts(&raw)
            .map_err(|e| RpcError::new("POWERTOYS_INVALID_JSON", e))?;
        let count = crate::window_manager_ctrl::import_powertoys_layouts_into_state(
            &coord_pt,
            converted,
        )?;
        Ok(json!({ "success": true, "importedCount": count }))
    })?;

    let coord_pbs = root.coordinator();
    root.register_host_fn("windowManager.previewBorderStyle", move |req| {
        crate::window_manager_ctrl::exec_window_manager_action(
            &coord_pbs,
            "preview_border_style",
            req.payload.clone(),
            true,
        )
    })?;

    let coord_swc = root.coordinator();
    root.register_host_fn("windowManager.startWorkspaceCapture", move |req| {
        crate::window_manager_ctrl::exec_window_manager_action(
            &coord_swc,
            "start_workspace_capture",
            req.payload.clone(),
            true,
        )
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
    let cfg_ofc = root.config();
    root.register_host_fn("picasaViewer.openFormatConfig", move |_req| {
        let lang = cfg_ofc.get_or("/general/language", "zh-CN".to_string());
        let outcome = reg_ofc
            .spawn_viewer_demoted(&["--config".to_string(), "--lang".to_string(), lang])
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
        let sent = crate::input_exec::execute_emergency_modifier_flush();
        coord_ef
            .arbitrator()
            .set_context_bit(t3k_hooks::input_context_bits::REMOTE_SESSION, false);
        if let Some(hk) = coord_ef.hotkey_manager() {
            let _ = hk.set_remote_suspended(false);
        }
        Ok(json!({ "success": true, "flushedKeys": plan.len(), "sentInputs": sent }))
    })?;

    let cfg_rr = root.config();
    let sync_rr = root.domain_sync();
    let comp_rr = root.compliance();
    let coord_rr = root.coordinator();
    let reg_rr = root.registry();
    root.register_host_fn("remote.resetDefaults", move |_req| {
        check_and_set_pointer(&comp_rr, &cfg_rr, &sync_rr, "remote.resetDefaults", "/remote_boost", json!({}))?;
        if comp_rr.check_write_pointer("/plugins/remote_boost/enabled").is_ok() {
            let _ = cfg_rr.set_value("/plugins/remote_boost/enabled", json!(false));
            let _ = cfg_rr.set_value("/plugins/remote/enabled", json!(false));
            let _ = cfg_rr.set_value("/remote_boost/enabled", json!(false));
            sync_rr.on_config_key_changed("/plugins/remote_boost/enabled");
            sync_rr.on_config_key_changed("/plugins/remote/enabled");
            sync_rr.on_config_key_changed("/remote_boost");
        }
        sync_rr.flush_pending();
        crate::runtime_inbound::input_bridges::sync_remote_master_from_config(&coord_rr);
        let _ = reg_rr.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "remote",
                "remote:stateChanged",
                json!({ "enabled": false, "reset": true }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        let _ = reg_rr.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "plugins",
                "plugins:changed",
                json!({ "id": "remote_boost", "enabled": false }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({ "success": true, "enabled": false }))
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
    let coord_srd = root.coordinator();
    root.register_host_fn("spotlight.resetDefaults", move |_req| {
        check_and_set_pointer(&comp_srd, &cfg_srd, &sync_srd, "spotlight.resetDefaults", "/spotlight", json!({}))?;
        coord_srd.sync_overlays_module_from_config();
        coord_srd.sync_overlay_tool_settings_from_config();
        sync_srd.flush_pending();
        Ok(json!({ "success": true }))
    })?;

    let reg_sps = root.registry();
    let br_sps = root.bridge();
    root.register_host_fn("superPanel.show", move |req| {
        Ok(notify_resident(
            &reg_sps,
            &br_sps,
            ResidentRole::GpuiHost,
            "superpanel",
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
    let reg_wfh = root.registry();
    root.register_host_fn("workflow.setHotkey", move |req| {
        let id = req
            .payload
            .get("id")
            .or_else(|| req.payload.get("workflowId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing workflow 'id'"))?;
        let shortcut = req
            .payload
            .get("hotkey")
            .or_else(|| req.payload.get("shortcut"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();

        // 1. 写入 /hotkeys/workflow_{id}
        let ptr = format!("/hotkeys/workflow_{id}");
        check_and_set_pointer(
            &comp_wfh,
            &cfg_wfh,
            &sync_wfh,
            "workflow.setHotkey",
            &ptr,
            json!(shortcut),
        )?;

        // 2. 同步内置热键映射（如 Translate In-Place / 简繁转换预设）
        let id_low = id.to_ascii_lowercase();
        let builtin_hk_name = if id_low.contains("translate_in_place")
            || id_low == "preset_translate_replace"
        {
            Some("Translate In-Place")
        } else if id_low.contains("zh_convert") || id_low.contains("chinese_convert") {
            Some("Convert Chinese Script")
        } else {
            None
        };
        if let Some(hk_name) = builtin_hk_name {
            let builtin_ptr = format!("/hotkeys/{hk_name}");
            let _ = cfg_wfh.set_value(&builtin_ptr, json!(shortcut));
            sync_wfh.on_config_key_changed(&builtin_ptr);
        }

        // 3. 同步更新 /workflows/items（及兼容 /actions/workflows）中匹配工作流条目的 hotkey 字段
        let mut updated_in_items = false;
        for list_ptr in ["/workflows/items", "/actions/workflows"] {
            if let Some(Value::Array(mut items)) = cfg_wfh.get_value(list_ptr) {
                let mut touched = false;
                for item in &mut items {
                    if item.get("id").and_then(Value::as_str) == Some(id)
                        && let Some(obj) = item.as_object_mut()
                    {
                        obj.insert("hotkey".to_string(), json!(shortcut));
                        touched = true;
                        updated_in_items = true;
                    }
                }
                if touched {
                    let _ = cfg_wfh.set_value(list_ptr, Value::Array(items));
                    sync_wfh.on_config_key_changed(list_ptr);
                }
            }
        }

        // 4. 同步写入 /workflows/presetOverrides/{id}/hotkey（确保内置预设覆盖持久生效）
        let preset_override_ptr = format!("/workflows/presetOverrides/{id}/hotkey");
        let _ = cfg_wfh.set_value(&preset_override_ptr, json!(shortcut));
        sync_wfh.on_config_key_changed(&preset_override_ptr);

        coord_wfh.sync_workflow_hotkeys_from_config();
        coord_wfh.sync_hotkeys_from_config();
        let event_hk_name = builtin_hk_name
            .map(str::to_string)
            .unwrap_or_else(|| format!("Workflow: {id}"));
        let _ = reg_wfh.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "settings",
                "hotkeys:changed",
                json!({
                    "name": event_hk_name,
                    "id": id,
                    "shortcut": shortcut,
                    "source": "workflows",
                }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({
            "success": true,
            "id": id,
            "hotkey": shortcut,
            "updatedWorkflowItem": updated_in_items,
            "builtinHotkeySynced": builtin_hk_name,
        }))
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
        let wf_id = req
            .payload
            .get("workflowId")
            .or_else(|| req.payload.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if actions.len() == 1 {
                    let target = actions[0].target.trim();
                    if !target.is_empty() && target != "workflow" {
                        return target.to_string();
                    }
                }
                String::new()
            });
        let payload_hash = compute_l3_workflow_payload_hash(&wf_id, &req.payload);
        comp_prop.record_audit("workflow.proposeDraft", summary, "queued", "L3");
        submit_l3_approval_draft_with_binding(
            &reg_prop,
            &br_prop,
            summary,
            actions,
            &req.trace_id,
            (!wf_id.is_empty()).then_some(wf_id.as_str()),
            Some(&payload_hash),
        )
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
        if let Some(wf_id) = req
            .payload
            .get("workflowId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut exec_payload = json!({
                "id": wf_id,
                "approvedDraftId": draft_id,
                "requireApproval": true,
            });
            if let Some(input) = req.payload.get("input") {
                exec_payload["input"] = input.clone();
            }
            if let Some(ctx) = req.payload.get("context") {
                exec_payload["context"] = ctx.clone();
            }
            let exec_resp = br_app.dispatch_sync(RpcRequest {
                method: "workflow.execute".to_string(),
                trace_id: req.trace_id.clone(),
                payload: exec_payload,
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

/// 将 `picasaViewer` 设置同步写入 `HKCU\Software\Tools3000\PicasaViewer\Preferences`，确保独立看图器实时读取。
pub(crate) fn sync_picasa_preferences_to_hkcu(prefs: &Value) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegCreateKeyExW(
                h_key: *mut c_void,
                lp_sub_key: *const u16,
                reserved: u32,
                lp_class: *const u16,
                dw_options: u32,
                sam_desired: u32,
                lp_sec_attrs: *const c_void,
                phk_result: *mut *mut c_void,
                lpdw_disposition: *mut u32,
            ) -> i32;
            fn RegSetValueExW(
                h_key: *mut c_void,
                lp_value_name: *const u16,
                reserved: u32,
                dw_type: u32,
                lp_data: *const u8,
                cb_data: u32,
            ) -> i32;
            fn RegCloseKey(h_key: *mut c_void) -> i32;
        }
        const HKEY_CURRENT_USER: isize = -2147483647;
        const KEY_SET_VALUE: u32 = 0x0002;
        const REG_SZ: u32 = 1;
        const REG_DWORD: u32 = 4;

        let Some(obj) = prefs.as_object() else {
            return;
        };
        let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let subkey = to_wide(r"Software\Tools3000\PicasaViewer\Preferences");
        let mut hkey: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER as *mut c_void,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != 0 || hkey.is_null() {
            return;
        }
        for (k, v) in obj {
            let name_w = to_wide(k);
            match v {
                Value::Bool(b) => {
                    let dw = u32::from(*b).to_le_bytes();
                    unsafe {
                        let _ = RegSetValueExW(hkey, name_w.as_ptr(), 0, REG_DWORD, dw.as_ptr(), 4);
                    }
                }
                Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        let dw = (i as u32).to_le_bytes();
                        unsafe {
                            let _ = RegSetValueExW(hkey, name_w.as_ptr(), 0, REG_DWORD, dw.as_ptr(), 4);
                        }
                    }
                }
                Value::String(s) => {
                    let val_w = to_wide(s);
                    let byte_len = (val_w.len() * 2) as u32;
                    unsafe {
                        let _ = RegSetValueExW(
                            hkey,
                            name_w.as_ptr(),
                            0,
                            REG_SZ,
                            val_w.as_ptr().cast(),
                            byte_len,
                        );
                    }
                }
                _ => {}
            }
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = prefs;
    }
}

/// 从 `HKCU\Software\Tools3000\PicasaViewer\Preferences` 反向读取独立看图器最新偏好设置。
pub(crate) fn read_picasa_preferences_from_hkcu() -> Map<String, Value> {
    let mut out = Map::new();
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegOpenKeyExW(
                h_key: *mut c_void,
                lp_sub_key: *const u16,
                ul_options: u32,
                sam_desired: u32,
                phk_result: *mut *mut c_void,
            ) -> i32;
            fn RegEnumValueW(
                h_key: *mut c_void,
                dw_index: u32,
                lp_value_name: *mut u16,
                lpcch_value_name: *mut u32,
                lp_reserved: *mut u32,
                lp_type: *mut u32,
                lp_data: *mut u8,
                lpcb_data: *mut u32,
            ) -> i32;
            fn RegCloseKey(h_key: *mut c_void) -> i32;
        }
        const HKEY_CURRENT_USER: isize = -2147483647;
        const KEY_READ: u32 = 0x20019;
        const REG_SZ: u32 = 1;
        const REG_DWORD: u32 = 4;

        let subkey: Vec<u16> = r"Software\Tools3000\PicasaViewer\Preferences"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut hkey: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER as *mut c_void,
                subkey.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if rc != 0 || hkey.is_null() {
            return out;
        }

        let is_bool_pref_key = |name: &str| -> bool {
            matches!(
                name,
                "enabled"
                    | "smoothZoom"
                    | "singleInstance"
                    | "confirmDelete"
                    | "escapeToExit"
                    | "contextMenuOpenImage"
                    | "contextMenuEnabled"
                    | "shellContextMenu"
                    | "showToolbar"
                    | "showStatusBar"
                    | "rememberWindowPos"
                    | "fitToWindow"
                    | "loopNavigation"
            )
        };

        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut val_type = 0u32;
            let mut data_buf = [0u8; 2048];
            let mut data_len = data_buf.len() as u32;
            let enum_rc = unsafe {
                RegEnumValueW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    &mut val_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if enum_rc != 0 {
                break;
            }
            idx += 1;
            let name = String::from_utf16_lossy(&name_buf[..(name_len as usize)]);
            if name.trim().is_empty() {
                continue;
            }
            if val_type == REG_DWORD && data_len >= 4 {
                let dw = u32::from_le_bytes([data_buf[0], data_buf[1], data_buf[2], data_buf[3]]);
                if is_bool_pref_key(&name) {
                    out.insert(name, json!(dw != 0));
                } else {
                    out.insert(name, json!(dw));
                }
            } else if val_type == REG_SZ && data_len >= 2 {
                let u16_len = (data_len as usize) / 2;
                let mut units = Vec::with_capacity(u16_len);
                for c in data_buf[..(u16_len * 2)].as_chunks::<2>().0 {
                    units.push(u16::from_le_bytes(*c));
                }
                while units.last() == Some(&0) {
                    units.pop();
                }
                out.insert(name, json!(String::from_utf16_lossy(&units)));
            }
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }
    }
    out
}

#[derive(Debug, Default)]
pub(crate) struct PicasaAssocStats {
    pub supported_count: usize,
    pub registered_count: usize,
    pub effective_default_count: usize,
    pub user_choice_locked_count: usize,
    pub unregistered_count: usize,
    pub registered_extensions: Vec<String>,
    pub effective_default_extensions: Vec<String>,
    pub user_choice_locked_extensions: Vec<String>,
}

pub(crate) fn probe_picasa_association_stats(dry_run: bool) -> PicasaAssocStats {
    let supported = t3k_system::PICASA_MANAGED_EXTENSIONS;
    let mut stats = PicasaAssocStats {
        supported_count: supported.len(),
        unregistered_count: supported.len(),
        ..Default::default()
    };
    if dry_run {
        return stats;
    }

    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegOpenKeyExW(
                h_key: *mut c_void,
                lp_sub_key: *const u16,
                ul_options: u32,
                sam_desired: u32,
                phk_result: *mut *mut c_void,
            ) -> i32;
            fn RegQueryValueExW(
                h_key: *mut c_void,
                lp_value_name: *const u16,
                lp_reserved: *mut u32,
                lp_type: *mut u32,
                lp_data: *mut u8,
                lpcb_data: *mut u32,
            ) -> i32;
            fn RegCloseKey(h_key: *mut c_void) -> i32;
        }
        const HKEY_CURRENT_USER: isize = -2147483647;
        const KEY_READ: u32 = 0x20019;
        const REG_SZ: u32 = 1;
        const LEGACY_PICASA_PROG_ID: &str = "Tools3000.PicasaViewer.Image";
        let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let hkcu_has_value = |subkey: &str, val_name: &str| -> bool {
            let sk = to_wide(subkey);
            let vn = to_wide(val_name);
            let mut hkey: *mut c_void = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER as *mut c_void, sk.as_ptr(), 0, KEY_READ, &mut hkey) } != 0
                || hkey.is_null()
            {
                return false;
            }
            let mut vtype = 0u32;
            let mut cb = 0u32;
            let exists = unsafe {
                RegQueryValueExW(hkey, vn.as_ptr(), std::ptr::null_mut(), &mut vtype, std::ptr::null_mut(), &mut cb)
            } == 0;
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            exists
        };
        let hkcu_read_str = |subkey: &str, val_name: Option<&str>| -> Option<String> {
            let sk = to_wide(subkey);
            let vn = val_name.map(to_wide);
            let mut hkey: *mut c_void = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER as *mut c_void, sk.as_ptr(), 0, KEY_READ, &mut hkey) } != 0
                || hkey.is_null()
            {
                return None;
            }
            let mut vtype = 0u32;
            let mut buf = [0u8; 512];
            let mut cb = buf.len() as u32;
            let rc = unsafe {
                RegQueryValueExW(
                    hkey,
                    vn.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                    std::ptr::null_mut(),
                    &mut vtype,
                    buf.as_mut_ptr(),
                    &mut cb,
                )
            };
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if rc != 0 || vtype != REG_SZ || cb < 2 {
                return None;
            }
            let n = (cb as usize) / 2;
            let mut u16s = Vec::with_capacity(n);
            for c in buf[..(n * 2)].as_chunks::<2>().0 {
                u16s.push(u16::from_le_bytes(*c));
            }
            while u16s.last() == Some(&0) {
                u16s.pop();
            }
            let s = String::from_utf16_lossy(&u16s).trim().to_string();
            (!s.is_empty()).then_some(s)
        };
        let is_picasa_prog_id = |s: &str| {
            s.eq_ignore_ascii_case(t3k_system::PICASA_PROG_ID)
                || s.eq_ignore_ascii_case(LEGACY_PICASA_PROG_ID)
        };

        let fa_subkey = r"Software\Tools3000\PicasaViewer\Capabilities\FileAssociations";
        for &dot_ext in supported {
            let clean = dot_ext.trim_start_matches('.').to_ascii_lowercase();
            let owp_subkey = format!(r"Software\Classes\.{clean}\OpenWithProgids");
            let registered = hkcu_has_value(&owp_subkey, t3k_system::PICASA_PROG_ID)
                || hkcu_has_value(&owp_subkey, LEGACY_PICASA_PROG_ID)
                || hkcu_read_str(fa_subkey, Some(dot_ext)).is_some_and(|v| is_picasa_prog_id(&v));
            if registered {
                stats.registered_extensions.push(clean.clone());
            }

            let uc_subkey = format!(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.{clean}\UserChoice"
            );
            if let Some(pid) = hkcu_read_str(&uc_subkey, Some("ProgId")) {
                if is_picasa_prog_id(&pid) {
                    stats.effective_default_extensions.push(clean);
                } else {
                    stats.user_choice_locked_extensions.push(clean);
                }
            } else {
                let cls_subkey = format!(r"Software\Classes\.{clean}");
                if hkcu_read_str(&cls_subkey, None).is_some_and(|v| is_picasa_prog_id(&v)) {
                    stats.effective_default_extensions.push(clean);
                }
            }
        }
        stats.registered_count = stats.registered_extensions.len();
        stats.effective_default_count = stats.effective_default_extensions.len();
        stats.user_choice_locked_count = stats.user_choice_locked_extensions.len();
        stats.unregistered_count = stats.supported_count.saturating_sub(stats.registered_count);
    }
    stats
}

/// 展平 `picasaViewer.updateSettings` 入参（同时兼容顶层与 `settings.*` 嵌套结构，统一 `contextMenuOpenImage` 三方别名）。
pub(crate) fn flatten_picasa_update_payload(payload: &Value) -> (Value, Option<bool>) {
    let mut flat = Map::new();
    if let Some(nested) = payload.get("settings").and_then(Value::as_object) {
        for (k, v) in nested {
            flat.insert(k.clone(), v.clone());
        }
    }
    if let Some(top) = payload.as_object() {
        for (k, v) in top {
            if k == "settings" || k == "dryRunForTest" {
                continue;
            }
            flat.insert(k.clone(), v.clone());
        }
    }
    let ctx_menu_opt = flat
        .get("contextMenuOpenImage")
        .and_then(Value::as_bool)
        .or_else(|| flat.get("contextMenuEnabled").and_then(Value::as_bool))
        .or_else(|| flat.get("shellContextMenu").and_then(Value::as_bool));
    if let Some(b) = ctx_menu_opt {
        flat.insert("contextMenuOpenImage".to_string(), json!(b));
        flat.insert("contextMenuEnabled".to_string(), json!(b));
        flat.insert("shellContextMenu".to_string(), json!(b));
    }
    (Value::Object(flat), ctx_menu_opt)
}

/// 构造完整 `picasaViewer.getStatus` 响应（含 6 项关联统计、HKCU 偏好反向同步与顶层+`settings` 双态展平）。
pub(crate) fn build_picasa_status_json(
    cfg: &t3k_config::ConfigStore,
    ns_prefix: &str,
    dry_run_override: Option<bool>,
) -> Value {
    let dry_run = dry_run_override
        .unwrap_or_else(|| ns_prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX);
    let viewer_exe = crate::supervisor::resolve_host_bin_dir().join("Tools3000_Picasa_Viewer.exe");
    let viewer_exists = viewer_exe.is_file();
    let exe_path_str = if viewer_exists {
        viewer_exe.display().to_string()
    } else {
        String::new()
    };

    let mut settings_map = cfg
        .get_value("/picasa_viewer")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    if !dry_run {
        let hkcu_prefs = read_picasa_preferences_from_hkcu();
        if !hkcu_prefs.is_empty() {
            let mut changed = false;
            for (k, v) in hkcu_prefs {
                if settings_map.get(&k) != Some(&v) {
                    settings_map.insert(k, v);
                    changed = true;
                }
            }
            if changed {
                let _ = cfg.set_value("/picasa_viewer", Value::Object(settings_map.clone()));
            }
        }
    }

    let ctx_open = cfg
        .get_value("/picasa/contextMenuOpenImage")
        .and_then(|v| v.as_bool())
        .or_else(|| settings_map.get("contextMenuOpenImage").and_then(Value::as_bool))
        .or_else(|| settings_map.get("contextMenuEnabled").and_then(Value::as_bool))
        .or_else(|| settings_map.get("shellContextMenu").and_then(Value::as_bool))
        .unwrap_or(false);
    settings_map
        .entry("defaultZoomMode".to_string())
        .or_insert_with(|| json!("auto_dpi"));
    settings_map
        .entry("defaultWindowMode".to_string())
        .or_insert_with(|| json!("overlay"));
    settings_map.insert("contextMenuOpenImage".to_string(), json!(ctx_open));
    settings_map.insert("contextMenuEnabled".to_string(), json!(ctx_open));

    let assoc = probe_picasa_association_stats(dry_run);
    let settings_val = Value::Object(settings_map.clone());
    let mut out = json!({
        "available": viewer_exists,
        "installed": viewer_exists,
        "binary": "Tools3000_Picasa_Viewer.exe",
        "exePath": exe_path_str,
        "binaryPath": exe_path_str,
        "associated": assoc.registered_count > 0,
        "supportedCount": assoc.supported_count,
        "registeredCount": assoc.registered_count,
        "effectiveDefaultCount": assoc.effective_default_count,
        "userChoiceLockedCount": assoc.user_choice_locked_count,
        "unregisteredCount": assoc.unregistered_count,
        "registeredExtensions": assoc.registered_extensions,
        "effectiveDefaultExtensions": assoc.effective_default_extensions,
        "userChoiceLockedExtensions": assoc.user_choice_locked_extensions,
        "settings": settings_val,
    });
    if let Some(obj) = out.as_object_mut() {
        for (k, v) in settings_map {
            obj.entry(k).or_insert(v);
        }
    }
    out
}

/// 将 PowerToys FancyZones `custom-layouts.json`（支持 `canvas` 与 `grid` 类型）转换为 Tools3000 `ZoneLayout` JSON 列表。
fn convert_powertoys_fancyzones_layouts(raw: &str) -> Result<Vec<Value>, String> {
    let parsed: Value = serde_json::from_str(raw).map_err(|e| format!("invalid JSON: {e}"))?;
    let arr = parsed
        .get("custom-layouts")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing 'custom-layouts' array".to_string())?;
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let uuid = item
            .get("uuid")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .trim_matches(['{', '}']);
        let id = if uuid.is_empty() {
            format!("powertoys_layout_{idx}")
        } else {
            format!("pt_{uuid}")
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("PowerToys Layout")
            .to_string();
        let kind = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(info) = item.get("info").and_then(Value::as_object) else {
            continue;
        };

        let mut zones: Vec<Value> = Vec::new();
        if kind == "canvas" {
            let ref_w = info
                .get("ref-width")
                .and_then(Value::as_f64)
                .filter(|&v| v > 1.0)
                .unwrap_or(1920.0);
            let ref_h = info
                .get("ref-height")
                .and_then(Value::as_f64)
                .filter(|&v| v > 1.0)
                .unwrap_or(1080.0);
            if let Some(z_arr) = info.get("zones").and_then(Value::as_array) {
                for (z_idx, z) in z_arr.iter().enumerate() {
                    let x = z.get("X").and_then(Value::as_f64).unwrap_or(0.0);
                    let y = z.get("Y").and_then(Value::as_f64).unwrap_or(0.0);
                    let w = z.get("width").and_then(Value::as_f64).unwrap_or(0.0);
                    let h = z.get("height").and_then(Value::as_f64).unwrap_or(0.0);
                    if w <= 0.0 || h <= 0.0 {
                        continue;
                    }
                    zones.push(json!({
                        "index": z_idx,
                        "x": (x / ref_w).clamp(0.0, 1.0),
                        "y": (y / ref_h).clamp(0.0, 1.0),
                        "width": (w / ref_w).clamp(0.01, 1.0),
                        "height": (h / ref_h).clamp(0.01, 1.0),
                    }));
                }
            }
        } else if kind == "grid" {
            let rows_pct: Vec<f64> = info
                .get("rows-percentage")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            let cols_pct: Vec<f64> = info
                .get("columns-percentage")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            let row_sum = rows_pct.iter().sum::<f64>().max(1.0);
            let col_sum = cols_pct.iter().sum::<f64>().max(1.0);
            let mut row_starts = Vec::with_capacity(rows_pct.len() + 1);
            let mut acc_r = 0.0;
            row_starts.push(0.0);
            for &rp in &rows_pct {
                acc_r += rp / row_sum;
                row_starts.push(acc_r.min(1.0));
            }
            let mut col_starts = Vec::with_capacity(cols_pct.len() + 1);
            let mut acc_c = 0.0;
            col_starts.push(0.0);
            for &cp in &cols_pct {
                acc_c += cp / col_sum;
                col_starts.push(acc_c.min(1.0));
            }

            if let Some(matrix) = info.get("cell-child-map").and_then(Value::as_array) {
                let mut bounds: std::collections::BTreeMap<i64, (usize, usize, usize, usize)> =
                    std::collections::BTreeMap::new();
                for (r, row_v) in matrix.iter().enumerate() {
                    if let Some(row_cells) = row_v.as_array() {
                        for (c, cell_v) in row_cells.iter().enumerate() {
                            if let Some(zone_id) = cell_v.as_i64() {
                                bounds
                                    .entry(zone_id)
                                    .and_modify(|b| {
                                        b.0 = b.0.min(r);
                                        b.1 = b.1.min(c);
                                        b.2 = b.2.max(r);
                                        b.3 = b.3.max(c);
                                    })
                                    .or_insert((r, c, r, c));
                            }
                        }
                    }
                }
                for (z_idx, (_, (r0, c0, r1, c1))) in bounds.into_iter().enumerate() {
                    let y0 = *row_starts.get(r0).unwrap_or(&0.0);
                    let y1 = *row_starts.get(r1 + 1).unwrap_or(&1.0);
                    let x0 = *col_starts.get(c0).unwrap_or(&0.0);
                    let x1 = *col_starts.get(c1 + 1).unwrap_or(&1.0);
                    zones.push(json!({
                        "index": z_idx,
                        "x": x0,
                        "y": y0,
                        "width": (x1 - x0).max(0.01),
                        "height": (y1 - y0).max(0.01),
                    }));
                }
            }
        }
        if !zones.is_empty() {
            let spacing = info.get("spacing").and_then(Value::as_i64).unwrap_or(8);
            out.push(json!({
                "id": id,
                "name": name,
                "type": kind,
                "spacing": spacing,
                "zones": zones,
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_and_spotlight_reset_defaults_sync_runtime_and_plugin_flags() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_win_picasa_rpc_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut ns = t3k_isolation::RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("WinPicasaResetTest_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(
            crate::composition::HostBootConfig::for_probe(ns, tmp.clone()),
        )
        .expect("bootstrap");

        root.config()
            .set_value("/plugins/remote_boost/enabled", json!(true))
            .unwrap();
        root.config()
            .set_value("/remote_boost/customApp", json!("mstsc.exe"))
            .unwrap();
        let rr = root.dispatch_rpc(RpcRequest {
            method: "remote.resetDefaults".to_string(),
            trace_id: "rr-1".to_string(),
            payload: json!({}),
        });
        assert!(rr.ok, "{rr:?}");
        assert_eq!(
            root.config().get_value("/plugins/remote_boost/enabled"),
            Some(json!(false))
        );
        assert_eq!(
            root.config().get_value("/plugins/remote/enabled"),
            Some(json!(false))
        );
        assert_eq!(root.config().get_value("/remote_boost/customApp"), None);

        // spotlight.updateSettings -> spotlight.resetDefaults clears both config & OverlaysFeatureModule state
        let su = root.dispatch_rpc(RpcRequest {
            method: "spotlight.updateSettings".to_string(),
            trace_id: "su-1".to_string(),
            payload: json!({ "doubleCtrlMode": "cinema_zoom", "dimOpacity": 0.72 }),
        });
        assert!(su.ok, "{su:?}");
        let sr = root.dispatch_rpc(RpcRequest {
            method: "spotlight.resetDefaults".to_string(),
            trace_id: "sr-1".to_string(),
            payload: json!({}),
        });
        assert!(sr.ok, "{sr:?}");
        let sg = root.dispatch_rpc(RpcRequest {
            method: "spotlight.getSettings".to_string(),
            trace_id: "sg-1".to_string(),
            payload: json!({}),
        });
        assert!(sg.ok);
        let sdata = sg.data.unwrap();
        assert_ne!(sdata.get("doubleCtrlMode").and_then(Value::as_str), Some("cinema_zoom"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
