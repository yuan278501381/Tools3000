//! 自动深浅色主题调度器运行期与 RPC 闭环 (`auto_theme_ops.rs`)。
//!
//! 1:1 对齐 `main:src/core/utils/AutoThemeScheduler.cpp`：
//! 1. 统一读写 `/general/autoTheme/*`（兼容旧扁平 `/general/autoThemeEnabled` 等只读迁移）；
//! 2. 接入 `t3k_system::auto_theme` 四元快照捕获/无损还原（含 Win11 `ColorPrevalence` 彩色任务栏保护）与 `TOOLS3000_AUTO_THEME_DRY_RUN`；
//! 3. 直接调用 Win32 `advapi32` 注册表 API 替代 `reg.exe` 子进程，广播 `WM_SETTINGCHANGE("ImmersiveColorSet")` + `SendNotifyMessageW` + `WM_THEMECHANGED`；
//! 4. 完整支持 `confirmSystemRegistry` / `scope` / `dryRun` / `deferInFullscreen` 及全部前端状态字段。

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::RpcError;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::auto_theme::{
    AutoThemeConfig, AutoThemeLocalDateTime, AutoThemeMode, AutoThemePreEnableSnapshot,
    AutoThemeScheduleEvaluation, AutoThemeScope, SystemThemeProbe, compute_theme_restore_plan,
    evaluate_auto_theme_schedule, find_auto_theme_city_preset, format_auto_theme_hh_mm,
    is_auto_theme_dry_run_env_enabled, parse_auto_theme_hh_mm, probe_windows_personalize_theme,
};

use crate::composition::HostCompositionRoot;

const CFG_AUTO_THEME_ROOT: &str = "/general/autoTheme";
const CFG_AUTO_THEME_SNAPSHOT: &str = "/general/autoTheme/preEnableSnapshot";

#[derive(Debug, Default)]
struct AutoThemeRuntimeState {
    deferred_by_fullscreen: bool,
    last_applied_dark: Option<bool>,
}

fn runtime_state() -> &'static Mutex<AutoThemeRuntimeState> {
    static STATE: OnceLock<Mutex<AutoThemeRuntimeState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(AutoThemeRuntimeState::default()))
}

fn current_local_hms_and_date() -> AutoThemeLocalDateTime {
    let local = crate::input_exec::current_local_datetime();
    let tz_offset_minutes = query_local_tz_offset_minutes();
    AutoThemeLocalDateTime {
        year: local.year.max(1970),
        month: local.month.clamp(1, 12),
        day: local.day.clamp(1, 31),
        hour: local.hour.min(23),
        minute: local.minute.min(59),
        tz_offset_minutes,
    }
}

