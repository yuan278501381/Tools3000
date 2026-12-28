//! `app.*` / `config.*` / `general.*` / `perf.*` / `plugins.*` / `system.*` 补齐路由。

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{Value, json};
use t3k_config::rollback::write_rollback_snapshot;
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_system::auto_theme::{
    AutoThemeConfig, AutoThemeLocalDateTime, AutoThemeMode, AutoThemeScope,
    evaluate_auto_theme_schedule, format_auto_theme_hh_mm,
};
use t3k_system::data_dir_migration::{
    DataDirInspectInput, DataDirMigrationJob, inspect_target, write_job_file,
};
use t3k_system::fs_atomic::atomic_write_str;
use t3k_system::{ShellContextConfig, ShellIntegrationManager};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{PCWSTR, s};

use crate::composition::HostCompositionRoot;
use crate::managed_registry::ResidentRole;
use crate::settings_compat_rpc::{
    enumerate_open_windows, get_domain_object, patch_domain_object,
};

use super::{
    check_airgap, check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    notify_resident, open_folder_or_select, open_whitelisted_url, probe_local_path_nonblocking,
};

#[cfg(windows)]
type EmptyWorkingSetFn = unsafe extern "system" fn(*mut c_void) -> i32;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetProcessWorkingSetSize(
        hProcess: *mut c_void,
        dwMinimumWorkingSetSize: usize,
        dwMaximumWorkingSetSize: usize,
    ) -> i32;
}

#[cfg(windows)]
fn invoke_os_trim_working_set() -> bool {
    static FN_EWS: OnceLock<Option<EmptyWorkingSetFn>> = OnceLock::new();
    let ews_opt = *FN_EWS.get_or_init(|| {
        let wide: Vec<u16> = "psapi.dll\0".encode_utf16().collect();
        let hmod: HMODULE = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }.ok()?;
        let proc = unsafe { GetProcAddress(hmod, s!("EmptyWorkingSet")) }?;
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, EmptyWorkingSetFn>(proc) })
    });
    let hproc = unsafe { GetCurrentProcess() };
    let ok1 = if let Some(ews) = ews_opt {
        unsafe { ews(hproc.0) != 0 }
    } else {
        false
    };
    let ok2 = unsafe { SetProcessWorkingSetSize(hproc.0, usize::MAX, usize::MAX) != 0 };
    ok1 || ok2
}

fn current_utc_hms_and_date() -> AutoThemeLocalDateTime {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let sec_of_day = (secs % 86_400) as i32;
    let hour = sec_of_day / 3600;
    let minute = (sec_of_day % 3600) / 60;
    let days_since_epoch = secs / 86_400;
    let z = days_since_epoch as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    AutoThemeLocalDateTime {
        year,
        month: m as u32,
        day: d as u32,
        hour: hour as u32,
        minute: minute as u32,
        tz_offset_minutes: 8 * 60,
    }
}

