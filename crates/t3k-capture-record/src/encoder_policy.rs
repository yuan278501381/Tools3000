//! 录屏双轨硬件/软件编码器策略、诚实能力判定与持久化崩溃熔断黑名单 (`#536` SSOT)。
//!
//! 固化全部历史红线：
//! 1. **双轨硬件编码候选排序**：
//!    - 轨道 1：按 DXGI `VendorId` 与 CPU 架构精准剪枝独显硬编（`nvenc` / `amf` 全架构含 ARM64，
//!      `qsv` 仅 x64 允许、ARM64 自动跳过）；
//!    - 轨道 2：纯 Windows 原生 `MfD3d11Encoder` (`h264_d3d11_mf` / `hevc_d3d11_mf`，x64 & ARM64 通用)；
//!    - 兼容层：FFmpeg `h264_mf` / `hevc_mf`（严格核验硬件，绝不伪报）；
//!    - 兜底层：高稳软件编码 (`libx264` / `libopenh264` / `libx265` / `mpeg4` / `libvpx-vp9`)；
//! 2. **诚实硬件能力判定** (`resolve_actual_hardware_encoder_flag`)：
//!    严禁将 `h264_mf` / `hevc_mf` 软件回退（`mf_pass >= 1`）或未验证硬件标志伪报为 `hardware_encoder = true`；
//! 3. **持久化崩溃编码器熔断黑名单**：
//!    支持从 SHM 尾部 `RecProbeStatusSlot(48B)` 读取卡死/崩溃编码器名并按 `vendor/device/drv/os_build`
//!    环境指纹持久化熔断（7 天自动过期或驱动升级后自动重探）。

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::atomic_write_str;
use windows::Win32::Foundation::HMODULE;
#[cfg(feature = "full")]
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
#[cfg(feature = "full")]
use windows::core::{GUID, HRESULT, Interface, PCSTR};
use windows::core::PCWSTR;

use crate::constants::{
    ENCODER_BLOCK_TTL_SECONDS, ENCODER_CACHE_FILE_NAME, ENCODER_CACHE_SCHEMA_VERSION,
    HIGH_RES_HEVC_UPGRADE_AREA_PX, MF_D3D11_H264_ENCODER_ID, MF_D3D11_HEVC_ENCODER_ID,
    REC_INIT_TIMEOUT_MS, TOTAL_HW_PROBE_BUDGET_MS,
};
#[cfg(feature = "full")]
use crate::mf_d3d11::probe_mf_d3d11_hardware_encoders;
use crate::wasapi_capture::{AudioDeviceInfo, enumerate_audio_devices};
use crate::worker_protocol::RecProbeStatusSlot;

#[cfg(not(feature = "full"))]
#[derive(Debug, Clone, Default)]
struct ClientMfProbeFallback {
    mf_runtime_available: bool,
    d3d11_available: bool,
    d3d11_feature_level: u32,
    h264_hardware_mft_available: bool,
    hevc_hardware_mft_available: bool,
    h264_mft_names: Vec<String>,
    hevc_mft_names: Vec<String>,
    detail_error: String,
}

#[cfg(not(feature = "full"))]
fn probe_mf_hardware_summary() -> ClientMfProbeFallback {
    ClientMfProbeFallback {
        detail_error: "client_mode_no_mf_d3d11".to_string(),
        ..ClientMfProbeFallback::default()
    }
}

#[cfg(feature = "full")]
fn probe_mf_hardware_summary() -> crate::mf_d3d11::MfHardwareEncoderProbeResult {
    probe_mf_d3d11_hardware_encoders()
}

/// 录屏目标容器与编码格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordFormat {
    #[serde(rename = "mp4_h264")]
    Mp4H264 = 0,
    #[serde(rename = "mp4_h265")]
    Mp4H265 = 1,
    #[serde(rename = "webm_vp9")]
    WebmVp9 = 2,
    #[serde(rename = "gif")]
    Gif = 3,
}

impl RecordFormat {
    pub fn from_wire_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Mp4H264),
            1 => Some(Self::Mp4H265),
            2 => Some(Self::WebmVp9),
            3 => Some(Self::Gif),
            _ => None,
        }
    }

    pub const fn to_wire_i32(self) -> i32 {
        self as i32
    }

    pub fn parse_str(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "mp4" | "mp4_h264" | "h264" => Some(Self::Mp4H264),
            "mp4_h265" | "hevc" | "h265" => Some(Self::Mp4H265),
            "webm" | "webm_vp9" | "vp9" => Some(Self::WebmVp9),
            "gif" => Some(Self::Gif),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mp4H264 => "mp4_h264",
            Self::Mp4H265 => "mp4_h265",
            Self::WebmVp9 => "webm_vp9",
            Self::Gif => "gif",
        }
    }

    pub const fn file_extension(self) -> &'static str {
        match self {
            Self::Mp4H264 | Self::Mp4H265 => ".mp4",
            Self::WebmVp9 => ".webm",
            Self::Gif => ".gif",
        }
    }
}

/// 编码器加速偏好模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordEncoderMode {
    #[default]
    Auto = 0,
    HardwareOnly = 1,
    SoftwareOnly = 2,
}

impl RecordEncoderMode {
    pub fn parse_str(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "hardware" | "hw" => Self::HardwareOnly,
            "software" | "sw" => Self::SoftwareOnly,
            _ => Self::Auto,
        }
    }

    pub fn from_wire_i32(value: i32) -> Self {
        match value {
            1 => Self::HardwareOnly,
            2 => Self::SoftwareOnly,
            _ => Self::Auto,
        }
    }

    pub const fn to_wire_i32(self) -> i32 {
        self as i32
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::HardwareOnly => "hardware",
            Self::SoftwareOnly => "software",
        }
    }
}

/// DXGI 显卡 PCI 厂商枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    #[default]
    Unknown = 0,
    Nvidia = 0x10DE,
    Intel = 0x8086,
    Amd = 0x1002,
}

impl GpuVendor {
    pub const fn from_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            0x10DE => Self::Nvidia,
            0x8086 => Self::Intel,
            0x1002 => Self::Amd,
            _ => Self::Unknown,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Nvidia => "nvidia",
            Self::Intel => "intel",
            Self::Amd => "amd",
            Self::Unknown => "unknown",
        }
    }
}

/// 目标 CPU 架构（用于离线确定性验证 x64 / ARM64 编码器剪枝差异）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetArch {
    X64,
    Arm64,
}

impl TargetArch {
    #[inline]
    pub const fn current() -> Self {
        #[cfg(target_arch = "aarch64")]
        {
            Self::Arm64
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            Self::X64
        }
    }
}

/// 判断编码器名称是否归属硬件加速编码器家族。
#[inline]
pub fn is_hardware_encoder_codec_name(name: &str) -> bool {
    name.contains("_nvenc")
        || name.contains("_qsv")
        || name.contains("_amf")
        || name.contains("_mf")
}

/// 判断编码器名称是否为纯 Windows 原生 D3D11 + Media Foundation 编码器。
#[inline]
pub fn is_native_d3d11_mf_codec(name: &str) -> bool {
    name == MF_D3D11_H264_ENCODER_ID || name == MF_D3D11_HEVC_ENCODER_ID
}

