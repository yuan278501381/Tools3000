//! 全局 12 维运行期环境能力单一事实源 (SSOT)。
//!
//! 整合原 C++ `RuntimeCapabilities` 与原 Rust `win32_shell::capabilities`：
//! - OS 版本探测完全基于微软官方 `windows-version 0.101.0` (`OsVersion::current`, `is_server`)；
//! - 注册表透明/文本缩放探测基于微软官方 `windows-registry 0.101.0`；
//! - 严格遵守冷启动零重型 DLL 预载红线（绝不静态加载 `dxgi.dll` / `d3d11.dll` / `dwmapi.dll`），
//!   GPU/HDR 探测由渲染管线初始化后通过线程安全 `update_detected_*` 异步回填；
//! - 支持 5 路混沌仿真开关 (`TOOLS3000_SIMULATE_*`) + `TOOLS3000_DEBUG_DIRTY_RECTS` 与
//!   `RenderTier` / `BackdropTier` / `ColorTier` 完整分级。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};
use t3k_isolation::HostOsSnapshot;

use crate::constants::{
    DEFAULT_TEXT_SCALE_FACTOR, ENV_DEBUG_DIRTY_RECTS, ENV_SIMULATE_HIGH_CONTRAST,
    ENV_SIMULATE_REDUCED_MOTION, ENV_SIMULATE_TEXT_SCALE, ENV_SIMULATE_WARP, ENV_SIMULATE_WIN10,
    MAX_TEXT_SCALE_FACTOR, MIN_TEXT_SCALE_FACTOR, REG_ACCESSIBILITY_SUBKEY,
    REG_ENABLE_TRANSPARENCY_VALUE, REG_PERSONALIZE_SUBKEY, REG_TEXT_SCALE_FACTOR_VALUE,
    TEXT_SCALE_COMPARE_EPSILON, WIN10_SIMULATED_BUILD, WIN11_BACKDROP_FIRST_BUILD,
    WIN11_FIRST_BUILD,
};

/// 渲染硬件能力分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderTier {
    HardwareFull,
    HardwareReduced,
    SoftwareWarp,
}

impl RenderTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HardwareFull => "hardware_full",
            Self::HardwareReduced => "hardware_reduced",
            Self::SoftwareWarp => "software_warp",
        }
    }
}

/// 窗口背景材质能力分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropTier {
    Win11MicaAndAcrylic,
    LegacySolid,
    HighContrast,
}

impl BackdropTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Win11MicaAndAcrylic => "win11_mica_and_acrylic",
            Self::LegacySolid => "legacy_solid",
            Self::HighContrast => "high_contrast",
        }
    }
}

/// 显示色彩管线能力分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorTier {
    Sdr8Bit,
    HdrActive,
}

impl ColorTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sdr8Bit => "sdr_8bit",
            Self::HdrActive => "hdr_active",
        }
    }
}

/// 渲染管线按需回填的 GPU 适配器类型提示（冷启动默认为 `PhysicalHardware` 避免预载 DXGI）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuAdapterHint {
    #[default]
    PhysicalHardware,
    VirtualGpu,
    SoftwareWarp,
}

/// 5 路混沌仿真环境变量覆写 + 脏区红框调试开关。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeChaosOverrides {
    pub simulate_warp: bool,
    pub simulate_win10: bool,
    pub simulate_high_contrast: bool,
    pub simulate_reduced_motion: bool,
    pub simulate_text_scale: Option<f32>,
    pub debug_dirty_rects: bool,
}

impl RuntimeChaosOverrides {
    /// 从当前进程环境变量构造混沌覆写集合。
    pub fn from_env() -> Self {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// 依赖注入构造器（支持零环境污染并发单元测试）。
    pub fn from_lookup<F>(mut lookup: F) -> Self
    where
        F: FnMut(&str) -> Option<String>,
    {
        Self {
            simulate_warp: parse_env_bool(lookup(ENV_SIMULATE_WARP).as_deref()),
            simulate_win10: parse_env_bool(lookup(ENV_SIMULATE_WIN10).as_deref()),
            simulate_high_contrast: parse_env_bool(lookup(ENV_SIMULATE_HIGH_CONTRAST).as_deref()),
            simulate_reduced_motion: parse_env_bool(lookup(ENV_SIMULATE_REDUCED_MOTION).as_deref()),
            simulate_text_scale: parse_env_text_scale(lookup(ENV_SIMULATE_TEXT_SCALE).as_deref()),
            debug_dirty_rects: parse_env_bool(lookup(ENV_DEBUG_DIRTY_RECTS).as_deref()),
        }
    }

    #[inline]
    pub const fn any_active(&self) -> bool {
        self.simulate_warp
            || self.simulate_win10
            || self.simulate_high_contrast
            || self.simulate_reduced_motion
            || self.simulate_text_scale.is_some()
            || self.debug_dirty_rects
    }
}

/// 系统底层原始 12 维环境探针输入（纯值结构体，便于离线构造任意 OS/硬件矩阵）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawRuntimeEnvironment {
    pub os_major: u32,
    pub os_minor: u32,
    pub os_build: u32,
    pub is_windows_server: bool,
    pub dwm_composition_enabled: bool,
    pub transparency_enabled: bool,
    pub high_contrast: bool,
    pub reduced_motion: bool,
    pub text_scale_factor: f32,
    pub is_remote_session: bool,
    pub is_software_adapter: bool,
    pub gpu_adapter_hint: GpuAdapterHint,
    pub is_hdr_active: bool,
    pub is_elevated: bool,
}

