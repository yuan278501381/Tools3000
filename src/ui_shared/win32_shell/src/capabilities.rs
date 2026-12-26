// ─────────────────────────────────────────────────────────────────────────────
// capabilities.rs — Tools3000 12 维全域兼容性运行时能力中枢 (SSOT)
//
// 面向 Win10 / Win11 / Windows Server / VM / RDP / WARP / 高对比度 / 透明关闭 /
// 减弱动效 / 辅助功能文本缩放（x64 & ARM64 原生通用）：
//   1. 与 C++ 侧 `RuntimeCapabilities` 保持 100% 同名同语义的纯函数推导模型；
//   2. 原生探测 `RtlGetVersion`（含 `wProductType` 区分 Server）、`DwmIsCompositionEnabled`、
//      `EnableTransparency`、`TextScaleFactor`、`SPI_GETHIGHCONTRAST`、
//      `SPI_GETCLIENTAREAANIMATION`、`SM_REMOTESESSION` 与 DXGI 适配器环境；
//   3. 内建 5 个混沌仿真开关 (`TOOLS3000_SIMULATE_*`)，支持在 Win11 开发机一键复现
//      Win10 / WARP / 高对比度 / 减弱动效 / 文本放大场景；
//   4. 线程安全 `OnceLock<RwLock<RuntimeCapabilities>>` 缓存，支持运行期响应系统设置变更热刷新。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::hardware_probe::{GpuAdapterClass, RenderFallbackPolicy};

/// Windows 11 首个正式版内核 Build 号 (21H2)
pub const WIN11_MIN_BUILD: u32 = 22000;
/// Windows 11 22H2+ 官方 `DWMWA_SYSTEMBACKDROP_TYPE` (Mica / MicaAlt / Acrylic) 最低 Build 号
pub const WIN11_BACKDROP_MIN_BUILD: u32 = 22621;
/// 混沌仿真 `TOOLS3000_SIMULATE_WIN10=1` 使用的 Windows 10 22H2 基准 Build 号
pub const WIN10_SIMULATED_BUILD: u32 = 19045;
/// Windows 辅助功能「文本大小 (TextScaleFactor)」合法缩放区间
pub const MIN_TEXT_SCALE_FACTOR: f32 = 1.0;
pub const MAX_TEXT_SCALE_FACTOR: f32 = 2.25;

/// 渲染硬件档位分级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderTier {
    /// 本地物理独显/核显且 DWM 合成健康：允许完整硬件合成与材质特效
    HardwareFull,
    /// 虚拟机 3D / RDP 远程会话 / Windows Server / 无 DWM：保留基础硬件路径但关闭高开销透明模糊
    HardwareReduced,
    /// Microsoft Basic Render Driver / 低显存虚拟机 / 强制或仿真 WARP：纯软件光栅化保守路径
    SoftwareWarp,
}

/// 窗口背景材质能力档位分级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropTier {
    /// Windows 11 22H2+ 且 DWM 与系统透明效果开启、硬件满血、非高对比度
    Win11MicaAndAcrylic,
    /// Win10 / Win11 21H2 / Server / VM / RDP / WARP / 关闭系统透明效果：平滑降级纯色实底
    LegacySolid,
    /// 系统高对比度模式（或混沌仿真高对比度）：强制纯色极高对比实底（最高优先级）
    HighContrast,
}

/// 混沌仿真环境变量覆写集合（与 C++ 侧 `RuntimeChaosOverrides` 100% 同名同语义）
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeChaosOverrides {
    /// `TOOLS3000_SIMULATE_WARP=1`
    pub simulate_warp: bool,
    /// `TOOLS3000_SIMULATE_WIN10=1`
    pub simulate_win10: bool,
    /// `TOOLS3000_SIMULATE_HIGH_CONTRAST=1`
    pub simulate_high_contrast: bool,
    /// `TOOLS3000_SIMULATE_REDUCED_MOTION=1`
    pub simulate_reduced_motion: bool,
    /// `TOOLS3000_SIMULATE_TEXT_SCALE=1.5`（钳制至 `1.0..=2.25`）
    pub simulate_text_scale: Option<f32>,
}

