//! 7 域单源右键菜单聚合同步与 Shell 交互路由 (`shell_menu_ops.rs`)。
//!
//! 1:1 对齐 `main:src/core/utils/ShellIntegrationManager.cpp:379-483` 与 `main:SystemInteractionHandlers.cpp:12`：
//! 1. 单源从 7 个业务域配置键聚合计算 `ShellContextConfig`，杜绝先清后写互相清空；
//! 2. 在 `capture`/`ocr`/`search`/`dialog`/`picasaViewer`/`quicklook`/`plugins.setEnabled("file_locksmith")`/切语言时统一增量同步 `ShellIntegrationManager`；
//! 3. `system.getShellMenuConfig` 同时附带真实 HKCU 注册表探测状态；
//! 4. 补注册 `system.showShellContextMenu` 与 `system.showFileProperties`（经不强杀的 ShellMenu Worker 派发）。

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_extension_sdk::RpcError;
use t3k_system::{
    ShellContextAction, ShellContextConfig, ShellIntegrationManager, ShellSyncReport,
};

use crate::compliance_guard::ComplianceGuard;
use crate::composition::HostCompositionRoot;

use super::{dispatch_shell_menu_worker, probe_local_path_nonblocking};

static SHELL_SYNC_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

const SHELL_MENU_WATCHED_KEYS: &[&str] = &[
    "/search/contextMenuSearchFolder",
    "/search/shellContextMenu",
    "/capture/contextMenuPinImage",
    "/capture/pinContextMenu",
    "/ocr/contextMenuOcrImage",
    "/ocr/shellContextMenu",
    "/picasa_viewer/contextMenuEnabled",
    "/picasa_viewer/shellContextMenu",
    "/quickLook/contextMenuPreview",
    "/quickLook/adapters/contextMenuPreview",
    "/quicklook/contextMenuPreview",
    "/dialog/contextMenuAddFavorite",
    "/dialog/shellContextMenu",
    "/general/shellMenuLocksmithEnabled",
    "/general/shellMenuLocksmithShiftOnly",
    "/fileLocksmith/enabled",
    "/fileLocksmith/shiftOnly",
    "/plugins/file_locksmith/enabled",
    "/general/language",
];

fn read_first_bool(cfg: &ConfigStore, pointers: &[&str], default: bool) -> bool {
    for ptr in pointers {
        if let Some(v) = cfg.get_value(ptr).and_then(|v| v.as_bool()) {
            return v;
        }
    }
    default
}

/// 从 7 个域配置键单源聚合完整 `ShellContextConfig`（兼容历史 `/general/shellMenu/*`）。
pub(crate) fn aggregate_shell_context_config(cfg: &ConfigStore) -> ShellContextConfig {
    ShellContextConfig {
        search_folder: read_first_bool(
            cfg,
            &[
                "/search/contextMenuSearchFolder",
                "/search/shellContextMenu",
                "/general/shellMenu/searchFolder",
            ],
            false,
        ),
        pin_image: read_first_bool(
            cfg,
            &[
                "/capture/contextMenuPinImage",
                "/capture/pinContextMenu",
                "/general/shellMenu/pinImage",
            ],
            false,
        ),
        ocr_image: read_first_bool(
            cfg,
            &[
                "/ocr/contextMenuOcrImage",
                "/ocr/shellContextMenu",
                "/general/shellMenu/ocrImage",
            ],
            false,
        ),
        picasa_viewer: read_first_bool(
            cfg,
            &[
                "/picasa_viewer/contextMenuEnabled",
                "/picasa_viewer/shellContextMenu",
                "/general/shellMenu/picasaViewer",
            ],
            false,
        ),
        quick_look_preview: read_first_bool(
            cfg,
            &[
                "/quickLook/contextMenuPreview",
                "/quickLook/adapters/contextMenuPreview",
                "/quicklook/contextMenuPreview",
                "/general/shellMenu/quickLookPreview",
            ],
            false,
        ),
        dialog_add_favorite: read_first_bool(
            cfg,
            &[
                "/dialog/contextMenuAddFavorite",
                "/dialog/shellContextMenu",
                "/general/shellMenu/dialogAddFavorite",
            ],
            false,
        ),
        file_locksmith: read_first_bool(
            cfg,
            &[
                "/general/shellMenuLocksmithEnabled",
                "/fileLocksmith/enabled",
                "/plugins/file_locksmith/enabled",
                "/general/shellMenu/fileLocksmith",
            ],
            false,
        ),
        file_locksmith_shift_only: read_first_bool(
            cfg,
            &[
                "/general/shellMenuLocksmithShiftOnly",
                "/fileLocksmith/shiftOnly",
                "/general/shellMenu/fileLocksmithShiftOnly",
            ],
            true,
        ),
    }
}