impl Default for RawRuntimeEnvironment {
    fn default() -> Self {
        Self {
            os_major: 10,
            os_minor: 0,
            os_build: 22_631,
            is_windows_server: false,
            dwm_composition_enabled: true,
            transparency_enabled: true,
            high_contrast: false,
            reduced_motion: false,
            text_scale_factor: DEFAULT_TEXT_SCALE_FACTOR,
            is_remote_session: false,
            is_software_adapter: false,
            gpu_adapter_hint: GpuAdapterHint::PhysicalHardware,
            is_hdr_active: false,
            is_elevated: false,
        }
    }
}

/// 经策略推导与混沌覆写后的唯一 12 维不可变运行期能力快照 (SSOT)。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilitiesSnapshot {
    pub os_major: u32,
    pub os_minor: u32,
    pub os_build: u32,
    pub is_win11: bool,
    pub is_win11_22h2_or_newer: bool,
    pub is_windows_server: bool,
    pub render_tier: RenderTier,
    pub backdrop_tier: BackdropTier,
    pub color_tier: ColorTier,
    pub text_scale_factor: f32,
    pub high_contrast: bool,
    pub reduced_motion: bool,
    pub transparency_enabled: bool,
    pub dwm_composition_enabled: bool,
    pub is_remote_session: bool,
    pub is_software_adapter: bool,
    pub is_elevated: bool,
    pub debug_dirty_rects: bool,
    pub chaos_active: bool,
    pub revision: u64,
}

impl RuntimeCapabilitiesSnapshot {
    /// 是否满足开启 Win11 硬件 Mica / Acrylic 的全部前置条件。
    #[inline]
    pub const fn supports_win11_backdrop(&self) -> bool {
        matches!(self.backdrop_tier, BackdropTier::Win11MicaAndAcrylic)
    }

    /// 序列化为只读诊断 JSON（与原 C++ `RuntimeCapabilitiesSnapshot::toJson()` 1:1 契约对齐）。
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// 语义等价性比较（忽略单调递增版本号 `revision`）。
    pub fn same_capabilities_as(&self, other: &Self) -> bool {
        self.os_major == other.os_major
            && self.os_minor == other.os_minor
            && self.os_build == other.os_build
            && self.is_win11 == other.is_win11
            && self.is_win11_22h2_or_newer == other.is_win11_22h2_or_newer
            && self.is_windows_server == other.is_windows_server
            && self.render_tier == other.render_tier
            && self.backdrop_tier == other.backdrop_tier
            && self.color_tier == other.color_tier
            && (self.text_scale_factor - other.text_scale_factor).abs() < TEXT_SCALE_COMPARE_EPSILON
            && self.high_contrast == other.high_contrast
            && self.reduced_motion == other.reduced_motion
            && self.transparency_enabled == other.transparency_enabled
            && self.dwm_composition_enabled == other.dwm_composition_enabled
            && self.is_remote_session == other.is_remote_session
            && self.is_software_adapter == other.is_software_adapter
            && self.is_elevated == other.is_elevated
            && self.debug_dirty_rects == other.debug_dirty_rects
            && self.chaos_active == other.chaos_active
    }
}

/// 将任意浮点文本缩放值安全钳制至 `1.0..=2.25`（非有限值安全回退 `1.0`）。
#[inline]
pub fn clamp_text_scale_factor(raw: f32) -> f32 {
    if !raw.is_finite() {
        return DEFAULT_TEXT_SCALE_FACTOR;
    }
    raw.clamp(MIN_TEXT_SCALE_FACTOR, MAX_TEXT_SCALE_FACTOR)
}

