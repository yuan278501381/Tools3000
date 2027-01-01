//! `UpdateService` 门面与 `t3k-extension-sdk::FeatureModule` 接入实现（注册 `app.*` RPC）。

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::constants::{
    CFG_ANONYMOUS_UPDATE_PING, CFG_CHECK_UPDATES, CFG_DISMISSED_VERSION, CFG_FIRST_SEEN_UNIX,
    CFG_LAST_BUG_FEEDBACK_UNIX, CFG_LAST_SEEN_VERSION, CFG_LAST_UPDATE_ERROR_UNIX,
    CFG_RECEIVE_BETA_UPDATES, CFG_SHOW_CHANGELOG_ON_UPDATE, CFG_STAR_PROMPT_ACTIVE_DAYS,
    CFG_STAR_PROMPT_CORE_ACTIONS, CFG_STAR_PROMPT_LAST_SNOOZED_UNIX, CFG_STAR_PROMPT_SNOOZE_COUNT,
    CFG_STAR_PROMPT_STATE, CURRENT_APP_VERSION, STAR_PROMPT_GITHUB_REPO_URL, UPDATE_MODULE_ID,
};
use crate::rollout_policy::{
    is_newer_strict_release_semver, is_strict_prerelease_semver, normalize_strict_release_tag,
};
use crate::star_prompt::{
    StarPromptDecision, StarPromptPolicyInput, apply_star_prompt_action,
    evaluate_star_prompt_policy,
};
use crate::telemetry::{
    EnvInsightSnapshot, ModInsightSnapshot, PrivacyPingPreviewContext, build_privacy_ping_preview,
};
use crate::compute_file_sha256_hex;

/// 更新状态快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStateSnapshot {
    pub status: String,
    pub has_update: bool,
    #[serde(default)]
    pub ready_to_install: bool,
    pub is_portable: bool,
    pub current_version: String,
    #[serde(default)]
    pub current_is_pre_release: bool,
    pub latest_version: String,
    #[serde(default)]
    pub stable_latest_version: String,
    #[serde(default)]
    pub stable_release_url: String,
    pub release_url: String,
    pub release_notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub progress: u8,
    pub error: String,
    pub verification_detail: String,
    #[serde(default)]
    pub manual_upgrade_recommended: bool,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub dismissed_version: String,
    #[serde(default)]
    pub staged_installer_path: String,
    pub rollout_active: bool,
    pub rollout_percent: i32,
    pub rollout_halted: bool,
}

impl UpdateStateSnapshot {
    /// 归一化更新完成状态：统一映射旧 `"downloaded"` 到 `"readyToInstall"` 并同步 `ready_to_install` 布尔标志，
    /// 1:1 满足 GPUI `about.rs` / `tray_view.rs` 安装就绪契约。
    pub fn normalize_status(&mut self) {
        self.current_is_pre_release = is_strict_prerelease_semver(&self.current_version);
        if self.error.eq_ignore_ascii_case("signatureInvalid") {
            self.manual_upgrade_recommended = true;
        }
        if self.status.eq_ignore_ascii_case("dismissed") {
            self.dismissed = true;
            self.has_update = false;
            self.ready_to_install = false;
        } else if self.status.eq_ignore_ascii_case("downloaded")
            || self.status.eq_ignore_ascii_case("readyToInstall")
            || self.ready_to_install
        {
            self.status = "readyToInstall".to_string();
            self.ready_to_install = true;
            if self.progress < 100 {
                self.progress = 100;
            }
        } else {
            self.ready_to_install = false;
        }
    }
}