/// 统一按 7 域单源聚合配置与当前界面语种同步 Windows HKCU 右键菜单（绝不因局部模块设置互相清空他域菜单）。
pub(crate) fn sync_shell_integration_from_config(
    cfg: &ConfigStore,
    ns_prefix: &str,
    dry_run_override: bool,
) -> Result<ShellSyncReport, String> {
    if SHELL_SYNC_IN_PROGRESS
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(ShellSyncReport::default());
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            SHELL_SYNC_IN_PROGRESS.store(false, Ordering::Release);
        }
    }
    let _guard = Guard;

    let shell_cfg = aggregate_shell_context_config(cfg);
    if let Ok(val) = serde_json::to_value(&shell_cfg) {
        let _ = cfg.set_value("/general/shellMenu", val);
    }
    let dry_run =
        dry_run_override || ns_prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
    let locale = cfg.get_or("/general/language", "zh-CN".to_string());
    let exe_path =
        crate::supervisor::resolve_host_bin_dir().join(crate::managed_registry::EXE_HOST_CORE);
    ShellIntegrationManager::sync_all_for_config_with_locale(
        &shell_cfg,
        &exe_path,
        None,
        dry_run,
        &locale,
    )
}

/// 读取 7 域聚合配置与真实 HKCU 注册表存在态。
pub(crate) fn build_shell_menu_config_response(cfg: &ConfigStore, ns_prefix: &str) -> Value {
    let shell_cfg = aggregate_shell_context_config(cfg);
    let is_prod = ns_prefix == t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
    let reg_probe = |action: ShellContextAction, fallback: bool| -> bool {
        if is_prod {
            ShellIntegrationManager::is_action_registered_in_registry(action, None).is_some()
        } else {
            fallback
        }
    };
    json!({
        "searchFolder": shell_cfg.search_folder,
        "pinImage": shell_cfg.pin_image,
        "ocrImage": shell_cfg.ocr_image,
        "picasaViewer": shell_cfg.picasa_viewer,
        "quickLookPreview": shell_cfg.quick_look_preview,
        "dialogAddFavorite": shell_cfg.dialog_add_favorite,
        "fileLocksmith": shell_cfg.file_locksmith,
        "enabled": shell_cfg.file_locksmith,
        "fileLocksmithShiftOnly": shell_cfg.file_locksmith_shift_only,
        "shiftOnly": shell_cfg.file_locksmith_shift_only,
        "registryState": {
            "searchFolder": reg_probe(ShellContextAction::SearchFolder, shell_cfg.search_folder),
            "pinImage": reg_probe(ShellContextAction::PinImage, shell_cfg.pin_image),
            "ocrImage": reg_probe(ShellContextAction::OcrImage, shell_cfg.ocr_image),
            "picasaViewer": reg_probe(ShellContextAction::PicasaViewer, shell_cfg.picasa_viewer),
            "quickLookPreview": reg_probe(ShellContextAction::QuickLookPreview, shell_cfg.quick_look_preview),
            "dialogAddFavorite": reg_probe(ShellContextAction::DialogAddFavorite, shell_cfg.dialog_add_favorite),
            "fileLocksmith": reg_probe(ShellContextAction::FileLocksmith, shell_cfg.file_locksmith),
        }
    })
}

