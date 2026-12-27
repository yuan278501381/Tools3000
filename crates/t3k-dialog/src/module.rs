//! `t3k-dialog` `FeatureModule` 声明与 15 项强类型 `dialog.*` RPC 路由注册器。
//!
//! 归属故障域：`FaultDomain::CoreHost`；激活策略：`ActivationPolicy::LazyOnCommand`。

use std::sync::Arc;

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_hooks::{HotkeyDef, HotkeySafetyLevel};
use t3k_logging::t3k_info;

use crate::constants::{
    DEFAULT_INLINE_SEARCH_HOTKEY, DEFAULT_QUICK_JUMP_HOTKEY, DIALOG_CONFIG_POINTER,
    DIALOG_CONFIG_SCHEMA_VERSION, DIALOG_I18N_NAMESPACE, DIALOG_MODULE_ID,
    RPC_DIALOG_ADD_FAVORITE, RPC_DIALOG_BROWSE_DIRECTORY, RPC_DIALOG_CLEAR_APP_MEMORIES,
    RPC_DIALOG_GET_APP_MEMORIES, RPC_DIALOG_GET_BLACKLIST, RPC_DIALOG_GET_CONFIG,
    RPC_DIALOG_GET_FAVORITES, RPC_DIALOG_INSPECT_WINDOW, RPC_DIALOG_NAVIGATE_TO_FOLDER,
    RPC_DIALOG_REMOVE_APP_MEMORY, RPC_DIALOG_REMOVE_FAVORITE, RPC_DIALOG_SET_APP_FIXED_WORKSPACE,
    RPC_DIALOG_SET_BLACKLIST, RPC_DIALOG_SET_FAVORITES, RPC_DIALOG_UPDATE_CONFIG,
};
use crate::navigator::{DialogControlSnapshot, DialogNavigationBackend, DialogNavigator};
use crate::path_memory::{DialogConfigSnapshot, PathMemoryManager};
use crate::policy::{DialogArchitecture, NonStandardDialogKind, classify_non_standard_dialog_candidate, is_wps_office_process_name};
use crate::tracker::{ExplorerTracker, LnkTargetResolver, SafePathProber, SystemSafePathProber};
use crate::win32_backend::Win32DialogNavigationBackend;
use crate::win32_tracker::Win32ExplorerTracker;

/// 目录选择对话框回调抽象（依赖倒置，支持短命子进程隔离选择器与单测注入）。
pub type DirectoryBrowseFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// 文件对话框增强功能模块实现。
pub struct DialogFeatureModule {
    memory: Arc<PathMemoryManager>,
    tracker: Arc<ExplorerTracker>,
    win32_tracker: Arc<Win32ExplorerTracker>,
    navigator: Arc<DialogNavigator>,
    browse_dir_fn: DirectoryBrowseFn,
}

impl Default for DialogFeatureModule {
    fn default() -> Self {
        Self::new()
    }
}

impl DialogFeatureModule {
    pub fn new() -> Self {
        Self::with_components(
            Arc::new(PathMemoryManager::new()),
            Arc::new(ExplorerTracker::new()),
            Arc::new(DialogNavigator::new()),
            Arc::new(|| None),
        )
    }

    /// 构造绑定真实 Win32/UIA 后端与 `Win32ExplorerTracker` 的生产级实例（支持注入 `LnkTargetResolver`）。
    pub fn new_win32(
        memory: Arc<PathMemoryManager>,
        lnk_resolver: Option<LnkTargetResolver>,
        browse_dir_fn: DirectoryBrowseFn,
    ) -> Self {
        let prober: Arc<dyn SafePathProber> = Arc::new(SystemSafePathProber);
        let tracker = Arc::new(ExplorerTracker::with_prober(Arc::clone(&prober)));
        let win32_tracker = Arc::new(Win32ExplorerTracker::with_deps(
            Arc::clone(&tracker),
            Arc::clone(&prober),
            lnk_resolver,
        ));
        let backend: Arc<dyn DialogNavigationBackend> =
            Arc::new(Win32DialogNavigationBackend::with_prober(Arc::clone(&prober)));
        let navigator = Arc::new(DialogNavigator::with_deps(prober, backend));
        Self {
            memory,
            tracker,
            win32_tracker,
            navigator,
            browse_dir_fn,
        }
    }

