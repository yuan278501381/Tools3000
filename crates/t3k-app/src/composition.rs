//! 域 1 主宿主 OCP 组合根 (`composition.rs`)。
//!
//! 核心架构职责：
//! 1. 经 `t3k-extension-sdk::ModuleRegistry` / `t3k-ipc::MessageBridge` 统一注册全部 20 个
//!    已就绪纯 Rust 2024 业务 `FeatureModule`（`keycast`, `tray`, `text_expander`, `remapper`,
//!    `clipboard`, `dialog`, `gesture`, `search`, `ocr_translate`, `update`, `backup`,
//!    `translate`, `diagnostics`, `actions`, `overlays`, `capture_grab`, `capture_markup`,
//!    `capture_pin`, `capture_scroll`, `capture_record`），严格校验 0 重复模块、0 RPC 路由冲突；
//! 2. 注册 10 组宿主核心 RPC 路由（`app.*`, `config.*`, `general.*`, `hotkey.*`, `i18n.*`,
//!    `perf.*`, `plugins.*`, `stats.*`, `system.*`, `window.*`）、39 条 GPUI 设置兼容路由及
//!    `rpc_domains` 400/400 对账补齐与 R3 合规路由（全量 483+ 条，全链路透传 `TraceId`）；
//! 3. 预留极简 OCP 扩展点 `register_extension_module`，未来 `t3k-overlays` 与 `t3k-capture-*`
//!    合入后仅需一行注册即可无入侵接入全局总装与诊断体系。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_actions::{ActionPipelineEngine, ActionsFeatureModule, BuiltinCommandBus};
use t3k_backup::{BackupFeatureModule, BackupService};
use t3k_capture_grab::CaptureGrabFeatureModule;
use t3k_capture_markup::{CaptureMarkupModule, MarkupSidecarStore};
use t3k_capture_pin::{CapturePinModule, PinManager};
use t3k_capture_record::CaptureRecordFeatureModule;
use t3k_capture_scroll::CaptureScrollFeatureModule;
use t3k_clipboard::ClipboardModule;
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_diagnostics::{DiagnosticsFeatureModule, DiagnosticsService, FeedbackHistoryStore};
use t3k_dialog::DialogFeatureModule;
use t3k_extension_sdk::{
    FeatureModule, ModuleDescriptor, RegistryError, RpcError, RpcRegistrationError, RpcRequest,
    RpcResponse, RpcRouter,
};
use t3k_gesture::GestureFeatureModule;
use t3k_hooks::{HotkeyDef, HotkeyManager, OsHotkeyBackend, ShortcutScope};
use t3k_i18n::{I18nCatalogManager, UiLanguage, list_custom_language_packs};
use t3k_ipc::MessageBridge;
use t3k_protocol::resolve_action_code;
use t3k_isolation::{RuntimeNamespace, probe_current_session_identity};
use t3k_keycast::KeycastModule;
use t3k_ocr::OcrTranslateModule;
use t3k_overlays::OverlaysFeatureModule;
use t3k_protocol::{MCP_TOOL_CATALOG, PROTOCOL_VERSION};
use t3k_remapper::RemapperModule;
use t3k_screen_selector::SelectorFeatureFlags;
use t3k_search::SearchFeatureModule;
use t3k_system::{
    AtomicInputStats, EventBus, ResourceProfileSnapshot, RuntimeCapabilitiesHub,
    normalize_gpui_memory_policy_id, sample_process_cpu_percent, sample_process_memory_counters,
};
use t3k_text_expander::TextExpanderModule;
use t3k_translate::{TranslateFeatureModule, TranslateService};
use t3k_tray::TrayModule;
use t3k_update::{UpdateFeatureModule, UpdateService};

use crate::compliance_guard::ComplianceGuard;
use crate::constants::{APP_VERSION, HOST_CORE_OWNER_ID};
use crate::managed_registry::ManagedChildRegistry;
use crate::pin_session_ssot::OverlaySessionLedger;
use crate::runtime_wiring::{P1RuntimeCoordinator, SwitchableOsHotkeyBackend};
use crate::shutdown::HostShutdownController;
use crate::supervisor::{HostSupervisor, resolve_host_bin_dir};

struct SharedDialogModule(Arc<DialogFeatureModule>);

impl FeatureModule for SharedDialogModule {
    fn descriptor(&self) -> ModuleDescriptor {
        self.0.descriptor()
    }
    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        self.0.register_rpc(router)
    }
}

struct SharedSearchModule(Arc<SearchFeatureModule>);

impl FeatureModule for SharedSearchModule {
    fn descriptor(&self) -> ModuleDescriptor {
        self.0.descriptor()
    }
    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        self.0.register_rpc(router)
    }
}

struct SharedOverlaysModule(Arc<OverlaysFeatureModule>);

impl FeatureModule for SharedOverlaysModule {
    fn descriptor(&self) -> ModuleDescriptor { self.0.descriptor() }
    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> { self.0.register_rpc(router) }
    fn on_activate(&self) -> Result<(), String> { self.0.on_activate() }
    fn on_deactivate(&self) -> Result<(), String> { self.0.on_deactivate() }
}

/// 注入 `BackupService` 的真实剪贴板历史导出/还原提供者（严格遵循 `BackupScope` 子类型与图片配额）。
struct HostClipboardBackupProvider {
    mgr: Arc<t3k_clipboard::ClipboardManager>,
}

impl HostClipboardBackupProvider {
    fn new(mgr: Arc<t3k_clipboard::ClipboardManager>) -> Self {
        Self { mgr }
    }
}

impl t3k_backup::ClipboardBackupProvider for HostClipboardBackupProvider {
    fn export_clipboard(&self, scope: &t3k_backup::BackupScope) -> Result<Value, String> {
        if !scope.include_clipboard {
            return Ok(json!({ "version": 1, "items": [] }));
        }
        let max_items = scope.clipboard_max_items.clamp(1, 2000) as usize;
        let max_img_bytes = (scope.clipboard_max_image_kb.max(0) as usize).saturating_mul(1024);
        let max_total_img_bytes =
            (scope.clipboard_max_total_image_mb.max(0) as usize).saturating_mul(1024 * 1024);
        let mut used_img_bytes = 0usize;

        let raw = self.mgr.query_items_json("", "", "", max_items, 0, false);
        let arr = raw
            .get("items")
            .and_then(Value::as_array)
            .or_else(|| raw.as_array())
            .cloned()
            .unwrap_or_default();
        let blobs_dir = self.mgr.blobs_dir();
        let mut out_items = Vec::new();

        for item in arr {
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("text")
                .to_ascii_lowercase();
            let allowed = match kind.as_str() {
                "color" => scope.clipboard_color,
                "image" => scope.clipboard_image,
                "files" | "file" => scope.clipboard_file,
                _ => scope.clipboard_text,
            };
            if !allowed {
                continue;
            }
            let source_app = item
                .get("sourceApp")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let pinned = item.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let note = item
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            if kind == "image" {
                let rel = item
                    .get("imageFile")
                    .or_else(|| item.get("imagePath"))
                    .or_else(|| item.get("blobFile"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if rel.is_empty() {
                    continue;
                }
                let full = crate::clipboard_win32::resolve_blob_path(&blobs_dir, rel);
                let Ok(bytes) = std::fs::read(&full) else {
                    continue;
                };
                if (max_img_bytes > 0 && bytes.len() > max_img_bytes)
                    || (max_total_img_bytes > 0
                        && used_img_bytes.saturating_add(bytes.len()) > max_total_img_bytes)
                {
                    continue;
                }
                used_img_bytes = used_img_bytes.saturating_add(bytes.len());
                out_items.push(json!({
                    "kind": "image",
                    "sourceApp": source_app,
                    "pinned": pinned,
                    "note": note,
                    "width": item.get("width").and_then(Value::as_u64).unwrap_or(0),
                    "height": item.get("height").and_then(Value::as_u64).unwrap_or(0),
                    "imageBase64": crate::input_exec::encode_base64_bytes(&bytes),
                }));
            } else {
                let text = item
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| item.get("preview").and_then(Value::as_str))
                    .or_else(|| item.get("colorHex").and_then(Value::as_str))
                    .unwrap_or("");
                if text.is_empty() {
                    continue;
                }
                out_items.push(json!({
                    "kind": kind,
                    "text": text,
                    "sourceApp": source_app,
                    "pinned": pinned,
                    "note": note,
                }));
            }
        }
        Ok(json!({ "version": 1, "items": out_items }))
    }

    fn restore_clipboard(
        &self,
        payload: &Value,
        scope: &t3k_backup::BackupScope,
    ) -> Result<usize, String> {
        if !scope.include_clipboard {
            return Ok(0);
        }
        let items = payload
            .get("items")
            .and_then(Value::as_array)
            .or_else(|| payload.as_array())
            .cloned()
            .unwrap_or_default();
        let mut restored = 0usize;
        // 逆序回灌以保持原始新旧时间顺序
        for item in items.into_iter().rev() {
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("text")
                .to_ascii_lowercase();
            let allowed = match kind.as_str() {
                "color" => scope.clipboard_color,
                "image" => scope.clipboard_image,
                "files" | "file" => scope.clipboard_file,
                _ => scope.clipboard_text,
            };
            if !allowed {
                continue;
            }
            let source_app = item
                .get("sourceApp")
                .and_then(Value::as_str)
                .unwrap_or("backup_restore");
            let pinned = item.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let note = item.get("note").and_then(Value::as_str).unwrap_or("");

            let new_id = match kind.as_str() {
                "image" => {
                    let b64 = item
                        .get("imageBase64")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Ok(bytes) = crate::input_exec::decode_base64_bytes(b64)
                        && !bytes.is_empty()
                    {
                        let w = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let h = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                        self.mgr.ingest_image_png(&bytes, w, h, source_app, "", None)
                    } else {
                        0
                    }
                }
                "files" | "file" => {
                    let paths: Vec<String> = item
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                    if paths.is_empty() {
                        0
                    } else {
                        self.mgr.ingest_files(&paths, source_app).0
                    }
                }
                _ => {
                    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                    if text.is_empty() {
                        0
                    } else {
                        self.mgr.ingest_text(text, source_app, None, None)
                    }
                }
            };
            if new_id > 0 {
                if pinned {
                    let _ = self.mgr.set_pinned(new_id, true);
                }
                if !note.is_empty() {
                    let _ = self.mgr.set_item_note(new_id, note);
                }
                restored += 1;
            }
        }
        Ok(restored)
    }
}

/// 组合根构造选项（支持 `--probe-startup` 无副作用模式与正常持久化目录模式）。
#[derive(Debug, Clone)]
pub struct HostBootConfig {
    pub namespace: RuntimeNamespace,
    pub data_dir: PathBuf,
    pub bin_dir: PathBuf,
    /// 为 `true` 时使用无磁盘写入的纯内存/轻量初始化（供 `--probe-startup` 与单测使用）。
    pub probe_mode: bool,
}

impl HostBootConfig {
    pub fn for_probe(namespace: RuntimeNamespace, data_dir: PathBuf) -> Self {
        Self {
            namespace,
            data_dir,
            bin_dir: resolve_host_bin_dir(),
            probe_mode: true,
        }
    }
}

/// 已注册模块审计元数据（供 `plugins.listModules` 与 `--probe-startup` 输出）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredModuleAudit {
    pub id: String,
    pub i18n_namespace: String,
    pub fault_domain: String,
    pub activation_policy: String,
    pub rpc_methods: Vec<String>,
}