/// 按 CPU 架构剪枝不兼容的硬件编码器：
/// - `nvenc` / `amf` 全架构（x64 + ARM64）均允许尝试；
/// - `qsv` (Intel Quick Sync Video) 仅在 x64 架构允许，ARM64 下直接剪枝跳过。
#[inline]
pub fn is_arch_incompatible_codec(codec_name: &str, arch: TargetArch) -> bool {
    arch == TargetArch::Arm64 && codec_name.contains("_qsv")
}

/// 按 DXGI 主显卡厂商剪枝跨厂商专有硬编（如 AMD 卡跳过 nvenc/qsv，杜绝无效探测挂起）。
#[inline]
pub fn is_vendor_specific_mismatch(codec_name: &str, primary_vendor: GpuVendor) -> bool {
    if primary_vendor == GpuVendor::Unknown {
        return false;
    }
    if codec_name.contains("_nvenc") && primary_vendor != GpuVendor::Nvidia {
        return true;
    }
    if codec_name.contains("_qsv") && primary_vendor != GpuVendor::Intel {
        return true;
    }
    if codec_name.contains("_amf") && primary_vendor != GpuVendor::Amd {
        return true;
    }
    false
}

/// 诚实硬件能力判定 (`#536` 核心红线)：
///
/// - `h264_d3d11_mf` / `hevc_d3d11_mf`：仅当经过前置 `MFT_ENUM_FLAG_HARDWARE` + 后置
///   `IMFSinkWriterEx::GetTransformForStream` 双重核验 (`mf_hardware_verified == true`) 才返回 `true`；
/// - `_nvenc` / `_amf` / `_qsv`：独立厂商 GPU 硬件编码器返回 `true`；
/// - FFmpeg `h264_mf` / `hevc_mf`：**严禁将 `mf_pass >= 1`（微软软件 MFT 回退通道）伪报为 `true`**，
///   仅当 `mf_pass == 0 && mf_hardware_verified` 才允许返回 `true`；
/// - 所有软编（`libx264` / `libopenh264` / `libx265` / `mpeg4` / `libvpx-vp9` / `gif`）恒返回 `false`。
pub fn resolve_actual_hardware_encoder_flag(
    codec_name: &str,
    mf_pass: i32,
    mf_hardware_verified: bool,
) -> bool {
    if codec_name.is_empty() {
        return false;
    }
    if is_native_d3d11_mf_codec(codec_name) {
        return mf_hardware_verified;
    }
    if codec_name.contains("_nvenc")
        || codec_name.contains("_amf")
        || codec_name.contains("_qsv")
    {
        return true;
    }
    if codec_name.contains("_mf") {
        return mf_pass == 0 && mf_hardware_verified;
    }
    false
}

/// 判定实际选中编码器是否相对于用户请求格式发生降级（如请求 H.265 实际落回 H.264/mpeg4）。
pub fn is_codec_format_downgraded(requested: RecordFormat, chosen_codec_name: &str) -> bool {
    if chosen_codec_name.is_empty() {
        return false;
    }
    match requested {
        RecordFormat::Mp4H265 => {
            !chosen_codec_name.contains("hevc") && !chosen_codec_name.contains("x265")
        }
        RecordFormat::Mp4H264 => chosen_codec_name == "mpeg4",
        RecordFormat::WebmVp9 => !chosen_codec_name.contains("vp9"),
        RecordFormat::Gif => chosen_codec_name != "gif",
    }
}

/// 生成双轨录屏视频编码候选有序列表（使用当前编译目标架构）。
pub fn build_dual_track_encoder_candidate_plan(
    format: RecordFormat,
    width: u32,
    height: u32,
    mode: RecordEncoderMode,
    vendor: GpuVendor,
    blocked_codecs: &[String],
) -> Vec<String> {
    build_dual_track_encoder_candidate_plan_for_arch(
        format,
        width,
        height,
        mode,
        vendor,
        blocked_codecs,
        TargetArch::current(),
    )
}

/// 生成双轨录屏视频编码候选有序列表（显式指定 `TargetArch`，便于在任意主机全量覆盖 x64 + ARM64 单测）。
///
/// 排序规则：
/// 1. 轨道 1：按 DXGI VendorId + 架构剪枝的独显硬编（`nvenc` / `amf` 全架构含 ARM64，`qsv` 仅 x64）；
/// 2. 轨道 2：纯 Windows 原生 `MfD3d11Encoder`（`h264_d3d11_mf` / `hevc_d3d11_mf`）；
/// 3. 兼容层：FFmpeg `h264_mf` / `hevc_mf`（大分辨率 H.264 会追加 HEVC 提质）；
/// 4. 兜底层：高稳软件回退 (`libx264` / `libopenh264` / `libx265` / `mpeg4` / `libvpx-vp9` / `gif`)。
pub fn build_dual_track_encoder_candidate_plan_for_arch(
    format: RecordFormat,
    width: u32,
    height: u32,
    mode: RecordEncoderMode,
    vendor: GpuVendor,
    blocked_codecs: &[String],
    arch: TargetArch,
) -> Vec<String> {
    let mut out = Vec::with_capacity(12);
    let is_blocked = |name: &str| blocked_codecs.iter().any(|b| b == name);

    let mut push_if_allowed = |name: &str| {
        if name.is_empty() {
            return;
        }
        let is_hw = is_hardware_encoder_codec_name(name);
        if mode == RecordEncoderMode::SoftwareOnly && is_hw {
            return;
        }
        if mode == RecordEncoderMode::HardwareOnly && !is_hw {
            return;
        }
        if is_hw && is_arch_incompatible_codec(name, arch) {
            return;
        }
        if is_hw && is_vendor_specific_mismatch(name, vendor) {
            return;
        }
        if is_hw && is_blocked(name) {
            return;
        }
        if !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    };

    let area = (width as u64).saturating_mul(height as u64);
    match format {
        RecordFormat::Mp4H264 => {
            for name in ["h264_nvenc", "h264_amf", "h264_qsv"] {
                push_if_allowed(name);
            }
            push_if_allowed(MF_D3D11_H264_ENCODER_ID);
            push_if_allowed("h264_mf");
            if area > HIGH_RES_HEVC_UPGRADE_AREA_PX {
                push_if_allowed(MF_D3D11_HEVC_ENCODER_ID);
                push_if_allowed("hevc_mf");
            }
            for name in ["libx264", "libopenh264", "mpeg4"] {
                push_if_allowed(name);
            }
        }
        RecordFormat::Mp4H265 => {
            for name in ["hevc_nvenc", "hevc_amf", "hevc_qsv"] {
                push_if_allowed(name);
            }
            push_if_allowed(MF_D3D11_HEVC_ENCODER_ID);
            push_if_allowed("hevc_mf");
            for name in ["libx265", "libx264", "mpeg4"] {
                push_if_allowed(name);
            }
        }
        RecordFormat::WebmVp9 => {
            push_if_allowed("libvpx-vp9");
        }
        RecordFormat::Gif => {
            push_if_allowed("gif");
        }
    }
    out
}