    pub fn with_components(
        memory: Arc<PathMemoryManager>,
        tracker: Arc<ExplorerTracker>,
        navigator: Arc<DialogNavigator>,
        browse_dir_fn: DirectoryBrowseFn,
    ) -> Self {
        let win32_tracker = Arc::new(Win32ExplorerTracker::with_deps(
            Arc::clone(&tracker),
            Arc::new(SystemSafePathProber),
            None,
        ));
        Self {
            memory,
            tracker,
            win32_tracker,
            navigator,
            browse_dir_fn,
        }
    }

    pub fn memory(&self) -> &Arc<PathMemoryManager> {
        &self.memory
    }

    pub fn tracker(&self) -> &Arc<ExplorerTracker> {
        &self.tracker
    }

    pub fn win32_tracker(&self) -> &Arc<Win32ExplorerTracker> {
        &self.win32_tracker
    }

    pub fn navigator(&self) -> &Arc<DialogNavigator> {
        &self.navigator
    }
}

fn validate_dialog_hotkey_param(
    raw: &str,
    field_name: &str,
) -> Result<String, Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let Some(parsed) = HotkeyDef::from_str_def(trimmed) else {
        return Err(json!({
            "success": false,
            "error": "invalid hotkey",
            "conflictType": "unsafe",
            "field": field_name,
            "hotkey": raw,
        }));
    };
    if parsed.safety_level() == HotkeySafetyLevel::HardBlocked {
        return Err(json!({
            "success": false,
            "error": "system_reserved_hotkey",
            "safetyLevel": "hard_blocked",
            "conflictType": "unsafe",
            "field": field_name,
            "hotkey": raw,
        }));
    }
    if !parsed.is_safe(false) {
        return Err(json!({
            "success": false,
            "error": "invalid hotkey",
            "conflictType": "unsafe",
            "field": field_name,
            "hotkey": raw,
        }));
    }
    Ok(parsed.to_display_string())
}

fn config_to_rpc_json(cfg: &DialogConfigSnapshot) -> Value {
    json!({
        "enabled": cfg.enabled,
        "perAppMemory": cfg.per_app_memory,
        "quickSwitch": cfg.quick_switch,
        "autoSwitch": cfg.auto_switch,
        "ribbonEnabled": cfg.ribbon_enabled,
        "inlineSearchEnabled": cfg.inline_search_enabled,
        "directTypeInDialog": cfg.direct_type_in_dialog,
        "directTypeInExplorer": cfg.direct_type_in_explorer,
        "includeSystemRecent": cfg.include_system_recent,
        "ribbonPosition": cfg.ribbon_position,
        "quickJumpHotkey": cfg.quick_jump_hotkey,
        "inlineSearchHotkey": cfg.inline_search_hotkey,
        "contextMenuAddFavorite": cfg.context_menu_add_favorite,
    })
}