fn query_local_tz_offset_minutes() -> i32 {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTimeBias {
            _fields: [u16; 8],
        }
        #[repr(C)]
        struct TimeZoneInformation {
            bias: i32,
            standard_name: [u16; 32],
            standard_date: SystemTimeBias,
            standard_bias: i32,
            daylight_name: [u16; 32],
            daylight_date: SystemTimeBias,
            daylight_bias: i32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetTimeZoneInformation(lp_tzi: *mut TimeZoneInformation) -> u32;
        }
        let mut tzi = TimeZoneInformation {
            bias: 0,
            standard_name: [0; 32],
            standard_date: SystemTimeBias { _fields: [0; 8] },
            standard_bias: 0,
            daylight_name: [0; 32],
            daylight_date: SystemTimeBias { _fields: [0; 8] },
            daylight_bias: 0,
        };
        let state = unsafe { GetTimeZoneInformation(&mut tzi) };
        let effective_bias = match state {
            2 => tzi.bias.saturating_add(tzi.daylight_bias),
            1 => tzi.bias.saturating_add(tzi.standard_bias),
            _ => tzi.bias,
        };
        (-effective_bias).clamp(-720, 840)
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// 检测当前是否存在全屏独占应用（仅用于 `deferInFullscreen` 延迟判断）。
fn is_fullscreen_exclusive_active() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SHQueryUserNotificationState(pquns: *mut i32) -> i32;
        }
        // QUNS_BUSY=2, QUNS_RUNNING_D3D_FULL_SCREEN=3, QUNS_PRESENTATION_MODE=4
        let mut state: i32 = 0;
        if unsafe { SHQueryUserNotificationState(&mut state) } == 0 {
            return matches!(state, 2..=4);
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 从 `ConfigStore` 读取统一 `/general/autoTheme/*`（兼容旧扁平 `/general/autoThemeEnabled` 等只读回退）。
pub(crate) fn load_auto_theme_config(cfg: &ConfigStore) -> AutoThemeConfig {
    let read_val = |nested: &str, legacy_flat: &str| {
        cfg.get_value(nested).or_else(|| cfg.get_value(legacy_flat))
    };
    let mut c = AutoThemeConfig::default();
    if let Some(v) =
        read_val("/general/autoTheme/enabled", "/general/autoThemeEnabled").and_then(|v| v.as_bool())
    {
        c.enabled = v;
    }
    if let Some(s) = read_val("/general/autoTheme/mode", "/general/autoThemeMode")
        .and_then(|v| v.as_str().map(str::to_string))
        && let Some(m) = AutoThemeMode::parse(&s)
    {
        c.mode = m;
    }
    if let Some(s) = read_val("/general/autoTheme/scope", "/general/autoThemeScope")
        .and_then(|v| v.as_str().map(str::to_string))
        && let Some(sc) = AutoThemeScope::parse(&s)
    {
        c.scope = sc;
    }
    if let Some(s) = read_val("/general/autoTheme/lightTime", "/general/autoThemeLightTime")
        .and_then(|v| v.as_str().map(str::to_string))
        && let Some(min) = parse_auto_theme_hh_mm(&s)
    {
        c.light_time = format_auto_theme_hh_mm(min);
    }
    if let Some(s) = read_val("/general/autoTheme/darkTime", "/general/autoThemeDarkTime")
        .and_then(|v| v.as_str().map(str::to_string))
        && let Some(min) = parse_auto_theme_hh_mm(&s)
    {
        c.dark_time = format_auto_theme_hh_mm(min);
    }
    if let Some(s) = read_val("/general/autoTheme/cityId", "/general/autoThemeCityId")
        .and_then(|v| v.as_str().map(str::to_string))
    {
        c.city_id = s;
    }
    if let Some(v) = read_val("/general/autoTheme/latitude", "/general/autoThemeLatitude")
        .and_then(|v| v.as_f64())
        && v.is_finite()
        && (-90.0..=90.0).contains(&v)
    {
        c.latitude = v;
    }
    if let Some(v) = read_val("/general/autoTheme/longitude", "/general/autoThemeLongitude")
        .and_then(|v| v.as_f64())
        && v.is_finite()
        && (-180.0..=180.0).contains(&v)
    {
        c.longitude = v;
    }
    if let Some(v) = read_val(
        "/general/autoTheme/sunriseOffsetMin",
        "/general/autoThemeSunriseOffsetMin",
    )
    .and_then(|v| v.as_i64())
    {
        c.sunrise_offset_min = (v as i32).clamp(-120, 120);
    }
    if let Some(v) = read_val(
        "/general/autoTheme/sunsetOffsetMin",
        "/general/autoThemeSunsetOffsetMin",
    )
    .and_then(|v| v.as_i64())
    {
        c.sunset_offset_min = (v as i32).clamp(-120, 120);
    }
    if let Some(b) = read_val(
        "/general/autoTheme/deferInFullscreen",
        "/general/autoThemeDeferInFullscreen",
    )
    .and_then(|v| v.as_bool())
    {
        c.defer_in_fullscreen = b;
    }
    if let Some(b) = read_val(
        "/general/autoTheme/systemRegistryConfirmed",
        "/general/autoThemeSystemRegistryConfirmed",
    )
    .and_then(|v| v.as_bool())
    {
        c.system_registry_confirmed = b;
    }
    c
}

fn load_pre_enable_snapshot(cfg: &ConfigStore) -> AutoThemePreEnableSnapshot {
    cfg.get_value(CFG_AUTO_THEME_SNAPSHOT)
        .and_then(|v| serde_json::from_value::<AutoThemePreEnableSnapshot>(v).ok())
        .unwrap_or_default()
}

fn persist_pre_enable_snapshot(cfg: &ConfigStore, snap: &AutoThemePreEnableSnapshot) {
    if let Ok(val) = serde_json::to_value(snap) {
        let _ = cfg.set_value(CFG_AUTO_THEME_SNAPSHOT, val);
    }
}

fn clear_pre_enable_snapshot(cfg: &ConfigStore) {
    let _ = cfg.set_value(CFG_AUTO_THEME_SNAPSHOT, Value::Null);
}

fn capture_current_theme_snapshot(cfg: &ConfigStore) -> AutoThemePreEnableSnapshot {
    let probe = probe_windows_personalize_theme();
    let app_theme = cfg
        .get_value("/general/theme")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "system".to_string());
    AutoThemePreEnableSnapshot {
        valid: true,
        system_light: probe.system_light,
        apps_light: probe.apps_light,
        color_prevalence: probe.color_prevalence,
        tools3000_theme: app_theme,
        last_written_system_light: None,
        last_written_apps_light: None,
        last_written_color_prevalence: None,
        last_written_tools3000_theme: None,
    }
}