pub fn split_csv_tokens(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn join_csv_tokens(items: &[String]) -> String {
    items.join(",")
}

#[inline]
pub fn current_unix_epoch_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 主显卡身份与驱动指纹（用于持久化熔断黑名单作用域键，驱动升级/OS 升级自动失效重探）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuProbeIdentity {
    pub vendor: GpuVendor,
    pub vendor_id: u32,
    pub device_id: u32,
    pub adapter_name: String,
    pub driver_version: u64,
    pub env_key: String,
    pub present_vendors: Vec<GpuVendor>,
}

impl Default for GpuProbeIdentity {
    fn default() -> Self {
        Self {
            vendor: GpuVendor::Unknown,
            vendor_id: 0,
            device_id: 0,
            adapter_name: String::new(),
            driver_version: 0,
            env_key: "generic_os0".to_string(),
            present_vendors: Vec::new(),
        }
    }
}

#[cfg(feature = "full")]
type FnCreateDxgiFactory1 = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;

fn load_system_dll_no_preload(dll_name: &str) -> Option<HMODULE> {
    let wide: Vec<u16> = dll_name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: wide 为合法以 NUL 结尾的 UTF-16 字符串。
    if let Ok(existing) = unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) } {
        return Some(existing);
    }
    // SAFETY: 仅在真正需要探测 GPU 时按需动态加载系统目录 DLL，冷启动零预载且不搜索当前目录。
    unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

#[cfg(feature = "full")]
fn wide_buf_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 通过动态加载 `dxgi.dll` 轻量探测主硬件显卡身份与驱动指纹（< 2ms，零 D3D11 设备开销，0 冷启预载）。
pub fn detect_primary_gpu_identity() -> GpuProbeIdentity {
    static CACHED: OnceLock<GpuProbeIdentity> = OnceLock::new();
    CACHED.get_or_init(probe_primary_gpu_identity_uncached).clone()
}

/// 执行一次无缓存的真实 DXGI 适配器枚举（兼容双显卡笔记本：优先选独立显存更大的独显并记录全部在场厂商）。
#[cfg(feature = "full")]
pub fn probe_primary_gpu_identity_uncached() -> GpuProbeIdentity {
    let os_build = t3k_isolation::HostOsSnapshot::probe_current().build;
    let mut id = GpuProbeIdentity {
        env_key: format!("generic_os{os_build}"),
        ..GpuProbeIdentity::default()
    };

    let Some(dxgi_mod) = load_system_dll_no_preload("dxgi.dll") else {
        return id;
    };
    let Some(proc_addr) =
        // SAFETY: dxgi_mod 为有效系统模块句柄，名称以 NUL 结尾。
        (unsafe { GetProcAddress(dxgi_mod, PCSTR(c"CreateDXGIFactory1".as_ptr().cast())) })
    else {
        return id;
    };
    // SAFETY: CreateDXGIFactory1 签名与 Windows SDK 完全一致。
    let create_factory: FnCreateDxgiFactory1 = unsafe { std::mem::transmute(proc_addr) };

    let mut raw_factory: *mut c_void = std::ptr::null_mut();
    // SAFETY: 传入 IDXGIFactory1 IID 与合法输出指针。
    let hr = unsafe { create_factory(&IDXGIFactory1::IID, &mut raw_factory) };
    if hr.is_err() || raw_factory.is_null() {
        return id;
    }
    // SAFETY: CreateDXGIFactory1 成功返回已 AddRef 的 IDXGIFactory1 指针。
    let factory: IDXGIFactory1 = unsafe { IDXGIFactory1::from_raw(raw_factory) };

    let mut best_vram: usize = 0;
    let mut best_is_discrete = false;
    let mut found_any = false;

    for idx in 0..32u32 {
        // SAFETY: 有效 factory 接口枚举适配器。
        let Ok(adapter): Result<IDXGIAdapter1, _> = (unsafe { factory.EnumAdapters1(idx) }) else {
            break;
        };
        // SAFETY: 有效 adapter 接口读取描述符。
        let Ok(desc): Result<DXGI_ADAPTER_DESC1, _> = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let is_software = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0
            || desc.VendorId == 0x1414;
        if is_software || desc.VendorId == 0 {
            continue;
        }
        let vendor = GpuVendor::from_vendor_id(desc.VendorId);
        if vendor != GpuVendor::Unknown && !id.present_vendors.contains(&vendor) {
            id.present_vendors.push(vendor);
        }

        let is_discrete = matches!(vendor, GpuVendor::Nvidia | GpuVendor::Amd)
            && desc.DedicatedVideoMemory >= 256 * 1024 * 1024;
        let is_better = !found_any
            || (is_discrete && !best_is_discrete)
            || (is_discrete == best_is_discrete && desc.DedicatedVideoMemory > best_vram);
        if is_better {
            // SAFETY: 检查 IDXGIDevice 接口版本以提取 UMD 驱动版本号。
            let drv_ver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
                .map(|v| v as u64)
                .unwrap_or(0);
            id.vendor = vendor;
            id.vendor_id = desc.VendorId;
            id.device_id = desc.DeviceId;
            id.adapter_name = wide_buf_to_string(&desc.Description);
            id.driver_version = drv_ver;
            id.env_key = format!(
                "v{:x}_d{:x}_drv{:x}_os{}",
                desc.VendorId, desc.DeviceId, drv_ver, os_build
            );
            best_vram = desc.DedicatedVideoMemory;
            best_is_discrete = is_discrete;
            found_any = true;
        }
    }

    id
}

#[cfg(not(feature = "full"))]
fn parse_pci_ven_dev(matching_id: &str) -> Option<(u32, u32)> {
    let upper = matching_id.to_ascii_uppercase();
    let ven_idx = upper.find("VEN_")?;
    let ven_hex = upper.get(ven_idx + 4..ven_idx + 8)?;
    let vendor_id = u32::from_str_radix(ven_hex, 16).ok()?;
    let device_id = upper
        .find("DEV_")
        .and_then(|di| upper.get(di + 4..di + 8))
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or(0);
    Some((vendor_id, device_id))
}

#[cfg(not(feature = "full"))]
fn parse_driver_version_str(ver: &str) -> u64 {
    let mut acc: u64 = 0;
    let parts: Vec<&str> = ver.trim().split('.').take(4).collect();
    for part in &parts {
        let trimmed = part.trim();
        let num = match trimmed.parse::<u64>() {
            Ok(v) if v <= u64::from(u16::MAX) => v,
            _ => {
                t3k_warn!(
                    "encoder_policy: driver version segment '{}' in '{}' is not a valid 16-bit number; treating as 0",
                    trimmed,
                    ver
                );
                0
            }
        };
        acc = (acc << 16) | num;
    }
    acc
}