impl Default for UpdateStateSnapshot {
    fn default() -> Self {
        Self {
            status: "idle".to_string(),
            has_update: false,
            ready_to_install: false,
            is_portable: false,
            current_version: CURRENT_APP_VERSION.to_string(),
            current_is_pre_release: is_strict_prerelease_semver(CURRENT_APP_VERSION),
            latest_version: String::new(),
            stable_latest_version: String::new(),
            stable_release_url: String::new(),
            release_url: String::new(),
            release_notes: String::new(),
            asset_name: String::new(),
            download_url: String::new(),
            progress: 0,
            error: String::new(),
            verification_detail: String::new(),
            manual_upgrade_recommended: false,
            dismissed: false,
            dismissed_version: String::new(),
            staged_installer_path: String::new(),
            rollout_active: false,
            rollout_percent: 0,
            rollout_halted: false,
        }
    }
}

/// 隐私观测预览所需的真实硬件与模块运行态快照（支持由宿主层 `t3k-app` 依赖倒置注入）。
#[derive(Debug, Clone)]
pub struct PrivacyPingRuntimeSnapshot {
    pub os_class: String,
    pub os_primary_lang: String,
    pub env_snap: EnvInsightSnapshot,
    pub mod_snap: ModInsightSnapshot,
}

/// 隐私观测预览快照提供器回调（DIP）。
pub type PrivacyPingSnapshotProvider =
    Arc<dyn Fn(&ConfigStore) -> PrivacyPingRuntimeSnapshot + Send + Sync>;

/// 更新状态变更通知回调（DIP，用于同步托盘徽标与 GPUI `update:stateChanged` 事件）。
pub type UpdateStateChangeHandler = Arc<dyn Fn(&UpdateStateSnapshot) + Send + Sync>;

pub fn detect_is_portable(config: &ConfigStore) -> bool {
    if let Some(flag) = config.get_value("/general/isPortable").and_then(|v| v.as_bool()) {
        return flag;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.parent()
                .map(|d| d.join("portable.flag").is_file() || d.join(".portable").is_file())
        })
        .unwrap_or(false)
}

pub fn sync_update_channel_from_config(config: &ConfigStore) -> bool {
    let receive_beta = config.get_or(CFG_RECEIVE_BETA_UPDATES, false);
    let desired = if receive_beta { "beta" } else { "stable" };
    if config
        .get_value("/update/channel")
        .and_then(|v| v.as_str().map(|s| s != desired))
        .unwrap_or(true)
    {
        let _ = config.set_value("/update/channel", Value::String(desired.to_string()));
    }
    receive_beta
}

pub fn resolve_build_date() -> String {
    if let Some(explicit) = option_env!("TOOLS3000_BUILD_DATE")
        && !explicit.trim().is_empty()
    {
        return explicit.trim().to_string();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Ok(meta) = std::fs::metadata(exe)
        && let Ok(modified) = meta.modified()
        && let Ok(dur) = modified.duration_since(UNIX_EPOCH)
    {
        let secs = dur.as_secs() as i64;
        let buckets = crate::compute_utc_calendar_buckets(secs);
        if !buckets.day.is_empty() {
            return buckets.day;
        }
    }
    "2026".to_string()
}

/// 更新检查执行器注入抽象（DIP，支持真实 WinHTTP 与离线测试桩）。
pub trait UpdateCheckProvider: Send + Sync {
    fn check(&self, force: bool, current: &UpdateStateSnapshot) -> UpdateStateSnapshot;
}

/// 默认离线只读检查桩（未注入外网传输器时安全保持零后台流量）。
pub struct NoopUpdateCheckProvider;

impl UpdateCheckProvider for NoopUpdateCheckProvider {
    fn check(&self, _force: bool, current: &UpdateStateSnapshot) -> UpdateStateSnapshot {
        let mut next = current.clone();
        if next.status == "idle" {
            next.status = "upToDate".to_string();
        }
        next
    }
}

/// 启动期升级更新日志展示决策。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogLaunchDecision {
    pub should_show: bool,
    pub should_persist_current_version: bool,
    pub previous_version: String,
    pub current_version: String,
}