/// 原始操作系统与图形硬件探测输入（纯数据快照，便于零副作用单元测试）
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawRuntimeEnv {
    pub os_build: u32,
    pub is_windows_server: bool,
    pub is_remote_session: bool,
    pub dwm_composition_enabled: bool,
    pub transparency_enabled: bool,
    pub high_contrast: bool,
    pub reduced_motion: bool,
    pub text_scale_factor: f32,
    pub gpu_adapter_class: GpuAdapterClass,
    pub gpu_recommended_policy: RenderFallbackPolicy,
}

impl Default for RawRuntimeEnv {
    fn default() -> Self {
        Self {
            os_build: 22631,
            is_windows_server: false,
            is_remote_session: false,
            dwm_composition_enabled: true,
            transparency_enabled: true,
            high_contrast: false,
            reduced_motion: false,
            text_scale_factor: MIN_TEXT_SCALE_FACTOR,
            gpu_adapter_class: GpuAdapterClass::DiscreteGpu,
            gpu_recommended_policy: RenderFallbackPolicy::HardwareDx11,
        }
    }
}

/// 全域运行时兼容性能力快照（SSOT，全仓 Win32 / GPUI / Slint 统一消费）
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilities {
    pub os_build: u32,
    pub is_win11: bool,
    pub is_windows_server: bool,
    pub is_remote_session: bool,
    pub dwm_composition_enabled: bool,
    pub transparency_enabled: bool,
    pub high_contrast: bool,
    pub reduced_motion: bool,
    pub text_scale_factor: f32,
    pub render_tier: RenderTier,
    pub backdrop_tier: BackdropTier,
    pub chaos_active: bool,
    pub revision: u64,
}

impl RuntimeCapabilities {
    /// 当前是否具备开启 Win11 硬件 Mica / MicaAlt / Acrylic 的全部前置条件
    #[inline]
    pub const fn supports_win11_backdrop(&self) -> bool {
        matches!(self.backdrop_tier, BackdropTier::Win11MicaAndAcrylic)
    }
}

/// 将任意浮点文本缩放值安全钳制至 `1.0..=2.25`（非有限值安全回退 `1.0`）
#[inline]
pub fn clamp_text_scale_factor(raw: f32) -> f32 {
    if !raw.is_finite() {
        return MIN_TEXT_SCALE_FACTOR;
    }
    raw.clamp(MIN_TEXT_SCALE_FACTOR, MAX_TEXT_SCALE_FACTOR)
}