/// 轻量 `client` 模式纯注册表显卡身份探测（0 `dxgi.dll` / `d3d11.dll` / `mfplat.dll` 加载，杜绝 P1 DLL 污染）。
#[cfg(not(feature = "full"))]
pub fn probe_primary_gpu_identity_uncached() -> GpuProbeIdentity {
    let os_build = t3k_isolation::HostOsSnapshot::probe_current().build;
    let mut id = GpuProbeIdentity {
        env_key: format!("generic_os{os_build}"),
        ..GpuProbeIdentity::default()
    };

    let Some(advapi) = load_system_dll_no_preload("advapi32.dll") else {
        return id;
    };
    type FnRegOpenKeyExW =
        unsafe extern "system" fn(isize, *const u16, u32, u32, *mut isize) -> i32;
    type FnRegEnumKeyExW = unsafe extern "system" fn(
        isize,
        u32,
        *mut u16,
        *mut u32,
        *const u32,
        *mut u16,
        *mut u32,
        *mut c_void,
    ) -> i32;
    type FnRegQueryValueExW = unsafe extern "system" fn(
        isize,
        *const u16,
        *const u32,
        *mut u32,
        *mut u8,
        *mut u32,
    ) -> i32;
    type FnRegCloseKey = unsafe extern "system" fn(isize) -> i32;

    let (Some(p_open), Some(p_enum), Some(p_query), Some(p_close)) = (
        unsafe { GetProcAddress(advapi, windows::core::PCSTR(c"RegOpenKeyExW".as_ptr().cast())) },
        unsafe { GetProcAddress(advapi, windows::core::PCSTR(c"RegEnumKeyExW".as_ptr().cast())) },
        unsafe { GetProcAddress(advapi, windows::core::PCSTR(c"RegQueryValueExW".as_ptr().cast())) },
        unsafe { GetProcAddress(advapi, windows::core::PCSTR(c"RegCloseKey".as_ptr().cast())) },
    ) else {
        return id;
    };

    let reg_open: FnRegOpenKeyExW = unsafe { std::mem::transmute(p_open) };
    let reg_enum: FnRegEnumKeyExW = unsafe { std::mem::transmute(p_enum) };
    let reg_query: FnRegQueryValueExW = unsafe { std::mem::transmute(p_query) };
    let reg_close: FnRegCloseKey = unsafe { std::mem::transmute(p_close) };

    const HKEY_LOCAL_MACHINE: isize = -2147483646isize; // 0x80000002
    const KEY_READ: u32 = 0x0002_0019;
    const REG_SZ: u32 = 1;
    const REG_BINARY: u32 = 3;
    const REG_DWORD: u32 = 4;
    const REG_QWORD: u32 = 11;

    let read_reg_string = |hkey: isize, value_name: &str| -> Option<String> {
        let name_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut reg_ty = 0u32;
        let mut buf = [0u16; 260];
        let mut cb = (buf.len() * 2) as u32;
        let st = unsafe {
            reg_query(
                hkey,
                name_w.as_ptr(),
                std::ptr::null(),
                &mut reg_ty,
                buf.as_mut_ptr().cast::<u8>(),
                &mut cb,
            )
        };
        if st != 0 || reg_ty != REG_SZ || cb < 2 {
            return None;
        }
        let words = ((cb as usize) / 2).min(buf.len());
        let nul = buf[..words].iter().position(|&c| c == 0).unwrap_or(words);
        Some(String::from_utf16_lossy(&buf[..nul]))
    };

    let read_reg_u64 = |hkey: isize, value_name: &str| -> u64 {
        let name_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut reg_ty = 0u32;
        let mut buf = [0u8; 16];
        let mut cb = buf.len() as u32;
        let st = unsafe {
            reg_query(
                hkey,
                name_w.as_ptr(),
                std::ptr::null(),
                &mut reg_ty,
                buf.as_mut_ptr(),
                &mut cb,
            )
        };
        if st != 0 {
            return 0;
        }
        match (reg_ty, cb) {
            (REG_QWORD | REG_BINARY, 8..) => u64::from_le_bytes(buf[0..8].try_into().unwrap_or([0; 8])),
            (REG_DWORD | REG_BINARY, 4..8) => {
                u32::from_le_bytes(buf[0..4].try_into().unwrap_or([0; 4])) as u64
            }
            _ => 0,
        }
    };

    let class_path: Vec<u16> =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
    let mut class_key: isize = 0;
    if unsafe { reg_open(HKEY_LOCAL_MACHINE, class_path.as_ptr(), 0, KEY_READ, &mut class_key) }
        != 0
        || class_key == 0
    {
        return id;
    }

    let mut best_vram: u64 = 0;
    let mut best_is_discrete = false;
    let mut found_any = false;

    for idx in 0..32u32 {
        let mut sub_name = [0u16; 64];
        let mut sub_len = sub_name.len() as u32;
        if unsafe {
            reg_enum(
                class_key,
                idx,
                sub_name.as_mut_ptr(),
                &mut sub_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } != 0
        {
            break;
        }
        let sub_str = String::from_utf16_lossy(&sub_name[..(sub_len as usize).min(sub_name.len())]);
        if !sub_str.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let sub_w: Vec<u16> = sub_str.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sub_key: isize = 0;
        if unsafe { reg_open(class_key, sub_w.as_ptr(), 0, KEY_READ, &mut sub_key) } != 0
            || sub_key == 0
        {
            continue;
        }

        if let Some(matching_id) = read_reg_string(sub_key, "MatchingDeviceId")
            && let Some((vendor_id, device_id)) = parse_pci_ven_dev(&matching_id)
            && vendor_id != 0
            && vendor_id != 0x1414
        {
            let vendor = GpuVendor::from_vendor_id(vendor_id);
            if vendor != GpuVendor::Unknown && !id.present_vendors.contains(&vendor) {
                id.present_vendors.push(vendor);
            }
            let vram = read_reg_u64(sub_key, "HardwareInformation.qwMemorySize");
            let is_discrete =
                matches!(vendor, GpuVendor::Nvidia | GpuVendor::Amd) && vram >= 256 * 1024 * 1024;
            let is_better = !found_any
                || (is_discrete && !best_is_discrete)
                || (is_discrete == best_is_discrete && vram > best_vram);
            if is_better {
                let adapter_name = read_reg_string(sub_key, "DriverDesc").unwrap_or_default();
                let drv_ver = read_reg_string(sub_key, "DriverVersion")
                    .map(|v| parse_driver_version_str(&v))
                    .unwrap_or(0);
                id.vendor = vendor;
                id.vendor_id = vendor_id;
                id.device_id = device_id;
                id.adapter_name = adapter_name;
                id.driver_version = drv_ver;
                id.env_key = format!(
                    "v{:x}_d{:x}_drv{:x}_os{}",
                    vendor_id, device_id, drv_ver, os_build
                );
                best_vram = vram;
                best_is_discrete = is_discrete;
                found_any = true;
            }
        }
        unsafe { reg_close(sub_key) };
    }

    unsafe { reg_close(class_key) };
    id
}

// ── 持久化崩溃编码器熔断黑名单 ────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedCodecEntry {
    pub until: i64,
    pub recorded_at: i64,
    pub reason: String,
    #[serde(default)]
    pub permanent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferredCodecEntry {
    pub codec: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EncoderCacheDocument {
    version: u32,
    #[serde(default)]
    blocked: BTreeMap<String, BTreeMap<String, BlockedCodecEntry>>,
    #[serde(default)]
    preferred: BTreeMap<String, BTreeMap<String, PreferredCodecEntry>>,
}

impl Default for EncoderCacheDocument {
    fn default() -> Self {
        Self {
            version: ENCODER_CACHE_SCHEMA_VERSION,
            blocked: BTreeMap::new(),
            preferred: BTreeMap::new(),
        }
    }
}

/// 跨进程/跨会话持久化编码器探测结果与崩溃熔断黑名单。
pub struct RecordEncoderProbeCache {
    path: PathBuf,
    inner: Mutex<CacheState>,
}

struct CacheState {
    loaded: bool,
    doc: EncoderCacheDocument,
}

impl RecordEncoderProbeCache {
    /// 使用指定磁盘文件路径构造缓存实例（便于单元测试物理隔离）。
    pub fn with_path(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            inner: Mutex::new(CacheState {
                loaded: false,
                doc: EncoderCacheDocument::default(),
            }),
        }
    }

    /// 按目录构造默认文件名 `record_encoder_cache.json` 的缓存实例。
    pub fn in_directory(dir: &Path) -> Self {
        Self::with_path(dir.join(ENCODER_CACHE_FILE_NAME))
    }

    pub fn cache_path(&self) -> &Path {
        &self.path
    }

    /// 读取当前环境指纹下处于熔断期或永久熔断的硬件编码器名单（升序去重）。
    pub fn get_blocked_codecs(&self, env_key: &str, now_epoch_sec: i64) -> Vec<String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        let Some(map) = guard.doc.blocked.get(env_key) else {
            return Vec::new();
        };
        let mut result: Vec<String> = map
            .iter()
            .filter(|(_, entry)| entry.permanent || entry.until > now_epoch_sec)
            .map(|(codec, _)| codec.clone())
            .collect();
        result.sort();
        result
    }

    /// 记录硬件编码器超时或挂起熔断（默认 7 天 TTL，仅针对硬件编码器生效）。
    pub fn record_codec_timeout_or_hang(
        &self,
        env_key: &str,
        codec_name: &str,
        reason: &str,
        now_epoch_sec: i64,
    ) -> bool {
        self.record_codec_block_internal(env_key, codec_name, reason, now_epoch_sec, false)
    }

    /// 直接从 SHM 尾部 `RecProbeStatusSlot(48B)` 读取崩溃/卡死时正在探测的编码器名并永久熔断避让。
    ///
    /// 返回被写入黑名单的编码器名（若槽位为空或非硬件编码器则返回 `None`）。
    pub fn record_crash_from_probe_slot(
        &self,
        env_key: &str,
        slot: &RecProbeStatusSlot,
        reason: &str,
        now_epoch_sec: i64,
    ) -> Option<String> {
        let hung_codec = slot.read_active_codec();
        if hung_codec.is_empty() {
            return None;
        }
        if self.record_codec_block_internal(env_key, &hung_codec, reason, now_epoch_sec, true) {
            Some(hung_codec)
        } else {
            None
        }
    }

    fn record_codec_block_internal(
        &self,
        env_key: &str,
        codec_name: &str,
        reason: &str,
        now_epoch_sec: i64,
        permanent: bool,
    ) -> bool {
        if env_key.is_empty() || codec_name.is_empty() || !is_hardware_encoder_codec_name(codec_name)
        {
            return false;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        guard.doc.version = ENCODER_CACHE_SCHEMA_VERSION;
        let until = if permanent {
            i64::MAX
        } else {
            now_epoch_sec.saturating_add(ENCODER_BLOCK_TTL_SECONDS)
        };
        guard
            .doc
            .blocked
            .entry(env_key.to_string())
            .or_default()
            .insert(
                codec_name.to_string(),
                BlockedCodecEntry {
                    until,
                    recorded_at: now_epoch_sec,
                    reason: reason.to_string(),
                    permanent,
                },
            );
        let saved = self.save_atomic_locked(&guard.doc);
        t3k_warn!(
            "RecordEncoderProbeCache: 熔断硬件编码器 codec={} env={} permanent={} reason={}",
            codec_name,
            env_key,
            permanent,
            reason
        );
        saved
    }

    /// 记录某编码器在本环境中初始化成功（自动解除旧黑名单并更新首选记录）。
    pub fn record_codec_success(
        &self,
        env_key: &str,
        format: RecordFormat,
        codec_name: &str,
        now_epoch_sec: i64,
    ) -> bool {
        if env_key.is_empty() || codec_name.is_empty() {
            return false;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        let mut dirty = false;
        if let Some(env_blocked) = guard.doc.blocked.get_mut(env_key)
            && env_blocked.remove(codec_name).is_some()
        {
            dirty = true;
        }
        let fmt_key = format.to_wire_i32().to_string();
        let needs_update = guard
            .doc
            .preferred
            .get(env_key)
            .and_then(|m| m.get(&fmt_key))
            .is_none_or(|prev| prev.codec != codec_name);
        if needs_update {
            guard.doc.version = ENCODER_CACHE_SCHEMA_VERSION;
            guard
                .doc
                .preferred
                .entry(env_key.to_string())
                .or_default()
                .insert(
                    fmt_key,
                    PreferredCodecEntry {
                        codec: codec_name.to_string(),
                        updated_at: now_epoch_sec,
                    },
                );
            dirty = true;
        }
        if dirty {
            self.save_atomic_locked(&guard.doc)
        } else {
            true
        }
    }

    /// 清空全部缓存的熔断黑名单与首选记录（对应 `recording.resetEncoderCache` RPC）。
    pub fn clear_all(&self) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.doc = EncoderCacheDocument::default();
        guard.loaded = true;
        let saved = self.save_atomic_locked(&guard.doc);
        t3k_info!("RecordEncoderProbeCache: 已清空全部编码器熔断黑名单与首选缓存");
        saved
    }

    fn ensure_loaded_locked(&self, state: &mut CacheState) {
        if state.loaded {
            return;
        }
        state.loaded = true;
        if self.path.as_os_str().is_empty() || !self.path.is_file() {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(&self.path)
            && let Ok(parsed) = serde_json::from_str::<EncoderCacheDocument>(&text)
        {
            state.doc = parsed;
        }
    }

    fn save_atomic_locked(&self, doc: &EncoderCacheDocument) -> bool {
        if self.path.as_os_str().is_empty() {
            return false;
        }
        let Ok(mut payload) = serde_json::to_string_pretty(doc) else {
            return false;
        };
        payload.push('\n');
        atomic_write_str(&self.path, &payload).is_ok()
    }
}

// ── recording.getCapabilities 诚实能力探测报告结构 ────────────────────────────

/// 单个编码器能力项（严禁将软编或软件回退 MFT 伪报为 `hardware = true`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderCapabilityItem {
    pub format: String,
    pub name: String,
    pub hardware: bool,
}

/// GPU 硬件通道轻量探测快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingGpuProbeReport {
    pub d3d11_available: bool,
    pub d3d11_feature_level: u32,
    pub media_foundation_hardware_mft_available: bool,
    pub ffmpeg_d3d11va_compiled: bool,
    pub adapter_luid_low: u32,
    pub adapter_luid_high: i32,
    pub d3d11_error: String,
    pub media_foundation_error: String,
    pub ffmpeg_error: String,
}