/// 组合根注册表元信息镜像（只记录只读审计清单，避免重复路由分发）。
#[derive(Default)]
struct CompositionAuditState {
    modules: Vec<RegisteredModuleAudit>,
    host_rpc_methods: Vec<String>,
    all_methods_owner: BTreeMap<String, String>,
    rpc_domains_sealed: bool,
    rpc_domains_methods: BTreeSet<String>,
}

/// OCR 宿主装配适配器：在组合根层复用 `t3k-ocr` 全量 `ocr.*` 及独有策略路由，
/// 对已由 `t3k-translate` 拥有的同名方法（如 `translate.resolveTargetLang`）保持 0 冲突、单一事实源。
struct OcrHostModuleAdapter {
    inner: OcrTranslateModule,
}

impl OcrHostModuleAdapter {
    const fn new() -> Self {
        Self {
            inner: OcrTranslateModule::new(),
        }
    }
}

impl FeatureModule for OcrHostModuleAdapter {
    fn descriptor(&self) -> ModuleDescriptor {
        self.inner.descriptor()
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let mut staging = RpcRouter::new();
        self.inner.register_rpc(&mut staging)?;
        let owner = self.inner.descriptor().id;
        let non_conflicting: Vec<String> = staging
            .methods()
            .into_iter()
            .filter(|m| router.owner_of(m).is_none())
            .map(str::to_string)
            .collect();
        let shared = Arc::new(staging);
        for method in non_conflicting {
            let st = Arc::clone(&shared);
            router.register_fn(owner.clone(), method, move |req| {
                let resp = st.dispatch(req);
                if resp.ok {
                    Ok(resp.data.unwrap_or(Value::Null))
                } else {
                    Err(resp
                        .error
                        .unwrap_or_else(|| RpcError::new("OCR_RPC_ERROR", "unknown ocr error")))
                }
            })?;
        }
        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        self.inner.on_activate()
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.inner.on_deactivate()
    }
}

/// 域 1 常驻主宿主组合根（单实例拥有全量底座服务、5 域监督器与统一 RPC 通信总线）。
pub struct HostCompositionRoot {
    started_at: Instant,
    namespace: RuntimeNamespace,
    data_dir: PathBuf,
    probe_mode: bool,
    pub resource_profile: Arc<ResourceProfileSnapshot>,
    full_resource_profile_cache: Arc<OnceLock<Arc<ResourceProfileSnapshot>>>,
    config: Arc<ConfigStore>,
    domain_sync: Arc<ConfigDomainSyncBridge>,
    event_bus: Arc<EventBus>,
    capabilities: Arc<RuntimeCapabilitiesHub>,
    i18n: Arc<I18nCatalogManager>,
    stats: Arc<AtomicInputStats>,
    hotkeys: Arc<HotkeyManager>,
    update_svc: Arc<UpdateService>,
    backup_svc: Arc<BackupService>,
    translate_svc: Arc<TranslateService>,
    shutdown: Arc<HostShutdownController>,
    supervisor: Arc<HostSupervisor>,
    bridge: Arc<MessageBridge>,
    coordinator: Arc<P1RuntimeCoordinator>,
    audit: Arc<Mutex<CompositionAuditState>>,
}

impl HostCompositionRoot {
    /// 组装完整主宿主组合根（注册全量 20 个业务模块 + 10 组宿主核心 RPC 路由 + M1 运行期协调器，0 冲突校验）。
    pub fn bootstrap(boot: HostBootConfig) -> Result<Self, String> {
        let config = Arc::new(ConfigStore::new());
        let domain_sync = Arc::new(ConfigDomainSyncBridge::new());
        let event_bus = Arc::new(EventBus::new());
        let capabilities = Arc::new(RuntimeCapabilitiesHub::new_from_host());

        let custom_pack_dir = boot.data_dir.join("locales");
        let i18n = Arc::new(I18nCatalogManager::new(
            None,
            if boot.probe_mode {
                None
            } else {
                Some(custom_pack_dir)
            },
            UiLanguage::ZhCN,
        ));
        let stats = Arc::new(AtomicInputStats::new());
        let hotkey_switch = Arc::new(SwitchableOsHotkeyBackend::with_deferred());
        let hotkeys = Arc::new(HotkeyManager::new(
            Arc::clone(&hotkey_switch) as Arc<dyn OsHotkeyBackend>,
        ));
        let actions_bus = Arc::new(BuiltinCommandBus::new());
        let update_svc = Arc::new(UpdateService::new(Arc::clone(&config)));
        let backup_svc = Arc::new(BackupService::new(Arc::clone(&config)));
        let translate_svc = Arc::new(TranslateService::new(Arc::clone(&config)));
        let shutdown = Arc::new(HostShutdownController::new());
        let supervisor = Arc::new(HostSupervisor::with_data_dir(
            boot.namespace.clone(),
            boot.bin_dir.clone(),
            boot.data_dir.clone(),
            shutdown.coordinator(),
        ));
        let bridge = Arc::new(MessageBridge::new());
        let resource_profile = Arc::new(ResourceProfileSnapshot::probe_base_for_data_dir(
            &boot.data_dir,
        ));
        let coordinator = P1RuntimeCoordinator::bootstrap(
            boot.namespace.clone(),
            boot.bin_dir.clone(),
            boot.data_dir.clone(),
            Arc::clone(&config),
            Arc::clone(&event_bus),
            Arc::clone(&capabilities),
            Arc::clone(&resource_profile),
            Arc::clone(&bridge),
            Arc::clone(&stats),
            Arc::clone(&hotkeys),
            hotkey_switch,
            actions_bus,
            supervisor.managed_registry(),
            boot.probe_mode,
        )?;
        translate_svc.set_engine_executor(Arc::new(
            crate::translate_gateway::WinHttpSingleEngineExecutor::new(
                Arc::clone(&config),
                Some(Arc::clone(coordinator.compliance())),
            ),
        ));
        translate_svc.set_llm_executor(Arc::new(
            crate::translate_gateway::WinHttpLlmExecutor::new(
                Arc::clone(&config),
                Some(Arc::clone(coordinator.compliance())),
            ),
        ));
        update_svc.set_check_provider(Arc::new(crate::update_gateway::HttpUpdateCheckProvider::new(
            Arc::clone(&config),
            Arc::clone(coordinator.compliance()),
            boot.data_dir.clone(),
        )));
        let upd_snap_dir = boot.data_dir.clone();
        let upd_snap_prof = Arc::clone(&resource_profile);
        update_svc.set_privacy_ping_snapshot_provider(Arc::new(move |cfg| {
            crate::rpc_domains::update_ops::build_privacy_ping_runtime_snapshot(
                cfg,
                &upd_snap_dir,
                &upd_snap_prof,
            )
        }));
        if !boot.probe_mode {
            crate::update_gateway::ensure_startup_pre_upgrade_cold_backup(&boot.data_dir, &config);
            backup_svc.set_config_file_path(boot.data_dir.join("config").join("config.json"));
            backup_svc.set_data_dir(boot.data_dir.clone());
        }
        backup_svc.set_clipboard_provider(Arc::new(HostClipboardBackupProvider::new(Arc::clone(
            coordinator.clipboard_mgr(),
        ))));
        let sync_cfg_restored = Arc::clone(&domain_sync);
        let coord_cfg_restored = Arc::clone(&coordinator);
        backup_svc.set_on_config_restored(Arc::new(move || {
            sync_cfg_restored.on_config_key_changed(t3k_config::constants::WILDCARD_NOTIFICATION_KEY);
            sync_cfg_restored.flush_pending();
            coord_cfg_restored.publish_visual_snapshot_and_broadcast();
        }));
        crate::runtime_wiring::runtime_wiring_sync::attach_foundation_sync_bridges(&domain_sync, &translate_svc, &coordinator);
        let reg_todo_reload = supervisor.managed_registry();
        backup_svc.set_on_todo_restored(Arc::new(move || {
            let _ = reg_todo_reload.send_resident_envelope(
                crate::managed_registry::ResidentRole::GpuiHost,
                &t3k_ipc::HostEnvelope::event("todo", "reload", json!({})),
                t3k_ipc::OutboundPriority::Normal,
            );
        }));
        coordinator.set_update_service(Arc::clone(&update_svc));
        let audit = Arc::new(Mutex::new(CompositionAuditState::default()));

        let root = Self {
            started_at: Instant::now(),
            namespace: boot.namespace,
            data_dir: boot.data_dir,
            probe_mode: boot.probe_mode,
            resource_profile,
            full_resource_profile_cache: Arc::new(OnceLock::new()),
            config,
            domain_sync,
            event_bus,
            capabilities,
            i18n,
            stats,
            hotkeys,
            update_svc,
            backup_svc,
            translate_svc,
            shutdown,
            supervisor,
            bridge,
            coordinator,
            audit,
        };

        // 1. 注册全部 20 个已就绪纯 Rust 2024 业务 FeatureModule
        root.register_all_builtin_feature_modules(boot.probe_mode)?;

        // 2. 注册 10 组宿主核心 RPC 路由（严格校验与全部业务模块 0 冲突）
        root.register_host_core_rpc_routes()?;

        // 3. 注册全部 39 条 GPUI 设置中心协议闭环兼容路由
        crate::settings_compat_rpc::register_settings_compat_routes(&root)?;

        // 4. 注册全部 204+ 条 main 400/400 对账补齐路由与 R3 合规/审批/拖拽路由
        let before_rpc_domains: BTreeSet<String> = {
            let audit = root.audit.lock().unwrap_or_else(|p| p.into_inner());
            audit.all_methods_owner.keys().cloned().collect()
        };
        crate::rpc_domains::register_all(&root)?;
        {
            let mut audit = root.audit.lock().unwrap_or_else(|p| p.into_inner());
            audit.rpc_domains_methods = audit
                .all_methods_owner
                .keys()
                .filter(|k| !before_rpc_domains.contains(*k))
                .cloned()
                .collect();
            audit.rpc_domains_sealed = true;
        }

        // 5. 全量模块就绪后同步语言、视觉快照、手势 / 触发角与用户动态工作流热键
        if let Some(lang) = root
            .config
            .get_value("/general/language")
            .and_then(|v| v.as_str().map(str::to_string))
        {
            root.i18n.set_language(&lang);
        }
        root.coordinator.publish_visual_snapshot_and_broadcast();
        crate::runtime_inbound::sync_gesture_and_hotcorner_from_config(&root.coordinator);
        crate::runtime_inbound::sync_workflow_hotkeys_from_config(&root.coordinator);

        Ok(root)
    }