/// 解析布尔型混沌环境变量值（兼容 `"1"`, `"true"`, `"yes"`, `"on"`，大小写不敏感）
pub fn parse_env_bool(raw: Option<&str>) -> bool {
    raw.map(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
    .unwrap_or(false)
}

/// 解析 `TOOLS3000_SIMULATE_TEXT_SCALE` 环境变量（支持 `"1.5"` 或 `"150"` / `"150%"`，钳制 `1.0..=2.25`）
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

impl RuntimeChaosOverrides {
    /// 从当前进程环境变量构造混沌覆写集
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// 纯函数：通过自定义键值查找器构造混沌覆写集（便于无环境变量污染的并发单元测试）
    pub fn from_lookup<F>(mut lookup: F) -> Self
    where
        F: FnMut(&str) -> Option<String>,
    {
        let simulate_warp = parse_env_bool(lookup("TOOLS3000_SIMULATE_WARP").as_deref());
        let simulate_win10 = parse_env_bool(lookup("TOOLS3000_SIMULATE_WIN10").as_deref());
        let simulate_high_contrast =
            parse_env_bool(lookup("TOOLS3000_SIMULATE_HIGH_CONTRAST").as_deref());
        let simulate_reduced_motion =
            parse_env_bool(lookup("TOOLS3000_SIMULATE_REDUCED_MOTION").as_deref());
        let simulate_text_scale =
            parse_env_text_scale(lookup("TOOLS3000_SIMULATE_TEXT_SCALE").as_deref());

        Self {
            simulate_warp,
            simulate_win10,
            simulate_high_contrast,
            simulate_reduced_motion,
            simulate_text_scale,
        }
    }

    /// 是否激活了任一混沌仿真开关
    #[inline]
    pub const fn is_any_active(&self) -> bool {
        self.simulate_warp
            || self.simulate_win10
            || self.simulate_high_contrast
            || self.simulate_reduced_motion
            || self.simulate_text_scale.is_some()
    }
}

/// 纯函数：依据原始系统探测输入与混沌仿真覆写，确定性推导出 `RuntimeCapabilities`（与 C++ 侧 100% 语义对齐）
pub fn resolve_runtime_capabilities(
    raw: &RawRuntimeEnv,
    chaos: &RuntimeChaosOverrides,
) -> RuntimeCapabilities {
    let chaos_active = chaos.is_any_active();
    let is_windows_server = raw.is_windows_server;
    let is_remote_session = raw.is_remote_session;
    let dwm_composition_enabled = raw.dwm_composition_enabled;

    let (os_build, is_win11) = if chaos.simulate_win10 {
        let clamped_build = if raw.os_build > 0 && raw.os_build < WIN11_MIN_BUILD {
            raw.os_build
        } else {
            WIN10_SIMULATED_BUILD
        };
        (clamped_build, false)
    } else {
        (
            raw.os_build,
            raw.os_build >= WIN11_MIN_BUILD && !is_windows_server,
        )
    };

    let high_contrast = raw.high_contrast || chaos.simulate_high_contrast;
    let transparency_enabled = raw.transparency_enabled && !high_contrast;
    let reduced_motion =
        raw.reduced_motion || is_remote_session || chaos.simulate_reduced_motion;
    let text_scale_factor = match chaos.simulate_text_scale {
        Some(ov) => clamp_text_scale_factor(ov),
        None => clamp_text_scale_factor(raw.text_scale_factor),
    };

    let render_tier = if chaos.simulate_warp
        || matches!(raw.gpu_recommended_policy, RenderFallbackPolicy::SoftwareWarp)
        || matches!(
            raw.gpu_adapter_class,
            GpuAdapterClass::SoftwareWarp | GpuAdapterClass::Unknown
        ) {
        RenderTier::SoftwareWarp
    } else if is_remote_session
        || is_windows_server
        || !dwm_composition_enabled
        || matches!(raw.gpu_adapter_class, GpuAdapterClass::VirtualGpu)
    {
        RenderTier::HardwareReduced
    } else {
        RenderTier::HardwareFull
    };

    let backdrop_tier = if high_contrast {
        BackdropTier::HighContrast
    } else if is_win11
        && os_build >= WIN11_BACKDROP_MIN_BUILD
        && dwm_composition_enabled
        && transparency_enabled
        && matches!(render_tier, RenderTier::HardwareFull)
    {
        BackdropTier::Win11MicaAndAcrylic
    } else {
        BackdropTier::LegacySolid
    };

    RuntimeCapabilities {
        os_build,
        is_win11,
        is_windows_server,
        is_remote_session,
        dwm_composition_enabled,
        transparency_enabled,
        high_contrast,
        reduced_motion,
        text_scale_factor,
        render_tier,
        backdrop_tier,
        chaos_active,
        revision: 1,
    }
}

/// 比较两份能力快照除 `revision` 外的所有业务字段是否完全一致
#[inline]
fn capabilities_payload_eq(a: &RuntimeCapabilities, b: &RuntimeCapabilities) -> bool {
    a.os_build == b.os_build
        && a.is_win11 == b.is_win11
        && a.is_windows_server == b.is_windows_server
        && a.is_remote_session == b.is_remote_session
        && a.dwm_composition_enabled == b.dwm_composition_enabled
        && a.transparency_enabled == b.transparency_enabled
        && a.high_contrast == b.high_contrast
        && a.reduced_motion == b.reduced_motion
        && a.text_scale_factor.to_bits() == b.text_scale_factor.to_bits()
        && a.render_tier == b.render_tier
        && a.backdrop_tier == b.backdrop_tier
        && a.chaos_active == b.chaos_active
}

// ─────────────────────────────────────────────────────────────────────────────
// Windows 原生硬件与系统偏好探测（x64 / ARM64 通用，零额外 Cargo feature 依赖）
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(windows)]
#[repr(C)]
struct RtlOsVersionInfoExW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
    w_service_pack_major: u16,
    w_service_pack_minor: u16,
    w_suite_mask: u16,
    w_product_type: u8,
    w_reserved: u8,
}