/// 面向设置页与 `recording.getEncoderCapabilities` 的全量诚实编码器能力报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingEncoderCapabilityReport {
    pub hardware_available: bool,
    pub preferred_backend: String,
    pub preferred_label: String,
    pub adapter_name: String,
    pub adapter_vendor: String,
    pub native_d3d11_h264: bool,
    pub native_d3d11_hevc: bool,
    pub native_mft_names: Vec<String>,
    pub ffmpeg_hardware_codecs: Vec<String>,
    pub software_codecs: Vec<String>,
    pub blocked_codecs: Vec<String>,
    pub diagnostic_detail: String,
}

/// 面向 `recording.getCapabilities` 的全量录屏能力探测报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingCapabilitiesReport {
    pub capture_backends: Vec<String>,
    pub encoders: Vec<EncoderCapabilityItem>,
    #[serde(default, rename = "audioDevices")]
    pub audio_devices: Vec<AudioDeviceInfo>,
    pub gpu_encoding: RecordingGpuProbeReport,
    pub encoder_capabilities: RecordingEncoderCapabilityReport,
}

/// 纯函数：根据原生 D3D11 硬件探测、FFmpeg 动态检测与黑名单拼装诚实编码器能力报告（100% 可离线单测）。
#[allow(clippy::too_many_arguments)]
pub fn assemble_honest_encoder_capability_report(
    gpu: &GpuProbeIdentity,
    native_h264: bool,
    native_hevc: bool,
    native_mft_names: Vec<String>,
    available_ffmpeg_hw_codecs: &[String],
    available_software_codecs: &[String],
    blocked_codecs: Vec<String>,
    diagnostic_detail: String,
    arch: TargetArch,
) -> RecordingEncoderCapabilityReport {
    let mut filtered_ffmpeg_hw = Vec::new();
    for codec in available_ffmpeg_hw_codecs {
        if !is_hardware_encoder_codec_name(codec) || is_native_d3d11_mf_codec(codec) {
            continue;
        }
        // FFmpeg h264_mf/hevc_mf 包装器不直接算作独立 GPU 硬编（防止软件 MFT 伪报）
        if codec.ends_with("_mf") {
            continue;
        }
        if is_arch_incompatible_codec(codec, arch) {
            continue;
        }
        let vendor_matches = gpu.present_vendors.iter().any(|&v| !is_vendor_specific_mismatch(codec, v))
            || !is_vendor_specific_mismatch(codec, gpu.vendor);
        if !vendor_matches || blocked_codecs.iter().any(|b| b == codec) {
            continue;
        }
        if !filtered_ffmpeg_hw.contains(codec) {
            filtered_ffmpeg_hw.push(codec.clone());
        }
    }

    let native_h264_usable =
        native_h264 && !blocked_codecs.iter().any(|b| b == MF_D3D11_H264_ENCODER_ID);
    let native_hevc_usable =
        native_hevc && !blocked_codecs.iter().any(|b| b == MF_D3D11_HEVC_ENCODER_ID);

    let hardware_available =
        !filtered_ffmpeg_hw.is_empty() || native_h264_usable || native_hevc_usable;

    let (preferred_backend, preferred_label) = if let Some(first_hw) = filtered_ffmpeg_hw.first() {
        let label = if first_hw.contains("_nvenc") {
            "NVENC"
        } else if first_hw.contains("_amf") {
            "AMF"
        } else if first_hw.contains("_qsv") {
            "QSV"
        } else {
            "GPU"
        };
        (first_hw.clone(), label.to_string())
    } else if native_h264_usable {
        (
            MF_D3D11_H264_ENCODER_ID.to_string(),
            "D3D11 MF".to_string(),
        )
    } else if native_hevc_usable {
        (
            MF_D3D11_HEVC_ENCODER_ID.to_string(),
            "D3D11 MF (HEVC)".to_string(),
        )
    } else if let Some(sw) = available_software_codecs.first() {
        (sw.clone(), sw.clone())
    } else {
        ("gif".to_string(), "GIF (Built-in)".to_string())
    };

    RecordingEncoderCapabilityReport {
        hardware_available,
        preferred_backend,
        preferred_label,
        adapter_name: gpu.adapter_name.clone(),
        adapter_vendor: gpu.vendor.slug().to_string(),
        native_d3d11_h264: native_h264_usable,
        native_d3d11_hevc: native_hevc_usable,
        native_mft_names,
        ffmpeg_hardware_codecs: filtered_ffmpeg_hw,
        software_codecs: available_software_codecs.to_vec(),
        blocked_codecs,
        diagnostic_detail,
    }
}