/// 直接调用 Win32 `advapi32` 注册表 API 写入 `HKCU\...\Themes\Personalize` 并广播 `WM_SETTINGCHANGE` + `SendNotifyMessageW` + `WM_THEMECHANGED`。
fn write_personalize_registry_and_broadcast(
    set_system_light: Option<bool>,
    set_apps_light: Option<bool>,
    set_color_prevalence: Option<bool>,
    broadcast: bool,
) -> bool {
    if set_system_light.is_none() && set_apps_light.is_none() && set_color_prevalence.is_none() {
        return true;
    }
    if is_auto_theme_dry_run_env_enabled() {
        return true;
    }
    #[cfg(windows)]
    {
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
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SendMessageTimeoutW(
                hwnd: isize,
                msg: u32,
                wparam: usize,
                lparam: isize,
                flags: u32,
                timeout: u32,
                res: *mut usize,
            ) -> isize;
            fn SendNotifyMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        }

        const HKEY_CURRENT_USER: isize = -2147483647;
        const KEY_SET_VALUE: u32 = 0x0002;
        const REG_DWORD: u32 = 4;
        const HWND_BROADCAST: isize = 0xFFFF;
        const WM_SETTINGCHANGE: u32 = 0x001A;
        const WM_THEMECHANGED: u32 = 0x031A;
        const SMTO_NORMAL: u32 = 0x0000;
        const SMTO_ABORTIFHUNG: u32 = 0x0002;

        let to_w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let subkey_w = to_w(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let mut hkey: *mut c_void = std::ptr::null_mut();
        let open_rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER as *mut c_void,
                subkey_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if open_rc != 0 || hkey.is_null() {
            t3k_warn!("[WARN] AutoTheme 打开 Personalize 注册表键失败: rc={open_rc}");
            return false;
        }

        let mut ok = true;
        let write_dword = |name: &str, flag: bool| -> bool {
            let name_w = to_w(name);
            let dw = u32::from(flag).to_le_bytes();
            let rc = unsafe { RegSetValueExW(hkey, name_w.as_ptr(), 0, REG_DWORD, dw.as_ptr(), 4) };
            if rc != 0 {
                t3k_warn!("[WARN] AutoTheme 写入注册表值 '{name}' 失败: rc={rc}");
                false
            } else {
                true
            }
        };

        if let Some(v) = set_system_light {
            ok &= write_dword("SystemUsesLightTheme", v);
        }
        if let Some(v) = set_apps_light {
            ok &= write_dword("AppsUseLightTheme", v);
        }
        if let Some(v) = set_color_prevalence {
            ok &= write_dword("ColorPrevalence", v);
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if ok && broadcast {
            let wide = to_w("ImmersiveColorSet");
            let mut res1 = 0usize;
            let mut res2 = 0usize;
            unsafe {
                let _ = SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    wide.as_ptr() as isize,
                    SMTO_ABORTIFHUNG | SMTO_NORMAL,
                    1500,
                    &mut res1,
                );
                let _ = SendNotifyMessageW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    wide.as_ptr() as isize,
                );
                let _ = SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_THEMECHANGED,
                    0,
                    0,
                    SMTO_ABORTIFHUNG | SMTO_NORMAL,
                    1500,
                    &mut res2,
                );
            }
        }
        ok
    }
    #[cfg(not(windows))]
    {
        let _ = (set_system_light, set_apps_light, set_color_prevalence, broadcast);
        false
    }
}

struct ApplyOutcome {
    config: AutoThemeConfig,
    evaluation: AutoThemeScheduleEvaluation,
    probe: SystemThemeProbe,
    has_pre_enable_snapshot: bool,
    deferred_by_fullscreen: bool,
    last_applied_dark: Option<bool>,
    applied: bool,
    changed: bool,
    dry_run: bool,
    system_registry_applied: bool,
}

fn build_state_json(res: &ApplyOutcome, include_apply_flags: bool) -> Value {
    let desired_theme = if res.evaluation.effective_desired_dark {
        "dark"
    } else {
        "light"
    };
    let mut out = json!({
        "success": true,
        "enabled": res.config.enabled,
        "mode": res.config.mode.as_str(),
        "lightTime": res.config.light_time,
        "darkTime": res.config.dark_time,
        "cityId": res.config.city_id,
        "latitude": res.config.latitude,
        "longitude": res.config.longitude,
        "sunriseOffsetMin": res.config.sunrise_offset_min,
        "sunsetOffsetMin": res.config.sunset_offset_min,
        "scope": res.config.scope.as_str(),
        "deferInFullscreen": res.config.defer_in_fullscreen,
        "systemRegistryConfirmed": res.config.system_registry_confirmed,
        "desiredDark": res.evaluation.effective_desired_dark,
        "effectiveDesiredDark": res.evaluation.effective_desired_dark,
        "theme": desired_theme,
        "todaySunrise": res.evaluation.today_sunrise,
        "todaySunset": res.evaluation.today_sunset,
        "effectiveLightTime": res.evaluation.effective_light_time,
        "effectiveDarkTime": res.evaluation.effective_dark_time,
        "lightMinute": res.evaluation.effective_light_minute,
        "darkMinute": res.evaluation.effective_dark_minute,
        "polarDayOrNight": res.evaluation.polar_day_or_night,
        "polarState": res.evaluation.polar_state.as_str(),
        "deferredByFullscreen": res.deferred_by_fullscreen,
        "lastAppliedDark": res.last_applied_dark,
        "currentSystemAppsLight": res.probe.apps_light,
        "currentSystemShellLight": res.probe.system_light,
        "currentSystemColorPrevalence": res.probe.color_prevalence,
        "hasPreEnableSnapshot": res.has_pre_enable_snapshot,
    });
    if include_apply_flags && let Some(obj) = out.as_object_mut() {
        obj.insert("applied".to_string(), json!(res.applied));
        obj.insert("changed".to_string(), json!(res.changed));
        obj.insert("dryRun".to_string(), json!(res.dry_run));
        obj.insert(
            "systemRegistryApplied".to_string(),
            json!(res.system_registry_applied),
        );
    }
    out
}