/// 纯函数裁决启动期是否自动弹出离线 What's New。
pub fn evaluate_changelog_on_startup(
    current_version: &str,
    last_seen_version: &str,
    show_changelog_on_update: bool,
) -> ChangelogLaunchDecision {
    let cur = current_version.trim().to_string();
    let prev = last_seen_version.trim().to_string();
    if prev.is_empty() {
        return ChangelogLaunchDecision {
            should_show: false,
            should_persist_current_version: !cur.is_empty(),
            previous_version: String::new(),
            current_version: cur,
        };
    }
    let upgraded = is_newer_strict_release_semver(&cur, &prev);
    ChangelogLaunchDecision {
        should_show: upgraded && show_changelog_on_update,
        should_persist_current_version: upgraded && !show_changelog_on_update,
        previous_version: prev,
        current_version: cur,
    }
}

/// 更新领域服务门面。
pub struct UpdateService {
    config: Arc<ConfigStore>,
    state: Mutex<UpdateStateSnapshot>,
    checker: Mutex<Arc<dyn UpdateCheckProvider>>,
    snapshot_provider: Mutex<Option<PrivacyPingSnapshotProvider>>,
    state_change_handler: Mutex<Option<UpdateStateChangeHandler>>,
}

impl UpdateService {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        let svc = Self {
            config,
            state: Mutex::new(UpdateStateSnapshot::default()),
            checker: Mutex::new(Arc::new(NoopUpdateCheckProvider)),
            snapshot_provider: Mutex::new(None),
            state_change_handler: Mutex::new(None),
        };
        svc.restore_staged_state_from_config();
        svc
    }

    pub fn set_state_change_handler(&self, handler: UpdateStateChangeHandler) {
        let mut guard = match self.state_change_handler.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(handler);
    }

    fn emit_state_changed(&self, snap: &UpdateStateSnapshot) {
        let cb = match self.state_change_handler.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        };
        if let Some(handler) = cb {
            handler(snap);
        }
    }

    /// 启动重启后从 `/update/stagedInstallerPath` 校验并恢复 `readyToInstall` 就绪态。
    pub fn restore_staged_state_from_config(&self) {
        let _ = sync_update_channel_from_config(&self.config);
        let is_portable = detect_is_portable(&self.config);
        let staged = self.config.get_or("/update/stagedInstallerPath", String::new());
        let expected_sha = self.config.get_or("/update/stagedInstallerSha256", String::new());
        let trust_mode = self.config.get_or("/update/stagedInstallerTrustMode", String::new());
        let latest_ver = self.config.get_or("/update/latestVersion", String::new());
        let release_url = self.config.get_or("/update/releaseUrl", String::new());
        let asset_name_cfg = self.config.get_or("/update/assetName", String::new());

        let mut next = UpdateStateSnapshot {
            is_portable,
            ..Default::default()
        };

        let trimmed = staged.trim();
        if !trimmed.is_empty() {
            let p = Path::new(trimmed);
            let sha_ok = p.is_file()
                && (expected_sha.trim().is_empty()
                    || compute_file_sha256_hex(p)
                        .is_ok_and(|actual| actual.eq_ignore_ascii_case(expected_sha.trim())));
            if sha_ok {
                let derived_name = if asset_name_cfg.trim().is_empty() {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string()
                } else {
                    asset_name_cfg
                };
                next.status = "readyToInstall".to_string();
                next.has_update = true;
                next.ready_to_install = true;
                next.progress = 100;
                next.staged_installer_path = trimmed.to_string();
                next.verification_detail = trust_mode;
                next.latest_version = latest_ver;
                next.release_url = release_url;
                next.asset_name = derived_name;
            } else {
                let _ = self.config.set_value("/update/stagedInstallerPath", json!(""));
                let _ = self.config.set_value("/update/stagedInstallerSha256", json!(""));
                let _ = self.config.set_value("/update/stagedInstallerTrustMode", json!(""));
            }
        }
        next.normalize_status();
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = next;
    }

    pub fn set_check_provider(&self, provider: Arc<dyn UpdateCheckProvider>) {
        let mut guard = match self.checker.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = provider;
    }

    /// 注入真实硬件环境与启用模块快照提供器（供 `t3k-app` 对接真实探测，替换默认本地采集）。
    pub fn set_privacy_ping_snapshot_provider(&self, provider: PrivacyPingSnapshotProvider) {
        let mut guard = match self.snapshot_provider.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(provider);
    }

    pub fn state_snapshot(&self) -> UpdateStateSnapshot {
        let mut snap = match self.state.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        };
        snap.normalize_status();
        snap
    }

    pub fn set_state(&self, mut next: UpdateStateSnapshot) {
        next.normalize_status();
        {
            let mut guard = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *guard = next.clone();
        }
        self.emit_state_changed(&next);
    }

    pub fn check_for_updates(&self, force: bool) -> UpdateStateSnapshot {
        let _ = sync_update_channel_from_config(&self.config);
        let current = self.state_snapshot();
        let provider = match self.checker.lock() {
            Ok(g) => Arc::clone(&g),
            Err(p) => Arc::clone(&p.into_inner()),
        };
        let mut next = provider.check(force, &current);
        next.normalize_status();
        self.set_state(next.clone());
        next
    }

    pub fn dismiss_current_update(&self) -> Result<bool, String> {
        let current = self.state_snapshot();
        let latest = if !current.latest_version.trim().is_empty() {
            current.latest_version.clone()
        } else {
            self.config.get_or("/update/latestVersion", String::new())
        };
        if latest.trim().is_empty() {
            return Ok(false);
        }
        let norm = normalize_strict_release_tag(&latest);
        let to_store = if norm.is_empty() { latest } else { norm };
        self.config
            .set_value(CFG_DISMISSED_VERSION, Value::String(to_store.clone()))?;
        let mut next = current;
        next.status = "dismissed".to_string();
        next.has_update = false;
        next.ready_to_install = false;
        next.dismissed = true;
        next.dismissed_version = to_store;
        self.set_state(next);
        Ok(true)
    }

    pub fn evaluate_star_prompt(&self, now_unix: i64) -> StarPromptDecision {
        let state = self.state_snapshot();
        let input = StarPromptPolicyInput {
            now_unix,
            first_seen_unix: self.config.get_or(CFG_FIRST_SEEN_UNIX, 0),
            active_days: self.config.get_or(CFG_STAR_PROMPT_ACTIVE_DAYS, 0),
            core_action_count: self.config.get_or(CFG_STAR_PROMPT_CORE_ACTIONS, 0),
            check_updates_enabled: self.config.get_or(CFG_CHECK_UPDATES, true),
            rollout_halted: state.rollout_halted,
            last_update_error_unix: self.config.get_or(CFG_LAST_UPDATE_ERROR_UNIX, 0),
            last_bug_feedback_unix: self.config.get_or(CFG_LAST_BUG_FEEDBACK_UNIX, 0),
            state: self.config.get_or(CFG_STAR_PROMPT_STATE, String::new()),
            snooze_count: self.config.get_or(CFG_STAR_PROMPT_SNOOZE_COUNT, 0),
            last_snoozed_unix: self.config.get_or(CFG_STAR_PROMPT_LAST_SNOOZED_UNIX, 0),
        };
        evaluate_star_prompt_policy(&input)
    }

    pub fn respond_star_prompt(
        &self,
        action: &str,
        now_unix: i64,
    ) -> Result<StarPromptDecision, String> {
        let current_snooze = self.config.get_or(CFG_STAR_PROMPT_SNOOZE_COUNT, 0);
        let transition = apply_star_prompt_action(action, current_snooze, now_unix)
            .map_err(str::to_string)?;
        self.config
            .set_value(CFG_STAR_PROMPT_STATE, Value::String(transition.next_state))?;
        self.config.set_value(
            CFG_STAR_PROMPT_SNOOZE_COUNT,
            Value::from(transition.next_snooze_count),
        )?;
        self.config.set_value(
            CFG_STAR_PROMPT_LAST_SNOOZED_UNIX,
            Value::from(transition.next_last_snoozed_unix),
        )?;
        Ok(self.evaluate_star_prompt(now_unix))
    }

    pub fn changelog_state(&self) -> ChangelogLaunchDecision {
        let last_seen: String = self.config.get_or(CFG_LAST_SEEN_VERSION, String::new());
        let show_on_update: bool = self.config.get_or(CFG_SHOW_CHANGELOG_ON_UPDATE, true);
        evaluate_changelog_on_startup(CURRENT_APP_VERSION, &last_seen, show_on_update)
    }

    pub fn mark_changelog_seen(&self) -> Result<bool, String> {
        self.config.set_value(
            CFG_LAST_SEEN_VERSION,
            Value::String(CURRENT_APP_VERSION.to_string()),
        )
    }

    pub fn privacy_ping_preview(&self, now_unix: i64) -> Value {
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let provider_opt = match self.snapshot_provider.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        };
        let runtime_snap = match provider_opt {
            Some(provider) => provider(&self.config),
            None => collect_default_runtime_privacy_snapshot(&self.config),
        };
        let ui_lang = self
            .config
            .get_or("/general/language", "zh-CN".to_string());
        let pkg_channel = if self.state_snapshot().is_portable {
            "portable"
        } else {
            "setup"
        };
        let preview = build_privacy_ping_preview(
            &self.config,
            &PrivacyPingPreviewContext {
                now_unix,
                arch,
                os_class: &runtime_snap.os_class,
                ui_lang: &ui_lang,
                os_primary_lang: &runtime_snap.os_primary_lang,
                pkg_channel,
                env_snap: &runtime_snap.env_snap,
                mod_snap: &runtime_snap.mod_snap,
            },
        );
        serde_json::to_value(preview).unwrap_or_else(|_| json!({}))
    }
}