/// 将 `system.updateShellMenuConfig` 载荷字段同步回对应 7 域单源配置键后再执行统一同步。
pub(crate) fn apply_shell_menu_patch_and_sync(
    comp: &ComplianceGuard,
    cfg: &ConfigStore,
    sync: &ConfigDomainSyncBridge,
    ns_prefix: &str,
    payload: &Value,
) -> Result<Value, RpcError> {
    if let Err(err) = comp.check_write_pointer("/general/shellMenu") {
        comp.record_audit("system.updateShellMenuConfig", "/general/shellMenu", err.error_code(), "L2");
        return Err(RpcError::new(err.error_code(), err.to_string()));
    }
    // 批量回写 7 域单源配置键期间抑制 on_change 中间触发，全部落盘后再一次性原子同步注册表
    let suppressed = SHELL_SYNC_IN_PROGRESS
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok();
    if let Some(obj) = payload.as_object() {
        if let Some(b) = obj.get("searchFolder").and_then(Value::as_bool) {
            let _ = cfg.set_value("/search/contextMenuSearchFolder", json!(b));
            sync.on_config_key_changed("/search/contextMenuSearchFolder");
        }
        if let Some(b) = obj.get("pinImage").and_then(Value::as_bool) {
            let _ = cfg.set_value("/capture/contextMenuPinImage", json!(b));
            sync.on_config_key_changed("/capture/contextMenuPinImage");
        }
        if let Some(b) = obj.get("ocrImage").and_then(Value::as_bool) {
            let _ = cfg.set_value("/ocr/contextMenuOcrImage", json!(b));
            sync.on_config_key_changed("/ocr/contextMenuOcrImage");
        }
        if let Some(b) = obj.get("picasaViewer").and_then(Value::as_bool) {
            let _ = cfg.set_value("/picasa_viewer/contextMenuEnabled", json!(b));
            sync.on_config_key_changed("/picasa_viewer/contextMenuEnabled");
        }
        if let Some(b) = obj.get("quickLookPreview").and_then(Value::as_bool) {
            let _ = cfg.set_value("/quicklook/contextMenuPreview", json!(b));
            let _ = cfg.set_value("/quicklook/adapters/contextMenuPreview", json!(b));
            let _ = cfg.set_value("/quickLook/contextMenuPreview", json!(b));
            let _ = cfg.set_value("/quickLook/adapters/contextMenuPreview", json!(b));
            sync.on_config_key_changed("/quicklook/contextMenuPreview");
        }
        if let Some(b) = obj.get("dialogAddFavorite").and_then(Value::as_bool) {
            let _ = cfg.set_value("/dialog/contextMenuAddFavorite", json!(b));
            sync.on_config_key_changed("/dialog/contextMenuAddFavorite");
        }
        if let Some(b) = obj
            .get("fileLocksmith")
            .or_else(|| obj.get("enabled"))
            .and_then(Value::as_bool)
        {
            let _ = cfg.set_value("/general/shellMenuLocksmithEnabled", json!(b));
            let _ = cfg.set_value("/fileLocksmith/enabled", json!(b));
            sync.on_config_key_changed("/general/shellMenuLocksmithEnabled");
        }
        if let Some(b) = obj
            .get("fileLocksmithShiftOnly")
            .or_else(|| obj.get("shiftOnly"))
            .and_then(Value::as_bool)
        {
            let _ = cfg.set_value("/general/shellMenuLocksmithShiftOnly", json!(b));
            let _ = cfg.set_value("/fileLocksmith/shiftOnly", json!(b));
            sync.on_config_key_changed("/general/shellMenuLocksmithShiftOnly");
        }
    }
    if suppressed {
        SHELL_SYNC_IN_PROGRESS.store(false, Ordering::Release);
    }

    let dry_run = payload
        .get("dryRunForTest")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let report = sync_shell_integration_from_config(cfg, ns_prefix, dry_run).ok();
    sync.on_config_key_changed("/general/shellMenu");
    comp.record_audit("system.updateShellMenuConfig", "/general/shellMenu", "ok", "L2");

    let mut out = build_shell_menu_config_response(cfg, ns_prefix);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("success".to_string(), json!(true));
        if let Some(rep) = report {
            obj.insert("shellSync".to_string(), json!(rep));
        }
    }
    Ok(out)
}