impl FeatureModule for DialogFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        let default_cfg = DialogConfigSnapshot::default();
        ModuleDescriptor {
            id: DIALOG_MODULE_ID.to_string(),
            i18n_namespace: DIALOG_I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: vec![
                HotkeySpec {
                    action_id: "dialog.quickJump".to_string(),
                    default_shortcut: DEFAULT_QUICK_JUMP_HOTKEY.to_string(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "dialog.inlineSearch".to_string(),
                    default_shortcut: DEFAULT_INLINE_SEARCH_HOTKEY.to_string(),
                    allow_in_fullscreen_default: false,
                },
            ],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: DIALOG_CONFIG_POINTER.to_string(),
                schema_version: DIALOG_CONFIG_SCHEMA_VERSION,
                defaults: config_to_rpc_json(&default_cfg),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::SafeStorageCloudAndNetworkPath,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // 1. dialog.getConfig
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_GET_CONFIG, move |_req| {
                Ok(config_to_rpc_json(&mem.config_snapshot()))
            })?;
        }

        // 2. dialog.updateConfig
        {
            let mem = Arc::clone(&self.memory);
            let tracker = Arc::clone(&self.tracker);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_UPDATE_CONFIG, move |req| {
                let Some(obj) = req.payload.as_object() else {
                    return Ok(json!({ "success": false }));
                };

                let validated_qj = if let Some(raw) =
                    obj.get("quickJumpHotkey").and_then(Value::as_str)
                {
                    match validate_dialog_hotkey_param(raw, "quickJumpHotkey") {
                        Ok(norm) => Some(norm),
                        Err(err_json) => return Ok(err_json),
                    }
                } else {
                    None
                };
                let validated_is = if let Some(raw) =
                    obj.get("inlineSearchHotkey").and_then(Value::as_str)
                {
                    match validate_dialog_hotkey_param(raw, "inlineSearchHotkey") {
                        Ok(norm) => Some(norm),
                        Err(err_json) => return Ok(err_json),
                    }
                } else {
                    None
                };

                if let (Some(qj), Some(is_hk)) = (&validated_qj, &validated_is)
                    && !qj.is_empty()
                    && qj.eq_ignore_ascii_case(is_hk)
                {
                    return Ok(json!({
                        "success": false,
                        "error": "hotkey conflict between Dialog Quick Jump and Dialog Inline Search",
                        "conflictType": "internal",
                        "conflictWith": "Dialog Quick Jump",
                    }));
                }

                let updated = mem.update_config_snapshot(|cfg| {
                    if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
                        cfg.enabled = v;
                    }
                    if let Some(v) = obj.get("perAppMemory").and_then(Value::as_bool) {
                        cfg.per_app_memory = v;
                    }
                    if let Some(v) = obj.get("quickSwitch").and_then(Value::as_bool) {
                        cfg.quick_switch = v;
                    }
                    if let Some(v) = obj.get("autoSwitch").and_then(Value::as_bool) {
                        cfg.auto_switch = v;
                    }
                    if let Some(v) = obj.get("ribbonEnabled").and_then(Value::as_bool) {
                        cfg.ribbon_enabled = v;
                    }
                    if let Some(v) = obj
                        .get("inlineSearchEnabled")
                        .or_else(|| obj.get("enableInlineSearch"))
                        .and_then(Value::as_bool)
                    {
                        cfg.inline_search_enabled = v;
                    }
                    if let Some(v) = obj.get("directTypeInDialog").and_then(Value::as_bool) {
                        cfg.direct_type_in_dialog = v;
                    }
                    if let Some(v) = obj.get("directTypeInExplorer").and_then(Value::as_bool) {
                        cfg.direct_type_in_explorer = v;
                    }
                    if let Some(v) = obj.get("includeSystemRecent").and_then(Value::as_bool) {
                        cfg.include_system_recent = v;
                    }
                    if let Some(v) = obj.get("ribbonPosition").and_then(Value::as_str) {
                        cfg.ribbon_position = v.to_string();
                    }
                    if let Some(v) = obj.get("contextMenuAddFavorite").and_then(Value::as_bool) {
                        cfg.context_menu_add_favorite = v;
                    }
                    if let Some(qj) = validated_qj {
                        cfg.quick_jump_hotkey = qj;
                    }
                    if let Some(is_hk) = validated_is {
                        cfg.inline_search_hotkey = is_hk;
                    }
                });
                if !updated.enabled {
                    tracker.set_active_monitoring(false);
                }
                Ok(json!({ "success": true }))
            })?;
        }

        // 3. dialog.browseDirectory
        {
            let browse = Arc::clone(&self.browse_dir_fn);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_BROWSE_DIRECTORY, move |_req| {
                Ok(match browse() {
                    Some(path) => Value::String(path),
                    None => Value::Null,
                })
            })?;
        }

        // 4. dialog.getFavorites
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_GET_FAVORITES, move |_req| {
                Ok(json!(mem.get_favorites()))
            })?;
        }

        // 5. dialog.setFavorites
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_SET_FAVORITES, move |req| {
                let list_opt = if let Some(arr) = req.payload.as_array() {
                    Some(arr)
                } else {
                    req.payload.get("favorites").and_then(Value::as_array)
                };
                if let Some(arr) = list_opt {
                    let favs = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    mem.set_favorites(favs);
                }
                Ok(json!({ "success": true }))
            })?;
        }

        // 6. dialog.addFavorite
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_ADD_FAVORITE, move |req| {
                if let Some(p) = req
                    .payload
                    .as_str()
                    .or_else(|| req.payload.get("path").and_then(Value::as_str))
                {
                    mem.add_favorite(p);
                }
                Ok(json!({ "success": true }))
            })?;
        }

        // 7. dialog.removeFavorite
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_REMOVE_FAVORITE, move |req| {
                if let Some(p) = req
                    .payload
                    .as_str()
                    .or_else(|| req.payload.get("path").and_then(Value::as_str))
                {
                    mem.remove_favorite(p);
                }
                Ok(json!({ "success": true }))
            })?;
        }

        // 8. dialog.getAppMemories
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_GET_APP_MEMORIES, move |_req| {
                let items: Vec<Value> = mem
                    .get_all_app_memories()
                    .into_iter()
                    .map(|item| {
                        json!({
                            "processName": item.process_name,
                            "lastPath": item.last_path,
                            "fixedWorkspace": item.fixed_workspace,
                            "isFixed": item.is_fixed,
                            "lastUsedTimestamp": item.last_used_timestamp,
                        })
                    })
                    .collect();
                Ok(Value::Array(items))
            })?;
        }

        // 9. dialog.setAppFixedWorkspace
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(
                DIALOG_MODULE_ID,
                RPC_DIALOG_SET_APP_FIXED_WORKSPACE,
                move |req| {
                    if let Some(proc_name) =
                        req.payload.get("processName").and_then(Value::as_str)
                    {
                        let ws = req
                            .payload
                            .get("workspacePath")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let fixed = req
                            .payload
                            .get("isFixed")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        mem.set_app_fixed_workspace(proc_name, ws, fixed);
                    }
                    Ok(json!({ "success": true }))
                },
            )?;
        }

        // 10. dialog.removeAppMemory
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_REMOVE_APP_MEMORY, move |req| {
                if let Some(proc_name) = req
                    .payload
                    .as_str()
                    .or_else(|| req.payload.get("processName").and_then(Value::as_str))
                {
                    mem.remove_app_memory(proc_name);
                }
                Ok(json!({ "success": true }))
            })?;
        }

        // 11. dialog.clearAppMemories
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_CLEAR_APP_MEMORIES, move |_req| {
                mem.clear_app_memories();
                Ok(json!({ "success": true }))
            })?;
        }

        // 12. dialog.getBlacklist
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_GET_BLACKLIST, move |_req| {
                Ok(json!(mem.get_blacklist()))
            })?;
        }

        // 13. dialog.setBlacklist
        {
            let mem = Arc::clone(&self.memory);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_SET_BLACKLIST, move |req| {
                let list_opt = if let Some(arr) = req.payload.as_array() {
                    Some(arr)
                } else {
                    req.payload.get("blacklist").and_then(Value::as_array)
                };
                if let Some(arr) = list_opt {
                    let bl = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    mem.set_blacklist(bl);
                }
                Ok(json!({ "success": true }))
            })?;
        }

        // 14. dialog.inspectWindow
        {
            let nav = Arc::clone(&self.navigator);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_INSPECT_WINDOW, move |req| {
                let raw_hwnd = req
                    .payload
                    .get("hwnd")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                if raw_hwnd == 0 {
                    return Ok(json!({ "isFileDialog": false, "processName": "" }));
                }
                match nav.inspect_window(raw_hwnd) {
                    Some(snap) => {
                        let is_dlg = snap.architecture != DialogArchitecture::Unknown
                            && !snap.is_installer_or_wizard
                            && !snap.is_progress_or_transfer
                            && !snap.is_property_sheet;
                        Ok(json!({
                            "isFileDialog": is_dlg,
                            "processName": snap.process_name,
                            "architecture": snap.architecture,
                            "mode": snap.mode,
                        }))
                    }
                    None => Ok(json!({ "isFileDialog": false, "processName": "" })),
                }
            })?;
        }

        // 15. dialog.navigateToFolder
        {
            let nav = Arc::clone(&self.navigator);
            router.register_fn(DIALOG_MODULE_ID, RPC_DIALOG_NAVIGATE_TO_FOLDER, move |req| {
                let Some(obj) = req.payload.as_object() else {
                    return Err(RpcError::new("INVALID_PARAMS", "params must be an object"));
                };
                let hwnd = obj.get("hwnd").and_then(Value::as_u64).unwrap_or(0) as usize;
                let path = obj.get("path").and_then(Value::as_str).unwrap_or_default();
                if hwnd == 0 || path.is_empty() {
                    return Ok(json!({
                        "success": false,
                        "error": "invalid target dialog or path"
                    }));
                }
                let snap = nav.inspect_window(hwnd).unwrap_or(DialogControlSnapshot {
                    dialog_hwnd: hwnd,
                    architecture: DialogArchitecture::ModernIFileDialog,
                    has_address_toolbar: true,
                    ..DialogControlSnapshot::default()
                });
                if snap.architecture == DialogArchitecture::Unknown
                    && !snap.is_installer_or_wizard
                    && !snap.is_progress_or_transfer
                    && !snap.is_property_sheet
                {
                    let proc_name = obj
                        .get("processName")
                        .and_then(Value::as_str)
                        .unwrap_or(&snap.process_name);
                    let non_std_target = match obj
                        .get("className")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        Some(class_name) => {
                            let ns_kind =
                                classify_non_standard_dialog_candidate(class_name, proc_name, true);
                            (ns_kind != NonStandardDialogKind::None)
                                .then(|| (ns_kind, is_wps_office_process_name(proc_name)))
                        }
                        None => nav.detect_non_standard_candidate(hwnd).or_else(|| {
                            Some((
                                NonStandardDialogKind::QtFileDialog,
                                is_wps_office_process_name(proc_name),
                            ))
                        }),
                    };
                    if let Some((ns_kind, is_wps)) = non_std_target
                        && let Some(insp) = nav.inspect_non_standard_window(hwnd, ns_kind, is_wps)
                        && insp.verified
                    {
                        return match nav.navigate_non_standard(hwnd, &insp, path) {
                            Ok(plan) => Ok(json!({
                                "success": true,
                                "strategy": plan.strategy,
                                "targetFolder": plan.target_folder,
                            })),
                            Err(err) => Ok(json!({
                                "success": false,
                                "error": err,
                            })),
                        };
                    }
                }
                match nav.navigate_standard(&snap, path) {
                    Ok(plan) => Ok(json!({
                        "success": true,
                        "strategy": plan.strategy,
                        "targetFolder": plan.target_folder,
                    })),
                    Err(err) => Ok(json!({
                        "success": false,
                        "error": err,
                    })),
                }
            })?;
        }

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("激活文件对话框增强模块 (t3k-dialog)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.tracker.set_active_monitoring(false);
        self.navigator.cancel_pending_navigation();
        t3k_info!("停用文件对话框增强模块 (t3k-dialog)");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus, SafePathProbeResult};

    use crate::navigator::{NavigationPlan, NonStandardDialogInspection};
    use crate::policy::{NonStandardEditRole, NonStandardEditSelection};

    struct FixedDirProber;
    impl SafePathProber for FixedDirProber {
        fn probe(&self, path: &str, _is_user_action: bool) -> SafePathProbeResult {
            SafePathProbeResult {
                status: ProbeStatus::Ok,
                attributes: 0x10,
                media_class: PathMediaClass::LocalFixed,
                resolved_path: path.to_string(),
                is_directory: true,
                is_cloud_placeholder: false,
                from_circuit_breaker: false,
                used_elevated_unc_fallback: false,
                win32_error: 0,
                file_size: 0,
            }
        }
    }

    #[derive(Default)]
    struct MockNonStdBackend {
        detect_override: Option<(NonStandardDialogKind, bool)>,
        executed: Mutex<Vec<NavigationPlan>>,
    }

    impl DialogNavigationBackend for MockNonStdBackend {
        fn execute_plan(&self, _dialog_hwnd: usize, plan: &NavigationPlan) -> Result<(), String> {
            self.executed.lock().unwrap().push(plan.clone());
            Ok(())
        }

        fn inspect_standard_window(&self, dialog_hwnd: usize) -> Option<DialogControlSnapshot> {
            Some(DialogControlSnapshot {
                dialog_hwnd,
                architecture: DialogArchitecture::Unknown,
                ..DialogControlSnapshot::default()
            })
        }

        fn detect_non_standard_candidate(
            &self,
            _dialog_hwnd: usize,
        ) -> Option<(NonStandardDialogKind, bool)> {
            self.detect_override
        }

        fn inspect_non_standard_window(
            &self,
            _dialog_hwnd: usize,
            kind: NonStandardDialogKind,
            is_wps_office: bool,
        ) -> Option<NonStandardDialogInspection> {
            Some(NonStandardDialogInspection {
                kind,
                verified: true,
                is_wps_office,
                has_file_list_or_tree: true,
                has_button: true,
                has_address_bar_edit: false,
                has_file_name_edit: true,
                has_breadcrumb_address_container: true,
                best_edit: NonStandardEditSelection {
                    index: 0,
                    role: NonStandardEditRole::FileNameEdit,
                    score: 100,
                },
                ..NonStandardDialogInspection::default()
            })
        }
    }

    #[test]
    fn navigate_to_folder_falls_back_to_non_standard_without_class_name() {
        // 场景 A：后端自动探测返回 JetBrains / WPS Qt 候选（未传 className）
        let backend_detected = Arc::new(MockNonStdBackend {
            detect_override: Some((NonStandardDialogKind::QtFileDialog, true)),
            executed: Mutex::new(Vec::new()),
        });
        let mut module = DialogFeatureModule::new();
        module.navigator = Arc::new(DialogNavigator::with_deps(
            Arc::new(FixedDirProber),
            backend_detected.clone(),
        ));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_DIALOG_NAVIGATE_TO_FOLDER.to_string(),
            trace_id: "nav-no-classname-detected".to_string(),
            payload: json!({
                "hwnd": 0x1234,
                "path": r"D:\TargetFolder"
            }),
        });
        assert!(resp.ok);
        let body = resp.data.unwrap();
        assert_eq!(body["success"], json!(true));
        assert_eq!(body["strategy"], json!("non_standard_uia_address_bar"));
        assert_eq!(body["targetFolder"], json!(r"D:\TargetFolder"));
        let plans = backend_detected.executed.lock().unwrap();
        assert_eq!(plans.len(), 1);
        assert!(plans[0].activate_wps_breadcrumb_first);

        // 场景 B：未传 className 且后端未返回候选（None），仍尝试 inspect_non_standard_window 回退
        let backend_fallback = Arc::new(MockNonStdBackend {
            detect_override: None,
            executed: Mutex::new(Vec::new()),
        });
        let mut module_fb = DialogFeatureModule::new();
        module_fb.navigator = Arc::new(DialogNavigator::with_deps(
            Arc::new(FixedDirProber),
            backend_fallback.clone(),
        ));
        let mut reg_fb = ModuleRegistry::new();
        reg_fb.register(Box::new(module_fb)).unwrap();

        let resp_fb = reg_fb.dispatch_rpc(&RpcRequest {
            method: RPC_DIALOG_NAVIGATE_TO_FOLDER.to_string(),
            trace_id: "nav-no-classname-fallback".to_string(),
            payload: json!({
                "hwnd": 0x5678,
                "path": r"D:\FallbackFolder"
            }),
        });
        assert!(resp_fb.ok);
        let body_fb = resp_fb.data.unwrap();
        assert_eq!(body_fb["success"], json!(true));
        assert_eq!(body_fb["strategy"], json!("non_standard_uia_file_name_edit"));
        assert_eq!(backend_fallback.executed.lock().unwrap().len(), 1);
    }
}