    /// OCP 统一模块扩展点：未来 `t3k-overlays`、`t3k-capture-*` 等新 crate 仅需调用此方法即可接入。
    pub fn register_extension_module(
        &self,
        module: Box<dyn FeatureModule>,
    ) -> Result<ModuleDescriptor, RegistryError> {
        let descriptor = module.descriptor();

        // 在正式注册前用零副作用临时路由器提取精确方法表（预装已有占位以模拟真实 router.owner_of）
        let existing_owners: Vec<(String, String)> = {
            let audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
            audit
                .all_methods_owner
                .iter()
                .map(|(m, o)| (m.clone(), o.clone()))
                .collect()
        };
        let mut probe_router = RpcRouter::new();
        for (method, owner) in &existing_owners {
            let _ = probe_router.register_fn(owner.clone(), method.clone(), |_| Ok(Value::Null));
        }
        module
            .register_rpc(&mut probe_router)
            .map_err(RegistryError::RpcConflict)?;

        let new_methods: Vec<String> = probe_router
            .methods()
            .into_iter()
            .filter(|m| probe_router.owner_of(m) == Some(descriptor.id.as_str()))
            .map(str::to_string)
            .collect();

        // 检查是否与已注册路由冲突
        {
            let audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
            for method in &new_methods {
                if let Some(existing) = audit.all_methods_owner.get(method) {
                    return Err(RegistryError::RpcConflict(
                        RpcRegistrationError::DuplicateMethod {
                            method: method.clone(),
                            existing_owner: existing.clone(),
                            new_owner: descriptor.id.clone(),
                        },
                    ));
                }
            }
        }

        self.bridge.register_module(module)?;

        let mut audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
        for method in &new_methods {
            audit
                .all_methods_owner
                .insert(method.clone(), descriptor.id.clone());
        }
        audit.modules.push(RegisteredModuleAudit {
            id: descriptor.id.clone(),
            i18n_namespace: descriptor.i18n_namespace.clone(),
            fault_domain: format!("{:?}", descriptor.fault_domain),
            activation_policy: format!("{:?}", descriptor.activation_policy),
            rpc_methods: new_methods,
        });
        Ok(descriptor)
    }