fn build_auto_theme_cfg_from_store(cfg: &t3k_config::ConfigStore) -> AutoThemeConfig {
    let mut c = AutoThemeConfig::default();
    if let Some(v) = cfg.get_value("/general/autoThemeEnabled").and_then(|v| v.as_bool()) {
        c.enabled = v;
    }
    if let Some(s) = cfg.get_value("/general/autoThemeMode").and_then(|v| v.as_str().map(str::to_string))
        && let Some(m) = AutoThemeMode::parse(&s)
    {
        c.mode = m;
    }
    if let Some(s) = cfg.get_value("/general/autoThemeScope").and_then(|v| v.as_str().map(str::to_string))
        && let Some(sc) = AutoThemeScope::parse(&s)
    {
        c.scope = sc;
    }
    if let Some(s) = cfg.get_value("/general/autoThemeLightTime").and_then(|v| v.as_str().map(str::to_string)) {
        c.light_time = s;
    }
    if let Some(s) = cfg.get_value("/general/autoThemeDarkTime").and_then(|v| v.as_str().map(str::to_string)) {
        c.dark_time = s;
    }
    if let Some(s) = cfg.get_value("/general/autoThemeCityId").and_then(|v| v.as_str().map(str::to_string)) {
        c.city_id = s;
    }
    if let Some(b) = cfg.get_value("/general/autoThemeSystemRegistryConfirmed").and_then(|v| v.as_bool()) {
        c.system_registry_confirmed = b;
    }
    c
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // ── 1. app.* (8 条) ──────────────────────────────────────────────────────
    let comp = root.compliance();
    let cfg = root.config();
    let upd_dl = root.update_service();
    let dir_dl = data_dir.clone();
    root.register_host_fn("app.downloadUpdate", move |req| {
        let snap = upd_dl.state_snapshot();
        let url = req
            .payload
            .get("downloadUrl")
            .or_else(|| req.payload.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| (!snap.download_url.is_empty()).then_some(snap.download_url.clone()))
            .or_else(|| {
                cfg.get_value("/update/downloadUrl")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .filter(|s| !s.trim().is_empty())
            });
        check_airgap(
            &comp,
            &cfg,
            "app.downloadUpdate",
            url.as_deref().unwrap_or("update.download"),
        )?;
        let Some(dl_url) = url else {
            return Ok(json!({
                "success": false,
                "status": snap.status,
                "error": "no update downloadUrl available; check for updates first",
            }));
        };
        let raw_name = req
            .payload
            .get("assetName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\', ':']))
            .map(str::to_string)
            .or_else(|| (!snap.asset_name.is_empty()).then_some(snap.asset_name.clone()))
            .unwrap_or_else(|| {
                dl_url
                    .rsplit('/')
                    .next()
                    .and_then(|seg| seg.split('?').next())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Tools3000-Update.exe")
                    .to_string()
            });
        let updates_dir = dir_dl.join("updates");
        let _ = std::fs::create_dir_all(&updates_dir);
        let dest = updates_dir.join(&raw_name);
        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "downloadUrl": dl_url,
                "dest": dest.display().to_string(),
            }));
        }

        let (bytes_written, _) = crate::http_client::download_to_file(&dl_url, &dest, 180_000, 512 * 1024 * 1024)
            .map_err(|e| RpcError::new("UPDATE_DOWNLOAD_FAILED", e))?;
        let actual_sha = t3k_update::compute_file_sha256_hex(&dest)
            .map_err(|e| RpcError::new("UPDATE_HASH_FAILED", e.to_string()))?;

        let mut verified_manifest = false;
        if let (Some(manifest_txt), Some(manifest_sig)) = (
            req.payload.get("manifestText").and_then(Value::as_str),
            req.payload.get("manifestSignature").and_then(Value::as_str),
        ) {
            t3k_update::verify_official_release_manifest(manifest_txt.as_bytes(), manifest_sig)
                .map_err(|e| RpcError::new("UPDATE_SIGNATURE_INVALID", e))?;
            if let Some(exp_sha) =
                t3k_update::extract_expected_sha256_for_asset(manifest_txt, &raw_name)
                && !exp_sha.eq_ignore_ascii_case(&actual_sha)
            {
                let _ = std::fs::remove_file(&dest);
                return Err(RpcError::new(
                    "UPDATE_SHA256_MISMATCH",
                    format!("expected {exp_sha}, got {actual_sha}"),
                ));
            }
            verified_manifest = true;
        } else if let Some(exp_sha) = req.payload.get("expectedSha256").and_then(Value::as_str)
            && !exp_sha.trim().is_empty()
            && !exp_sha.trim().eq_ignore_ascii_case(&actual_sha)
        {
            let _ = std::fs::remove_file(&dest);
            return Err(RpcError::new(
                "UPDATE_SHA256_MISMATCH",
                format!("expected {}, got {actual_sha}", exp_sha.trim()),
            ));
        }

        let _ = cfg.set_value("/update/stagedInstallerPath", json!(dest.display().to_string()));
        let mut next_snap = snap;
        next_snap.status = "downloaded".to_string();
        next_snap.progress = 100;
        upd_dl.set_state(next_snap);
        comp.record_audit("app.downloadUpdate", dest.display().to_string(), "ok", "L2");
        Ok(json!({
            "success": true,
            "status": "downloaded",
            "stagedInstaller": dest.display().to_string(),
            "bytes": bytes_written,
            "sha256": actual_sha,
            "verifiedManifest": verified_manifest,
        }))
    })?;

    let dir_exp = data_dir.clone();
    let comp_exp = root.compliance();
    root.register_host_fn("app.exportLogs", move |req| {
        let logs_dir = dir_exp.join("logs");
        let audit_file = dir_exp.join("audit").join("audit.jsonl");
        let target_path = req
            .payload
            .get("targetPath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_exp.join("exports").join("tools3000_logs_export.txt"));
        if let Some(p) = target_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let mut report = String::new();
        report.push_str("=== Tools3000 Diagnostic Log Export ===\n");
        if logs_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&logs_dir)
        {
            for entry in rd.flatten().take(16) {
                if let Ok(content) = std::fs::read_to_string(entry.path()) {
                    report.push_str(&format!("\n--- {} ---\n", entry.file_name().to_string_lossy()));
                    let start = content.len().saturating_sub(32 * 1024);
                    report.push_str(&content[start..]);
                }
            }
        }
        if audit_file.is_file()
            && let Ok(audit_txt) = std::fs::read_to_string(&audit_file)
        {
            report.push_str("\n--- audit.jsonl ---\n");
            let start = audit_txt.len().saturating_sub(16 * 1024);
            report.push_str(&audit_txt[start..]);
        }
        atomic_write_str(&target_path, &report)
            .map_err(|e| RpcError::new("EXPORT_LOGS_FAILED", e.to_string()))?;
        comp_exp.record_audit("app.exportLogs", target_path.display().to_string(), "ok", "L0");
        Ok(json!({
            "success": true,
            "path": target_path.display().to_string(),
            "bytes": report.len(),
        }))
    })?;

    let comp_inst = root.compliance();
    let cfg_inst = root.config();
    let sd_inst = root.shutdown();
    root.register_host_fn("app.installUpdate", move |req| {
        let installer_path = req
            .payload
            .get("installerPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let staged = if installer_path.is_empty() {
            cfg_inst
                .get_value("/update/stagedInstallerPath")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        } else {
            installer_path.to_string()
        };
        if staged.is_empty() || !std::path::Path::new(&staged).is_file() {
            return Ok(json!({
                "success": false,
                "error": "no verified update installer staged",
            }));
        }
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        comp_inst.record_audit("app.installUpdate", &staged, if dry_run { "dry_run" } else { "launched" }, "L2");
        if dry_run {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "stagedInstaller": staged,
                "readyToApply": true,
            }));
        }
        let child = std::process::Command::new(&staged)
            .spawn()
            .map_err(|e| RpcError::new("INSTALLER_SPAWN_FAILED", e.to_string()))?;
        let pid = child.id();
        sd_inst.request_manual_quit();
        Ok(json!({
            "success": true,
            "stagedInstaller": staged,
            "installerPid": pid,
            "readyToApply": true,
        }))
    })?;

    let dir_log = data_dir.clone();
    root.register_host_fn("app.openLogDir", move |_req| {
        let p = dir_log.join("logs");
        let _ = std::fs::create_dir_all(&p);
        let _ = open_folder_or_select(&p, false);
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let dir_bak = data_dir.clone();
    root.register_host_fn("app.openPreUpgradeBackupDir", move |_req| {
        let p = dir_bak.join("backups").join("pre_upgrade");
        let _ = std::fs::create_dir_all(&p);
        let _ = open_folder_or_select(&p, false);
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let reg_rst = root.registry();
    let sd_rst = root.shutdown();
    root.register_host_fn("app.restart", move |_req| {
        let pid = reg_rst.spawn_elevated_successor(&[]).ok();
        sd_rst.request_manual_quit();
        Ok(json!({ "accepted": true, "successorPid": pid, "mode": "standard" }))
    })?;

    let cfg_dem = root.config();
    let sync_dem = root.domain_sync();
    let sd_dem = root.shutdown();
    root.register_host_fn("app.restartDemoted", move |_req| {
        let _ = cfg_dem.set_value("/general/runAsAdmin", json!(false));
        sync_dem.flush_pending();
        match crate::elevation::launch_unelevated_successor(&[]) {
            Ok(pid) => {
                sd_dem.request_manual_quit();
                Ok(json!({
                    "ok": true,
                    "success": true,
                    "accepted": true,
                    "successorPid": pid,
                    "mode": "demoted",
                }))
            }
            Err(err) => Ok(json!({
                "ok": false,
                "success": false,
                "cancelled": false,
                "error": err.to_string(),
                "mode": "demoted",
            })),
        }
    })?;

    let cfg_elv = root.config();
    let sync_elv = root.domain_sync();
    let sd_elv = root.shutdown();
    root.register_host_fn("app.restartElevated", move |_req| {
        match crate::elevation::launch_elevated_successor(&[], false) {
            Ok(()) => {
                let _ = cfg_elv.set_value("/general/runAsAdmin", json!(true));
                sync_elv.flush_pending();
                sd_elv.request_manual_quit();
                Ok(json!({
                    "ok": true,
                    "success": true,
                    "accepted": true,
                    "mode": "elevated",
                }))
            }
            Err(crate::elevation::ElevationLaunchError::Cancelled) => Ok(json!({
                "ok": false,
                "success": false,
                "cancelled": true,
                "error": "user_cancelled_uac",
                "mode": "elevated",
            })),
            Err(err) => Ok(json!({
                "ok": false,
                "success": false,
                "cancelled": false,
                "error": err.to_string(),
                "mode": "elevated",
            })),
        }
    })?;

    // ── 2. config.* (3 条) ───────────────────────────────────────────────────
    let cfg_cexp = root.config();
    let comp_cexp = root.compliance();
    root.register_host_fn("config.export", move |req| {
        let snap = cfg_cexp.snapshot();
        let pretty = serde_json::to_string_pretty(&snap)
            .map_err(|e| RpcError::new("CONFIG_EXPORT_FAILED", e.to_string()))?;
        if let Some(path) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            atomic_write_str(Path::new(path), &pretty)
                .map_err(|e| RpcError::new("CONFIG_EXPORT_WRITE_FAILED", e.to_string()))?;
            comp_cexp.record_audit("config.export", path, "ok", "L0");
            return Ok(json!({ "success": true, "path": path, "bytes": pretty.len() }));
        }
        Ok(json!({ "success": true, "config": snap, "json": pretty }))
    })?;

    let cfg_cimp = root.config();
    let sync_cimp = root.domain_sync();
    let comp_cimp = root.compliance();
    let dir_cimp = data_dir.clone();
    root.register_host_fn("config.import", move |req| {
        let patch_val = if let Some(path) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| RpcError::new("CONFIG_IMPORT_READ_FAILED", e.to_string()))?;
            serde_json::from_str::<Value>(&raw)
                .map_err(|e| RpcError::new("CONFIG_IMPORT_INVALID_JSON", e.to_string()))?
        } else if let Some(obj) = req.payload.get("config").or_else(|| req.payload.get("patch")) {
            obj.clone()
        } else {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'path' or 'config'"));
        };

        if let Err(err) = comp_cimp.check_merge_patch(&patch_val) {
            comp_cimp.record_audit("config.import", "*", err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }

        let before = cfg_cimp.snapshot();
        let rb = write_rollback_snapshot(&dir_cimp, &before).ok();
        let changed = cfg_cimp
            .merge_patch(&patch_val, "config.import")
            .map_err(|e| RpcError::new("CONFIG_IMPORT_FAILED", e))?;
        if changed {
            sync_cimp.flush_pending();
        }
        comp_cimp.record_audit("config.import", "root", "ok", "L2");
        Ok(json!({
            "success": true,
            "changed": changed,
            "rollbackSeq": rb.map(|r| r.seq),
            "version": cfg_cimp.version(),
        }))
    })?;

    let cfg_crst = root.config();
    let sync_crst = root.domain_sync();
    let comp_crst = root.compliance();
    let dir_crst = data_dir.clone();
    root.register_host_fn("config.reset", move |req| {
        let domain = req
            .payload
            .get("domain")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let ptr = if domain.is_empty() || domain == "/" {
            "/".to_string()
        } else if domain.starts_with('/') {
            domain.to_string()
        } else {
            format!("/{domain}")
        };
        if let Err(err) = comp_crst.check_write_pointer(&ptr) {
            comp_crst.record_audit("config.reset", &ptr, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        let before = cfg_crst.snapshot();
        let rb = write_rollback_snapshot(&dir_crst, &before).ok();
        if ptr == "/" {
            let locked = comp_crst.locked_pointers();
            if !locked.is_empty() {
                comp_crst.record_audit("config.reset", "/", "E_POLICY_LOCKED", "L2");
                return Err(RpcError::new(
                    "E_POLICY_LOCKED",
                    "cannot reset root config while GPO policies are locked",
                ));
            }
            let _ = cfg_crst.replace_root(json!({}), "config.reset");
        } else {
            let _ = cfg_crst.set_value(&ptr, json!({}));
        }
        sync_crst.flush_pending();
        comp_crst.record_audit("config.reset", &ptr, "ok", "L2");
        Ok(json!({
            "success": true,
            "pointer": ptr,
            "rollbackSeq": rb.map(|r| r.seq),
        }))
    })?;

    // ── 3. general.* (6 条 + R3 general.getPolicyStatus) ────────────────────
    let cfg_at_apply = root.config();
    let coord_at_apply = root.coordinator();
    let comp_at_apply = root.compliance();
    root.register_host_fn("general.applyAutoThemeNow", move |_req| {
        let at_cfg = build_auto_theme_cfg_from_store(&cfg_at_apply);
        let dt = current_utc_hms_and_date();
        let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
        let desired_theme = if eval.effective_desired_dark { "dark" } else { "light" };
        if let Err(err) = comp_at_apply.check_write_pointer("/general/theme") {
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        let _ = cfg_at_apply.set_value("/general/theme", json!(desired_theme));
        coord_at_apply.publish_visual_snapshot_and_broadcast();
        Ok(json!({
            "success": true,
            "desiredDark": eval.effective_desired_dark,
            "theme": desired_theme,
            "lightMinute": eval.effective_light_minute,
            "darkMinute": eval.effective_dark_minute,
            "polarState": eval.polar_state.as_str(),
        }))
    })?;

    let reg_bfm = root.registry();
    let dir_bfm = data_dir.clone();
    root.register_host_fn("general.browseFileManagerExe", move |req| {
        let mut job = json!({
            "mode": "open_file",
            "title": "Select File Manager Executable",
            "filters": [{ "label": "Executables (*.exe)", "pattern": "*.exe" }],
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_bfm, &dir_bfm, crate::managed_registry::WorkerMode::ShellDialog, job))
    })?;

    let cfg_at_state = root.config();
    root.register_host_fn("general.getAutoThemeState", move |_req| {
        let at_cfg = build_auto_theme_cfg_from_store(&cfg_at_state);
        let dt = current_utc_hms_and_date();
        let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
        Ok(json!({
            "enabled": at_cfg.enabled,
            "mode": at_cfg.mode.as_str(),
            "scope": at_cfg.scope.as_str(),
            "cityId": at_cfg.city_id,
            "desiredDark": eval.effective_desired_dark,
            "lightTime": format_auto_theme_hh_mm(eval.effective_light_minute),
            "darkTime": format_auto_theme_hh_mm(eval.effective_dark_minute),
            "polarState": eval.polar_state.as_str(),
            "systemRegistryConfirmed": at_cfg.system_registry_confirmed,
        }))
    })?;

    let cfg_tfm = root.config();
    let dir_tfm = data_dir.clone();
    root.register_host_fn("general.testFileManager", move |req| {
        let fm_val = cfg_tfm.get_value("/general/fileManager");
        let mut fm_cfg = t3k_dialog::FileManagerLauncher::config_from_json(fm_val.as_ref());
        if let Some(m) = req.payload.get("mode").and_then(Value::as_str) {
            fm_cfg.mode = m.to_string();
        }
        if let Some(p) = req.payload.get("presetId").and_then(Value::as_str) {
            fm_cfg.preset_id = p.to_string();
        }
        if let Some(e) = req
            .payload
            .get("customExePath")
            .or_else(|| req.payload.get("exePath"))
            .and_then(Value::as_str)
        {
            fm_cfg.custom_exe_path = e.to_string();
        }
        if let Some(a) = req.payload.get("customOpenFolderArgs").and_then(Value::as_str) {
            fm_cfg.custom_open_folder_args = a.to_string();
        }
        if let Some(a) = req.payload.get("customSelectFileArgs").and_then(Value::as_str) {
            fm_cfg.custom_select_file_args = a.to_string();
        }
        let test_dir = req
            .payload
            .get("testDir")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| dir_tfm.display().to_string());
        let res = t3k_dialog::FileManagerLauncher::test_configured_manager(&fm_cfg, &test_dir);
        serde_json::to_value(&res).map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    let cfg_at_upd = root.config();
    let sync_at_upd = root.domain_sync();
    let comp_at_upd = root.compliance();
    let coord_at_upd = root.coordinator();
    root.register_host_fn("general.updateAutoThemeSettings", move |req| {
        if let Some(obj) = req.payload.as_object() {
            for (k, v) in obj {
                let ptr = format!("/general/{k}");
                check_and_set_pointer(&comp_at_upd, &cfg_at_upd, &sync_at_upd, "general.updateAutoThemeSettings", &ptr, v.clone())?;
            }
        }
        coord_at_upd.publish_visual_snapshot_and_broadcast();
        Ok(json!({ "success": true }))
    })?;

    let cfg_fm_upd = root.config();
    let sync_fm_upd = root.domain_sync();
    let comp_fm_upd = root.compliance();
    root.register_host_fn("general.updateFileManagerConfig", move |req| {
        patch_domain_object(&comp_fm_upd, &cfg_fm_upd, &sync_fm_upd, "/general/fileManager", &req.payload)
    })?;

    let comp_pol = root.compliance();
    let cfg_pol = root.config();
    let dir_pol = data_dir.clone();
    root.register_host_fn("general.getPolicyStatus", move |_req| {
        let dlp = comp_pol.effective_clipboard_dlp_policy(&cfg_pol);
        Ok(json!({
            "airgapMode": comp_pol.is_airgap_mode_enabled(&cfg_pol),
            "lockedPointers": comp_pol.locked_pointers(),
            "clipboardDlp": {
                "disablePersistence": dlp.disable_persistence,
                "ttlSeconds": dlp.ttl_seconds,
                "disableRemoteSync": dlp.disable_remote_sync,
            },
            "auditLogPath": dir_pol.join("audit").join("audit.jsonl").display().to_string(),
        }))
    })?;

    // ── 4. perf.trimMemory & plugins.setEnabled ──────────────────────────────
    let comp_trim = root.compliance();
    root.register_host_fn("perf.trimMemory", move |_req| {
        #[cfg(windows)]
        let trimmed = invoke_os_trim_working_set();
        #[cfg(not(windows))]
        let trimmed = true;
        comp_trim.record_audit("perf.trimMemory", "self", "ok", "L0");
        Ok(json!({ "success": true, "trimmed": trimmed }))
    })?;

    let cfg_plug = root.config();
    let sync_plug = root.domain_sync();
    let comp_plug = root.compliance();
    let coord_plug = root.coordinator();
    let reg_plug = root.registry();
    root.register_host_fn("plugins.setEnabled", move |req| {
        let raw_id = req
            .payload
            .get("id")
            .or_else(|| req.payload.get("pluginId"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing plugin 'id'"))?;
        let enabled = req
            .payload
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let canonical_id = match raw_id.trim().to_ascii_lowercase().as_str() {
            "dialogenhancer" | "dialog_enhancer" => "dialog_enhancer",
            "quicklook" | "quick_look" => "quick_look",
            "remote" | "remote_boost" => "remote_boost",
            "textexpander" | "text_expander" => "text_expander",
            "windowmanager" | "window_manager" => "window_manager",
            "keyboardremapper" | "keyboard_remapper" => "keyboard_remapper",
            "filelocksmith" | "file_locksmith" => "file_locksmith",
            "picasaviewer" | "picasa_viewer" => "picasa_viewer",
            "keycast" => "keycast",
            "clipboard" => "clipboard",
            "spotlight" => "spotlight",
            _ => raw_id.trim(),
        };
        let ptr = format!("/plugins/{canonical_id}/enabled");
        check_and_set_pointer(&comp_plug, &cfg_plug, &sync_plug, "plugins.setEnabled", &ptr, json!(enabled))?;
        // 同步兼容历史别名键（dialogenhancer / remote）及对应域总开关，防止新旧键位脑裂
        match canonical_id {
            "dialog_enhancer" => {
                let _ = cfg_plug.set_value("/plugins/dialogenhancer/enabled", json!(enabled));
            }
            "remote_boost" => {
                let _ = cfg_plug.set_value("/plugins/remote/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/remote_boost/enabled", json!(enabled));
            }
            "spotlight" => {
                let _ = cfg_plug.set_value("/spotlight/enabled", json!(enabled));
            }
            "keycast" => {
                let _ = cfg_plug.set_value("/keycast/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/general/keycastEnabled", json!(enabled));
                sync_plug.on_config_key_changed("/keycast/enabled");
                coord_plug.flush_persisted_config_now();
            }
            "clipboard" => {
                let _ = cfg_plug.set_value("/clipboard/enabled", json!(enabled));
            }
            "quick_look" => {
                let _ = cfg_plug.set_value("/quicklook/enabled", json!(enabled));
            }
            "text_expander" => {
                let _ = cfg_plug.set_value("/textExpander/enabled", json!(enabled));
            }
            "window_manager" => {
                let _ = cfg_plug.set_value("/windowManager/enabled", json!(enabled));
            }
            _ => {}
        }
        coord_plug.sync_hotkeys_from_config();
        let _ = reg_plug.send_resident_envelope(
            crate::managed_registry::ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "settings",
                "plugins:changed",
                json!({ "id": canonical_id, "enabled": enabled }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({ "success": true, "ok": true, "id": canonical_id, "enabled": enabled, "restartRequired": false }))
    })?;

    // ── 5. system.* (11 条) ──────────────────────────────────────────────────
    let reg_bdata = root.registry();
    let dir_bdata = data_dir.clone();
    let ns_bdata = root.namespace().clone();
    root.register_host_fn("system.browseDataDirTarget", move |req| {
        let mut job = json!({
            "mode": "pick_folder",
            "title": "Select Data Directory",
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        let res = dispatch_p4_worker_job(
            &reg_bdata,
            &dir_bdata,
            crate::managed_registry::WorkerMode::ShellDialog,
            job,
        );
        let cancelled = res
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let picked = res
            .get("paths")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .or_else(|| res.get("path").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if cancelled || picked.is_none() {
            return Ok(json!({
                "success": true,
                "cancelled": true,
            }));
        }
        let picked_path = picked.unwrap_or_default();
        let default_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_bdata.clone())
            .join(&ns_bdata.prefix);
        let exe_dir = crate::supervisor::resolve_host_bin_dir();
        let detected_portable =
            exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").is_file();
        let input = DataDirInspectInput {
            current_dir: dir_bdata.clone(),
            raw_target_dir: PathBuf::from(&picked_path),
            is_portable: detected_portable
                || req
                    .payload
                    .get("isPortable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            default_dir,
            exe_dir,
            reset_to_default: false,
            windows_dir: std::env::var_os("SystemRoot").map(PathBuf::from),
            protected_dirs: Vec::new(),
            simulated_target_free_bytes_for_test: req
                .payload
                .get("simulatedTargetFreeBytesForTest")
                .and_then(Value::as_u64),
        };
        let insp = inspect_target(&input);
        Ok(json!({
            "success": true,
            "cancelled": false,
            "path": picked_path,
            "inspection": insp,
        }))
    })?;

    let reg_bfl = root.registry();
    let dir_bfl = data_dir.clone();
    root.register_host_fn("system.browseFileLocksmithTarget", move |req| {
        let mut job = json!({
            "mode": "open_file",
            "title": "Select File for Locksmith",
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_bfl, &dir_bfl, crate::managed_registry::WorkerMode::ShellDialog, job))
    })?;

    root.register_host_fn("system.copyText", move |req| {
        let text = req
            .payload
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'text'"))?;
        copy_unicode_text_safely(text).map_err(|e| RpcError::new("CLIPBOARD_COPY_FAILED", e))?;
        Ok(json!({ "success": true, "chars": text.chars().count() }))
    })?;

    root.register_host_fn("system.getProcessIcons", move |_req| {
        let windows = enumerate_open_windows();
        let icons: Vec<Value> = windows
            .into_iter()
            .map(|w| {
                json!({
                    "pid": w["pid"],
                    "processName": w["processName"],
                    "exePath": w["exePath"],
                    "iconDataUrl": "",
                })
            })
            .collect();
        Ok(json!({ "icons": icons }))
    })?;

    let caps_rt = root.capabilities();
    root.register_host_fn("system.getRuntimeCapabilities", move |_req| {
        Ok(caps_rt.snapshot().to_json())
    })?;

    let dir_ins = data_dir.clone();
    let ns_ins = root.namespace().clone();
    root.register_host_fn("system.inspectDataDirTarget", move |req| {
        let reset_to_default = req
            .payload
            .get("resetToDefault")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let raw_target = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("targetPath"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !reset_to_default && raw_target.trim().is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'path'"));
        }
        let default_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_ins.clone())
            .join(&ns_ins.prefix);
        let exe_dir = crate::supervisor::resolve_host_bin_dir();
        let detected_portable =
            exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").is_file();
        let input = DataDirInspectInput {
            current_dir: dir_ins.clone(),
            raw_target_dir: PathBuf::from(raw_target),
            is_portable: detected_portable
                || req
                    .payload
                    .get("isPortable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            default_dir,
            exe_dir,
            reset_to_default,
            windows_dir: std::env::var_os("SystemRoot").map(PathBuf::from),
            protected_dirs: Vec::new(),
            simulated_target_free_bytes_for_test: req
                .payload
                .get("simulatedTargetFreeBytesForTest")
                .and_then(Value::as_u64),
        };
        let res = inspect_target(&input);
        serde_json::to_value(&res).map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    let comp_mig = root.compliance();
    let cfg_mig = root.config();
    let sync_mig = root.domain_sync();
    let dir_mig = data_dir.clone();
    let ns_mig = root.namespace().clone();
    let shutdown_mig = root.shutdown();
    root.register_host_fn("system.migrateDataDir", move |req| {
        let requested_mode = req
            .payload
            .get("mode")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        let reset_to_default = requested_mode.as_deref() == Some("reset_default")
            || req
                .payload
                .get("resetToDefault")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let adopt_explicit = requested_mode.as_deref() == Some("adopt")
            || req
                .payload
                .get("adoptExisting")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let target = req
            .payload
            .get("targetPath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !reset_to_default && target.trim().is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'targetPath'"));
        }
        let default_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_mig.clone())
            .join(&ns_mig.prefix);
        let exe_dir = crate::supervisor::resolve_host_bin_dir();
        let detected_portable =
            exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").is_file();
        let input = DataDirInspectInput {
            current_dir: dir_mig.clone(),
            raw_target_dir: PathBuf::from(target),
            is_portable: detected_portable
                || req
                    .payload
                    .get("isPortable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            default_dir,
            exe_dir,
            reset_to_default,
            windows_dir: std::env::var_os("SystemRoot").map(PathBuf::from),
            protected_dirs: Vec::new(),
            simulated_target_free_bytes_for_test: req
                .payload
                .get("simulatedTargetFreeBytesForTest")
                .and_then(Value::as_u64),
        };
        let insp = inspect_target(&input);
        let mode = if reset_to_default {
            "reset_default".to_string()
        } else if adopt_explicit || (!insp.ok && insp.can_adopt) || (insp.can_adopt && !insp.can_migrate) {
            "adopt".to_string()
        } else {
            "migrate".to_string()
        };
        let allowed_adopt = mode == "adopt" && insp.can_adopt;
        if !insp.ok && !allowed_adopt {
            let msg = if insp.reason_message.is_empty() {
                insp.reason.clone()
            } else {
                insp.reason_message.clone()
            };
            return Err(RpcError::new("INVALID_DATA_DIR", msg));
        }

        let resolved_target = if mode == "adopt" && !insp.adopt_dir.is_empty() {
            PathBuf::from(&insp.adopt_dir)
        } else {
            PathBuf::from(&insp.effective_target_dir)
        };
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cleanup_source = if mode == "adopt" {
            false
        } else {
            req.payload
                .get("cleanupSource")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };
        let job_path =
            std::env::temp_dir().join(format!("Tools3000_migrate_{}.json", std::process::id()));
        let job = DataDirMigrationJob {
            mode: mode.clone(),
            source_dir: dir_mig.clone(),
            target_dir: resolved_target.clone(),
            parent_pid: std::process::id(),
            relaunch_exe: std::env::current_exe().ok(),
            cleanup_source,
            wait_for_parent: !dry_run,
            result_file_path: None,
        };
        write_job_file(&job_path, &job)
            .map_err(|e| RpcError::new("MIGRATE_JOB_WRITE_FAILED", e))?;

        if !dry_run {
            let host_exe = std::env::current_exe()
                .map_err(|e| RpcError::new("MIGRATE_SPAWN_FAILED", e.to_string()))?;
            let mut cmd = std::process::Command::new(host_exe);
            cmd.args([
                "--migrate-data-dir",
                &job_path.display().to_string(),
                "--namespace",
                &ns_mig.prefix,
            ]);
            cmd.spawn()
                .map_err(|e| RpcError::new("MIGRATE_SPAWN_FAILED", e.to_string()))?;
            let _ = cfg_mig.set_value(
                "/general/customDataDir",
                json!(resolved_target.display().to_string()),
            );
            sync_mig.on_config_key_changed("/general/customDataDir");
            shutdown_mig.request_manual_quit();
        }

        comp_mig.record_audit(
            "system.migrateDataDir",
            resolved_target.display().to_string(),
            if dry_run { "dry_run" } else { "cold_job_spawned" },
            "L2",
        );
        Ok(json!({
            "success": true,
            "mode": mode,
            "targetDir": resolved_target.display().to_string(),
            "targetPath": resolved_target.display().to_string(),
            "jobFilePath": job_path.display().to_string(),
            "dryRun": dry_run,
            "restartRequired": true,
            "inspect": insp,
        }))
    })?;

    let comp_oext = root.compliance();
    let cfg_oext = root.config();
    root.register_host_fn("system.openExternal", move |req| {
        let target = req
            .payload
            .get("target")
            .or_else(|| req.payload.get("url"))
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'target'"))?;
        let lower = target.trim().to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            check_airgap(&comp_oext, &cfg_oext, "system.openExternal", target)?;
            open_whitelisted_url(target)?;
            return Ok(json!({ "success": true, "kind": "url" }));
        }
        let p = probe_local_path_nonblocking(target)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("OPEN_EXTERNAL_FAILED", e))?;
        Ok(json!({ "success": true, "kind": "path" }))
    })?;

    let reg_fl = root.registry();
    let br_fl = root.bridge();
    root.register_host_fn("system.openFileLocksmith", move |req| {
        let target = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let _ = br_fl.dispatch_sync(RpcRequest {
            method: "fileLocksmith.inspect".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": target }),
        });
        Ok(notify_resident(
            &reg_fl,
            &br_fl,
            ResidentRole::OverlayHost,
            "fileLocksmith",
            "show",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    root.register_host_fn("system.openFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("OPEN_FOLDER_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let comp_url = root.compliance();
    let cfg_url = root.config();
    root.register_host_fn("system.openUrl", move |req| {
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'url'"))?;
        if !url.trim().to_ascii_lowercase().starts_with("ms-settings:") {
            check_airgap(&comp_url, &cfg_url, "system.openUrl", url)?;
        }
        open_whitelisted_url(url)?;
        comp_url.record_audit("system.openUrl", url, "ok", "L0");
        Ok(json!({ "success": true, "url": url }))
    })?;

    Ok(())
}

/// 注册 `system.{getShellMenuConfig, updateShellMenuConfig}` 并与 `ShellIntegrationManager` 联动。
pub(crate) fn register_shell_menu_routes(root: &HostCompositionRoot) -> Result<(), String> {
    let cfg_get = root.config();
    root.register_host_fn("system.getShellMenuConfig", move |_req| {
        Ok(get_domain_object(&cfg_get, "/general/shellMenu"))
    })?;

    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let comp_upd = root.compliance();
    let ns_upd = root.namespace().clone();
    root.register_host_fn("system.updateShellMenuConfig", move |req| {
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || ns_upd.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        let mut resp = patch_domain_object(
            &comp_upd,
            &cfg_upd,
            &sync_upd,
            "/general/shellMenu",
            &req.payload,
        )?;
        let merged = get_domain_object(&cfg_upd, "/general/shellMenu");
        let shell_cfg: ShellContextConfig = serde_json::from_value(merged).unwrap_or_default();
        let exe_path =
            crate::supervisor::resolve_host_bin_dir().join(crate::managed_registry::EXE_HOST_CORE);
        if let Ok(report) =
            ShellIntegrationManager::sync_all_for_config(&shell_cfg, &exe_path, None, dry_run)
            && let Some(obj) = resp.as_object_mut()
        {
            obj.insert("shellSync".to_string(), json!(report));
        }
        Ok(resp)
    })?;

    Ok(())
}