fn evaluate_and_apply(
    cfg: &ConfigStore,
    coord: &crate::runtime_wiring::P1RuntimeCoordinator,
    force_apply: bool,
    dry_run_param: bool,
    respect_fullscreen: bool,
) -> ApplyOutcome {
    let at_cfg = load_auto_theme_config(cfg);
    let dt = current_local_hms_and_date();
    let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
    let effective_dry_run = dry_run_param || is_auto_theme_dry_run_env_enabled();
    let desired_dark = eval.effective_desired_dark;
    let desired_light = !desired_dark;
    let desired_theme = if desired_dark { "dark" } else { "light" };

    if respect_fullscreen && at_cfg.defer_in_fullscreen && is_fullscreen_exclusive_active() {
        let mut rt = runtime_state().lock().unwrap_or_else(|p| p.into_inner());
        rt.deferred_by_fullscreen = true;
        let last_dark = rt.last_applied_dark;
        drop(rt);
        return ApplyOutcome {
            config: at_cfg,
            evaluation: eval,
            probe: probe_windows_personalize_theme(),
            has_pre_enable_snapshot: load_pre_enable_snapshot(cfg).valid,
            deferred_by_fullscreen: true,
            last_applied_dark: last_dark,
            applied: false,
            changed: false,
            dry_run: effective_dry_run,
            system_registry_applied: false,
        };
    }

    let cur_theme = cfg
        .get_value("/general/theme")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "system".to_string());
    let before_probe = probe_windows_personalize_theme();

    let mut applied = false;
    let mut changed = false;
    let mut sys_reg_written = false;

    if !effective_dry_run {
        let mut snap = load_pre_enable_snapshot(cfg);
        let mut snap_dirty = false;

        if cur_theme != desired_theme || force_apply {
            let _ = cfg.set_value("/general/theme", json!(desired_theme));
            if cur_theme != desired_theme {
                changed = true;
            }
            if snap.valid {
                snap.last_written_tools3000_theme = Some(desired_theme.to_string());
                snap_dirty = true;
            }
            applied = true;
        }

        if at_cfg.scope.writes_windows_registry() && at_cfg.system_registry_confirmed {
            let want_apps = Some(desired_light);
            let want_sys = if at_cfg.scope == AutoThemeScope::SystemAndApps {
                Some(desired_light)
            } else {
                None
            };
            // Win11 暗坑防御：从浅色恢复深色任务栏时若原始快照有 ColorPrevalence=true 则显式补回
            let want_prev = if want_sys == Some(false) && snap.valid && snap.color_prevalence == Some(true) {
                Some(true)
            } else {
                None
            };
            let need_reg = force_apply
                || want_apps != before_probe.apps_light
                || (want_sys.is_some() && want_sys != before_probe.system_light)
                || (want_prev.is_some() && want_prev != before_probe.color_prevalence);
            if need_reg {
                let write_ok =
                    write_personalize_registry_and_broadcast(want_sys, want_apps, want_prev, true);
                if write_ok {
                    sys_reg_written = true;
                    applied = true;
                    changed = true;
                    if snap.valid {
                        if want_apps.is_some() {
                            snap.last_written_apps_light = want_apps;
                        }
                        if want_sys.is_some() {
                            snap.last_written_system_light = want_sys;
                        }
                        if want_prev.is_some() {
                            snap.last_written_color_prevalence = want_prev;
                        }
                        snap_dirty = true;
                    }
                }
            }
        }

        if snap_dirty {
            persist_pre_enable_snapshot(cfg, &snap);
        }

        if applied {
            coord.publish_visual_snapshot_and_broadcast();
        }
        let mut rt = runtime_state().lock().unwrap_or_else(|p| p.into_inner());
        rt.deferred_by_fullscreen = false;
        rt.last_applied_dark = Some(desired_dark);
    }

    let (deferred_by_fullscreen, last_applied_dark) = {
        let rt = runtime_state().lock().unwrap_or_else(|p| p.into_inner());
        (rt.deferred_by_fullscreen, rt.last_applied_dark)
    };
    ApplyOutcome {
        config: at_cfg,
        evaluation: eval,
        probe: probe_windows_personalize_theme(),
        has_pre_enable_snapshot: load_pre_enable_snapshot(cfg).valid,
        deferred_by_fullscreen,
        last_applied_dark,
        applied,
        changed,
        dry_run: effective_dry_run,
        system_registry_applied: sys_reg_written,
    }
}