    /// 组合根注册全量 20 个已就绪业务模块（全部共享 `coordinator` 单一事实源，消除 P1 内部脑裂）。
    fn register_all_builtin_feature_modules(&self, probe_mode: bool) -> Result<(), String> {
        // 1. Keycast（按键回显 — 共享 `coordinator.keycast_state()` 并注入 DIP 单源写盘与广播钩子）
        let c_kc_upd = Arc::downgrade(&self.coordinator);
        let c_kc_prev = Arc::downgrade(&self.coordinator);
        let c_kc_trig = Arc::downgrade(&self.coordinator);
        let c_kc_dock = Arc::downgrade(&self.coordinator);
        let kc_hooks = t3k_keycast::KeycastHostHooks {
            on_settings_changed: Some(Arc::new(move |settings, want_preview, sample, dur| {
                if let Some(c) = c_kc_upd.upgrade() {
                    crate::keycast_bridge::persist_and_broadcast_keycast_settings(
                        &c,
                        settings,
                        want_preview,
                        sample,
                        dur,
                    );
                }
            })),
            on_preview_position: Some(Arc::new(move |settings, sample, dur, force| {
                if let Some(c) = c_kc_prev.upgrade() {
                    crate::keycast_bridge::broadcast_keycast_preview_position(
                        &c, settings, sample, dur, force,
                    );
                }
            })),
            on_trigger_demo: Some(Arc::new(move |settings, combo| {
                if let Some(c) = c_kc_trig.upgrade() {
                    crate::keycast_bridge::broadcast_keycast_trigger_demo(&c, settings, combo);
                }
            })),
            on_docking_region_changed: Some(Arc::new(move |region| {
                if let Some(c) = c_kc_dock.upgrade() {
                    crate::keycast_bridge::broadcast_keycast_docking_region(&c, region);
                }
            })),
        };
        self.register_extension_module(Box::new(
            KeycastModule::with_shared_state(Arc::clone(self.coordinator.keycast_state()))
                .with_host_hooks(kc_hooks),
        ))
        .map_err(|e| format!("注册 keycast 失败: {e}"))?;

        // 2. Tray（系统托盘 — 共享 `coordinator.tray()`，绑定真实 16 项托盘菜单动作执行器与 8 域聚合快照）
        let tray_mod = TrayModule::with_controller(Arc::clone(self.coordinator.tray()));
        let coord_tray_act = Arc::clone(&self.coordinator);
        tray_mod.set_action_handler(Arc::new(move |action, payload| {
            crate::clipboard_ui_bridge::execute_tray_or_panel_action(
                &coord_tray_act,
                action,
                payload,
            )
        }));
        let br_tray_snap = Arc::clone(&self.bridge);
        tray_mod.set_snapshot_handler(Arc::new(move |trace_id| {
            let call = |method: &str, payload: Value| -> Value {
                let r = br_tray_snap.dispatch_sync(RpcRequest {
                    method: method.to_string(),
                    trace_id: trace_id.to_string(),
                    payload,
                });
                r.data.unwrap_or_else(|| json!({}))
            };
            json!({
                "general": call("general.getSettings", json!({})),
                "plugins": call("plugins.getAll", json!({})),
                "hotkeys": call("hotkey.getAll", json!({})),
                "updateState": call("app.getUpdateState", json!({})),
                "gestureState": call("gesture.getState", json!({})),
                "pinGroups": call("capture.pinGroupControl", json!({ "action": "status" })),
                "remoteSettings": call("remote.getSettings", json!({})),
                "screenAnnotator": call("screenAnnotator.getSettings", json!({})),
            })
        }));
        crate::runtime_wiring::runtime_wiring_sync::attach_tray_settings_persist_handler(
            &tray_mod,
            &self.coordinator,
            &self.domain_sync,
            self.compliance(),
        );
        self.register_extension_module(Box::new(tray_mod))
            .map_err(|e| format!("注册 tray 失败: {e}"))?;

        // 3. TextExpander（文本扩展器 — 共享 `coordinator.text_expander_mgr()` 并绑定 `/textExpander` 持久化）
        {
            let cfg_te = Arc::clone(&self.config);
            let sync_te = Arc::clone(&self.domain_sync);
            self.coordinator
                .text_expander_mgr()
                .set_settings_persist_hook(Arc::new(move |snap| {
                    let _ = cfg_te.set_value("/textExpander", snap.clone());
                    sync_te.on_config_key_changed("/textExpander");
                }));
        }
        self.register_extension_module(Box::new(TextExpanderModule::new(Arc::clone(
            self.coordinator.text_expander_mgr(),
        ))))
        .map_err(|e| format!("注册 text_expander 失败: {e}"))?;

        // 4. Remapper（键鼠统一映射 — 共享 `coordinator.kbd_remapper()` & `mouse_remapper()` 并绑定持久化）
        let cfg_rm = Arc::clone(&self.config);
        let sync_rm = Arc::clone(&self.domain_sync);
        self.register_extension_module(Box::new(
            RemapperModule::new(
                Arc::clone(self.coordinator.kbd_remapper()),
                Arc::clone(self.coordinator.mouse_remapper()),
            )
            .with_persist_hook(Arc::new(move |ptr, val| {
                let _ = cfg_rm.set_value(ptr, val.clone());
                sync_rm.on_config_key_changed(ptr);
            })),
        ))
        .map_err(|e| format!("注册 remapper 失败: {e}"))?;

        // 5. Clipboard（剪贴板历史与粘贴队列 — 共享 `coordinator.clipboard_mgr()` 并注入 DIP 宿主钩子）
        let c_clip_upd = Arc::downgrade(&self.coordinator);
        let c_clip_show = Arc::downgrade(&self.coordinator);
        let c_clip_cap = Arc::downgrade(&self.coordinator);
        let c_clip_note = Arc::downgrade(&self.coordinator);
        let c_clip_pq_next = Arc::downgrade(&self.coordinator);
        let c_clip_pq_af = Arc::downgrade(&self.coordinator);
        let c_clip_pq_chg = Arc::downgrade(&self.coordinator);
        let clip_hooks = t3k_clipboard::ClipboardHostHooks {
            on_settings_updated: Some(Arc::new(move |settings| {
                if let Some(c) = c_clip_upd.upgrade() {
                    crate::clipboard_ui_bridge::persist_and_broadcast_clipboard_settings(&c, settings);
                }
            })),
            on_show_window: Some(Arc::new(move || {
                if let Some(c) = c_clip_show.upgrade() {
                    crate::clipboard_ui_bridge::show_clipboard_window_with_sync(&c, "rpc", false);
                }
            })),
            on_open_data_dir: Some(Arc::new(|dir| {
                crate::clipboard_win32::open_folder_and_select(&dir.display().to_string())
            })),
            on_capture_fixed_placement: Some(Arc::new(move || {
                if let Some(c) = c_clip_cap.upgrade() {
                    crate::clipboard_ui_bridge::capture_fixed_placement_from_live_window(&c)
                } else {
                    (false, t3k_clipboard::ClipboardSettings::default())
                }
            })),
            on_item_note_changed: Some(Arc::new(move |id, note| {
                if let Some(c) = c_clip_note.upgrade() {
                    crate::clipboard_ui_bridge::sync_clipboard_note_to_pins(&c, id, note);
                }
            })),
            on_paste_queue_next: Some(Arc::new(move |payload| {
                if let Some(c) = c_clip_pq_next.upgrade() {
                    crate::clipboard_ui_bridge::execute_paste_queue_next(&c, payload)
                } else {
                    json!({ "active": false })
                }
            })),
            on_paste_queue_auto_fill_tab: Some(Arc::new(move |payload| {
                if let Some(c) = c_clip_pq_af.upgrade() {
                    crate::clipboard_ui_bridge::execute_paste_queue_auto_fill_tab(&c, payload)
                } else {
                    json!({ "active": false })
                }
            })),
            on_paste_queue_state_changed: Some(Arc::new(move |_state| {
                if let Some(c) = c_clip_pq_chg.upgrade() {
                    let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(&c);
                }
            })),
        };
        self.register_extension_module(Box::new(
            ClipboardModule::new(Arc::clone(self.coordinator.clipboard_mgr()))
                .with_host_hooks(clip_hooks),
        ))
        .map_err(|e| format!("注册 clipboard 失败: {e}"))?;

        // 6. Dialog（文件对话框增强 + LNK 本地目标安全解析 + P4 ShellDialog 选文件夹）
        let dlg_mem = if probe_mode {
            Arc::new(t3k_dialog::PathMemoryManager::new())
        } else {
            Arc::new(t3k_dialog::PathMemoryManager::with_storage_path(
                self.data_dir.join("dialog_path_memory.json"),
            ))
        };
        let reg_dlg = self.registry();
        let dir_dlg = self.data_dir.clone();
        let browse_dir_fn: t3k_dialog::DirectoryBrowseFn = Arc::new(move || {
            let res = crate::rpc_domains::dispatch_p4_worker_job(
                &reg_dlg,
                &dir_dlg,
                crate::managed_registry::WorkerMode::ShellDialog,
                json!({ "mode": "pick_folder", "title": "Select Folder" }),
            );
            res.get("paths")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(Value::as_str)
                .or_else(|| res.get("path").and_then(Value::as_str))
                .map(str::to_string)
        });
        let dialog_mod = Arc::new(DialogFeatureModule::new_win32(
            dlg_mem,
            Some(Arc::new(|p: &std::path::Path| {
                t3k_system::lnk_parser::resolve_local_lnk_target(p).map(PathBuf::from)
            })),
            browse_dir_fn,
        ));
        self.coordinator.set_dialog_module(Arc::clone(&dialog_mod));
        self.register_extension_module(Box::new(SharedDialogModule(dialog_mod)))
            .map_err(|e| format!("注册 dialog 失败: {e}"))?;

        // 7. Gesture（鼠标手势与屏幕触发角 — 共享 `coordinator.gesture_shared()`）
        self.register_extension_module(Box::new(GestureFeatureModule::with_shared_state(
            Arc::clone(self.coordinator.gesture_shared()),
        )))
        .map_err(|e| format!("注册 gesture 失败: {e}"))?;

        // 8. Search（多源融合搜索，严守 DEMAND_START 红线；注入真实 UserSID 与管道路由标识，同步 Everything IPC 开关而不唤醒 SearchService）
        let search_sid = t3k_system::query_current_process_user_sid().unwrap_or_default();
        let is_isolated_ns = probe_mode
            || !self.namespace.allow_scm_service
            || self.namespace.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        let search_token = resolve_search_pipe_token(
            &self.config,
            &self.namespace.prefix,
            is_isolated_ns,
            |k| std::env::var(k).ok(),
        );
        let bin_dir_srch = resolve_host_bin_dir();
        let search_portable = is_isolated_ns
            || (bin_dir_srch.join("portable.flag").is_file()
                && !bin_dir_srch.join("unins000.exe").is_file());
        let search_mod = Arc::new(SearchFeatureModule::with_pipe_identity(
            search_sid.clone(),
            search_token,
            search_portable,
        ));
        search_mod
            .folder_worker()
            .set_snapshot_dir(self.data_dir.join("search_folder_cache"));
        let cfg_search_persist = Arc::clone(&self.config);
        search_mod.set_settings_persist_hook(Arc::new(move |snap| {
            if let Ok(Value::Object(map)) = serde_json::to_value(snap) {
                for (k, v) in map {
                    let _ = cfg_search_persist.set_value(&format!("/search/{k}"), v);
                }
            }
        }));
        if !probe_mode {
            // 仅离线扫描本机开始菜单应用与 Chromium 浏览器书签，严守 DEMAND_START 0 服务唤醒
            search_mod.spawn_background_local_catalog_scan();
        }
        self.coordinator.set_search_module(Arc::clone(&search_mod), search_sid, search_portable);
        crate::window_manager_ctrl::sync_searchable_workspaces_to_search(&self.coordinator);
        self.register_extension_module(Box::new(SharedSearchModule(search_mod)))
            .map_err(|e| format!("注册 search 失败: {e}"))?;
        if !probe_mode
            && let Some(search_cfg) = self.config.get_value("/search")
            && search_cfg.is_object()
        {
            let _ = self.bridge.dispatch_sync(RpcRequest {
                method: "search.updateSettings".to_string(),
                trace_id: "boot-sync".to_string(),
                payload: search_cfg,
            });
        }

        // 9. Update（更新验签与灰度策略）
        self.register_extension_module(Box::new(UpdateFeatureModule::new(Arc::clone(
            &self.update_svc,
        ))))
        .map_err(|e| format!("注册 update 失败: {e}"))?;

        // 10. Backup（.t3kpack v2 加密备份与云同步 — 共享组合根实例，已绑定 pre-restore 与 data_dir）
        self.register_extension_module(Box::new(BackupFeatureModule::new(Arc::clone(
            &self.backup_svc,
        ))))
        .map_err(|e| format!("注册 backup 失败: {e}"))?;

        // 11. Translate（多引擎翻译与 AI 待办解析；先于 OCR 注册以确保 translate.* 单一事实源）
        self.register_extension_module(Box::new(TranslateFeatureModule::new(Arc::clone(
            &self.translate_svc,
        ))))
        .map_err(|e| format!("注册 translate 失败: {e}"))?;

        // 12. OCR & 条码（仅启用 client 特性，0 链接 onnxruntime / t3k-graphics；经适配器保 0 路由冲突）
        self.register_extension_module(Box::new(OcrHostModuleAdapter::new()))
            .map_err(|e| format!("注册 ocr_translate 失败: {e}"))?;

        // 13. Diagnostics（10 维隐私脱敏与反馈诊断包）
        let diag_history_path = if probe_mode {
            std::env::temp_dir().join(format!(
                "t3k_probe_feedback_{}_{}.json",
                self.namespace.prefix,
                std::process::id()
            ))
        } else {
            self.data_dir.join("feedback_history.json")
        };
        let diag_svc = Arc::new(DiagnosticsService::new(
            Arc::clone(&self.config),
            Arc::new(FeedbackHistoryStore::with_file(diag_history_path)),
        ));
        diag_svc.set_data_dir(self.data_dir.clone());
        diag_svc.set_relay_submitter(
            crate::rpc_domains::feedback_ops::build_feedback_relay_submitter(
                Arc::clone(&self.config),
                self.compliance(),
            ),
        );
        self.register_extension_module(Box::new(DiagnosticsFeatureModule::new(diag_svc)))
            .map_err(|e| format!("注册 diagnostics 失败: {e}"))?;

        // 14. Actions（62 项内置命令总线、4 段式动作流跨领域步骤/采集/输出分发、超级面板与 L3 审批校验）
        let actions_pipeline = Arc::new(ActionPipelineEngine::new(Arc::clone(&self.config)));
        crate::builtin_commands_wiring::register_all_62_builtin_commands(
            self.coordinator.actions_bus(),
            Arc::downgrade(&self.coordinator),
        );
        crate::builtin_commands_wiring::wire_action_pipeline_and_text_expander_extensions(
            &actions_pipeline,
            &self.coordinator,
            &self.translate_svc,
        );
        let comp_l3 = Arc::clone(self.coordinator.compliance());
        let l3_verifier = Arc::new(move |wf_id: &str, payload: &Value| -> Result<(), String> {
            let draft_id = payload
                .get("approvedDraftId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "E_APPROVAL_REQUIRED: missing 'approvedDraftId'".to_string())?;
            let payload_hash = crate::rpc_domains::compute_l3_workflow_payload_hash(wf_id, payload);
            let now = crate::rpc_domains::monotonic_now_ms();
            let mut q = crate::rpc_domains::l3_approval_queue()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            match q.consume_approved_draft(draft_id, wf_id, &payload_hash, now) {
                Ok(()) => {
                    comp_l3.record_audit("workflow.execute", wf_id, "approved", "L3");
                    Ok(())
                }
                Err(err) => {
                    comp_l3.record_audit("workflow.execute", wf_id, "E_APPROVAL_REQUIRED", "L3");
                    Err(if err.message.starts_with("E_APPROVAL_REQUIRED") {
                        err.message
                    } else {
                        format!("E_APPROVAL_REQUIRED: {}", err.message)
                    })
                }
            }
        });
        self.register_extension_module(Box::new(
            ActionsFeatureModule::new(
                Arc::clone(self.coordinator.actions_bus()),
                actions_pipeline,
            )
            .with_l3_approval_verifier(l3_verifier),
        ))
        .map_err(|e| format!("注册 actions 失败: {e}"))?;

        // 15. Overlays（Toast / Spotlight / CinemaZoom / ScreenAnnotator / QuickLook / Locksmith）
        let overlays_mod = crate::runtime_wiring::runtime_wiring_sync::build_overlays_module_with_bridges(
            &self.coordinator,
            &self.domain_sync,
        );
        self.register_extension_module(Box::new(SharedOverlaysModule(overlays_mod)))
            .map_err(|e| format!("注册 overlays 失败: {e}"))?;

        // 16. CaptureGrab（多屏 DirectComposition 硬件采图与智能选区几何底座）
        self.register_extension_module(Box::new(CaptureGrabFeatureModule::new()))
            .map_err(|e| format!("注册 capture_grab 失败: {e}"))?;

        // 17. CaptureMarkup（纯 Rust 矢量标注、FMM Telea 消除、#464 Sidecar 与单源水印）
        let sidecar_dir = if probe_mode {
            std::env::temp_dir().join(format!(
                "t3k_probe_sidecar_{}_{}",
                self.namespace.prefix,
                std::process::id()
            ))
        } else {
            self.data_dir
                .join(t3k_capture_markup::constants::SIDECAR_SUBDIR_NAME)
        };
        let sidecar_store = Arc::new(MarkupSidecarStore::new(sidecar_dir, Arc::clone(&self.config)));
        self.register_extension_module(Box::new(CaptureMarkupModule::new(
            Arc::clone(&self.config),
            Arc::clone(&sidecar_store),
        )))
        .map_err(|e| format!("注册 capture_markup 失败: {e}"))?;

        // 18. CapturePin（桌面贴图池、纯 Rust 显著性折叠、GIF 解码与 F3 离线再标注；按硬件画像传入热像素预算）
        let mut pin_mgr_inner = PinManager::new(Some(sidecar_store));
        pin_mgr_inner.memory_governor = t3k_capture_pin::PinMemoryGovernor::with_budget(
            self.resource_profile.budgets.pin_hot_pixel_budget_bytes,
        );
        let pin_mgr = Arc::new(Mutex::new(pin_mgr_inner));
        self.register_extension_module(Box::new(CapturePinModule::new(pin_mgr)))
            .map_err(|e| format!("注册 capture_pin 失败: {e}"))?;

        // 19. CaptureScroll（100% 零 OpenCV 2D FFT 长截图拼接与网格拼图引擎）
        self.register_extension_module(Box::new(CaptureScrollFeatureModule::new()))
            .map_err(|e| format!("注册 capture_scroll 失败: {e}"))?;

        // 20. CaptureRecord（GPU 硬编录屏、演播室时间轴与毒丸恢复策略；重编码走域 4 MediaWorker）
        let cap_rec_mod = if probe_mode {
            CaptureRecordFeatureModule::new_in_memory()
        } else {
            CaptureRecordFeatureModule::with_encoder_cache_path(
                self.data_dir.join("encoder_probe_cache.json"),
            )
        }
        .with_config_store(Arc::clone(&self.config));
        self.register_extension_module(Box::new(cap_rec_mod))
            .map_err(|e| format!("注册 capture_record 失败: {e}"))?;

        Ok(())
    }

    #[track_caller]
    pub(crate) fn register_host_fn<F>(&self, method: &str, func: F) -> Result<(), String>
    where
        F: Fn(&RpcRequest) -> Result<Value, RpcError> + Send + Sync + 'static,
    {
        let caller_file = std::panic::Location::caller().file();
        {
            let audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
            if audit.rpc_domains_sealed
                && caller_file.contains("rpc_domains")
                && audit.rpc_domains_methods.contains(method)
            {
                return Ok(());
            }
            if let Some(existing) = audit.all_methods_owner.get(method) {
                return Err(format!(
                    "宿主核心 RPC 路由 '{method}' 与已注册模块 '{existing}' 冲突"
                ));
            }
        }
        self.bridge
            .register_fn(HOST_CORE_OWNER_ID, method, func)
            .map_err(|e| format!("注册宿主 RPC '{method}' 失败: {e}"))?;
        let mut audit = self.audit.lock().unwrap_or_else(|p| p.into_inner());
        audit
            .all_methods_owner
            .insert(method.to_string(), HOST_CORE_OWNER_ID.to_string());
        audit.host_rpc_methods.push(method.to_string());
        Ok(())
    }

    /// 注册 10 组宿主核心 RPC 路由（`app.*`, `config.*`, `general.*`, `hotkey.*`, `i18n.*`,
    /// `perf.*`, `plugins.*`, `stats.*`, `system.*`, `window.*`）。
    fn register_host_core_rpc_routes(&self) -> Result<(), String> {
        // ── 1. app.* ─────────────────────────────────────────────────────────
        let ns_prefix = self.namespace.prefix.clone();
        let data_dir_str = self.data_dir.display().to_string();
        self.register_host_fn("app.getRuntimeInfo", move |_req| {
            Ok(json!({
                "version": APP_VERSION,
                "pid": std::process::id(),
                "namespace": ns_prefix,
                "dataDir": data_dir_str,
                "luaRuntimeCompiled": cfg!(feature = "lua-runtime"),
                "arch": std::env::consts::ARCH,
                "protocolVersion": PROTOCOL_VERSION,
                "mcpToolCount": MCP_TOOL_CATALOG.len(),
            }))
        })?;

        let sup_status = Arc::clone(&self.supervisor);
        self.register_host_fn("app.getSupervisorStatus", move |_req| {
            Ok(sup_status.status_json())
        })?;

        let shutdown_quit = Arc::clone(&self.shutdown);
        let coord_quit = Arc::clone(&self.coordinator);
        self.register_host_fn("app.requestQuit", move |_req| {
            shutdown_quit.request_manual_quit();
            coord_quit.post_close_to_bound_hwnd();
            Ok(json!({ "accepted": true, "ok": true, "success": true }))
        })?;

        // ── 2. config.* ──────────────────────────────────────────────────────
        let cfg_get = Arc::clone(&self.config);
        self.register_host_fn("config.get", move |req| {
            let pointer = req
                .payload
                .get("pointer")
                .or_else(|| req.payload.get("key"))
                .and_then(Value::as_str)
                .unwrap_or("/");
            let normalized = normalize_json_pointer(pointer);
            Ok(json!({
                "pointer": normalized,
                "value": cfg_get.get_value(&normalized).unwrap_or(Value::Null),
                "version": cfg_get.version(),
            }))
        })?;

        let cfg_all = Arc::clone(&self.config);
        self.register_host_fn("config.getAll", move |_req| {
            Ok(json!({
                "version": cfg_all.version(),
                "config": cfg_all.snapshot(),
            }))
        })?;

        let cfg_set = Arc::clone(&self.config);
        let sync_set = Arc::clone(&self.domain_sync);
        let comp_set = self.compliance();
        self.register_host_fn("config.set", move |req| {
            let pointer = req
                .payload
                .get("pointer")
                .or_else(|| req.payload.get("key"))
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'pointer' or 'key'"))?;
            let value = req.payload.get("value").cloned().unwrap_or(Value::Null);
            let normalized = normalize_json_pointer(pointer);
            if let Err(err) = comp_set.check_write_pointer(&normalized) {
                comp_set.record_audit("config.set", &normalized, err.error_code(), "L2");
                return Err(RpcError::new(err.error_code(), err.to_string()));
            }
            let changed = cfg_set
                .set_value(&normalized, value)
                .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
            if changed {
                sync_set.on_config_key_changed(&normalized);
                sync_set.flush_pending();
            }
            Ok(json!({ "ok": true, "success": true, "changed": changed, "version": cfg_set.version() }))
        })?;

        for method in ["config.patch", "config.update"] {
            let cfg_patch = Arc::clone(&self.config);
            let sync_patch = Arc::clone(&self.domain_sync);
            let comp_patch = self.compliance();
            let coord_patch = Arc::clone(&self.coordinator);
            self.register_host_fn(method, move |req| {
                let patch = req.payload.get("patch").unwrap_or(&req.payload);
                if let Err(err) = comp_patch.check_merge_patch(patch) {
                    comp_patch.record_audit(method, "*", err.error_code(), "L2");
                    return Err(RpcError::new(err.error_code(), err.to_string()));
                }
                let changed = cfg_patch
                    .merge_patch(patch, t3k_config::constants::WILDCARD_NOTIFICATION_KEY)
                    .map_err(|e| RpcError::new("CONFIG_PATCH_FAILED", e))?;
                if changed {
                    if let Some(obj) = patch.as_object() {
                        for k in obj.keys() {
                            sync_patch.on_config_key_changed(&format!("/{k}"));
                        }
                    } else {
                        sync_patch.on_config_key_changed(
                            t3k_config::constants::WILDCARD_NOTIFICATION_KEY,
                        );
                    }
                    sync_patch.flush_pending();
                    if patch.get("general").is_some() {
                        coord_patch.publish_visual_snapshot_and_broadcast();
                    }
                }
                Ok(json!({ "ok": true, "success": true, "changed": changed, "version": cfg_patch.version() }))
            })?;
        }

        // ── 3. general.* ─────────────────────────────────────────────────────
        let cfg_gen_get = Arc::clone(&self.config);
        let ns_gen_get = self.namespace.clone();
        let dir_gen_get = self.data_dir.clone();
        let caps_gen_get = Arc::clone(&self.capabilities);
        let i18n_gen_get = Arc::clone(&self.i18n);
        let profile_gen_get = Arc::clone(&self.resource_profile);
        self.register_host_fn("general.getSettings", move |_req| {
            let mut obj = serde_json::Map::new();
            let default_policy = profile_gen_get
                .budgets
                .default_gpui_memory_policy_id
                .as_str();
            // 1:1 对齐原版 e3fb5d09:MessageBridgeConfigHandlers.cpp 默认值基线，再覆写磁盘真实配置
            obj.insert("autoStart".to_string(), json!(false));
            obj.insert("regionPreference".to_string(), json!("auto"));
            obj.insert("runAsAdmin".to_string(), json!(true));
            obj.insert("minimizeToTray".to_string(), json!(true));
            obj.insert("checkUpdates".to_string(), json!(true));
            obj.insert("autoDownloadUpdates".to_string(), json!(true));
            obj.insert("receiveBetaUpdates".to_string(), json!(false));
            obj.insert("updateMirrorEnabled".to_string(), json!(true));
            obj.insert("anonymousUpdatePing".to_string(), json!(true));
            obj.insert("showChangelogOnUpdate".to_string(), json!(true));
            obj.insert("autoReleaseSettingsMemory".to_string(), json!(true));
            obj.insert("gpuiMemoryPolicy".to_string(), json!(default_policy));
            obj.insert("fullscreenMode".to_string(), json!("smart"));
            obj.insert("keycastEnabled".to_string(), json!(true));
            obj.insert("showOnboarding".to_string(), json!(false));
            obj.insert("language".to_string(), json!("auto"));
            obj.insert("fontFamily".to_string(), json!("auto"));
            obj.insert("uiScale".to_string(), json!("auto"));
            obj.insert(
                "logLevel".to_string(),
                json!(t3k_config::DEFAULT_LOG_LEVEL_STR),
            );
            obj.insert(
                "logRetentionDays".to_string(),
                json!(t3k_config::DEFAULT_LOG_RETENTION_DAYS),
            );
            obj.insert("theme".to_string(), json!("system"));
            obj.insert("accentColor".to_string(), json!("blue"));
            obj.insert("surfaceMaterial".to_string(), json!("mica"));
            obj.insert("trayIconTheme".to_string(), json!("system"));
            obj.insert("trayLeftClickAction".to_string(), json!("double_click"));
            obj.insert("trayLeftClickFeature".to_string(), json!("screenshot"));
            obj.insert("seasonalDecorations".to_string(), json!("auto"));
            obj.insert("seasonalMotionMode".to_string(), json!("entrance"));
            obj.insert("seasonalPreviewTheme".to_string(), json!("auto"));

            if let Some(stored) = cfg_gen_get
                .get_value("/general")
                .and_then(|v| v.as_object().cloned())
            {
                for (k, v) in stored {
                    obj.insert(k, v);
                }
            }
            let raw_policy = obj
                .get("gpuiMemoryPolicy")
                .and_then(Value::as_str)
                .unwrap_or("");
            let normalized_policy = normalize_gpui_memory_policy_id(
                raw_policy,
                profile_gen_get.budgets.memory_tier,
            );
            obj.insert("gpuiMemoryPolicy".to_string(), json!(normalized_policy));

            let theme_mode = obj
                .get("theme")
                .and_then(Value::as_str)
                .unwrap_or("system");
            let vis_snap = caps_gen_get.visual_theme_snapshot();
            let effective_dark = match theme_mode {
                "dark" => true,
                "light" => false,
                _ => vis_snap.effective_dark,
            };
            let caps_snap = caps_gen_get.snapshot();
            let resolved_lang = i18n_gen_get.effective_language().canonical_tag();
            let active_custom_pack = i18n_gen_get
                .active_custom_pack_meta()
                .map(|m| m.id)
                .unwrap_or_default();
            let auto_region = if resolved_lang.eq_ignore_ascii_case("zh-CN") {
                "cn"
            } else {
                "global"
            };
            let region_pref = obj
                .get("regionPreference")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let resolved_region = if region_pref.eq_ignore_ascii_case("cn")
                || region_pref.eq_ignore_ascii_case("global")
            {
                region_pref.to_string()
            } else {
                auto_region.to_string()
            };

            let bin_dir = resolve_host_bin_dir();
            let is_portable =
                bin_dir.join("portable.flag").is_file() && !bin_dir.join("unins000.exe").is_file();
            let resolved = t3k_system::resolve_app_data_directory(&ns_gen_get);
            let default_dir = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| dir_gen_get.clone())
                .join(&ns_gen_get.prefix);
            let is_custom = !is_portable
                && matches!(
                    resolved.source,
                    t3k_system::paths::DataDirSource::CustomRegistry
                );
            let configured_custom = if is_portable {
                String::new()
            } else {
                resolved
                    .configured_registry_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            };

            crate::autostart_manager::enrich_general_settings_with_autostart(
                &mut obj,
                &ns_gen_get.prefix,
                &bin_dir,
            );
            obj.insert("elevated".to_string(), json!(caps_snap.is_elevated));
            obj.insert("dark".to_string(), json!(effective_dark));
            obj.insert("systemLanguage".to_string(), json!(resolved_lang));
            obj.insert("rawSystemLanguage".to_string(), json!(resolved_lang));
            obj.insert("resolvedLanguage".to_string(), json!(resolved_lang));
            obj.insert("activeCustomPackId".to_string(), json!(active_custom_pack));
            obj.insert("isRtl".to_string(), json!(i18n_gen_get.is_rtl()));
            obj.insert("automaticRegion".to_string(), json!(auto_region));
            obj.insert("resolvedRegion".to_string(), json!(resolved_region));
            obj.insert("dataDirectory".to_string(), json!(dir_gen_get.display().to_string()));
            obj.insert("defaultDataDirectory".to_string(), json!(default_dir.display().to_string()));
            obj.insert("isPortableMode".to_string(), json!(is_portable));
            obj.insert("isPortable".to_string(), json!(is_portable));
            obj.insert("isCustomDataDir".to_string(), json!(is_custom));
            obj.insert(
                "customDataDirFallbackActive".to_string(),
                json!(!is_portable && resolved.registry_fallback_active),
            );
            obj.insert(
                "configuredCustomDataDirectory".to_string(),
                json!(configured_custom),
            );
            Ok(Value::Object(obj))
        })?;

        let cfg_gen_upd = Arc::clone(&self.config);
        let sync_gen_upd = Arc::clone(&self.domain_sync);
        let comp_gen_upd = self.compliance();
        let coord_gen_upd = Arc::clone(&self.coordinator);
        let i18n_gen_upd = Arc::clone(&self.i18n);
        let ns_gen_upd = self.namespace.prefix.clone();
        self.register_host_fn("general.updateSettings", move |req| {
            let patch = json!({ "general": req.payload });
            if let Err(err) = comp_gen_upd.check_merge_patch(&patch) {
                comp_gen_upd.record_audit("general.updateSettings", "/general", err.error_code(), "L2");
                return Err(RpcError::new(err.error_code(), err.to_string()));
            }
            let mut lang_changed = false;
            if let Some(lang) = req.payload.get("language").and_then(Value::as_str) {
                i18n_gen_upd.set_language(lang);
                lang_changed = true;
            }
            if let Err(err) = crate::autostart_manager::apply_explicit_autostart_patch_if_present(
                &req.payload,
                &cfg_gen_upd,
                &ns_gen_upd,
            ) {
                comp_gen_upd.record_audit("general.updateSettings", "/general/autoStart", err.error_code(), "L2");
                return Err(RpcError::new(err.error_code(), err.to_string()));
            }
            let changed = cfg_gen_upd
                .merge_patch(&patch, "/general")
                .map_err(|e| RpcError::new("GENERAL_UPDATE_FAILED", e))?;
            if req.payload.get("logLevel").is_some()
                && t3k_logging::LogLevel::from_env_override().is_none()
            {
                t3k_logging::set_global_log_level(cfg_gen_upd.effective_log_level());
            }
            if lang_changed {
                crate::runtime_wiring::runtime_wiring_sync::broadcast_general_language_update(
                    &coord_gen_upd,
                    i18n_gen_upd.effective_language().canonical_tag(),
                    i18n_gen_upd.is_rtl(),
                );
                let _ = crate::rpc_domains::shell_menu_ops::sync_shell_integration_from_config(
                    &cfg_gen_upd,
                    &ns_gen_upd,
                    false,
                );
            }
            coord_gen_upd.sync_tray_settings_from_config();
            let mut restart_action = "none";
            if let Some(want_admin) = req.payload.get("runAsAdmin").and_then(Value::as_bool) {
                let currently_elevated = crate::elevation::is_current_process_elevated();
                restart_action = match crate::elevation::elevation_restart_after_setting(
                    want_admin,
                    currently_elevated,
                ) {
                    crate::elevation::ElevationRestartAction::Elevate => "elevate",
                    crate::elevation::ElevationRestartAction::DropElevation => "dropElevation",
                    crate::elevation::ElevationRestartAction::None => "none",
                };
                crate::autostart_manager::sync_autostart_after_admin_toggle(
                    &req.payload,
                    &cfg_gen_upd,
                    &ns_gen_upd,
                    want_admin,
                    currently_elevated,
                );
            }
            if changed {
                sync_gen_upd.on_config_key_changed("/general");
                sync_gen_upd.flush_pending();
                coord_gen_upd.publish_visual_snapshot_and_broadcast();
            }
            comp_gen_upd.record_audit("general.updateSettings", "/general", "ok", "L2");
            Ok(json!({
                "ok": true,
                "success": true,
                "changed": changed,
                "version": cfg_gen_upd.version(),
                "restartAction": restart_action,
            }))
        })?;

        // ── 4. hotkey.* ──────────────────────────────────────────────────────
        let hk_list = Arc::clone(&self.hotkeys);
        self.register_host_fn("hotkey.list", move |_req| {
            let items: Vec<Value> = hk_list
                .snapshot_all()
                .into_iter()
                .map(|e| {
                    json!({
                        "id": e.id,
                        "name": e.name,
                        "shortcut": e.def.to_display_string(),
                        "registered": e.registered,
                        "armed": e.armed,
                        "useHook": e.use_hook,
                    })
                })
                .collect();
            Ok(json!({ "paused": hk_list.is_paused(), "hotkeys": items }))
        })?;

        let coord_hk_pause = Arc::clone(&self.coordinator);
        self.register_host_fn("hotkey.setPaused", move |req| {
            Ok(crate::runtime_inbound::input_bridges::handle_hotkey_set_paused_rpc(
                &coord_hk_pause,
                &req.payload,
            ))
        })?;

        let hk_reconcile = Arc::clone(&self.hotkeys);
        self.register_host_fn("hotkey.reconcile", move |_req| {
            let summary = hk_reconcile.reconcile_all("rpc_reconcile", false);
            Ok(json!({
                "attempted": summary.attempted,
                "recovered": summary.recovered,
                "failed": summary.failed,
                "retryScheduled": summary.retry_scheduled,
                "nextRetryDelayMs": summary.next_retry_delay_ms,
            }))
        })?;

        let hk_conflict = Arc::clone(&self.hotkeys);
        self.register_host_fn("hotkey.checkConflict", move |req| {
            let shortcut = req
                .payload
                .get("shortcut")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'shortcut'"))?;
            let exclude = req
                .payload
                .get("excludeName")
                .and_then(Value::as_str)
                .unwrap_or("");
            let def = HotkeyDef::from_str_def(shortcut)
                .ok_or_else(|| RpcError::new("INVALID_SHORTCUT", format!("invalid: {shortcut}")))?;
            let info = hk_conflict.check_conflict(&def, exclude, ShortcutScope::Global, false);
            Ok(json!({
                "hasConflict": info.has_conflict,
                "conflictType": info.conflict_type,
                "conflictWith": info.conflict_with,
            }))
        })?;

        // ── 5. i18n.* ────────────────────────────────────────────────────────
        let i18n_get = Arc::clone(&self.i18n);
        self.register_host_fn("i18n.getLanguage", move |_req| {
            Ok(json!({
                "language": i18n_get.effective_language().canonical_tag(),
                "rtl": i18n_get.is_rtl(),
                "customPack": i18n_get.active_custom_pack_meta(),
            }))
        })?;

        let i18n_set = Arc::clone(&self.i18n);
        let cfg_i18n_set = Arc::clone(&self.config);
        let coord_i18n_set = Arc::clone(&self.coordinator);
        let ns_i18n_set = self.namespace.prefix.clone();
        self.register_host_fn("i18n.setLanguage", move |req| {
            let tag = req
                .payload
                .get("language")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            i18n_set.set_language(tag);
            let _ = cfg_i18n_set.set_value("/general/language", json!(tag));
            let _ = crate::rpc_domains::shell_menu_ops::sync_shell_integration_from_config(
                &cfg_i18n_set,
                &ns_i18n_set,
                false,
            );
            let resolved = i18n_set.effective_language().canonical_tag();
            let rtl = i18n_set.is_rtl();
            coord_i18n_set.broadcast_language_change_to_residents(resolved, rtl);
            Ok(json!({
                "language": resolved,
                "rtl": rtl,
            }))
        })?;

        let custom_dir = self.data_dir.join("locales");
        self.register_host_fn("i18n.listCustomPacks", move |_req| {
            let packs = if custom_dir.is_dir() {
                list_custom_language_packs(&custom_dir)
            } else {
                Vec::new()
            };
            Ok(json!({ "packs": packs }))
        })?;

        // ── 6. perf.* ────────────────────────────────────────────────────────
        let started_at = self.started_at;
        let sup_perf = Arc::clone(&self.supervisor);
        self.register_host_fn("perf.getMetrics", move |_req| {
            let mem = sample_process_memory_counters();
            let cpu_pct = sample_process_cpu_percent();
            Ok(json!({
                "uptimeMs": started_at.elapsed().as_millis() as u64,
                "activeDomains": sup_perf.active_domain_count(),
                "pid": std::process::id(),
                "privateMemoryMB": mem.private_mb,
                "memoryMB": mem.working_set_mb,
                "workingSetBytes": mem.working_set_bytes,
                "privateBytes": mem.private_bytes,
                "cpuUsage": cpu_pct,
                "cpuPercent": cpu_pct,
            }))
        })?;

        // ── 7. plugins.* ─────────────────────────────────────────────────────
        let audit_list = Arc::clone(&self.audit);
        self.register_host_fn("plugins.listModules", move |_req| {
            let guard = audit_list.lock().unwrap_or_else(|p| p.into_inner());
            Ok(json!({
                "moduleCount": guard.modules.len(),
                "totalRpcRoutes": guard.all_methods_owner.len(),
                "modules": guard.modules,
            }))
        })?;

        let audit_desc = Arc::clone(&self.audit);
        self.register_host_fn("plugins.getDescriptor", move |req| {
            let id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing module 'id'"))?;
            let guard = audit_desc.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .modules
                .iter()
                .find(|m| m.id == id)
                .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
                .ok_or_else(|| RpcError::new("MODULE_NOT_FOUND", format!("module not found: {id}")))
        })?;

        // ── 8. stats.* ───────────────────────────────────────────────────────
        let stats_snap = Arc::clone(&self.stats);
        self.register_host_fn("stats.getSnapshot", move |_req| {
            Ok(json!({
                "collectionEnabled": stats_snap.is_collection_enabled(),
                "countKeyRepeat": stats_snap.is_count_key_repeat(),
            }))
        })?;

        let stats_drain = Arc::clone(&self.stats);
        self.register_host_fn("stats.drainDelta", move |_req| {
            let delta = stats_drain.drain_delta();
            Ok(json!({
                "totalKeys": delta.total_keys,
                "leftClicks": delta.left_clicks,
                "rightClicks": delta.right_clicks,
                "scrolls": delta.scrolls,
                "mouseDistance": delta.mouse_distance,
                "featureUsageMask": delta.feature_usage_mask,
                "coreActions": delta.core_actions,
            }))
        })?;

        // ── 9. system.* ──────────────────────────────────────────────────────
        let caps_get = Arc::clone(&self.capabilities);
        self.register_host_fn("system.getCapabilities", move |_req| {
            Ok(caps_get.snapshot().to_json())
        })?;

        let caps_refresh = Arc::clone(&self.capabilities);
        self.register_host_fn("system.refreshCapabilities", move |_req| {
            Ok(caps_refresh.refresh().to_json())
        })?;

        self.register_host_fn("system.getSessionIdentity", move |_req| {
            let id = probe_current_session_identity()
                .map_err(|e| RpcError::new("SESSION_PROBE_FAILED", e))?;
            Ok(json!({
                "pid": id.pid,
                "sessionId": id.session_id,
                "userSid": id.user_sid,
            }))
        })?;

        // ── 10. window.* ─────────────────────────────────────────────────────
        let sup_win_status = Arc::clone(&self.supervisor);
        self.register_host_fn("window.getStatus", move |_req| {
            Ok(sup_win_status.status_json())
        })?;

        let sup_win_sync = Arc::clone(&self.supervisor);
        let cfg_win_sync = Arc::clone(&self.config);
        self.register_host_fn("window.syncFromConfig", move |_req| {
            let action = sup_win_sync
                .sync_window_kit_from_config(&cfg_win_sync, 1)
                .map_err(|e| RpcError::new("WINDOW_KIT_SYNC_FAILED", e))?;
            Ok(json!({ "action": format!("{action:?}") }))
        })?;

        let coord_win_act = Arc::clone(&self.coordinator);
        self.register_host_fn("window.execAction", move |req| {
            let action_name = req
                .payload
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'action'"))?;
            let _code = resolve_action_code(action_name).ok_or_else(|| {
                RpcError::new(
                    "UNKNOWN_WINDOW_ACTION",
                    format!("unknown window action: {action_name}"),
                )
            })?;
            let from_ui = req
                .payload
                .get("fromInteractiveUi")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut res = crate::window_manager_ctrl::exec_window_manager_action(
                &coord_win_act,
                action_name,
                req.payload.clone(),
                from_ui,
            )?;
            if let Some(obj) = res.as_object_mut()
                && !obj.contains_key("success")
            {
                return Ok(json!({ "success": false, "action": action_name }));
            }
            Ok(res)
        })?;

        Ok(())
    }