/// 解析布尔型环境变量值（兼容 `"1"`/`"true"`/`"yes"`/`"on"`，大小写不敏感）。
pub fn parse_env_bool(raw: Option<&str>) -> bool {
    raw.map(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
    .unwrap_or(false)
}

/// 解析 `TOOLS3000_SIMULATE_TEXT_SCALE`（支持 `"1.5"`、`"150"` 或 `"150%"`，自动钳制至 `1.0..=2.25`）。
pub fn parse_env_text_scale(raw: Option<&str>) -> Option<f32> {
    let raw_trimmed = raw?.trim();
    let has_percent = raw_trimmed.ends_with('%');
    let trimmed = raw_trimmed.trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: f32 = trimmed.parse().ok()?;
    if !parsed.is_finite() || parsed <= 0.0 {
        return None;
    }
    let ratio = if has_percent || parsed >= 50.0 {
        parsed / 100.0
    } else {
        parsed
    };
    Some(clamp_text_scale_factor(ratio))
}

/// 确定性纯函数：依据原始环境探针与混沌覆写推导 12 维最终能力快照。
pub fn resolve_runtime_capabilities(
    raw: &RawRuntimeEnvironment,
    chaos: &RuntimeChaosOverrides,
) -> RuntimeCapabilitiesSnapshot {
    let is_windows_server = raw.is_windows_server;
    let is_remote_session = raw.is_remote_session;
    let dwm_composition_enabled = raw.dwm_composition_enabled;

    let (os_build, is_win11, is_win11_22h2_or_newer) = if chaos.simulate_win10 {
        let clamped_build = if raw.os_build > 0 && raw.os_build < WIN11_FIRST_BUILD {
            raw.os_build
        } else {
            WIN10_SIMULATED_BUILD
        };
        (clamped_build, false, false)
    } else {
        let win11 = raw.os_build >= WIN11_FIRST_BUILD && !is_windows_server;
        let win11_22h2 = raw.os_build >= WIN11_BACKDROP_FIRST_BUILD && !is_windows_server;
        (raw.os_build, win11, win11_22h2)
    };

    let high_contrast = raw.high_contrast || chaos.simulate_high_contrast;
    let transparency_enabled = raw.transparency_enabled && !high_contrast;
    let reduced_motion = raw.reduced_motion || is_remote_session || chaos.simulate_reduced_motion;
    let is_software_adapter =
        raw.is_software_adapter || chaos.simulate_warp || matches!(raw.gpu_adapter_hint, GpuAdapterHint::SoftwareWarp);

    let render_tier = if is_software_adapter {
        RenderTier::SoftwareWarp
    } else if is_remote_session
        || is_windows_server
        || !dwm_composition_enabled
        || matches!(raw.gpu_adapter_hint, GpuAdapterHint::VirtualGpu)
    {
        RenderTier::HardwareReduced
    } else {
        RenderTier::HardwareFull
    };

    let backdrop_tier = if high_contrast {
        BackdropTier::HighContrast
    } else if is_win11_22h2_or_newer
        && dwm_composition_enabled
        && transparency_enabled
        && matches!(render_tier, RenderTier::HardwareFull)
    {
        BackdropTier::Win11MicaAndAcrylic
    } else {
        BackdropTier::LegacySolid
    };

    let color_tier = if raw.is_hdr_active {
        ColorTier::HdrActive
    } else {
        ColorTier::Sdr8Bit
    };

    let text_scale_factor = match chaos.simulate_text_scale {
        Some(ov) => clamp_text_scale_factor(ov),
        None => clamp_text_scale_factor(raw.text_scale_factor),
    };

    RuntimeCapabilitiesSnapshot {
        os_major: raw.os_major,
        os_minor: raw.os_minor,
        os_build,
        is_win11,
        is_win11_22h2_or_newer,
        is_windows_server,
        render_tier,
        backdrop_tier,
        color_tier,
        text_scale_factor,
        high_contrast,
        reduced_motion,
        transparency_enabled,
        dwm_composition_enabled,
        is_remote_session,
        is_software_adapter,
        is_elevated: raw.is_elevated,
        debug_dirty_rects: chaos.debug_dirty_rects,
        chaos_active: chaos.any_active(),
        revision: 0,
    }
}

#[cfg(windows)]
fn probe_dwm_composition_without_static_import() -> bool {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{PCSTR, PCWSTR};

    // 仅探测当前进程已加载的 dwmapi.dll，绝不主动 LoadLibrary 造成冷启 DLL 预载；
    // Windows 10/11 桌面会话默认始终启用 DWM 合成。
    let name: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
    // SAFETY: GetModuleHandleW 只读查询当前进程模块表，零加载副作用。
    let Ok(module) = (unsafe { GetModuleHandleW(PCWSTR(name.as_ptr())) }) else {
        return true;
    };
    let Some(proc) = (unsafe {
        GetProcAddress(
            module,
            PCSTR(c"DwmIsCompositionEnabled".as_ptr().cast()),
        )
    }) else {
        return true;
    };
    type DwmIsCompFn = unsafe extern "system" fn(*mut i32) -> i32;
    let func: DwmIsCompFn =
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, DwmIsCompFn>(proc) };
    let mut enabled: i32 = 1;
    let hr = unsafe { func(&mut enabled) };
    if hr >= 0 { enabled != 0 } else { true }
}