#[cfg(windows)]
const VER_NT_WORKSTATION: u8 = 1;

#[cfg(windows)]
#[repr(C)]
struct HighContrastW {
    cb_size: u32,
    dw_flags: u32,
    lpsz_default_scheme: *mut u16,
}

#[cfg(windows)]
const SPI_GETHIGHCONTRAST_CODE: u32 = 0x0042;
#[cfg(windows)]
const HCF_HIGHCONTRASTON_FLAG: u32 = 0x0000_0001;
#[cfg(windows)]
const HKEY_CURRENT_USER_RAW: isize = -2147483647_isize; // 0x80000001
#[cfg(windows)]
const RRF_RT_REG_DWORD_FLAG: u32 = 0x0000_0010;

#[cfg(windows)]
fn query_hkcu_dword(sub_key: &str, value_name: &str) -> Option<u32> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut core::ffi::c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }
    let sub_key_w: Vec<u16> = sub_key.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut data: u32 = 0;
    let mut cb: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER_RAW,
            sub_key_w.as_ptr(),
            val_w.as_ptr(),
            RRF_RT_REG_DWORD_FLAG,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut cb,
        )
    };
    if status == 0 {
        Some(data)
    } else {
        None
    }
}

#[cfg(windows)]
pub(crate) fn query_os_build_and_server() -> (u32, bool) {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(lp_version_information: *mut RtlOsVersionInfoExW) -> i32;
    }
    let mut info = RtlOsVersionInfoExW {
        dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoExW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0u16; 128],
        w_service_pack_major: 0,
        w_service_pack_minor: 0,
        w_suite_mask: 0,
        w_product_type: 0,
        w_reserved: 0,
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 {
        let is_server = info.w_product_type != 0 && info.w_product_type != VER_NT_WORKSTATION;
        (info.dw_build_number, is_server)
    } else {
        (0, false)
    }
}