    /// 同步分发任意结构化 RPC 请求（全链路透传 `TraceId`）。
    pub fn dispatch_rpc(&self, req: RpcRequest) -> RpcResponse {
        self.bridge.dispatch_sync(req)
    }

    /// 返回全部已注册业务模块只读审计快照。
    pub fn registered_modules(&self) -> Vec<RegisteredModuleAudit> {
        self.audit
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .modules
            .clone()
    }

    /// 返回全部宿主核心 RPC 路由名称列表。
    pub fn host_rpc_methods(&self) -> Vec<String> {
        self.audit
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .host_rpc_methods
            .clone()
    }

    /// 返回全域已注册 RPC 路由总数（20 个业务模块 + 10 组宿主核心 + settings_compat + rpc_domains 全量路由）。
    pub fn total_rpc_route_count(&self) -> usize {
        self.audit
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .all_methods_owner
            .len()
    }

    pub fn namespace(&self) -> &RuntimeNamespace {
        &self.namespace
    }

    pub fn resource_profile(&self) -> Arc<ResourceProfileSnapshot> {
        Arc::clone(&self.resource_profile)
    }

    /// 按需获取完整硬件资源画像（基于纯注册表 `HostHardwareSnapshot::probe()`，P1 保持 0 `dxgi.dll` 负载）。
    pub fn full_resource_profile(&self) -> Arc<ResourceProfileSnapshot> {
        if self.probe_mode {
            return Arc::clone(&self.resource_profile);
        }
        Arc::clone(self.full_resource_profile_cache.get_or_init(|| {
            Arc::new(ResourceProfileSnapshot::probe_full_for_data_dir(
                &self.data_dir,
            ))
        }))
    }