fn collect_default_runtime_privacy_snapshot(config: &ConfigStore) -> PrivacyPingRuntimeSnapshot {
    let mut os_class = "w11".to_string();
    let mut os_primary_lang = "zh-CN".to_string();
    let mut ram_bucket = "16".to_string();
    #[allow(unused_assignments)]
    let mut monitor_bucket = "1".to_string();
    let mut dpi_bucket = "100".to_string();
    let disk_topology = if t3k_system::is_system_drive_rotational() {
        "hdd".to_string()
    } else {
        "ssd".to_string()
    };

    #[cfg(windows)]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;

        let mut loc_buf = [0u16; 85];
        let loc_len = unsafe { GetUserDefaultLocaleName(&mut loc_buf) };
        if loc_len > 1 {
            let s = String::from_utf16_lossy(&loc_buf[..(loc_len as usize - 1)]);
            if !s.trim().is_empty() {
                os_primary_lang = s;
            }
        }

        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        #[repr(C)]
        struct RtlOsVersionInfoW {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
            fn GetModuleHandleW(lp_module_name: *const u16) -> *mut core::ffi::c_void;
            fn GetProcAddress(
                h_module: *mut core::ffi::c_void,
                lp_proc_name: *const u8,
            ) -> *mut core::ffi::c_void;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetSystemMetrics(n_index: i32) -> i32;
        }

        let mut mem = MemoryStatusEx {
            dw_length: core::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 && mem.ull_total_phys > 0 {
            let gb = mem.ull_total_phys / (1024 * 1024 * 1024);
            ram_bucket = if gb <= 8 {
                "le8"
            } else if gb <= 20 {
                "16"
            } else if gb <= 40 {
                "32"
            } else {
                "gt32"
            }
            .to_string();
        }

        let monitors = unsafe { GetSystemMetrics(80) }; // SM_CMONITORS = 80
        monitor_bucket = if monitors >= 3 {
            "3p"
        } else if monitors == 2 {
            "2"
        } else {
            "1"
        }
        .to_string();

        let user32_w: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let h_user32 = unsafe { GetModuleHandleW(user32_w.as_ptr()) };
        if !h_user32.is_null() {
            let p = unsafe { GetProcAddress(h_user32, c"GetDpiForSystem".as_ptr() as *const u8) };
            if !p.is_null() {
                let get_dpi: unsafe extern "system" fn() -> u32 = unsafe { core::mem::transmute(p) };
                let dpi = unsafe { get_dpi() };
                let scale = ((dpi as u64) * 100 + 48) / 96;
                dpi_bucket = if scale >= 175 {
                    "175p"
                } else if scale >= 120 {
                    "125_150"
                } else {
                    "100"
                }
                .to_string();
            }
        }

        let ntdll_w: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        let h_ntdll = unsafe { GetModuleHandleW(ntdll_w.as_ptr()) };
        if !h_ntdll.is_null() {
            let p = unsafe { GetProcAddress(h_ntdll, c"RtlGetVersion".as_ptr() as *const u8) };
            if !p.is_null() {
                let rtl_ver: unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32 =
                    unsafe { core::mem::transmute(p) };
                let mut vi = RtlOsVersionInfoW {
                    dw_os_version_info_size: core::mem::size_of::<RtlOsVersionInfoW>() as u32,
                    dw_major_version: 0,
                    dw_minor_version: 0,
                    dw_build_number: 0,
                    dw_platform_id: 0,
                    sz_csd_version: [0u16; 128],
                };
                if unsafe { rtl_ver(&mut vi) } == 0 {
                    os_class = if vi.dw_major_version >= 10 && vi.dw_build_number >= 22000 {
                        "w11".to_string()
                    } else {
                        "w10".to_string()
                    };
                }
            }
        }
    }

    let mut enabled_codes = Vec::new();
    let module_checks: &[(&str, &str, bool)] = &[
        ("/gesture/enabled", "gesture", true),
        ("/search/enabled", "search", true),
        ("/clipboard/enabled", "clipboard", true),
        ("/capture/enabled", "capture", true),
        ("/ocr/enabled", "ocr", true),
        ("/translate/enabled", "translate", true),
        ("/dialog/enabled", "dialog", true),
        ("/quickLook/enabled", "quicklook", true),
        ("/keyboardRemapper/enabled", "kbd_remap", false),
        ("/mouseRemapper/enabled", "mouse_remap", false),
        ("/textExpander/enabled", "text_expander", false),
        ("/spotlight/enabled", "spotlight", false),
        ("/keycast/enabled", "keycast", false),
    ];
    for &(ptr, code, def_on) in module_checks {
        if config.get_or(ptr, def_on) {
            enabled_codes.push(code.to_string());
        }
    }

    let ocr_backend = config.get_or("/ocr/engineBackend", "none".to_string());
    let index_scale = if config.get_or("/search/enabled", true) {
        "lt500k".to_string()
    } else {
        "off".to_string()
    };

    PrivacyPingRuntimeSnapshot {
        os_class,
        os_primary_lang,
        env_snap: EnvInsightSnapshot {
            disk_topology,
            monitor_bucket,
            dpi_bucket,
            ram_bucket,
            theme: config.get_or("/general/theme", "system".to_string()),
            elevated: false,
        },
        mod_snap: ModInsightSnapshot {
            enabled_module_codes: enabled_codes,
            ocr_backend,
            index_scale,
            ..ModInsightSnapshot::default()
        },
    }
}