/// 低频自动日夜主题定时评估器（每 30 秒检查一次；录屏中与 `deferInFullscreen` 全屏独占时静默避让）。
pub(crate) fn poll_auto_theme_schedule_tick(coord: &crate::runtime_wiring::P1RuntimeCoordinator) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST_AUTO_THEME_POLL_MS: AtomicU64 = AtomicU64::new(0);
    let now = crate::runtime_wiring::monotonic_ms();
    let prev = LAST_AUTO_THEME_POLL_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < 30_000 {
        return;
    }
    LAST_AUTO_THEME_POLL_MS.store(now, Ordering::Relaxed);
    if coord
        .arbitrator()
        .is_silenced(t3k_hooks::input_context_bits::RECORDING)
    {
        return;
    }
    let at_cfg = load_auto_theme_config(coord.config_store());
    if !at_cfg.enabled {
        return;
    }
    let _ = evaluate_and_apply(coord.config_store(), coord, false, false, true);
}

/// 注册 `general.{getAutoThemeState, updateAutoThemeSettings, applyAutoThemeNow}` 完整路由。
pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let cfg_state = root.config();
    root.register_host_fn("general.getAutoThemeState", move |_req| {
        let at_cfg = load_auto_theme_config(&cfg_state);
        let dt = current_local_hms_and_date();
        let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
        let (deferred, last_dark) = {
            let rt = runtime_state().lock().unwrap_or_else(|p| p.into_inner());
            (rt.deferred_by_fullscreen, rt.last_applied_dark)
        };
        let snap = ApplyOutcome {
            config: at_cfg,
            evaluation: eval,
            probe: probe_windows_personalize_theme(),
            has_pre_enable_snapshot: load_pre_enable_snapshot(&cfg_state).valid,
            deferred_by_fullscreen: deferred,
            last_applied_dark: last_dark,
            applied: false,
            changed: false,
            dry_run: is_auto_theme_dry_run_env_enabled(),
            system_registry_applied: false,
        };
        Ok(build_state_json(&snap, false))
    })?;

    let cfg_apply = root.config();
    let coord_apply = root.coordinator();
    let comp_apply = root.compliance();
    let sync_apply = root.domain_sync();
    root.register_host_fn("general.applyAutoThemeNow", move |req| {
        if let Err(err) = comp_apply.check_write_pointer("/general/theme") {
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        if let Err(err) = comp_apply.check_write_pointer(CFG_AUTO_THEME_ROOT) {
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        let dry_run = req
            .payload
            .get("dryRun")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || is_auto_theme_dry_run_env_enabled();
        let confirm_system_registry = req
            .payload
            .get("confirmSystemRegistry")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let requested_scope = req
            .payload
            .get("scope")
            .or_else(|| req.payload.get("autoThemeScope"))
            .and_then(Value::as_str)
            .and_then(AutoThemeScope::parse);

        let prev = load_auto_theme_config(&cfg_apply);
        let effective_scope = requested_scope.unwrap_or(prev.scope);
        if effective_scope.writes_windows_registry()
            && !prev.system_registry_confirmed
            && !confirm_system_registry
            && !dry_run
        {
            t3k_warn!(
                "[WARN] AutoTheme applyNow 拦截未确认的系统注册表写入请求: scope={}",
                effective_scope.as_str()
            );
            let dt = current_local_hms_and_date();
            let eval = evaluate_auto_theme_schedule(&prev, &dt);
            let snap = ApplyOutcome {
                config: prev,
                evaluation: eval,
                probe: probe_windows_personalize_theme(),
                has_pre_enable_snapshot: load_pre_enable_snapshot(&cfg_apply).valid,
                deferred_by_fullscreen: false,
                last_applied_dark: None,
                applied: false,
                changed: false,
                dry_run,
                system_registry_applied: false,
            };
            let mut out = build_state_json(&snap, false);
            if let Some(obj) = out.as_object_mut() {
                obj.insert("success".to_string(), json!(false));
                obj.insert("requiresRegistryConfirmation".to_string(), json!(true));
                obj.insert(
                    "error".to_string(),
                    json!("system_registry_confirmation_required"),
                );
                obj.insert("requestedScope".to_string(), json!(effective_scope.as_str()));
            }
            return Ok(out);
        }

        let mut cfg_touched = false;
        if let Some(sc) = requested_scope {
            let _ = cfg_apply.set_value("/general/autoTheme/scope", json!(sc.as_str()));
            cfg_touched = true;
        }
        if confirm_system_registry {
            if !dry_run && !load_pre_enable_snapshot(&cfg_apply).valid {
                let snap = capture_current_theme_snapshot(&cfg_apply);
                persist_pre_enable_snapshot(&cfg_apply, &snap);
            }
            let _ = cfg_apply.set_value("/general/autoTheme/systemRegistryConfirmed", json!(true));
            cfg_touched = true;
        }
        if cfg_touched {
            sync_apply.on_config_key_changed(CFG_AUTO_THEME_ROOT);
        }

        let res = evaluate_and_apply(&cfg_apply, &coord_apply, true, dry_run, false);
        if !dry_run && (res.applied || cfg_touched) {
            sync_apply.on_config_key_changed("/general/theme");
            sync_apply.flush_pending();
        } else if cfg_touched {
            sync_apply.flush_pending();
        }
        Ok(build_state_json(&res, true))
    })?;

    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let comp_upd = root.compliance();
    let coord_upd = root.coordinator();
    root.register_host_fn("general.updateAutoThemeSettings", move |req| {
        let Some(params) = req.payload.as_object() else {
            return Ok(json!({ "success": false, "error": "invalid autoTheme settings payload" }));
        };
        if let Err(err) = comp_upd.check_write_pointer(CFG_AUTO_THEME_ROOT) {
            comp_upd.record_audit("general.updateAutoThemeSettings", CFG_AUTO_THEME_ROOT, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }

        let prev = load_auto_theme_config(&cfg_upd);
        let was_enabled = prev.enabled;
        let mut next = prev.clone();
        let dry_run = params
            .get("dryRun")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let effective_dry_run = dry_run || is_auto_theme_dry_run_env_enabled();
        let confirm_system_registry = params
            .get("confirmSystemRegistry")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if let Some(v) = params
            .get("enabled")
            .or_else(|| params.get("autoThemeEnabled"))
            .and_then(Value::as_bool)
        {
            next.enabled = v;
        }
        if let Some(s) = params
            .get("mode")
            .or_else(|| params.get("autoThemeMode"))
            .and_then(Value::as_str)
            && let Some(m) = AutoThemeMode::parse(s)
        {
            next.mode = m;
        }
        if let Some(s) = params
            .get("scope")
            .or_else(|| params.get("autoThemeScope"))
            .and_then(Value::as_str)
            && let Some(sc) = AutoThemeScope::parse(s)
        {
            next.scope = sc;
        }
        if let Some(s) = params
            .get("lightTime")
            .or_else(|| params.get("autoThemeLightTime"))
            .and_then(Value::as_str)
            && let Some(min) = parse_auto_theme_hh_mm(s)
        {
            next.light_time = format_auto_theme_hh_mm(min);
        }
        if let Some(s) = params
            .get("darkTime")
            .or_else(|| params.get("autoThemeDarkTime"))
            .and_then(Value::as_str)
            && let Some(min) = parse_auto_theme_hh_mm(s)
        {
            next.dark_time = format_auto_theme_hh_mm(min);
        }
        let mut has_city_update = false;
        let mut requested_city_id = String::new();
        if let Some(s) = params
            .get("cityId")
            .or_else(|| params.get("autoThemeCityId"))
            .and_then(Value::as_str)
        {
            requested_city_id = s.trim().to_ascii_lowercase();
            has_city_update = true;
        }
        let mut has_coord_update = false;
        if let Some(lat) = params
            .get("latitude")
            .or_else(|| params.get("autoThemeLatitude"))
            .and_then(Value::as_f64)
            && lat.is_finite()
            && (-90.0..=90.0).contains(&lat)
        {
            next.latitude = lat;
            has_coord_update = true;
        }
        if let Some(lon) = params
            .get("longitude")
            .or_else(|| params.get("autoThemeLongitude"))
            .and_then(Value::as_f64)
            && lon.is_finite()
            && (-180.0..=180.0).contains(&lon)
        {
            next.longitude = lon;
            has_coord_update = true;
        }
        if has_city_update {
            if requested_city_id == "custom" {
                next.city_id = "custom".to_string();
            } else if let Some(preset) = find_auto_theme_city_preset(&requested_city_id) {
                next.city_id = preset.id.to_string();
                next.latitude = preset.latitude;
                next.longitude = preset.longitude;
            }
        } else if has_coord_update {
            next.city_id = "custom".to_string();
        }
        if let Some(v) = params
            .get("sunriseOffsetMin")
            .or_else(|| params.get("autoThemeSunriseOffsetMin"))
            .and_then(Value::as_i64)
        {
            next.sunrise_offset_min = (v as i32).clamp(-120, 120);
        }
        if let Some(v) = params
            .get("sunsetOffsetMin")
            .or_else(|| params.get("autoThemeSunsetOffsetMin"))
            .and_then(Value::as_i64)
        {
            next.sunset_offset_min = (v as i32).clamp(-120, 120);
        }
        if let Some(b) = params
            .get("deferInFullscreen")
            .or_else(|| params.get("autoThemeDeferInFullscreen"))
            .and_then(Value::as_bool)
        {
            next.defer_in_fullscreen = b;
        }
        if let Some(b) = params
            .get("systemRegistryConfirmed")
            .or_else(|| params.get("autoThemeSystemRegistryConfirmed"))
            .and_then(Value::as_bool)
            && b
        {
            next.system_registry_confirmed = true;
        }

        // 未确认授权时严禁静默修改 Windows 系统注册表
        if next.enabled
            && next.scope.writes_windows_registry()
            && !prev.system_registry_confirmed
            && !next.system_registry_confirmed
            && !confirm_system_registry
            && !effective_dry_run
        {
            t3k_warn!(
                "[WARN] AutoTheme 拦截未确认的系统注册表写入请求: scope={}",
                next.scope.as_str()
            );
            let dt = current_local_hms_and_date();
            let eval = evaluate_auto_theme_schedule(&prev, &dt);
            let snap = ApplyOutcome {
                config: prev,
                evaluation: eval,
                probe: probe_windows_personalize_theme(),
                has_pre_enable_snapshot: load_pre_enable_snapshot(&cfg_upd).valid,
                deferred_by_fullscreen: false,
                last_applied_dark: None,
                applied: false,
                changed: false,
                dry_run: effective_dry_run,
                system_registry_applied: false,
            };
            let mut out = build_state_json(&snap, false);
            if let Some(obj) = out.as_object_mut() {
                obj.insert("success".to_string(), json!(false));
                obj.insert("requiresRegistryConfirmation".to_string(), json!(true));
                obj.insert("error".to_string(), json!("system_registry_confirmation_required"));
                obj.insert("requestedScope".to_string(), json!(next.scope.as_str()));
            }
            return Ok(out);
        }
        if confirm_system_registry && !effective_dry_run {
            next.system_registry_confirmed = true;
        }

        // enabled 从 false -> true 且非 dryRun 时先捕获四元原始快照
        let captured_snap = if !was_enabled && next.enabled && !effective_dry_run {
            Some(capture_current_theme_snapshot(&cfg_upd))
        } else {
            None
        };

        let existing_snap = cfg_upd.get_value(CFG_AUTO_THEME_SNAPSHOT);
        let mut auto_theme_obj = json!({
            "enabled": next.enabled,
            "mode": next.mode.as_str(),
            "lightTime": next.light_time,
            "darkTime": next.dark_time,
            "cityId": next.city_id,
            "latitude": next.latitude,
            "longitude": next.longitude,
            "sunriseOffsetMin": next.sunrise_offset_min,
            "sunsetOffsetMin": next.sunset_offset_min,
            "scope": next.scope.as_str(),
            "deferInFullscreen": next.defer_in_fullscreen,
            "systemRegistryConfirmed": next.system_registry_confirmed,
        });
        if let Some(prev_s) = existing_snap
            && !prev_s.is_null()
            && let Some(obj) = auto_theme_obj.as_object_mut()
        {
            obj.insert("preEnableSnapshot".to_string(), prev_s);
        }
        cfg_upd
            .set_value(CFG_AUTO_THEME_ROOT, auto_theme_obj)
            .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
        let _ = cfg_upd.set_value("/general/autoThemeEnabled", json!(next.enabled));
        if let Some(ref snap) = captured_snap {
            persist_pre_enable_snapshot(&cfg_upd, snap);
            t3k_info!(
                "[INFO] AutoTheme 开启前捕获四元快照: sys={:?}, apps={:?}, colorPrev={:?}, app={}",
                snap.system_light,
                snap.apps_light,
                snap.color_prevalence,
                snap.tools3000_theme
            );
        }
        sync_upd.on_config_key_changed(CFG_AUTO_THEME_ROOT);
        comp_upd.record_audit("general.updateAutoThemeSettings", CFG_AUTO_THEME_ROOT, "ok", "L2");

        if !next.enabled {
            let mut rt = runtime_state().lock().unwrap_or_else(|p| p.into_inner());
            rt.deferred_by_fullscreen = false;
            rt.last_applied_dark = None;
        }

        if next.enabled {
            // 开启态下从写系统注册表切回 tools3000_only 时，先无损还原 Windows 注册表三项
            let mut scope_restored = false;
            let mut restored_apps: Option<bool> = None;
            let mut restored_sys: Option<bool> = None;
            let mut restored_prev: Option<bool> = None;
            if was_enabled
                && !effective_dry_run
                && prev.scope.writes_windows_registry()
                && next.scope == AutoThemeScope::Tools3000Only
            {
                let mut snap = load_pre_enable_snapshot(&cfg_upd);
                if snap.valid {
                    let cur_probe = probe_windows_personalize_theme();
                    let plan = compute_theme_restore_plan(&snap, &cur_probe, None);
                    if plan.has_registry_changes()
                        && write_personalize_registry_and_broadcast(
                            plan.restore_system_light,
                            plan.restore_apps_light,
                            plan.restore_color_prevalence,
                            true,
                        )
                    {
                        scope_restored = true;
                        restored_apps = plan.restore_apps_light;
                        restored_sys = plan.restore_system_light;
                        restored_prev = plan.restore_color_prevalence;
                    }
                    snap.last_written_system_light = None;
                    snap.last_written_apps_light = None;
                    snap.last_written_color_prevalence = None;
                    persist_pre_enable_snapshot(&cfg_upd, &snap);
                }
            }

            let apply_res = evaluate_and_apply(&cfg_upd, &coord_upd, false, dry_run, false);
            let mut out = build_state_json(&apply_res, true);
            if let Some(obj) = out.as_object_mut() {
                obj.insert("restoredPreviousTheme".to_string(), json!(scope_restored));
                obj.insert("restoredAppsLight".to_string(), json!(restored_apps));
                obj.insert("restoredSystemLight".to_string(), json!(restored_sys));
                obj.insert("restoredColorPrevalence".to_string(), json!(restored_prev));
            }
            return Ok(out);
        }

        // 停用态：从四元快照执行无损还原（Windows 注册表 + Tools3000 应用主题）并清理快照
        let mut restored_prev_theme = false;
        let mut restored_apps: Option<bool> = None;
        let mut restored_sys: Option<bool> = None;
        let mut restored_prev: Option<bool> = None;
        if was_enabled && !effective_dry_run {
            let snap = load_pre_enable_snapshot(&cfg_upd);
            if snap.valid {
                let cur_probe = probe_windows_personalize_theme();
                let cur_app_theme = cfg_upd
                    .get_value("/general/theme")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "system".to_string());
                let plan = compute_theme_restore_plan(&snap, &cur_probe, Some(&cur_app_theme));
                if plan.has_registry_changes()
                    && write_personalize_registry_and_broadcast(
                        plan.restore_system_light,
                        plan.restore_apps_light,
                        plan.restore_color_prevalence,
                        true,
                    )
                {
                    restored_prev_theme = true;
                    restored_apps = plan.restore_apps_light;
                    restored_sys = plan.restore_system_light;
                    restored_prev = plan.restore_color_prevalence;
                }
                if let Some(orig_app) = plan.restore_tools3000_theme {
                    let _ = cfg_upd.set_value("/general/theme", json!(orig_app));
                    restored_prev_theme = true;
                }
                clear_pre_enable_snapshot(&cfg_upd);
                if restored_prev_theme {
                    coord_upd.publish_visual_snapshot_and_broadcast();
                }
            }
        }

        let dt = current_local_hms_and_date();
        let eval = evaluate_auto_theme_schedule(&next, &dt);
        let outcome = ApplyOutcome {
            config: next,
            evaluation: eval,
            probe: probe_windows_personalize_theme(),
            has_pre_enable_snapshot: load_pre_enable_snapshot(&cfg_upd).valid,
            deferred_by_fullscreen: false,
            last_applied_dark: None,
            applied: restored_prev_theme,
            changed: restored_prev_theme,
            dry_run: effective_dry_run,
            system_registry_applied: restored_apps.is_some()
                || restored_sys.is_some()
                || restored_prev.is_some(),
        };
        let mut out = build_state_json(&outcome, true);
        if let Some(obj) = out.as_object_mut() {
            obj.insert("restoredPreviousTheme".to_string(), json!(restored_prev_theme));
            obj.insert("restoredAppsLight".to_string(), json!(restored_apps));
            obj.insert("restoredSystemLight".to_string(), json!(restored_sys));
            obj.insert("restoredColorPrevalence".to_string(), json!(restored_prev));
        }
        Ok(out)
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_extension_sdk::RpcRequest;

    #[test]
    fn apply_auto_theme_now_respects_scope_and_confirm_system_registry() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_autotheme_apply_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut ns = t3k_isolation::RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("AutoThemeApplyTest_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = crate::composition::HostCompositionRoot::bootstrap(
            crate::composition::HostBootConfig::for_probe(ns, tmp.clone()),
        )
        .expect("bootstrap");

        // 1. 请求写入注册表作用域但未确认且未设 dryRun，必须拦截并返回 requiresRegistryConfirmation
        let blocked = root.dispatch_rpc(RpcRequest {
            method: "general.applyAutoThemeNow".to_string(),
            trace_id: "at-1".to_string(),
            payload: json!({
                "scope": "system_and_apps",
                "confirmSystemRegistry": false,
                "dryRun": false
            }),
        });
        assert!(blocked.ok, "{blocked:?}");
        let b_data = blocked.data.unwrap();
        assert_eq!(b_data["success"], json!(false));
        assert_eq!(b_data["requiresRegistryConfirmation"], json!(true));
        assert_eq!(b_data["requestedScope"], json!("system_and_apps"));

        // 2. 携带 confirmSystemRegistry: true + scope + dryRun 应写入并更新状态
        let confirmed = root.dispatch_rpc(RpcRequest {
            method: "general.applyAutoThemeNow".to_string(),
            trace_id: "at-2".to_string(),
            payload: json!({
                "scope": "apps_only",
                "confirmSystemRegistry": true,
                "dryRun": true
            }),
        });
        assert!(confirmed.ok, "{confirmed:?}");
        let c_data = confirmed.data.unwrap();
        assert_eq!(c_data["success"], json!(true));
        assert_eq!(c_data["scope"], json!("apps_only"));
        assert_eq!(c_data["systemRegistryConfirmed"], json!(true));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