    pub fn resource_profile_lazy_resolver(
        &self,
    ) -> Arc<dyn Fn() -> Arc<ResourceProfileSnapshot> + Send + Sync> {
        let base = Arc::clone(&self.resource_profile);
        let cache = Arc::clone(&self.full_resource_profile_cache);
        let data_dir = self.data_dir.clone();
        let probe_mode = self.probe_mode;
        Arc::new(move || {
            if probe_mode {
                return Arc::clone(&base);
            }
            Arc::clone(cache.get_or_init(|| {
                Arc::new(ResourceProfileSnapshot::probe_full_for_data_dir(&data_dir))
            }))
        })
    }

    pub fn config(&self) -> Arc<ConfigStore> {
        Arc::clone(&self.config)
    }

    pub fn domain_sync(&self) -> Arc<ConfigDomainSyncBridge> {
        Arc::clone(&self.domain_sync)
    }

    pub fn event_bus(&self) -> Arc<EventBus> {
        Arc::clone(&self.event_bus)
    }

    pub fn capabilities(&self) -> Arc<RuntimeCapabilitiesHub> {
        Arc::clone(&self.capabilities)
    }

    pub fn hotkeys(&self) -> Arc<HotkeyManager> {
        Arc::clone(&self.hotkeys)
    }

    pub fn stats(&self) -> Arc<AtomicInputStats> {
        Arc::clone(&self.stats)
    }