/// 执行带严格超时预算的同步探测任务；超时立即返回 `timed_out = true`，防驱动挂起阻塞录屏。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedBudgetOutcome<T> {
    pub value: Option<T>,
    pub timed_out: bool,
    pub elapsed_ms: u64,
}

pub fn run_with_timeout_budget<T, F>(budget_ms: u64, task: F) -> TimedBudgetOutcome<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let started = Instant::now();
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("t3k-rec-budget-probe".to_string())
        .spawn(move || {
            let res = task();
            let _ = tx.send(res);
        });
    match rx.recv_timeout(Duration::from_millis(budget_ms.max(1))) {
        Ok(val) => TimedBudgetOutcome {
            value: Some(val),
            timed_out: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
        },
        Err(_) => TimedBudgetOutcome {
            value: None,
            timed_out: true,
            elapsed_ms: started.elapsed().as_millis() as u64,
        },
    }
}

/// 在 `REC_INIT_TIMEOUT_MS` (6000ms) 默认总超时预算内执行硬件初始化，超时或失败立即降级软编。
pub fn resolve_encoder_init_with_default_timeout<T, F, S>(hw_init: F, sw_fallback: S) -> (T, bool)
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
    S: FnOnce() -> T,
{
    resolve_encoder_init_with_timeout_budget(REC_INIT_TIMEOUT_MS as u64, hw_init, sw_fallback)
}

/// 在 `total_budget_ms`（生产默认 `REC_INIT_TIMEOUT_MS = 6000ms`）预算内执行硬件初始化；
/// 若超时或失败则立即降级调用 `sw_fallback()`，返回 `(result, timed_out_or_failed)`。
pub fn resolve_encoder_init_with_timeout_budget<T, F, S>(
    total_budget_ms: u64,
    hw_init: F,
    sw_fallback: S,
) -> (T, bool)
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
    S: FnOnce() -> T,
{
    let outcome = run_with_timeout_budget(total_budget_ms, hw_init);
    match outcome.value {
        Some(Ok(v)) => (v, false),
        Some(Err(err)) => {
            t3k_warn!("硬编初始化失败，降级软编: {}", err);
            (sw_fallback(), false)
        }
        None => {
            t3k_warn!(
                "硬编初始化超出总预算 {}ms（实耗 {}ms），熔断降级软编",
                total_budget_ms,
                outcome.elapsed_ms
            );
            (sw_fallback(), true)
        }
    }
}

/// 独立窗口录屏采集后端选择策略（SSOT）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowCaptureBackendKind {
    WgcDirect3D11,
    PrintWindow,
    GdiRegionFallback,
}