fn format_star_prompt_flat_json(decision: &StarPromptDecision) -> Value {
    json!({
        "success": true,
        "shouldShowBanner": decision.should_show_banner,
        "eligibleByUsage": decision.eligible_by_usage,
        "installedDays": decision.installed_days,
        "activeDays": decision.active_days,
        "coreActionCount": decision.core_action_count,
        "canSnoozeAgain": decision.can_snooze_again,
        "state": decision.normalized_state,
        "suppressionReason": decision.suppression_reason,
        "repoUrl": STAR_PROMPT_GITHUB_REPO_URL,
        "decision": decision,
    })
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`，零冷启动重负载）。
pub struct UpdateFeatureModule {
    service: Arc<UpdateService>,
}

impl UpdateFeatureModule {
    pub fn new(service: Arc<UpdateService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Arc<UpdateService> {
        &self.service
    }
}

impl FeatureModule for UpdateFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: UPDATE_MODULE_ID.to_string(),
            i18n_namespace: "update".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/update".to_string(),
                schema_version: 1,
                defaults: json!({
                    "dismissedVersion": "",
                    "rolloutSeed": "",
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::CrossArchAndPowerLifecycle,
                CompatDimension::EnterpriseProxyAndWinHttpCerts,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = UPDATE_MODULE_ID;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getVersion", move |_req| {
            let receive_beta = sync_update_channel_from_config(&svc.config);
            let is_portable = detect_is_portable(&svc.config);
            Ok(json!({
                "version": CURRENT_APP_VERSION,
                "isPreRelease": is_strict_prerelease_semver(CURRENT_APP_VERSION),
                "isPortable": is_portable,
                "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
                "channel": if receive_beta { "beta" } else { "stable" },
                "receiveBetaUpdates": receive_beta,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getUpdateState", move |_req| {
            let _ = sync_update_channel_from_config(&svc.config);
            let mut snap = svc.state_snapshot();
            snap.is_portable = detect_is_portable(&svc.config);
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.checkForUpdates", move |req| {
            let resume = req
                .payload
                .get("resume")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let automatic = req
                .payload
                .get("automatic")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let force = if resume {
                true
            } else {
                req.payload
                    .get("force")
                    .and_then(Value::as_bool)
                    .unwrap_or(!automatic)
            };
            let snap = svc.check_for_updates(force);
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.dismissUpdate", move |_req| {
            let changed = svc
                .dismiss_current_update()
                .map_err(|e| RpcError::new("CONFIG_ERROR", e))?;
            let snap = svc.state_snapshot();
            Ok(json!({
                "success": true,
                "dismissed": changed,
                "dismissedVersion": snap.dismissed_version,
                "state": snap,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getChangelogState", move |_req| {
            let decision = svc.changelog_state();
            serde_json::to_value(decision)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.markChangelogSeen", move |_req| {
            let changed = svc
                .mark_changelog_seen()
                .map_err(|e| RpcError::new("CONFIG_ERROR", e))?;
            Ok(json!({ "success": true, "persisted": changed }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getStarPromptState", move |req| {
            let now = req
                .payload
                .get("nowUnix")
                .and_then(Value::as_i64)
                .unwrap_or_else(unix_now);
            let decision = svc.evaluate_star_prompt(now);
            Ok(format_star_prompt_flat_json(&decision))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.respondStarPrompt", move |req| {
            let action = req
                .payload
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing action"))?;
            let now = req
                .payload
                .get("nowUnix")
                .and_then(Value::as_i64)
                .unwrap_or_else(unix_now);
            let decision = svc
                .respond_star_prompt(action, now)
                .map_err(|e| RpcError::new("INVALID_ACTION", e))?;
            Ok(format_star_prompt_flat_json(&decision))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getPrivacyPingPreview", move |req| {
            let now = req
                .payload
                .get("nowUnix")
                .and_then(Value::as_i64)
                .unwrap_or_else(unix_now);
            Ok(svc.privacy_ping_preview(now))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getSystemInfo", move |_req| {
            let receive_beta = sync_update_channel_from_config(&svc.config);
            let is_portable = detect_is_portable(&svc.config);
            Ok(json!({
                "appVersion": CURRENT_APP_VERSION,
                "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
                "isPortable": is_portable,
                "isPortableMode": is_portable,
                "buildDate": resolve_build_date(),
                "channel": if receive_beta { "beta" } else { "stable" },
                "receiveBetaUpdates": receive_beta,
                "checkUpdates": svc.config.get_or(CFG_CHECK_UPDATES, true),
                "anonymousUpdatePing": svc.config.get_or(CFG_ANONYMOUS_UPDATE_PING, true),
            }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-update 模块已按需惰性激活");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_state_snapshot_serializes_beta_downgrade_fields_and_syncs_prerelease() {
        let mut snap = UpdateStateSnapshot {
            current_version: "1.8.0-beta.2".to_string(),
            stable_latest_version: "v1.7.26".to_string(),
            stable_release_url:
                "https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26".to_string(),
            status: "upToDate".to_string(),
            ..Default::default()
        };
        snap.normalize_status();
        assert!(snap.current_is_pre_release);

        let json_val = serde_json::to_value(&snap).expect("serialize UpdateStateSnapshot");
        assert_eq!(json_val["currentIsPreRelease"], json!(true));
        assert_eq!(json_val["stableLatestVersion"], json!("v1.7.26"));
        assert_eq!(
            json_val["stableReleaseUrl"],
            json!("https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.26")
        );

        let mut stable_snap = UpdateStateSnapshot {
            current_version: "1.7.26".to_string(),
            ..Default::default()
        };
        stable_snap.normalize_status();
        assert!(!stable_snap.current_is_pre_release);
    }

    #[test]
    fn restores_ready_to_install_on_restart_and_dismisses_in_memory_and_syncs_beta_and_sysinfo() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_update_mod_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let pkg = tmp.join("Tools3000-Setup-1.8.0.exe");
        let payload = b"MZ_STAGED_UPDATE_TEST";
        std::fs::write(&pkg, payload).unwrap();
        let sha = compute_file_sha256_hex(&pkg).unwrap();

        let cfg = Arc::new(ConfigStore::new());
        cfg.set_value("/update/stagedInstallerPath", json!(pkg.display().to_string())).unwrap();
        cfg.set_value("/update/stagedInstallerSha256", json!(sha)).unwrap();
        cfg.set_value("/update/stagedInstallerTrustMode", json!("ed25519_verified")).unwrap();
        cfg.set_value("/update/latestVersion", json!("v1.8.0")).unwrap();
        cfg.set_value("/general/receiveBetaUpdates", json!(true)).unwrap();
        cfg.set_value("/general/isPortable", json!(true)).unwrap();

        let svc = Arc::new(UpdateService::new(Arc::clone(&cfg)));
        let snap = svc.state_snapshot();
        assert_eq!(snap.status, "readyToInstall");
        assert!(snap.ready_to_install);
        assert!(snap.has_update);
        assert_eq!(snap.latest_version, "v1.8.0");
        assert_eq!(cfg.get_or("/update/channel", String::new()), "beta");

        let mod_upd = UpdateFeatureModule::new(Arc::clone(&svc));
        let mut router = RpcRouter::new();
        mod_upd.register_rpc(&mut router).unwrap();

        let sys_resp = router.dispatch(&t3k_extension_sdk::RpcRequest {
            method: "app.getSystemInfo".to_string(),
            trace_id: "u-sys-1".to_string(),
            payload: json!({}),
        });
        assert!(sys_resp.ok);
        let sys_data = sys_resp.data.unwrap();
        assert_eq!(sys_data["isPortable"], json!(true));
        assert!(!sys_data["buildDate"].as_str().unwrap_or("").is_empty());

        let dis_resp = router.dispatch(&t3k_extension_sdk::RpcRequest {
            method: "app.dismissUpdate".to_string(),
            trace_id: "u-dis-1".to_string(),
            payload: json!({}),
        });
        assert!(dis_resp.ok);
        let dis_data = dis_resp.data.unwrap();
        assert_eq!(dis_data["dismissed"], json!(true));
        let after = svc.state_snapshot();
        assert_eq!(after.status, "dismissed");
        assert!(after.dismissed);
        assert!(!after.has_update);
        assert!(!after.ready_to_install);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