    pub fn shutdown(&self) -> Arc<HostShutdownController> {
        Arc::clone(&self.shutdown)
    }

    pub fn supervisor(&self) -> Arc<HostSupervisor> {
        Arc::clone(&self.supervisor)
    }

    pub fn bridge(&self) -> Arc<MessageBridge> {
        Arc::clone(&self.bridge)
    }

    pub fn coordinator(&self) -> Arc<P1RuntimeCoordinator> {
        Arc::clone(&self.coordinator)
    }

    pub fn compliance(&self) -> Arc<ComplianceGuard> {
        Arc::clone(self.coordinator.compliance())
    }

    pub fn registry(&self) -> Arc<ManagedChildRegistry> {
        Arc::clone(self.coordinator.registry())
    }

    pub fn ledger(&self) -> Arc<OverlaySessionLedger> {
        Arc::clone(self.coordinator.ledger())
    }

    pub fn update_service(&self) -> Arc<UpdateService> {
        Arc::clone(&self.update_svc)
    }

    pub fn backup_service(&self) -> Arc<BackupService> {
        Arc::clone(&self.backup_svc)
    }

    pub fn translate_service(&self) -> Arc<TranslateService> {
        Arc::clone(&self.translate_svc)
    }

    /// 读取 R3.1 独立开关状态供 `t3k-screen-selector` 平级取景底座联动使用。
    pub fn selector_feature_flags(&self) -> SelectorFeatureFlags {
        let read_flag = |ptr: &str, default_val: bool| -> bool {
            self.config
                .get_value(ptr)
                .and_then(|v| v.as_bool())
                .unwrap_or(default_val)
        };
        SelectorFeatureFlags {
            screenshot_enabled: read_flag("/features/screenshot/enabled", true),
            recording_enabled: read_flag("/features/recording/enabled", true),
            pin_enabled: read_flag("/features/pin/enabled", true),
            ocr_enabled: read_flag("/ocr/enabled", true),
        }
    }
}

fn resolve_search_pipe_token<F>(
    config: &ConfigStore,
    ns_prefix: &str,
    is_isolated_ns: bool,
    mut env_lookup: F,
) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let non_empty = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    non_empty(config.get_value("/search/pipeToken").and_then(|v| v.as_str().map(str::to_string)))
        .or_else(|| non_empty(env_lookup("TOOLS3000_SEARCH_PIPE_TOKEN")))
        .or_else(|| non_empty(env_lookup("TOOLS3000_PIPE_TOKEN")))
        .unwrap_or_else(|| if is_isolated_ns { format!("iso_{ns_prefix}") } else { String::new() })
}

fn normalize_json_pointer(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return "/".to_string();
    }
    if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

pub(crate) fn build_resident_resource_profile_envelopes(
    config: &ConfigStore,
    profile: &ResourceProfileSnapshot,
    role: crate::managed_registry::ResidentRole,
) -> Vec<t3k_ipc::HostEnvelope> {
    let raw_policy = config
        .get_value("/general/gpuiMemoryPolicy")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let active_policy =
        normalize_gpui_memory_policy_id(&raw_policy, profile.budgets.memory_tier);
    let ocr_idle_minutes = config
        .get_value("/ocr/workerIdleMinutes")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32);
    let ocr_compute_backend = config
        .get_value("/ocr/computeBackend")
        .and_then(|v| v.as_str().map(str::to_string));
    let keep_search_resident = config
        .get_value("/search/keepWindowResident")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let payload = profile.to_ipc_payload(
        Some(active_policy),
        ocr_idle_minutes,
        ocr_compute_backend.as_deref(),
    );
    match role {
        crate::managed_registry::ResidentRole::GpuiHost => vec![
            t3k_ipc::HostEnvelope::event("*", "system:resourceProfile", payload),
            t3k_ipc::HostEnvelope::cmd(
                "settings",
                "setMemoryPolicy",
                json!({
                    "policy": active_policy,
                    "keepSearchResident": keep_search_resident,
                    "isHdd": profile.hdd_pagefile_guard_active,
                }),
            ),
        ],
        crate::managed_registry::ResidentRole::OverlayHost => vec![
            t3k_ipc::HostEnvelope::event("overlay", "system:resourceProfile", payload),
        ],
        _ => Vec::new(),
    }
}