/// 统一判定独立窗口录制的实际采集后端：
/// - 窗口模式且目标 `HWND` 有效时，优先 `WgcDirect3D11`（Win10 1903+ 抗遮挡），其次 `PrintWindow`，最后回退区域 GDI；
/// - 非窗口模式或 `HWND` 无效时直接走区域采集。
pub const fn select_window_capture_backend(
    window_capture_mode: bool,
    has_valid_hwnd: bool,
    wgc_supported: bool,
    print_window_supported: bool,
) -> WindowCaptureBackendKind {
    if !window_capture_mode || !has_valid_hwnd {
        return WindowCaptureBackendKind::GdiRegionFallback;
    }
    if wgc_supported {
        WindowCaptureBackendKind::WgcDirect3D11
    } else if print_window_supported {
        WindowCaptureBackendKind::PrintWindow
    } else {
        WindowCaptureBackendKind::GdiRegionFallback
    }
}

/// 过滤可独立录制的顶层窗口（排除瞬态覆盖层、录屏指示条、桌面壳及不可见/最小化/Cloaked 窗口）。
pub fn is_capturable_window_filter_allowed(
    class_name: &str,
    title: &str,
    is_visible: bool,
    is_minimized: bool,
    is_cloaked: bool,
    width: i32,
    height: i32,
) -> bool {
    if !is_visible || is_minimized || is_cloaked || width < 64 || height < 64 {
        return false;
    }
    if title.trim().is_empty() || class_name.trim().is_empty() {
        return false;
    }
    if matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
    ) {
        return false;
    }
    if class_name.starts_with("Tools3000_")
        && matches!(
            class_name,
            "Tools3000_CaptureOverlay"
                | "Tools3000_RecordingIndicator"
                | "Tools3000_RecordingIndicatorBorder"
                | "Tools3000_RecordingCountdown"
                | "Tools3000_ScrollCaptureOverlay"
                | "Tools3000_ScrollCaptureControlBar"
                | "Tools3000_ScrollCaptureDock"
                | "Tools3000_GestureTrailOverlay"
                | "Tools3000_GestureToastOverlay"
                | "Tools3000_KeycastOverlay"
                | "Tools3000_SpotlightOverlay"
                | "Tools3000_ShortcutHintOverlay"
                | "Tools3000_PinGroupBarOverlay"
                | "Tools3000_DialogRibbonOverlay"
                | "Tools3000_PasteQueueOverlay"
                | "Tools3000_MessageWindow"
                | "Tools3000_HiddenMessageWindow"
                | "Tools3000_StudioPrepBackdrop"
        )
    {
        return false;
    }
    true
}

/// 带 `budget_ms` 探测超时保护的录屏编码器能力探测（超时自动降级纯软编列表，绝不卡死）。
pub fn probe_recording_encoder_capabilities_with_budget(
    cache: Option<&RecordEncoderProbeCache>,
    budget_ms: u64,
) -> RecordingEncoderCapabilityReport {
    let gpu = detect_primary_gpu_identity();
    let blocked = cache
        .map(|c| c.get_blocked_codecs(&gpu.env_key, current_unix_epoch_seconds()))
        .unwrap_or_default();

    let probe_outcome = run_with_timeout_budget(budget_ms, || {
        let mf_probe = probe_mf_hardware_summary();
        let ff_probe = crate::ffmpeg_ffi::probe_dynamic_ffmpeg_codecs();
        (mf_probe, ff_probe)
    });

    if let Some((mf_probe, ff_probe)) = probe_outcome.value {
        let mut mft_names = mf_probe.h264_mft_names.clone();
        for name in &mf_probe.hevc_mft_names {
            if !mft_names.contains(name) {
                mft_names.push(name.clone());
            }
        }
        return assemble_honest_encoder_capability_report(
            &gpu,
            mf_probe.h264_hardware_mft_available,
            mf_probe.hevc_hardware_mft_available,
            mft_names,
            &ff_probe.hardware_codecs,
            &ff_probe.software_codecs,
            blocked,
            mf_probe.detail_error,
            TargetArch::current(),
        );
    }

    t3k_warn!(
        "编码器能力探测超出 {}ms 预算，主动降级软编列表",
        budget_ms
    );
    assemble_honest_encoder_capability_report(
        &gpu,
        false,
        false,
        Vec::new(),
        &[],
        &[
            "libx264".to_string(),
            "libopenh264".to_string(),
            "libvpx-vp9".to_string(),
        ],
        blocked,
        format!("probe_timeout_exceeded_{}ms", budget_ms),
        TargetArch::current(),
    )
}

/// 执行实机诚实录屏编码器能力探测（遵循 `TOTAL_HW_PROBE_BUDGET_MS = 4500ms` 预算，绝不伪报软编为硬编）。
pub fn probe_recording_encoder_capabilities(
    cache: Option<&RecordEncoderProbeCache>,
) -> RecordingEncoderCapabilityReport {
    probe_recording_encoder_capabilities_with_budget(cache, TOTAL_HW_PROBE_BUDGET_MS)
}