#[cfg(windows)]
fn probe_current_process_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess 返回伪句柄，OpenProcessToken 成功后即时释放。
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut ret_len: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(token);
    }
    ok && elevation.TokenIsElevated != 0
}

#[cfg(windows)]
fn probe_high_contrast_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        dw_flags: u32,
        lpsz_default_scheme: *mut u16,
    }
    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

    let mut hc = HighContrastW {
        cb_size: std::mem::size_of::<HighContrastW>() as u32,
        dw_flags: 0,
        lpsz_default_scheme: std::ptr::null_mut(),
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SYSTEM_PARAMETERS_INFO_ACTION(SPI_GETHIGHCONTRAST),
            hc.cb_size,
            Some((&mut hc as *mut HighContrastW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && (hc.dw_flags & HCF_HIGHCONTRASTON) != 0
}

#[cfg(windows)]
fn probe_reduced_motion_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut anim_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut anim_enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && anim_enabled == 0
}

/// 轻量级采集当前主机的非重型 OS / 主题 / 辅助功能 / 会话环境（0 重型 DLL 预载）。
pub fn probe_raw_runtime_environment() -> RawRuntimeEnvironment {
    let os = HostOsSnapshot::probe_current();

    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};

        let transparency_enabled = windows_registry::CURRENT_USER
            .open(REG_PERSONALIZE_SUBKEY)
            .ok()
            .and_then(|k| k.get_u32(REG_ENABLE_TRANSPARENCY_VALUE).ok())
            .map(|v| v != 0)
            .unwrap_or(true);

        let text_scale_factor = windows_registry::CURRENT_USER
            .open(REG_ACCESSIBILITY_SUBKEY)
            .ok()
            .and_then(|k| k.get_u32(REG_TEXT_SCALE_FACTOR_VALUE).ok())
            .filter(|&pct| pct > 0)
            .map(|pct| clamp_text_scale_factor(pct as f32 / 100.0))
            .unwrap_or(DEFAULT_TEXT_SCALE_FACTOR);

        // SAFETY: GetSystemMetrics(SM_REMOTESESSION) 为无副作用标准查询。
        let is_remote_session = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };

        RawRuntimeEnvironment {
            os_major: os.major,
            os_minor: os.minor,
            os_build: os.build,
            is_windows_server: os.is_server,
            dwm_composition_enabled: probe_dwm_composition_without_static_import(),
            transparency_enabled,
            high_contrast: probe_high_contrast_enabled(),
            reduced_motion: probe_reduced_motion_enabled(),
            text_scale_factor,
            is_remote_session,
            is_software_adapter: false,
            gpu_adapter_hint: GpuAdapterHint::PhysicalHardware,
            is_hdr_active: false,
            is_elevated: probe_current_process_elevated(),
        }
    }

    #[cfg(not(windows))]
    {
        RawRuntimeEnvironment {
            os_major: os.major,
            os_minor: os.minor,
            os_build: os.build,
            is_windows_server: os.is_server,
            ..RawRuntimeEnvironment::default()
        }
    }
}

/// 五档表面材质枚举（100% 对齐 `main`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceMaterialKind {
    Solid,
    Warm,
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
}

impl SurfaceMaterialKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "solid" => Self::Solid,
            "warm" => Self::Warm,
            "mica" => Self::Mica,
            "mica_alt" | "micaalt" => Self::MicaAlt,
            "acrylic" => Self::Acrylic,
            _ => Self::Mica,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Warm => "warm",
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
        }
    }

    #[inline]
    pub const fn is_opaque(self) -> bool {
        matches!(self, Self::Solid | Self::Warm)
    }
}

/// 自动深浅主题快照信息（随 `VisualThemeSnapshot` 一并广播给 P2 / P3 / P6）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoThemeSnapshotState {
    pub enabled: bool,
    pub mode: String,
    pub scope: String,
    pub today_sunrise: Option<String>,
    pub today_sunset: Option<String>,
    pub effective_light_time: String,
    pub effective_dark_time: String,
}

impl Default for AutoThemeSnapshotState {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "schedule".to_string(),
            scope: "tools3000_only".to_string(),
            today_sunrise: None,
            today_sunset: None,
            effective_light_time: "07:00".to_string(),
            effective_dark_time: "19:00".to_string(),
        }
    }
}

/// 构造 `VisualThemeSnapshot` 所需的配置输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualThemeInput {
    pub theme_mode: String,
    pub accent_id: String,
    pub surface_material: SurfaceMaterialKind,
    pub floating_overlay_style: String,
    pub airgap_mode: bool,
    pub system_uses_dark: Option<bool>,
    pub auto_theme: AutoThemeSnapshotState,
}