impl Drop for HostCompositionRoot {
    fn drop(&mut self) {
        self.coordinator.cleanup_probe_temp_dir();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use t3k_extension_sdk::{
        ActivationPolicy, CompatDimension, FaultDomain, ModuleDescriptor,
    };

    use super::*;

    struct FutureOverlaysStub;

    impl FeatureModule for FutureOverlaysStub {
        fn descriptor(&self) -> ModuleDescriptor {
            ModuleDescriptor {
                id: "overlays_future".to_string(),
                i18n_namespace: "overlays".to_string(),
                fault_domain: FaultDomain::CoreHost,
                activation_policy: ActivationPolicy::LazyOnCommand,
                hotkeys: Vec::new(),
                config_sections: Vec::new(),
                compat_dimensions: vec![CompatDimension::OsAndDesktopShell],
            }
        }

        fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
            router.register_fn("overlays_future", "overlays.ping", |_req| {
                Ok(json!({ "pong": true }))
            })
        }
    }

    fn make_probe_root(tag: &str) -> HostCompositionRoot {
        use std::sync::atomic::{AtomicU64, Ordering};
        static PROBE_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("Tools3000RustCompTest_{tag}_{}_{}_{}", std::process::id(), nanos, seq);
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        let _ = std::fs::remove_dir_all(&data_dir);
        HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, data_dir))
            .expect("composition root bootstrap should succeed with zero RPC conflict")
    }

    #[test]
    fn registers_all_14_feature_modules_and_10_host_core_rpc_groups_with_zero_conflict() {
        let root = make_probe_root("All14");
        let mods = root.registered_modules();
        assert_eq!(mods.len(), 20);

        let mod_ids: BTreeSet<String> = mods.iter().map(|m| m.id.clone()).collect();
        for expected in [
            "keycast",
            "tray",
            "text_expander",
            "remapper",
            "clipboard",
            "dialog",
            "gesture",
            "search",
            "ocr_translate",
            "update",
            "backup",
            "translate",
            "diagnostics",
            "actions",
            "overlays",
            "capture_grab",
            "capture_markup",
            "capture_pin",
            "capture_scroll",
            "capture_record",
        ] {
            assert!(
                mod_ids.contains(expected),
                "组合根必须注册业务模块: {expected}"
            );
        }

        // 冷启动 0 子进程拉起
        assert_eq!(root.supervisor().active_domain_count(), 0);
        // 业务模块 + 宿主核心 + settings_compat + rpc_domains 全量路由总数应 >= 483（100% 覆盖 main 400/400）
        assert!(
            root.total_rpc_route_count() >= 483,
            "实际路由数: {}（预期 >= 483）",
            root.total_rpc_route_count()
        );

        // 端到端检验 10 组宿主路由 + 业务模块路由 + TraceId 透传
        for (method, payload) in [
            ("app.getRuntimeInfo", json!({})),
            ("app.getVersion", json!({})),
            ("config.set", json!({ "pointer": "/general/theme", "value": "dark" })),
            ("config.get", json!({ "pointer": "/general/theme" })),
            ("general.getSettings", json!({})),
            ("hotkey.list", json!({})),
            ("i18n.getLanguage", json!({})),
            ("perf.getMetrics", json!({})),
            ("plugins.listModules", json!({})),
            ("stats.getSnapshot", json!({})),
            ("system.getCapabilities", json!({})),
            ("window.execAction", json!({ "action": "toggleAlwaysOnTop" })),
            ("ocr.status", json!({})),
            ("search.getServiceStatus", json!({})),
            ("spotlight.getState", json!({})),
            ("pin.getStats", json!({})),
            ("scroll.status", json!({})),
            ("recording.getSettings", json!({})),
            ("capture.getEditableLayersStats", json!({})),
        ] {
            let resp = root.dispatch_rpc(RpcRequest {
                method: method.to_string(),
                trace_id: format!("trace-{method}"),
                payload,
            });
            assert!(resp.ok, "RPC '{method}' 调用失败: {:?}", resp.error);
            assert_eq!(resp.trace_id, format!("trace-{method}"));
        }

        // 静态契约门禁：t3k-app 自身 Cargo.toml 绝不允许启用 t3k-ocr/worker-ort 或 ui 特性
        // （当运行 cargo test --workspace 时 Cargo 会统一合并工作区特性，故同时以清单红线永久守护）
        let app_manifest = include_str!("../Cargo.toml");
        assert!(
            app_manifest.contains(r#"t3k-ocr = { path = "../t3k-ocr", default-features = false, features = ["client"] }"#),
            "t3k-app 严禁直接启用 t3k-ocr 的 worker-ort 或 ui 特性"
        );
        let ocr_resp = root.dispatch_rpc(RpcRequest {
            method: "ocr.status".to_string(),
            trace_id: "ocr-check".to_string(),
            payload: json!({}),
        });
        assert!(ocr_resp.ok);
    }

    #[test]
    fn ocp_extension_point_registers_future_module_without_touching_core() {
        let root = make_probe_root("OcpExt");
        let before_mods = root.registered_modules().len();
        let before_routes = root.total_rpc_route_count();

        let desc = root
            .register_extension_module(Box::new(FutureOverlaysStub))
            .expect("register future overlay module");
        assert_eq!(desc.id, "overlays_future");
        assert_eq!(root.registered_modules().len(), before_mods + 1);
        assert_eq!(root.total_rpc_route_count(), before_routes + 1);

        let resp = root.dispatch_rpc(RpcRequest {
            method: "overlays.ping".to_string(),
            trace_id: "ocp-1".to_string(),
            payload: json!({}),
        });
        assert!(resp.ok);
        assert_eq!(resp.data.unwrap()["pong"], true);
    }

    #[test]
    fn composition_wires_coordinator_compliance_registry_and_ledger() {
        let root = make_probe_root("Wiring");
        let coord = root.coordinator();
        assert!(Arc::ptr_eq(coord.compliance(), &root.compliance()));
        assert!(Arc::ptr_eq(coord.registry(), &root.registry()));
        assert!(Arc::ptr_eq(coord.ledger(), &root.ledger()));
        assert_eq!(root.ledger().active_sticky_count(), 0);
        assert_eq!(root.supervisor().active_domain_count(), 0);
        assert!(root.selector_feature_flags().screenshot_enabled);
        let rt_info = root.dispatch_rpc(RpcRequest {
            method: "app.getRuntimeInfo".to_string(),
            trace_id: "wiring-1".to_string(),
            payload: json!({}),
        });
        assert!(rt_info.ok);
        let data = rt_info.data.unwrap();
        assert_eq!(data["protocolVersion"], json!(PROTOCOL_VERSION));
        assert_eq!(data["mcpToolCount"], json!(15));
    }

    #[test]
    fn p1_shared_state_unification_eliminates_split_brain() {
        let root = make_probe_root("SplitBrain");
        let coord = root.coordinator();
        let call = |method: &str, payload| {
            root.dispatch_rpc(RpcRequest { method: method.into(), trace_id: method.into(), payload })
        };

        // 1. HotkeyManager 与 RPC 共享唯一 Arc：RPC 切换暂停状态，coordinator 立即感知
        let _ = call("hotkey.setPaused", json!({ "paused": true }));
        assert!(coord.hotkey_manager().unwrap().is_paused());

        // 2. GestureSharedState 与 RPC 共享：gesture.setPaused 立即反映到 1000Hz 热路径
        let _ = call("gesture.setPaused", json!({ "paused": true }));
        assert!(coord.gesture_shared().is_paused_atomic());

        // 3. KeycastStateMachine 与 RPC 共享
        let _ = call("keycast.updateSettings", json!({ "enabled": true, "fontSize": 22 }));
        assert!(coord.keycast_state().lock().unwrap().settings().enabled);

        // 4. TextExpanderManager 与 RPC 共享
        let _ = call("textExpander.updateSettings", json!({ "enabled": true }));
        assert!(coord.text_expander_mgr().get_settings().enabled);

        // 5. Keyboard & Mouse Remapper 与 RPC 共享
        let _ = call("keyboardRemapper.updateSettings", json!({ "enabled": true }));
        assert!(coord.kbd_remapper().is_enabled());
        let _ = call("mouseRemapper.updateSettings", json!({ "enabled": true }));
        assert!(coord.mouse_remapper().is_enabled());

        // 6. ClipboardManager 与 WM_CLIPBOARDUPDATE 唯一共享
        let clip_id = coord.clipboard_mgr().ingest_text("shared-clip-item", "", None, None);
        assert!(clip_id > 0);
        assert!(call("clipboard.togglePin", json!({ "id": clip_id })).ok);
        assert_eq!(coord.clipboard_mgr().get_item_json(clip_id).unwrap()["pinned"], json!(true));

        // 7. M1 修复：HostSupervisor 与 P1RuntimeCoordinator 共享唯一 ManagedChildRegistry
        assert!(Arc::ptr_eq(&root.supervisor().managed_registry(), coord.registry()));
        assert_eq!(root.supervisor().active_domain_count(), 0);
        coord.registry().set_search_pipe_token(Some("tok123".to_string()));
        assert!(Arc::ptr_eq(&root.registry(), coord.registry()));

        // 8. general.getSettings 默认 logLevel 必须与全仓 SSOT ("trace") 严格一致
        let gen_resp = call("general.getSettings", json!({}));
        assert!(gen_resp.ok);
        let gen_data = gen_resp.data.unwrap();
        assert_eq!(gen_data.get("logLevel").and_then(Value::as_str), Some(t3k_config::DEFAULT_LOG_LEVEL_STR));
        assert_eq!(gen_data.get("logLevel").and_then(Value::as_str), Some("trace"));
    }

    #[test]
    fn search_pipe_token_prefers_config_then_env_vars_then_isolated_fallback() {
        let cfg = ConfigStore::new();
        assert_eq!(resolve_search_pipe_token(&cfg, "NsE2E", true, |_| None), "iso_NsE2E");
        assert_eq!(resolve_search_pipe_token(&cfg, "NsProd", false, |_| None), "");
        assert_eq!(
            resolve_search_pipe_token(&cfg, "NsE2E", true, |k| (k == "TOOLS3000_PIPE_TOKEN").then(|| "tok_pipe".into())),
            "tok_pipe"
        );
        assert_eq!(
            resolve_search_pipe_token(&cfg, "NsE2E", true, |k| match k {
                "TOOLS3000_SEARCH_PIPE_TOKEN" => Some("tok_search".into()),
                "TOOLS3000_PIPE_TOKEN" => Some("tok_pipe".into()),
                _ => None,
            }),
            "tok_search"
        );
        cfg.set_value("/search/pipeToken", json!("tok_cfg")).unwrap();
        assert_eq!(resolve_search_pipe_token(&cfg, "NsE2E", true, |_| Some("tok_env".into())), "tok_cfg");
    }
}