#[cfg(windows)]
fn query_high_contrast_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut hc = HighContrastW {
        cb_size: std::mem::size_of::<HighContrastW>() as u32,
        dw_flags: 0,
        lpsz_default_scheme: std::ptr::null_mut(),
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SYSTEM_PARAMETERS_INFO_ACTION(SPI_GETHIGHCONTRAST_CODE),
            hc.cb_size,
            Some((&mut hc as *mut HighContrastW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    ok && (hc.dw_flags & HCF_HIGHCONTRASTON_FLAG) != 0
}

#[cfg(windows)]
fn query_reduced_motion_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut anim_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut anim_enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    ok && anim_enabled == 0
}

/// 采集当前本机真实 OS / DWM / 注册表 / 辅助功能 / DXGI 环境快照
pub fn probe_raw_runtime_env() -> RawRuntimeEnv {
    #[cfg(windows)]
    {
        use crate::hardware_probe::probe_windows_gpu_environment;
        use windows::Win32::Graphics::Dwm::DwmIsCompositionEnabled;
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};

        let (os_build, is_windows_server) = query_os_build_and_server();
        let is_remote_session = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
        let dwm_composition_enabled = unsafe {
            DwmIsCompositionEnabled()
                .map(|b| b.as_bool())
                .unwrap_or(false)
        };
        let transparency_enabled = query_hkcu_dword(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            "EnableTransparency",
        )
        .map(|v| v != 0)
        .unwrap_or(true);
        let high_contrast = query_high_contrast_enabled();
        let reduced_motion = query_reduced_motion_enabled();
        let text_scale_factor = query_hkcu_dword(
            "Software\\Microsoft\\Accessibility",
            "TextScaleFactor",
        )
        .filter(|&pct| (100..=225).contains(&pct))
        .map(|pct| clamp_text_scale_factor(pct as f32 / 100.0))
        .unwrap_or(MIN_TEXT_SCALE_FACTOR);

        let gpu = probe_windows_gpu_environment();
        RawRuntimeEnv {
            os_build,
            is_windows_server,
            is_remote_session: is_remote_session || gpu.is_remote_session,
            dwm_composition_enabled,
            transparency_enabled,
            high_contrast,
            reduced_motion,
            text_scale_factor,
            gpu_adapter_class: gpu.adapter_class,
            gpu_recommended_policy: gpu.recommended_policy,
        }
    }
    #[cfg(not(windows))]
    {
        RawRuntimeEnv {
            os_build: 0,
            is_windows_server: false,
            is_remote_session: false,
            dwm_composition_enabled: false,
            transparency_enabled: true,
            high_contrast: false,
            reduced_motion: false,
            text_scale_factor: MIN_TEXT_SCALE_FACTOR,
            gpu_adapter_class: GpuAdapterClass::SoftwareWarp,
            gpu_recommended_policy: RenderFallbackPolicy::SoftwareWarp,
        }
    }
}

static RUNTIME_CAPABILITIES_CACHE: OnceLock<RwLock<RuntimeCapabilities>> = OnceLock::new();
static RUNTIME_CAPABILITIES_REV: AtomicU64 = AtomicU64::new(1);

fn probe_resolved_now() -> RuntimeCapabilities {
    let raw = probe_raw_runtime_env();
    let chaos = RuntimeChaosOverrides::from_env();
    resolve_runtime_capabilities(&raw, &chaos)
}

fn capabilities_lock() -> &'static RwLock<RuntimeCapabilities> {
    RUNTIME_CAPABILITIES_CACHE.get_or_init(|| {
        let mut init = probe_resolved_now();
        init.revision = RUNTIME_CAPABILITIES_REV.load(Ordering::Acquire);
        RwLock::new(init)
    })
}

/// 读取当前进程缓存的 `RuntimeCapabilities`（O(1) 读锁，零堆分配）
pub fn runtime_capabilities() -> RuntimeCapabilities {
    match capabilities_lock().read() {
        Ok(guard) => *guard,
        Err(poisoned) => *poisoned.into_inner(),
    }
}