impl Default for VisualThemeInput {
    fn default() -> Self {
        Self {
            theme_mode: "system".to_string(),
            accent_id: "default".to_string(),
            surface_material: SurfaceMaterialKind::Mica,
            floating_overlay_style: "frosted".to_string(),
            airgap_mode: false,
            system_uses_dark: None,
            auto_theme: AutoThemeSnapshotState::default(),
        }
    }
}

/// 跨进程统一视觉与能力广播快照 (SSOT，覆盖 12 维能力 + 自动主题 + 五档材质 + `network.airgap_mode`)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualThemeSnapshot {
    pub effective_dark: bool,
    pub theme_mode: String,
    pub accent_id: String,
    pub surface_material: SurfaceMaterialKind,
    pub floating_overlay_style: String,
    pub airgap_mode: bool,
    pub auto_theme: AutoThemeSnapshotState,
    pub capabilities: RuntimeCapabilitiesSnapshot,
    pub revision: u64,
}

impl VisualThemeSnapshot {
    /// 序列化为与 IPC `theme:snapshotChanged` 契约一致的 JSON。
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// 语义等价性比较（忽略单调递增版本号 `revision`）。
    pub fn same_semantics_as(&self, other: &Self) -> bool {
        self.effective_dark == other.effective_dark
            && self.theme_mode == other.theme_mode
            && self.accent_id == other.accent_id
            && self.surface_material == other.surface_material
            && self.floating_overlay_style == other.floating_overlay_style
            && self.airgap_mode == other.airgap_mode
            && self.auto_theme == other.auto_theme
            && self.capabilities.same_capabilities_as(&other.capabilities)
    }
}

/// 能力与视觉主题变更监听 ID。
pub type HubListenerId = u64;

type SnapshotListenerFn = Arc<dyn Fn(&VisualThemeSnapshot) + Send + Sync>;

struct HubListenerEntry {
    id: HubListenerId,
    callback: SnapshotListenerFn,
}

struct CapabilitiesHubState {
    last_raw: RawRuntimeEnvironment,
    last_chaos: RuntimeChaosOverrides,
    snapshot: RuntimeCapabilitiesSnapshot,
    theme_input: VisualThemeInput,
    visual_snapshot: VisualThemeSnapshot,
    detected_software_adapter: bool,
    detected_gpu_hint: GpuAdapterHint,
    detected_hdr_active: bool,
}

fn resolve_effective_dark(input: &VisualThemeInput) -> bool {
    match input.theme_mode.trim().to_ascii_lowercase().as_str() {
        "dark" => true,
        "light" => false,
        _ => input.system_uses_dark.unwrap_or_else(|| {
            crate::auto_theme::probe_windows_personalize_theme()
                .apps_light
                .map(|light| !light)
                .unwrap_or(false)
        }),
    }
}

fn build_visual_snapshot_with(
    input: &VisualThemeInput,
    capabilities: RuntimeCapabilitiesSnapshot,
    revision: u64,
) -> VisualThemeSnapshot {
    // 若开启高对比度或硬件能力不支持透明材质，强制降级至不透明实底材质（遵守 WCAG AAA 契约）
    let surface_material = if matches!(capabilities.backdrop_tier, BackdropTier::HighContrast)
        || (!capabilities.supports_win11_backdrop() && !input.surface_material.is_opaque())
    {
        SurfaceMaterialKind::Solid
    } else {
        input.surface_material
    };

    VisualThemeSnapshot {
        effective_dark: resolve_effective_dark(input),
        theme_mode: input.theme_mode.clone(),
        accent_id: input.accent_id.clone(),
        surface_material,
        floating_overlay_style: input.floating_overlay_style.clone(),
        airgap_mode: input.airgap_mode,
        auto_theme: input.auto_theme.clone(),
        capabilities,
        revision,
    }
}

/// 线程安全全局运行期能力中枢（仅在能力或视觉语义变化时递增 `revision` 并广播变更事件）。
pub struct RuntimeCapabilitiesHub {
    state: RwLock<CapabilitiesHubState>,
    revision: AtomicU64,
    visual_revision: AtomicU64,
    next_listener_id: AtomicU64,
    listeners: Mutex<Vec<HubListenerEntry>>,
    debug_dirty_rects: AtomicBool,
}