/// 构造 `recording.getCapabilities` 完整响应报告。
pub fn probe_full_recording_capabilities(
    cache: Option<&RecordEncoderProbeCache>,
) -> RecordingCapabilitiesReport {
    let mf_probe = probe_mf_hardware_summary();
    let enc_caps = probe_recording_encoder_capabilities(cache);
    let mut encoders = Vec::new();
    for codec in &enc_caps.ffmpeg_hardware_codecs {
        let fmt = if codec.starts_with("hevc") {
            "mp4_h265"
        } else {
            "mp4_h264"
        };
        encoders.push(EncoderCapabilityItem {
            format: fmt.to_string(),
            name: codec.clone(),
            hardware: resolve_actual_hardware_encoder_flag(codec, 0, true),
        });
    }
    if enc_caps.native_d3d11_h264 {
        encoders.push(EncoderCapabilityItem {
            format: "mp4_h264".to_string(),
            name: MF_D3D11_H264_ENCODER_ID.to_string(),
            hardware: resolve_actual_hardware_encoder_flag(MF_D3D11_H264_ENCODER_ID, 0, true),
        });
    }
    if enc_caps.native_d3d11_hevc {
        encoders.push(EncoderCapabilityItem {
            format: "mp4_h265".to_string(),
            name: MF_D3D11_HEVC_ENCODER_ID.to_string(),
            hardware: resolve_actual_hardware_encoder_flag(MF_D3D11_HEVC_ENCODER_ID, 0, true),
        });
    }
    for sw in &enc_caps.software_codecs {
        let fmt = if sw.contains("265") {
            "mp4_h265"
        } else if sw.contains("vp9") {
            "webm_vp9"
        } else {
            "mp4_h264"
        };
        encoders.push(EncoderCapabilityItem {
            format: fmt.to_string(),
            name: sw.clone(),
            hardware: false,
        });
    }
    encoders.push(EncoderCapabilityItem {
        format: "gif".to_string(),
        name: "gif_inproc".to_string(),
        hardware: false,
    });

    RecordingCapabilitiesReport {
        capture_backends: vec![
            "wgc_d3d11".to_string(),
            "dxgi_desktop_duplication".to_string(),
            "gdi_bitblt_fallback".to_string(),
        ],
        encoders,
        audio_devices: enumerate_audio_devices(),
        gpu_encoding: RecordingGpuProbeReport {
            d3d11_available: mf_probe.d3d11_available,
            d3d11_feature_level: mf_probe.d3d11_feature_level,
            media_foundation_hardware_mft_available: mf_probe.h264_hardware_mft_available
                || mf_probe.hevc_hardware_mft_available,
            ffmpeg_d3d11va_compiled: crate::ffmpeg_ffi::probe_dynamic_ffmpeg_codecs()
                .d3d11va_available,
            adapter_luid_low: 0,
            adapter_luid_high: 0,
            d3d11_error: if mf_probe.d3d11_available {
                String::new()
            } else {
                mf_probe.detail_error.clone()
            },
            media_foundation_error: if mf_probe.mf_runtime_available {
                String::new()
            } else {
                mf_probe.detail_error.clone()
            },
            ffmpeg_error: String::new(),
        },
        encoder_capabilities: enc_caps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_report_serializes_audio_devices_camel_case() {
        let report = RecordingCapabilitiesReport {
            audio_devices: vec![crate::wasapi_capture::AudioDeviceInfo {
                id: "dev_1".to_string(),
                name: "Speakers".to_string(),
                system_audio: true,
                default_device: true,
            }],
            ..RecordingCapabilitiesReport::default()
        };
        let v = serde_json::to_value(&report).unwrap();
        assert_eq!(v["audioDevices"][0]["id"], "dev_1");
        assert_eq!(v["audioDevices"][0]["systemAudio"], true);
        assert_eq!(v["audioDevices"][0]["defaultDevice"], true);
    }

    #[test]
    fn encoder_init_timeout_budget_triggers_soft_encoder_fallback() {
        assert_eq!(TOTAL_HW_PROBE_BUDGET_MS, 4_500);
        assert_eq!(REC_INIT_TIMEOUT_MS, 6_000);

        let (chosen, timed_out) = resolve_encoder_init_with_timeout_budget(
            40,
            || {
                std::thread::sleep(Duration::from_millis(180));
                Ok::<_, String>("h264_nvenc".to_string())
            },
            || "libx264".to_string(),
        );
        assert!(timed_out, "hung hardware init must trigger timeout fallback");
        assert_eq!(chosen, "libx264");

        let (fast_chosen, fast_timed_out) = resolve_encoder_init_with_timeout_budget(
            REC_INIT_TIMEOUT_MS as u64,
            || Ok::<_, String>("h264_d3d11_mf".to_string()),
            || "libx264".to_string(),
        );
        assert!(!fast_timed_out);
        assert_eq!(fast_chosen, "h264_d3d11_mf");
    }

    #[test]
    fn window_capture_filter_and_backend_selection_policy() {
        assert_eq!(
            select_window_capture_backend(true, true, true, true),
            WindowCaptureBackendKind::WgcDirect3D11
        );
        assert_eq!(
            select_window_capture_backend(true, true, false, true),
            WindowCaptureBackendKind::PrintWindow
        );
        assert_eq!(
            select_window_capture_backend(true, false, true, true),
            WindowCaptureBackendKind::GdiRegionFallback
        );
        assert_eq!(
            select_window_capture_backend(false, true, true, true),
            WindowCaptureBackendKind::GdiRegionFallback
        );
        assert!(!is_capturable_window_filter_allowed(
            "Tools3000_RecordingIndicator",
            "Recording",
            true,
            false,
            false,
            400,
            80
        ));
        assert!(is_capturable_window_filter_allowed(
            "Notepad",
            "notes.txt - Notepad",
            true,
            false,
            false,
            1024,
            768
        ));
        assert!(!is_capturable_window_filter_allowed(
            "Notepad",
            "notes.txt - Notepad",
            true,
            true,
            false,
            1024,
            768
        ));
    }

    #[cfg(feature = "full")]
    #[test]
    fn raw_dxgi_com_abi_matches_windows_crate_definitions() {
        #[repr(C)]
        struct ExpectedLuid {
            low_part: u32,
            high_part: i32,
        }
        #[repr(C)]
        struct ExpectedDesc1 {
            description: [u16; 128],
            vendor_id: u32,
            device_id: u32,
            sub_sys_id: u32,
            revision: u32,
            dedicated_video_memory: usize,
            dedicated_system_memory: usize,
            shared_system_memory: usize,
            adapter_luid: ExpectedLuid,
            flags: u32,
        }
        assert_eq!(
            std::mem::size_of::<DXGI_ADAPTER_DESC1>(),
            std::mem::size_of::<ExpectedDesc1>()
        );
        assert_eq!(
            IDXGIFactory1::IID,
            GUID::from_u128(0x770aae78_f26f_4dba_a829_253c83d1b387)
        );
        assert_eq!(
            IDXGIDevice::IID,
            GUID::from_u128(0x54ec77fa_1377_44e6_8c32_88fd5f44c84c)
        );
        assert_eq!(DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32, 2);
    }

    #[cfg(not(feature = "full"))]
    #[test]
    fn client_mode_gpu_probe_never_loads_dxgi_d3d11_or_mfplat() {
        let is_loaded = |dll: &str| -> bool {
            let w: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe { GetModuleHandleW(PCWSTR(w.as_ptr())) }
                .map(|m| !m.is_invalid())
                .unwrap_or(false)
        };
        let dxgi_before = is_loaded("dxgi.dll");
        let d3d11_before = is_loaded("d3d11.dll");
        let mfplat_before = is_loaded("mfplat.dll");

        let id = probe_primary_gpu_identity_uncached();
        assert!(!id.env_key.is_empty());

        if !dxgi_before {
            assert!(
                !is_loaded("dxgi.dll"),
                "client mode probe_primary_gpu_identity_uncached must NEVER load dxgi.dll"
            );
        }
        if !d3d11_before {
            assert!(
                !is_loaded("d3d11.dll"),
                "client mode probe_primary_gpu_identity_uncached must NEVER load d3d11.dll"
            );
        }
        if !mfplat_before {
            assert!(
                !is_loaded("mfplat.dll"),
                "client mode probe_primary_gpu_identity_uncached must NEVER load mfplat.dll"
            );
        }

        assert_eq!(
            parse_pci_ven_dev(r"PCI\VEN_10DE&DEV_2684&SUBSYS_000010DE"),
            Some((0x10DE, 0x2684))
        );
        assert!(parse_driver_version_str("32.0.15.6636") > 0);
    }

    #[cfg(not(feature = "full"))]
    #[test]
    fn parse_driver_version_str_clamps_overlong_segments_and_recovers_from_garbage() {
        // 合法 4 段版本: 32.0.15.6636 -> 0x0020_0000_000F_19EC
        assert_eq!(
            parse_driver_version_str("32.0.15.6636"),
            0x0020_0000_000F_19EC
        );
        // 段值超过 16 位时必须夹紧到 0xFFFF，而非静默按位与截断（如 0x10000 -> 0x0000）
        assert_eq!(parse_driver_version_str("1.65536.0.0"), 0x0001_FFFF_0000_0000);
        // 畸形段（负数/空串/非数字）不得 panic，按 0 处理且不污染其余段
        let torn = parse_driver_version_str("32.0..-1");
        assert_eq!(torn >> 16, 0x0020_0000_0000);
    }
}