/// 重新探测本机系统设置与硬件能力并原子更新缓存；仅在能力字段发生实质变更时递增 `revision`
pub fn refresh_runtime_capabilities() -> RuntimeCapabilities {
    let mut next = probe_resolved_now();
    let lock = capabilities_lock();
    let mut guard = match lock.write() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if capabilities_payload_eq(&guard, &next) {
        return *guard;
    }
    let next_rev = RUNTIME_CAPABILITIES_REV.fetch_add(1, Ordering::AcqRel) + 1;
    next.revision = next_rev;
    *guard = next;
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win11_physical_desktop_resolves_hardware_full_and_mica_backdrop() {
        let raw = RawRuntimeEnv {
            os_build: 22631,
            is_windows_server: false,
            is_remote_session: false,
            dwm_composition_enabled: true,
            transparency_enabled: true,
            high_contrast: false,
            reduced_motion: false,
            text_scale_factor: 1.0,
            gpu_adapter_class: GpuAdapterClass::DiscreteGpu,
            gpu_recommended_policy: RenderFallbackPolicy::HardwareDx11,
        };
        let caps = resolve_runtime_capabilities(&raw, &RuntimeChaosOverrides::default());
        assert_eq!(caps.os_build, 22631);
        assert!(caps.is_win11);
        assert!(!caps.is_windows_server);
        assert!(!caps.is_remote_session);
        assert!(caps.dwm_composition_enabled);
        assert!(caps.transparency_enabled);
        assert!(!caps.high_contrast);
        assert!(!caps.reduced_motion);
        assert!((caps.text_scale_factor - 1.0).abs() < 0.001);
        assert_eq!(caps.render_tier, RenderTier::HardwareFull);
        assert_eq!(caps.backdrop_tier, BackdropTier::Win11MicaAndAcrylic);
        assert!(caps.supports_win11_backdrop());
        assert!(!caps.chaos_active);
        assert_eq!(caps.revision, 1);
    }

    #[test]
    fn win10_win11_21h2_and_transparency_off_degrade_to_legacy_solid() {
        let win10 = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 19045,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(!win10.is_win11);
        assert_eq!(win10.render_tier, RenderTier::HardwareFull);
        assert_eq!(win10.backdrop_tier, BackdropTier::LegacySolid);
        assert!(!win10.supports_win11_backdrop());

        // Win11 21H2 (Build 22000) 无官方 DWMWA_SYSTEMBACKDROP_TYPE
        let win11_21h2 = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 22000,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(win11_21h2.is_win11);
        assert_eq!(win11_21h2.backdrop_tier, BackdropTier::LegacySolid);

        // Win11 22H2+ 关闭系统透明效果 (EnableTransparency=0)
        let trans_off = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 22631,
                transparency_enabled: false,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(!trans_off.transparency_enabled);
        assert_eq!(trans_off.backdrop_tier, BackdropTier::LegacySolid);
        assert!(!trans_off.supports_win11_backdrop());
    }

    #[test]
    fn windows_server_rdp_virtual_gpu_and_warp_classify_tiers_accurately() {
        let server_2022 = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 20348,
                is_windows_server: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(server_2022.is_windows_server);
        assert!(!server_2022.is_win11);
        assert_eq!(server_2022.render_tier, RenderTier::HardwareReduced);
        assert_eq!(server_2022.backdrop_tier, BackdropTier::LegacySolid);

        let server_2025 = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 26100,
                is_windows_server: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(server_2025.is_windows_server);
        assert!(!server_2025.is_win11);
        assert_eq!(server_2025.render_tier, RenderTier::HardwareReduced);
        assert_eq!(server_2025.backdrop_tier, BackdropTier::LegacySolid);

        let rdp = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 22631,
                is_remote_session: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(rdp.is_remote_session);
        assert!(rdp.reduced_motion);
        assert_eq!(rdp.render_tier, RenderTier::HardwareReduced);
        assert_eq!(rdp.backdrop_tier, BackdropTier::LegacySolid);

        let vm_3d = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 22631,
                gpu_adapter_class: GpuAdapterClass::VirtualGpu,
                gpu_recommended_policy: RenderFallbackPolicy::HardwareDx11,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert_eq!(vm_3d.render_tier, RenderTier::HardwareReduced);
        assert_eq!(vm_3d.backdrop_tier, BackdropTier::LegacySolid);

        let warp = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 22631,
                gpu_adapter_class: GpuAdapterClass::SoftwareWarp,
                gpu_recommended_policy: RenderFallbackPolicy::SoftwareWarp,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert_eq!(warp.render_tier, RenderTier::SoftwareWarp);
        assert_eq!(warp.backdrop_tier, BackdropTier::LegacySolid);
    }

    #[test]
    fn high_contrast_overrides_win11_backdrop_and_disables_transparency() {
        let hc = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                os_build: 26100,
                high_contrast: true,
                transparency_enabled: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!(hc.high_contrast);
        assert!(!hc.transparency_enabled);
        assert_eq!(hc.backdrop_tier, BackdropTier::HighContrast);
        assert!(!hc.supports_win11_backdrop());
    }

    #[test]
    fn all_five_chaos_overrides_and_text_scale_clamping_work_deterministically() {
        let base = RawRuntimeEnv::default();

        // 1. TOOLS3000_SIMULATE_WARP=1
        let c_warp = RuntimeChaosOverrides::from_lookup(|k| {
            (k == "TOOLS3000_SIMULATE_WARP").then(|| "1".to_string())
        });
        assert!(c_warp.is_any_active());
        let r_warp = resolve_runtime_capabilities(&base, &c_warp);
        assert!(r_warp.chaos_active);
        assert_eq!(r_warp.render_tier, RenderTier::SoftwareWarp);
        assert_eq!(r_warp.backdrop_tier, BackdropTier::LegacySolid);

        // 2. TOOLS3000_SIMULATE_WIN10=1
        let c_w10 = RuntimeChaosOverrides::from_lookup(|k| {
            (k == "TOOLS3000_SIMULATE_WIN10").then(|| "true".to_string())
        });
        let r_w10 = resolve_runtime_capabilities(&base, &c_w10);
        assert!(r_w10.chaos_active);
        assert!(!r_w10.is_win11);
        assert_eq!(r_w10.os_build, WIN10_SIMULATED_BUILD);
        assert_eq!(r_w10.backdrop_tier, BackdropTier::LegacySolid);
        assert!(!r_w10.supports_win11_backdrop());

        // 3. TOOLS3000_SIMULATE_HIGH_CONTRAST=1
        let c_hc = RuntimeChaosOverrides::from_lookup(|k| {
            (k == "TOOLS3000_SIMULATE_HIGH_CONTRAST").then(|| "yes".to_string())
        });
        let r_hc = resolve_runtime_capabilities(&base, &c_hc);
        assert!(r_hc.chaos_active);
        assert!(r_hc.high_contrast);
        assert!(!r_hc.transparency_enabled);
        assert_eq!(r_hc.backdrop_tier, BackdropTier::HighContrast);

        // 4. TOOLS3000_SIMULATE_REDUCED_MOTION=1
        let c_rm = RuntimeChaosOverrides::from_lookup(|k| {
            (k == "TOOLS3000_SIMULATE_REDUCED_MOTION").then(|| "on".to_string())
        });
        let r_rm = resolve_runtime_capabilities(&base, &c_rm);
        assert!(r_rm.chaos_active);
        assert!(r_rm.reduced_motion);

        // 5. TOOLS3000_SIMULATE_TEXT_SCALE 正常解析与上下界钳制（1.0..=2.25）
        let c_ts_mid = RuntimeChaosOverrides::from_lookup(|k| {
            (k == "TOOLS3000_SIMULATE_TEXT_SCALE").then(|| "1.5".to_string())
        });
        let r_ts_mid = resolve_runtime_capabilities(&base, &c_ts_mid);
        assert!(r_ts_mid.chaos_active);
        assert!((r_ts_mid.text_scale_factor - 1.5).abs() < 0.001);

        // 支持百分比与超界钳制
        assert_eq!(parse_env_text_scale(Some("175%")), Some(1.75));
        assert_eq!(parse_env_text_scale(Some("0.5")), Some(MIN_TEXT_SCALE_FACTOR));
        assert_eq!(parse_env_text_scale(Some("5.0")), Some(MAX_TEXT_SCALE_FACTOR));
        assert_eq!(parse_env_text_scale(Some("300%")), Some(MAX_TEXT_SCALE_FACTOR));
        assert_eq!(parse_env_text_scale(Some("abc")), None);
        assert_eq!(parse_env_text_scale(Some("NaN")), None);
        assert_eq!(parse_env_text_scale(Some("-1.2")), None);

        // 原始输入 text_scale_factor 同样钳制
        let r_nan = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                text_scale_factor: f32::NAN,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!((r_nan.text_scale_factor - 1.0).abs() < 0.001);
        let r_huge = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                text_scale_factor: 9.0,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert!((r_huge.text_scale_factor - MAX_TEXT_SCALE_FACTOR).abs() < 0.001);
    }

    #[test]
    fn backdrop_capability_report_respects_win10_high_contrast_transparency_and_warp_simulation() {
        use crate::chrome::backdrop_capability_report_from_runtime;

        let base = RawRuntimeEnv::default();

        // 正常 Win11 物理机：启用硬件材质
        let win11_caps = resolve_runtime_capabilities(&base, &RuntimeChaosOverrides::default());
        let win11_rep = backdrop_capability_report_from_runtime(&win11_caps);
        assert!(win11_rep.supports_win11_backdrop);
        assert_eq!(win11_rep.windows_build, 22631);
        assert!(!win11_rep.is_software_or_remote);

        // TOOLS3000_SIMULATE_WIN10=1：立刻降级，build 回退 19045
        let sim_win10_caps = resolve_runtime_capabilities(
            &base,
            &RuntimeChaosOverrides {
                simulate_win10: true,
                ..Default::default()
            },
        );
        let sim_win10_rep = backdrop_capability_report_from_runtime(&sim_win10_caps);
        assert!(!sim_win10_rep.supports_win11_backdrop);
        assert_eq!(sim_win10_rep.windows_build, WIN10_SIMULATED_BUILD);
        assert!(sim_win10_rep.summary_zh.contains("19045"));

        // TOOLS3000_SIMULATE_HIGH_CONTRAST=1：强制关闭半透材质
        let sim_hc_caps = resolve_runtime_capabilities(
            &base,
            &RuntimeChaosOverrides {
                simulate_high_contrast: true,
                ..Default::default()
            },
        );
        let sim_hc_rep = backdrop_capability_report_from_runtime(&sim_hc_caps);
        assert!(!sim_hc_rep.supports_win11_backdrop);
        assert!(sim_hc_rep.summary_zh.contains("高对比度"));

        // 关闭系统透明效果 (EnableTransparency=0)：平滑降级纯净瓷纸
        let trans_off_caps = resolve_runtime_capabilities(
            &RawRuntimeEnv {
                transparency_enabled: false,
                ..base
            },
            &RuntimeChaosOverrides::default(),
        );
        let trans_off_rep = backdrop_capability_report_from_runtime(&trans_off_caps);
        assert!(!trans_off_rep.supports_win11_backdrop);
        assert!(trans_off_rep.summary_zh.contains("透明效果"));

        // TOOLS3000_SIMULATE_WARP=1：标记软件渲染并关闭半透材质
        let sim_warp_caps = resolve_runtime_capabilities(
            &base,
            &RuntimeChaosOverrides {
                simulate_warp: true,
                ..Default::default()
            },
        );
        let sim_warp_rep = backdrop_capability_report_from_runtime(&sim_warp_caps);
        assert!(!sim_warp_rep.supports_win11_backdrop);
        assert!(sim_warp_rep.is_software_or_remote);
    }

    #[cfg(windows)]
    #[test]
    fn windows_ffi_structs_match_exact_abi_layout() {
        assert_eq!(std::mem::size_of::<RtlOsVersionInfoExW>(), 284);
        assert!(std::mem::size_of::<HighContrastW>() >= 12);
        let caps = runtime_capabilities();
        assert!(caps.revision >= 1);
        assert!(
            caps.text_scale_factor >= MIN_TEXT_SCALE_FACTOR
                && caps.text_scale_factor <= MAX_TEXT_SCALE_FACTOR
        );
    }
}