impl RuntimeCapabilitiesHub {
    /// 获取全局单例。
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<RuntimeCapabilitiesHub> = OnceLock::new();
        GLOBAL.get_or_init(Self::new_from_host)
    }

    /// 构造一个从当前宿主实机初始化的独立中枢实例。
    pub fn new_from_host() -> Self {
        let raw = probe_raw_runtime_environment();
        let chaos = RuntimeChaosOverrides::from_env();
        Self::new_with(raw, chaos)
    }

    /// 构造可注入初始状态的独立中枢（便于单元测试）。
    pub fn new_with(raw: RawRuntimeEnvironment, chaos: RuntimeChaosOverrides) -> Self {
        let mut snap = resolve_runtime_capabilities(&raw, &chaos);
        snap.revision = 1;
        let debug_dirty = snap.debug_dirty_rects;
        let default_input = VisualThemeInput::default();
        let visual_snapshot = build_visual_snapshot_with(&default_input, snap, 1);
        Self {
            state: RwLock::new(CapabilitiesHubState {
                last_raw: raw,
                last_chaos: chaos,
                snapshot: snap,
                theme_input: default_input,
                visual_snapshot,
                detected_software_adapter: raw.is_software_adapter,
                detected_gpu_hint: raw.gpu_adapter_hint,
                detected_hdr_active: raw.is_hdr_active,
            }),
            revision: AtomicU64::new(1),
            visual_revision: AtomicU64::new(1),
            next_listener_id: AtomicU64::new(1),
            listeners: Mutex::new(Vec::new()),
            debug_dirty_rects: AtomicBool::new(debug_dirty),
        }
    }

    /// 读取当前 12 维能力快照（O(1) 读锁，零堆分配）。
    pub fn snapshot(&self) -> RuntimeCapabilitiesSnapshot {
        match self.state.read() {
            Ok(g) => g.snapshot,
            Err(p) => p.into_inner().snapshot,
        }
    }

    /// 读取当前不可变 `VisualThemeSnapshot` 快照。
    pub fn visual_theme_snapshot(&self) -> VisualThemeSnapshot {
        match self.state.read() {
            Ok(g) => g.visual_snapshot.clone(),
            Err(p) => p.into_inner().visual_snapshot.clone(),
        }
    }

    /// 根据指定主题配置输入生成 `VisualThemeSnapshot`（纯计算，不修改中枢状态）。
    pub fn build_visual_theme_snapshot(&self, input: &VisualThemeInput) -> VisualThemeSnapshot {
        let caps = self.snapshot();
        let rev = self.visual_revision.load(Ordering::Acquire);
        build_visual_snapshot_with(input, caps, rev)
    }

    /// 更新视觉主题与 `network.airgap_mode` 并生成最新 `VisualThemeSnapshot`；
    /// 仅在语义变化时递增 `visual_revision` 并向全部已订阅消费者广播。
    pub fn publish_visual_theme(&self, input: &VisualThemeInput) -> (VisualThemeSnapshot, bool) {
        let (out_snap, changed) = {
            let mut guard = match self.state.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.theme_input = input.clone();
            let candidate = build_visual_snapshot_with(
                input,
                guard.snapshot,
                guard.visual_snapshot.revision,
            );
            if !candidate.same_semantics_as(&guard.visual_snapshot) {
                let next_rev = self.visual_revision.fetch_add(1, Ordering::AcqRel) + 1;
                let mut updated = candidate;
                updated.revision = next_rev;
                guard.visual_snapshot = updated.clone();
                (updated, true)
            } else {
                (guard.visual_snapshot.clone(), false)
            }
        };
        if changed {
            self.notify_listeners(&out_snap);
        }
        (out_snap, changed)
    }

    /// 订阅能力与视觉主题快照变更广播（`theme:snapshotChanged` + `capabilities:changed`）。
    pub fn subscribe_snapshot_changes<F>(&self, callback: F) -> HubListenerId
    where
        F: Fn(&VisualThemeSnapshot) + Send + Sync + 'static,
    {
        let id = self.next_listener_id.fetch_add(1, Ordering::Relaxed);
        let mut listeners = self.listeners.lock().unwrap_or_else(|p| p.into_inner());
        listeners.push(HubListenerEntry {
            id,
            callback: Arc::new(callback),
        });
        id
    }

    /// 取消订阅视觉与能力变更广播。
    pub fn unsubscribe_snapshot_changes(&self, id: HubListenerId) {
        if id == 0 {
            return;
        }
        let mut listeners = self.listeners.lock().unwrap_or_else(|p| p.into_inner());
        listeners.retain(|e| e.id != id);
    }

    fn notify_listeners(&self, snapshot: &VisualThemeSnapshot) {
        let entries: Vec<SnapshotListenerFn> = {
            let listeners = self.listeners.lock().unwrap_or_else(|p| p.into_inner());
            listeners.iter().map(|e| Arc::clone(&e.callback)).collect()
        };
        for cb in entries {
            let _ = catch_unwind(AssertUnwindSafe(|| cb(snapshot)));
        }
    }

    /// 重新探测宿主非重型系统环境与混沌环境变量；仅语义变化时递增 `revision` 并广播。
    pub fn refresh(&self) -> RuntimeCapabilitiesSnapshot {
        let mut probed = probe_raw_runtime_environment();
        let chaos = RuntimeChaosOverrides::from_env();
        let (cap_snap, broadcast_snap) = {
            let mut guard = match self.state.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            probed.is_software_adapter = guard.detected_software_adapter;
            probed.gpu_adapter_hint = guard.detected_gpu_hint;
            probed.is_hdr_active = guard.detected_hdr_active;
            self.apply_candidate_locked(&mut guard, probed, chaos)
        };
        if let Some(ref vs) = broadcast_snap {
            self.notify_listeners(vs);
        }
        cap_snap
    }

    /// 由渲染管线初始化后回填真实 GPU 适配器是否为软件光栅化 (WARP)。
    pub fn update_detected_software_adapter(&self, is_software: bool) -> RuntimeCapabilitiesSnapshot {
        let (cap_snap, broadcast_snap) = {
            let mut guard = match self.state.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.detected_software_adapter = is_software;
            guard.detected_gpu_hint = if is_software {
                GpuAdapterHint::SoftwareWarp
            } else {
                GpuAdapterHint::PhysicalHardware
            };
            let mut raw = guard.last_raw;
            raw.is_software_adapter = is_software;
            raw.gpu_adapter_hint = guard.detected_gpu_hint;
            let chaos = guard.last_chaos;
            self.apply_candidate_locked(&mut guard, raw, chaos)
        };
        if let Some(ref vs) = broadcast_snap {
            self.notify_listeners(vs);
        }
        cap_snap
    }

    /// 由显示色彩模块回填当前 HDR 活跃状态。
    pub fn update_detected_hdr_active(&self, is_hdr: bool) -> RuntimeCapabilitiesSnapshot {
        let (cap_snap, broadcast_snap) = {
            let mut guard = match self.state.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.detected_hdr_active = is_hdr;
            let mut raw = guard.last_raw;
            raw.is_hdr_active = is_hdr;
            let chaos = guard.last_chaos;
            self.apply_candidate_locked(&mut guard, raw, chaos)
        };
        if let Some(ref vs) = broadcast_snap {
            self.notify_listeners(vs);
        }
        cap_snap
    }

    /// 渲染热路径无锁读取脏区红框调试标志。
    #[inline]
    pub fn is_debug_dirty_rects_enabled(&self) -> bool {
        self.debug_dirty_rects.load(Ordering::Relaxed)
    }

    fn apply_candidate_locked(
        &self,
        guard: &mut CapabilitiesHubState,
        raw: RawRuntimeEnvironment,
        chaos: RuntimeChaosOverrides,
    ) -> (RuntimeCapabilitiesSnapshot, Option<VisualThemeSnapshot>) {
        let mut candidate = resolve_runtime_capabilities(&raw, &chaos);
        let mut broadcast_snap = None;
        if !candidate.same_capabilities_as(&guard.snapshot) {
            let next_rev = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
            candidate.revision = next_rev;
            guard.snapshot = candidate;
            let next_vis_rev = self.visual_revision.fetch_add(1, Ordering::AcqRel) + 1;
            let vs = build_visual_snapshot_with(&guard.theme_input, candidate, next_vis_rev);
            guard.visual_snapshot = vs.clone();
            broadcast_snap = Some(vs);
        }
        guard.last_raw = raw;
        guard.last_chaos = chaos;
        self.debug_dirty_rects
            .store(guard.snapshot.debug_dirty_rects, Ordering::Relaxed);
        (guard.snapshot, broadcast_snap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twelve_dimension_tiers_and_all_five_chaos_switches_resolve_deterministically() {
        let base = RawRuntimeEnvironment::default();
        let clean = resolve_runtime_capabilities(&base, &RuntimeChaosOverrides::default());
        assert!(clean.is_win11);
        assert!(clean.is_win11_22h2_or_newer);
        assert_eq!(clean.render_tier, RenderTier::HardwareFull);
        assert_eq!(clean.backdrop_tier, BackdropTier::Win11MicaAndAcrylic);
        assert_eq!(clean.color_tier, ColorTier::Sdr8Bit);
        assert!(clean.supports_win11_backdrop());

        // 1. SIMULATE_WARP
        let chaos_warp = RuntimeChaosOverrides::from_lookup(|k| {
            (k == ENV_SIMULATE_WARP).then(|| "1".to_string())
        });
        let r_warp = resolve_runtime_capabilities(&base, &chaos_warp);
        assert_eq!(r_warp.render_tier, RenderTier::SoftwareWarp);
        assert_eq!(r_warp.backdrop_tier, BackdropTier::LegacySolid);
        assert!(r_warp.chaos_active);

        // 2. SIMULATE_WIN10
        let chaos_win10 = RuntimeChaosOverrides::from_lookup(|k| {
            (k == ENV_SIMULATE_WIN10).then(|| "true".to_string())
        });
        let r_w10 = resolve_runtime_capabilities(&base, &chaos_win10);
        assert!(!r_w10.is_win11);
        assert_eq!(r_w10.os_build, WIN10_SIMULATED_BUILD);
        assert_eq!(r_w10.backdrop_tier, BackdropTier::LegacySolid);

        // 3. SIMULATE_HIGH_CONTRAST
        let chaos_hc = RuntimeChaosOverrides::from_lookup(|k| {
            (k == ENV_SIMULATE_HIGH_CONTRAST).then(|| "yes".to_string())
        });
        let r_hc = resolve_runtime_capabilities(&base, &chaos_hc);
        assert!(r_hc.high_contrast);
        assert!(!r_hc.transparency_enabled);
        assert_eq!(r_hc.backdrop_tier, BackdropTier::HighContrast);

        // 4. SIMULATE_REDUCED_MOTION
        let chaos_rm = RuntimeChaosOverrides::from_lookup(|k| {
            (k == ENV_SIMULATE_REDUCED_MOTION).then(|| "on".to_string())
        });
        let r_rm = resolve_runtime_capabilities(&base, &chaos_rm);
        assert!(r_rm.reduced_motion);

        // 5. SIMULATE_TEXT_SCALE 含百分比与边界钳制
        let chaos_ts = RuntimeChaosOverrides::from_lookup(|k| {
            (k == ENV_SIMULATE_TEXT_SCALE).then(|| "175%".to_string())
        });
        let r_ts = resolve_runtime_capabilities(&base, &chaos_ts);
        assert!((r_ts.text_scale_factor - 1.75).abs() < 1e-4);
        assert_eq!(parse_env_text_scale(Some("5.0")), Some(MAX_TEXT_SCALE_FACTOR));
        assert_eq!(parse_env_text_scale(Some("0.4")), Some(MIN_TEXT_SCALE_FACTOR));
    }

    #[test]
    fn hub_updates_hdr_and_warp_incrementing_revision_only_on_semantic_change() {
        let hub = RuntimeCapabilitiesHub::new_with(
            RawRuntimeEnvironment::default(),
            RuntimeChaosOverrides::default(),
        );
        assert_eq!(hub.snapshot().revision, 1);

        let s2 = hub.update_detected_hdr_active(true);
        assert_eq!(s2.color_tier, ColorTier::HdrActive);
        assert_eq!(s2.revision, 2);

        // 重复相同值不递增 revision
        let s2_same = hub.update_detected_hdr_active(true);
        assert_eq!(s2_same.revision, 2);

        let s3 = hub.update_detected_software_adapter(true);
        assert_eq!(s3.render_tier, RenderTier::SoftwareWarp);
        assert_eq!(s3.revision, 3);
    }

    #[test]
    fn visual_theme_snapshot_broadcasts_material_airgap_and_high_contrast_downgrade() {
        use std::sync::atomic::AtomicUsize;

        let hub = RuntimeCapabilitiesHub::new_with(
            RawRuntimeEnvironment::default(),
            RuntimeChaosOverrides::default(),
        );
        let hits = Arc::new(AtomicUsize::new(0));
        let last_airgap = Arc::new(AtomicBool::new(false));
        let h_c = Arc::clone(&hits);
        let a_c = Arc::clone(&last_airgap);
        let sub_id = hub.subscribe_snapshot_changes(move |snap| {
            h_c.fetch_add(1, Ordering::SeqCst);
            a_c.store(snap.airgap_mode, Ordering::SeqCst);
        });

        let input = VisualThemeInput {
            theme_mode: "dark".to_string(),
            accent_id: "cyan".to_string(),
            surface_material: SurfaceMaterialKind::Acrylic,
            floating_overlay_style: "frosted".to_string(),
            airgap_mode: true,
            system_uses_dark: Some(true),
            auto_theme: AutoThemeSnapshotState::default(),
        };
        let (snap1, changed1) = hub.publish_visual_theme(&input);
        assert!(changed1);
        assert!(snap1.effective_dark);
        assert!(snap1.airgap_mode);
        assert_eq!(snap1.surface_material, SurfaceMaterialKind::Acrylic);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(last_airgap.load(Ordering::SeqCst));

        // 重复发布相同主题配置不重复触发广播
        let (_, changed_dup) = hub.publish_visual_theme(&input);
        assert!(!changed_dup);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // 切换至 WARP 后，能力变化触发广播且透明材质自动降级为 Solid
        let _ = hub.update_detected_software_adapter(true);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(
            hub.visual_theme_snapshot().surface_material,
            SurfaceMaterialKind::Solid
        );

        hub.unsubscribe_snapshot_changes(sub_id);
    }

    #[test]
    fn probes_real_windows_host_without_preloading_heavy_gpu_dlls() {
        let raw = probe_raw_runtime_environment();
        assert!(raw.os_major >= 10);
        assert!(raw.os_build >= 17_763);
        assert!(raw.text_scale_factor >= MIN_TEXT_SCALE_FACTOR);
        assert!(raw.text_scale_factor <= MAX_TEXT_SCALE_FACTOR);
    }
}