/// 注册 `system.{getShellMenuConfig, updateShellMenuConfig, showShellContextMenu, showFileProperties}`，
/// 并挂载 7 域配置键与 `/general/language` 自动增量同步监听。
pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    crate::runtime_inbound::dialog_sync::attach_dialog_bidirectional_sync(
        root.config(),
        root.bridge(),
        root.coordinator(),
        &data_dir,
    );

    // 全局监听 7 域右键菜单配置键及语言切换：无论由宿主 RPC 还是子模块内部修改（如 t3k-search / t3k-dialog），均自动单源聚合同步
    let cfg_watch = root.config();
    let ns_watch = root.namespace().prefix.clone();
    let cfg_watch_cb = std::sync::Arc::clone(&cfg_watch);
    let _watch_id = cfg_watch.on_change(move |changed_key: &str| {
        if SHELL_SYNC_IN_PROGRESS.load(Ordering::Acquire) {
            return;
        }
        let matched = SHELL_MENU_WATCHED_KEYS
            .iter()
            .any(|k| changed_key == *k || changed_key.starts_with(k));
        if matched {
            let _ = sync_shell_integration_from_config(&cfg_watch_cb, &ns_watch, false);
        }
    });

    let cfg_get = root.config();
    let ns_get = root.namespace().prefix.clone();
    root.register_host_fn("system.getShellMenuConfig", move |_req| {
        Ok(build_shell_menu_config_response(&cfg_get, &ns_get))
    })?;

    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let comp_upd = root.compliance();
    let ns_upd = root.namespace().prefix.clone();
    root.register_host_fn("system.updateShellMenuConfig", move |req| {
        apply_shell_menu_patch_and_sync(&comp_upd, &cfg_upd, &sync_upd, &ns_upd, &req.payload)
    })?;

    // 1:1 对齐 main:SystemInteractionHandlers.cpp:12
    let reg_ctx = root.registry();
    let dir_ctx = data_dir.clone();
    root.register_host_fn("system.showShellContextMenu", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("filePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let extended = req
            .payload
            .get("extended")
            .or_else(|| req.payload.get("extendedVerbs"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(dispatch_shell_menu_worker(
            &reg_ctx,
            &dir_ctx,
            json!({
                "action": "context_menu",
                "path": p.display().to_string(),
                "screenX": req.payload.get("x").or_else(|| req.payload.get("screenX")),
                "screenY": req.payload.get("y").or_else(|| req.payload.get("screenY")),
                "extended": extended,
                "extendedVerbs": extended,
                "dryRunForTest": dry_run,
            }),
            true,
            dry_run,
        ))
    })?;

    let reg_prop = root.registry();
    let dir_prop = data_dir;
    root.register_host_fn("system.showFileProperties", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("filePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(dispatch_shell_menu_worker(
            &reg_prop,
            &dir_prop,
            json!({
                "action": "properties",
                "path": p.display().to_string(),
                "dryRunForTest": dry_run,
            }),
            false,
            dry_run,
        ))
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use t3k_config::ConfigDomainSyncBridge;

    #[test]
    fn quick_look_preview_writes_both_cases_and_notifies_lowercase_domain() {
        let dir = std::env::temp_dir().join(format!("t3k_shell_menu_ql_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let comp = ComplianceGuard::open(Some(&dir), true);
        let cfg = ConfigStore::new();
        let sync = ConfigDomainSyncBridge::new();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_cb = Arc::clone(&seen);
        sync.start(
            || {},
            || true,
            move |domains| {
                seen_cb.lock().unwrap().extend(domains.iter().cloned());
            },
        );

        let res = apply_shell_menu_patch_and_sync(
            &comp,
            &cfg,
            &sync,
            "T3kShellMenuTest",
            &json!({ "quickLookPreview": true, "dryRunForTest": true }),
        );
        assert!(res.is_ok(), "{res:?}");
        assert_eq!(cfg.get_value("/quicklook/contextMenuPreview"), Some(json!(true)));
        assert_eq!(
            cfg.get_value("/quicklook/adapters/contextMenuPreview"),
            Some(json!(true))
        );
        assert_eq!(cfg.get_value("/quickLook/contextMenuPreview"), Some(json!(true)));
        assert_eq!(
            cfg.get_value("/quickLook/adapters/contextMenuPreview"),
            Some(json!(true))
        );
        sync.flush_pending();
        let domains = seen.lock().unwrap();
        assert!(domains.iter().any(|d| d == "quicklook"), "domains={domains:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
