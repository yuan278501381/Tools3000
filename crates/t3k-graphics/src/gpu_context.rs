//! 进程级 Direct2D / D3D11 / DXGI / DirectComposition / DirectWrite 共享上下文与冷路径显存修剪 (SSOT)。
//!
//! 严格坚守历史根治红线：
//! 1. **冷启动零违规预载**：不静态链接 `d2d1.dll` / `d3d11.dll` / `dxgi.dll` / `dcomp.dll` / `dwrite.dll`，
//!    全部入口经 `LoadLibraryW` + `GetProcAddress` 在首次实际渲染调用时按需惰性解析；
//! 2. **`#501` 两阶段低功耗硬件选卡策略**：
//!    - 环境变量 `TOOLS3000_SIMULATE_WARP=1` 时强制直走 `D3D_DRIVER_TYPE_WARP` 混沌仿真路径；
//!    - Pass 0：`IDXGIFactory6::EnumAdapterByGpuPreference(MINIMUM_POWER)` 优先挑选 `EnumOutputs(0)`
//!      具备真实活跃显示输出的硬件适配器，规避空载核显跨 PCIe 拷贝与 Win11 + NVIDIA 黑屏；
//!    - Pass 1：通用低功耗物理硬件 / 默认硬件适配器；
//!    - Pass 2：`D3D_DRIVER_TYPE_WARP` 软件光栅化兜底；
//! 3. **双重健康自愈**：每次获取设备校验 `ID3D11Device::GetDeviceRemovedReason()` 与
//!    `IDXGIFactory::IsCurrent()`，HDR 开关或热插拔拓扑变更后自动重建干净设备；
//! 4. **冷路径修剪 (`DxgiMemoryTrim`)**：仅允许在窗口隐藏/销毁/任务退场等冷路径调用
//!    `ID2D1Device::ClearResources(0)` + `ClearState/Flush` + `IDXGIDevice3::Trim()`，严禁热路径调用。

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::constants::ENV_SIMULATE_WARP;
use t3k_system::{RuntimeCapabilitiesHub, parse_env_bool};
use windows::Win32::Foundation::{HMODULE, S_OK};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DEBUG_LEVEL_NONE, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE, D2D1_FACTORY_TYPE_MULTI_THREADED,
    ID2D1Device, ID2D1Device2, ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_9_1, D3D_FEATURE_LEVEL_9_2, D3D_FEATURE_LEVEL_9_3,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, ID3D11Device,
    ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionDevice;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE, DWRITE_FACTORY_TYPE_SHARED, IDWriteFactory,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_MINIMUM_POWER, IDXGIAdapter, IDXGIAdapter1,
    IDXGIDevice, IDXGIDevice3, IDXGIFactory1, IDXGIFactory2, IDXGIFactory6,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::core::{GUID, HRESULT, IUnknown_Vtbl, Interface, PCSTR, PCWSTR};

use crate::types::GraphicsError;

/// Microsoft Basic Render Driver / WARP Vendor ID。
pub const WARP_ADAPTER_VENDOR_ID: u32 = 0x1414;
/// Microsoft Basic Render Driver / WARP Device ID。
pub const WARP_ADAPTER_DEVICE_ID: u32 = 0x008C;

const FEATURE_LEVELS: [D3D_FEATURE_LEVEL; 7] = [
    D3D_FEATURE_LEVEL_11_1,
    D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_9_3,
    D3D_FEATURE_LEVEL_9_2,
    D3D_FEATURE_LEVEL_9_1,
];

/// GPU 后端选卡路径分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuBackendKind {
    /// Pass 0：命中挂载了活跃显示输出的低功耗硬件适配器。
    HardwareActiveOutput,
    /// Pass 1：回退至任意低功耗硬件或默认硬件适配器。
    HardwareFallback,
    /// Pass 2：回退（或经混沌开关强制）至 WARP 软件光栅化。
    SoftwareWarp,
}

/// 纯值适配器候选描述符（供两阶段低功耗选卡策略离线确定性单元测试）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterCandidate {
    pub description: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub is_software_flag: bool,
    pub has_active_output: bool,
}

/// 两阶段低功耗选卡策略纯决策结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterSelectionPlan {
    pub chosen_index: Option<usize>,
    pub backend_kind: GpuBackendKind,
}

/// 纯策略：判定 DXGI 适配器是否为软件光栅化适配器（Microsoft Basic Render Driver / WARP）。
#[inline]
pub const fn is_software_dxgi_adapter(
    vendor_id: u32,
    device_id: u32,
    dxgi_adapter_flags: u32,
) -> bool {
    if (dxgi_adapter_flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
        return true;
    }
    vendor_id == WARP_ADAPTER_VENDOR_ID && device_id == WARP_ADAPTER_DEVICE_ID
}

/// 纯策略：基于适配器可读描述字符串判定是否为 WARP/软件渲染后端。
pub fn is_software_adapter_description(description: &str) -> bool {
    let lower = description.to_ascii_lowercase();
    lower.contains("[warp]")
        || lower.contains("0x1414:0x008c")
        || lower.contains("microsoft basic render driver")
        || lower.contains("software")
}

/// 纯策略：执行 `#501` 两阶段低功耗硬件选卡算法。
///
/// - `force_warp == true`（如 `TOOLS3000_SIMULATE_WARP=1`）：跳过所有硬件直接走 WARP；
/// - Pass 0：优先挑选首个非软件、非 `0x1414` 且拥有活跃显示输出 (`has_active_output == true`) 的适配器；
/// - Pass 1：若均无活跃显示输出（无头/远程桌面），退回首个非软件硬件适配器；
/// - Pass 2：无可用物理硬件时降级至 WARP。
pub fn select_adapter_plan(
    candidates: &[AdapterCandidate],
    force_warp: bool,
) -> AdapterSelectionPlan {
    if force_warp {
        return AdapterSelectionPlan {
            chosen_index: None,
            backend_kind: GpuBackendKind::SoftwareWarp,
        };
    }

    for pass in 0..2 {
        let require_active_output = pass == 0;
        for (idx, cand) in candidates.iter().enumerate() {
            if cand.is_software_flag || cand.vendor_id == WARP_ADAPTER_VENDOR_ID {
                continue;
            }
            if require_active_output && !cand.has_active_output {
                continue;
            }
            return AdapterSelectionPlan {
                chosen_index: Some(idx),
                backend_kind: if require_active_output {
                    GpuBackendKind::HardwareActiveOutput
                } else {
                    GpuBackendKind::HardwareFallback
                },
            };
        }
    }

    AdapterSelectionPlan {
        chosen_index: None,
        backend_kind: GpuBackendKind::SoftwareWarp,
    }
}

/// 将 DXGI UTF-16 适配器名与 PCI 标识格式化为纯 ASCII 诊断字符串。
pub fn format_dxgi_adapter_ascii(desc_u16: &[u16], vendor_id: u32, device_id: u32) -> String {
    let mut name = String::with_capacity(96);
    for &ch in desc_u16 {
        if ch == 0 {
            break;
        }
        if (0x20..=0x7E).contains(&ch) {
            name.push(ch as u8 as char);
        } else {
            name.push('?');
        }
    }
    if name.is_empty() {
        name.push_str("adapter");
    }
    name.push_str(&format!(" (0x{vendor_id:04X}:0x{device_id:04X})"));
    name
}

/// 检测环境变量 `TOOLS3000_SIMULATE_WARP` 是否强制走 WARP 软渲染。
pub fn is_warp_simulation_env_enabled() -> bool {
    parse_env_bool(std::env::var(ENV_SIMULATE_WARP).ok().as_deref())
}

// ── 零静态预载的动态图形 DLL 函数解析器 ────────────────────────────────────────

type FnD2D1CreateFactory = unsafe extern "system" fn(
    D2D1_FACTORY_TYPE,
    *const GUID,
    *const D2D1_FACTORY_OPTIONS,
    *mut *mut c_void,
) -> HRESULT;

type FnCreateDXGIFactory1 = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;

type FnD3D11CreateDevice = unsafe extern "system" fn(
    *mut c_void,
    D3D_DRIVER_TYPE,
    HMODULE,
    u32,
    *const D3D_FEATURE_LEVEL,
    u32,
    u32,
    *mut *mut c_void,
    *mut D3D_FEATURE_LEVEL,
    *mut *mut c_void,
) -> HRESULT;

type FnDCompositionCreateDevice =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;

type FnDWriteCreateFactory =
    unsafe extern "system" fn(DWRITE_FACTORY_TYPE, *const GUID, *mut *mut c_void) -> HRESULT;

/// 进程级惰性常驻 DLL 槽位（等价于 `/DELAYLOAD`：冷启动零加载，首次按需 `LoadLibraryW` 后随进程常驻、永不 `FreeLibrary`）。
///
/// 之所以绝不手动 `FreeLibrary` 系统图形 DLL（`d2d1`/`d3d11`/`dxgi`/`dcomp`/`dwrite`），是因为
/// 业务视图或驱动后台线程可能仍持有 COM 引用，提前卸载 DLL 会导致 `IUnknown::Release()` 跳入已卸载代码页引发 AV。
struct LazyDllSlot {
    name: &'static str,
    handle: OnceLock<Result<usize, i32>>,
}

impl LazyDllSlot {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            handle: OnceLock::new(),
        }
    }

    fn module(&self) -> Result<HMODULE, GraphicsError> {
        let cached = self.handle.get_or_init(|| {
            let wide: Vec<u16> = self.name.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: wide 为合法以 NUL 结尾的 UTF-16 字符串。
            if let Ok(existing) = unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) } {
                return Ok(existing.0 as usize);
            }
            // SAFETY: 惰性按需加载系统图形 DLL，仅在真正需要 GPU 渲染时首次触发。
            unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }
                .map(|m| m.0 as usize)
                .map_err(|e| e.code().0)
        });
        match *cached {
            Ok(raw) => Ok(HMODULE(raw as *mut c_void)),
            Err(code) => Err(GraphicsError::DllLoadFailed {
                dll: self.name,
                code,
            }),
        }
    }

    fn resolve_raw(
        &self,
        symbol: &'static str,
        c_symbol: &core::ffi::CStr,
    ) -> Result<unsafe extern "system" fn() -> isize, GraphicsError> {
        let module = self.module()?;
        // SAFETY: module 为进程期常驻有效 HMODULE，c_symbol 为静态以 NUL 结尾 ASCII 符号名。
        unsafe { GetProcAddress(module, PCSTR(c_symbol.as_ptr().cast())) }.ok_or(
            GraphicsError::ProcNotFound {
                dll: self.name,
                symbol,
            },
        )
    }
}

static DLL_D2D1: LazyDllSlot = LazyDllSlot::new("d2d1.dll");
static DLL_D3D11: LazyDllSlot = LazyDllSlot::new("d3d11.dll");
static DLL_DXGI: LazyDllSlot = LazyDllSlot::new("dxgi.dll");
static DLL_DCOMP: LazyDllSlot = LazyDllSlot::new("dcomp.dll");
static DLL_DWRITE: LazyDllSlot = LazyDllSlot::new("dwrite.dll");

/// 包装已开启多线程保护的 COM 接口指针，严格限定于受 Mutex 同步的 `SharedGpuState` 内部使用。
struct SendCom<T>(T);

// SAFETY: D2D1Factory1 使用 MULTI_THREADED 创建，D3D11Device 已启用 ID3D11Multithread 多线程保护，
// DirectWrite 使用 SHARED 工厂，且全部读写/销毁均受 SharedGpuState Mutex 串行保护。
unsafe impl<T> Send for SendCom<T> {}

/// 从 `SharedGpuContext::acquire_d2d_device` 获取的同源 GPU 设备包。
#[derive(Clone)]
pub struct SharedD2dDeviceBundle {
    pub d3d_device: ID3D11Device,
    pub d3d_context: ID3D11DeviceContext,
    pub d2d_device: ID2D1Device,
    pub dxgi_factory: IDXGIFactory2,
    pub adapter_description: String,
    pub backend_kind: GpuBackendKind,
}

impl SharedD2dDeviceBundle {
    #[inline]
    pub const fn is_warp(&self) -> bool {
        matches!(self.backend_kind, GpuBackendKind::SoftwareWarp)
    }
}

/// 只读 COM 生命周期与设备释放引用计数归 0 探针（供单测与 E2E 日志断言）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuDeviceReleaseProbe {
    pub device_generation: u64,
    pub has_live_devices: bool,
    pub dcomp_release_refcnt: Option<u32>,
    pub d2d_device_release_refcnt: Option<u32>,
    pub d3d_context_release_refcnt: Option<u32>,
    pub dxgi_factory_release_refcnt: Option<u32>,
    pub d3d_device_release_refcnt: Option<u32>,
    pub all_zero_released: bool,
}

#[inline]
unsafe fn peek_com_refcount<T: Interface>(obj: &T) -> u32 {
    let raw = obj.as_raw();
    if raw.is_null() {
        return 0;
    }
    // SAFETY: 所有 COM 接口首部 vtable 均为 IUnknown_Vtbl；直接借用原始指针而不 cast，避免额外 QueryInterface AddRef。
    unsafe {
        let vtbl = *(raw as *const *const IUnknown_Vtbl);
        ((*vtbl).AddRef)(raw);
        ((*vtbl).Release)(raw)
    }
}

#[inline]
unsafe fn release_com_final<T: Interface>(obj: T) -> u32 {
    let raw = obj.into_raw();
    if raw.is_null() {
        return 0;
    }
    // SAFETY: into_raw 转移所有权且不减引用，随后调用一次 Release() 返还真实剩余引用计数。
    unsafe {
        let vtbl = *(raw as *const *const IUnknown_Vtbl);
        ((*vtbl).Release)(raw)
    }
}

struct SharedGpuState {
    shutting_down: bool,
    force_warp_override: Option<bool>,
    device_generation: u64,
    last_release_probe: GpuDeviceReleaseProbe,
    d2d_factory: Option<SendCom<ID2D1Factory1>>,
    d3d_device: Option<SendCom<ID3D11Device>>,
    d3d_context: Option<SendCom<ID3D11DeviceContext>>,
    d2d_device: Option<SendCom<ID2D1Device>>,
    dxgi_factory: Option<SendCom<IDXGIFactory2>>,
    dcomp_device: Option<SendCom<IDCompositionDevice>>,
    dwrite_factory: Option<SendCom<IDWriteFactory>>,
    baseline_d3d_context_rc: u32,
    baseline_d2d_device_rc: u32,
    baseline_dxgi_factory_rc: u32,
    baseline_dcomp_device_rc: u32,
    adapter_description: String,
    backend_kind: GpuBackendKind,
}

impl SharedGpuState {
    fn new(force_warp_override: Option<bool>) -> Self {
        Self {
            shutting_down: false,
            force_warp_override,
            device_generation: 0,
            last_release_probe: GpuDeviceReleaseProbe::default(),
            d2d_factory: None,
            d3d_device: None,
            d3d_context: None,
            d2d_device: None,
            dxgi_factory: None,
            dcomp_device: None,
            dwrite_factory: None,
            baseline_d3d_context_rc: 1,
            baseline_d2d_device_rc: 1,
            baseline_dxgi_factory_rc: 1,
            baseline_dcomp_device_rc: 1,
            adapter_description: "uninitialized".to_string(),
            backend_kind: GpuBackendKind::HardwareActiveOutput,
        }
    }

    #[inline]
    fn has_live_devices(&self) -> bool {
        self.d3d_device.is_some()
            || self.d3d_context.is_some()
            || self.d2d_device.is_some()
            || self.dxgi_factory.is_some()
            || self.dcomp_device.is_some()
    }

    fn are_devices_unused(&self) -> bool {
        let mut dcomp_rc = 0u32;
        let mut d2d_rc = 0u32;

        if let Some(ref dcomp) = self.dcomp_device {
            // SAFETY: 只读检测外部是否仍持有 IDCompositionDevice 强引用（含 Visual/Target/Surface）。
            dcomp_rc = unsafe { peek_com_refcount(&dcomp.0) };
            if dcomp_rc > self.baseline_dcomp_device_rc {
                t3k_info!(
                    "[INFO] SharedGpuContext release deferred (dcomp busy): dcomp={}/{} d2d={}/{}",
                    dcomp_rc,
                    self.baseline_dcomp_device_rc,
                    self.d2d_device
                        .as_ref()
                        .map(|c| unsafe { peek_com_refcount(&c.0) })
                        .unwrap_or(0),
                    self.baseline_d2d_device_rc,
                );
                return false;
            }
        }
        if let Some(ref d2d) = self.d2d_device {
            // SAFETY: 只读检测外部是否仍持有 ID2D1Device / ID2D1DeviceContext 强引用。
            d2d_rc = unsafe { peek_com_refcount(&d2d.0) };
            if d2d_rc > self.baseline_d2d_device_rc {
                t3k_info!(
                    "[INFO] SharedGpuContext release deferred (d2d busy): dcomp={}/{} d2d={}/{}",
                    dcomp_rc,
                    self.baseline_dcomp_device_rc,
                    d2d_rc,
                    self.baseline_d2d_device_rc,
                );
                return false;
            }
        }

        // 检查 d3d_context / dxgi_factory 前，先在空闲前提下刷出 D2D/D3D11/DComp/DXGI 内部延迟释放队列，
        // 避免 SwapChain::Present 或 BeginDraw/EndDraw 归还后滞留的临时内部引用误判。
        let need_flush_trim = self
            .d3d_context
            .as_ref()
            .is_some_and(|c| unsafe { peek_com_refcount(&c.0) } > self.baseline_d3d_context_rc)
            || self
                .dxgi_factory
                .as_ref()
                .is_some_and(|f| unsafe { peek_com_refcount(&f.0) } > self.baseline_dxgi_factory_rc);
        if need_flush_trim {
            if let Some(ref dcomp) = self.dcomp_device {
                // SAFETY: 提交挂起 DComp 删除事务。
                unsafe {
                    let _ = dcomp.0.Commit();
                }
            }
            if let Some(ref d2d) = self.d2d_device {
                // SAFETY: 清退 D2D1 内部资源池，归还对 DXGI/D3D11 的临时引用。
                unsafe { d2d.0.ClearResources(0) };
            }
            if let Some(ref ctx) = self.d3d_context {
                // SAFETY: 清空管线状态并刷出已完成命令，清理延迟销毁队列。
                unsafe {
                    ctx.0.ClearState();
                    ctx.0.Flush();
                }
            }
            if let Some(ref d3d) = self.d3d_device {
                trim_d3d11_device_resources(&d3d.0, None);
            }
        }

        let mut ctx_rc = 0u32;
        if let Some(ref ctx) = self.d3d_context {
            // SAFETY: 只读检测外部是否仍持有 ID3D11DeviceContext 强引用。
            ctx_rc = unsafe { peek_com_refcount(&ctx.0) };
            if ctx_rc > self.baseline_d3d_context_rc {
                t3k_info!(
                    "[INFO] SharedGpuContext release deferred (d3d_context busy): dcomp={}/{} d2d={}/{} ctx={}/{} fac={}/{}",
                    dcomp_rc,
                    self.baseline_dcomp_device_rc,
                    d2d_rc,
                    self.baseline_d2d_device_rc,
                    ctx_rc,
                    self.baseline_d3d_context_rc,
                    self.dxgi_factory
                        .as_ref()
                        .map(|f| unsafe { peek_com_refcount(&f.0) })
                        .unwrap_or(0),
                    self.baseline_dxgi_factory_rc,
                );
                return false;
            }
        }
        if let Some(ref fac) = self.dxgi_factory {
            // SAFETY: 只读检测外部是否仍持有 IDXGIFactory2 / SwapChain 父工厂强引用。
            let fac_rc = unsafe { peek_com_refcount(&fac.0) };
            if fac_rc > self.baseline_dxgi_factory_rc {
                t3k_info!(
                    "[INFO] SharedGpuContext release deferred (dxgi_factory busy): dcomp={}/{} d2d={}/{} ctx={}/{} fac={}/{}",
                    dcomp_rc,
                    self.baseline_dcomp_device_rc,
                    d2d_rc,
                    self.baseline_d2d_device_rc,
                    ctx_rc,
                    self.baseline_d3d_context_rc,
                    fac_rc,
                    self.baseline_dxgi_factory_rc,
                );
                return false;
            }
        }
        // 注：ID3D11Device 在首次 D2D1 BeginDraw/EndDraw 后会被 D2D1 内部管线/着色器状态池持有少量懒加载子引用
        // （仅在 reset_d2d_device 销毁 d2d_device 时一并归零，实测不阻止 d3d_dev_rc == 0）。
        let _ = (dcomp_rc, d2d_rc, ctx_rc);
        true
    }

    fn effective_force_warp(&self) -> bool {
        if let Some(ov) = self.force_warp_override {
            return ov;
        }
        is_warp_simulation_env_enabled()
    }

    fn ensure_d2d_factory(&mut self) -> Result<ID2D1Factory1, GraphicsError> {
        if self.shutting_down {
            return Err(GraphicsError::ShuttingDown);
        }
        if let Some(fac) = &self.d2d_factory {
            return Ok(fac.0.clone());
        }
        let proc = DLL_D2D1.resolve_raw("D2D1CreateFactory", c"D2D1CreateFactory")?;
        // SAFETY: 符号签名与 Windows SDK d2d1.h 中 D2D1CreateFactory 完全一致。
        let create_fn: FnD2D1CreateFactory = unsafe { std::mem::transmute(proc) };

        let opts = D2D1_FACTORY_OPTIONS {
            debugLevel: D2D1_DEBUG_LEVEL_NONE,
        };
        let mut raw: *mut c_void = std::ptr::null_mut();
        // SAFETY: 传入有效 IID 与 out 指针，成功后 raw 持有引用计数为 1 的 ID2D1Factory1。
        let hr = unsafe {
            create_fn(
                D2D1_FACTORY_TYPE_MULTI_THREADED,
                &ID2D1Factory1::IID,
                &opts,
                &mut raw,
            )
        };
        if hr.is_err() || raw.is_null() {
            return Err(GraphicsError::from_hresult("D2D1CreateFactory", hr));
        }
        // SAFETY: raw 经 D2D1CreateFactory 按 ID2D1Factory1::IID 构造且所有权已转移给 Rust。
        let fac = unsafe { ID2D1Factory1::from_raw(raw) };
        self.d2d_factory = Some(SendCom(fac.clone()));
        Ok(fac)
    }

    fn reset_d2d_device(&mut self) -> GpuDeviceReleaseProbe {
        let had_live = self.has_live_devices();
        if let Some(ref dcomp) = self.dcomp_device {
            // SAFETY: 释放前提交未决 DComp 事务，防止悬空可视化树。
            let _ = unsafe { dcomp.0.Commit() };
        }
        if let Some(ref d2d_dev) = self.d2d_device {
            // SAFETY: 冷路径清退 D2D1 内部纹理资源池。
            unsafe { d2d_dev.0.ClearResources(0) };
        }
        if let Some(ref ctx) = self.d3d_context {
            // SAFETY: 清空管线状态并刷出挂起命令，避免延迟销毁队列滞留 ID3D11Device 引用。
            unsafe {
                ctx.0.ClearState();
                ctx.0.Flush();
            }
        }
        if let Some(ref dev) = self.d3d_device {
            trim_d3d11_device_resources(&dev.0, None);
        }

        // 严格按「子级 -> 父级」顺序释放，并记录每项最终 Release() 返还引用计数
        let dcomp_rc = self
            .dcomp_device
            .take()
            .map(|c| unsafe { release_com_final(c.0) });
        let d2d_rc = self
            .d2d_device
            .take()
            .map(|c| unsafe { release_com_final(c.0) });
        let d3d_ctx_rc = self
            .d3d_context
            .take()
            .map(|c| unsafe { release_com_final(c.0) });
        let dxgi_rc = self
            .dxgi_factory
            .take()
            .map(|c| unsafe { release_com_final(c.0) });
        let d3d_dev_rc = self
            .d3d_device
            .take()
            .map(|c| unsafe { release_com_final(c.0) });
        self.baseline_d3d_context_rc = 1;
        self.baseline_d2d_device_rc = 1;
        self.baseline_dxgi_factory_rc = 1;
        self.baseline_dcomp_device_rc = 1;
        self.adapter_description = "uninitialized".to_string();

        let all_zero = dcomp_rc.unwrap_or(0) == 0
            && d2d_rc.unwrap_or(0) == 0
            && d3d_ctx_rc.unwrap_or(0) == 0
            && d3d_dev_rc.unwrap_or(0) == 0;
        let probe = GpuDeviceReleaseProbe {
            device_generation: self.device_generation,
            has_live_devices: self.has_live_devices(),
            dcomp_release_refcnt: dcomp_rc,
            d2d_device_release_refcnt: d2d_rc,
            d3d_context_release_refcnt: d3d_ctx_rc,
            dxgi_factory_release_refcnt: dxgi_rc,
            d3d_device_release_refcnt: d3d_dev_rc,
            all_zero_released: all_zero,
        };
        if had_live {
            self.last_release_probe = probe;
            t3k_info!(
                "[INFO] SharedGpuContext released devices gen={} has_live_devices={} dcomp_rc={:?} d2d_rc={:?} d3d_ctx_rc={:?} dxgi_rc={:?} d3d_dev_rc={:?} all_zero={}",
                probe.device_generation,
                probe.has_live_devices,
                probe.dcomp_release_refcnt,
                probe.d2d_device_release_refcnt,
                probe.d3d_context_release_refcnt,
                probe.dxgi_factory_release_refcnt,
                probe.d3d_device_release_refcnt,
                probe.all_zero_released
            );
        }
        probe
    }

    fn ensure_d2d_device(&mut self) -> Result<SharedD2dDeviceBundle, GraphicsError> {
        let d2d_factory = self.ensure_d2d_factory()?;

        // 双重健康守卫：设备未移除 且 DXGI Factory 仍对应当前显示拓扑（HDR/热插拔变更后自动自愈）
        if let (Some(d3d), Some(ctx), Some(d2d), Some(fac)) = (
            &self.d3d_device,
            &self.d3d_context,
            &self.d2d_device,
            &self.dxgi_factory,
        ) {
            // SAFETY: GetDeviceRemovedReason 与 IsCurrent 均为无副作用只读健康探针。
            let device_ok = unsafe { d3d.0.GetDeviceRemovedReason() }.is_ok();
            let factory_current = unsafe { fac.0.IsCurrent() }.as_bool();
            if device_ok && factory_current {
                return Ok(SharedD2dDeviceBundle {
                    d3d_device: d3d.0.clone(),
                    d3d_context: ctx.0.clone(),
                    d2d_device: d2d.0.clone(),
                    dxgi_factory: fac.0.clone(),
                    adapter_description: self.adapter_description.clone(),
                    backend_kind: self.backend_kind,
                });
            }
            t3k_warn!(
                "[WARN] SharedGpuContext device/topology stale (device_ok={}, factory_current={}), rebuilding",
                device_ok,
                factory_current
            );
            self.reset_d2d_device();
        }

        let d3d_proc = DLL_D3D11.resolve_raw("D3D11CreateDevice", c"D3D11CreateDevice")?;
        let dxgi_proc = DLL_DXGI.resolve_raw("CreateDXGIFactory1", c"CreateDXGIFactory1")?;
        // SAFETY: 符号签名与 Windows SDK 严格对齐。
        let d3d_create_fn: FnD3D11CreateDevice = unsafe { std::mem::transmute(d3d_proc) };
        let dxgi_create_fn: FnCreateDXGIFactory1 = unsafe { std::mem::transmute(dxgi_proc) };

        let force_warp = self.effective_force_warp();
        let (d3d, ctx, backend_kind) =
            create_low_power_d3d11_device(d3d_create_fn, dxgi_create_fn, force_warp)?;

        // 启用 D3D11 多线程临界区保护，保障跨线程与冷路径 Trim 绝对安全
        if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
            // SAFETY: 开启 ID3D11Multithread 多线程保护。
            let _ = unsafe { mt.SetMultithreadProtected(true) };
        }

        let dxgi_device: IDXGIDevice = d3d
            .cast()
            .map_err(|e| GraphicsError::from_win32("ID3D11Device::cast::<IDXGIDevice>", e))?;

        // SAFETY: d2d_factory 与 dxgi_device 均为有效 COM 对象。
        let d2d_dev = unsafe { d2d_factory.CreateDevice(&dxgi_device) }
            .map_err(|e| GraphicsError::from_win32("ID2D1Factory1::CreateDevice", e))?;

        // SAFETY: 从同源 IDXGIDevice 获取绑定的物理适配器与父级 IDXGIFactory2。
        let adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter() }
            .map_err(|e| GraphicsError::from_win32("IDXGIDevice::GetAdapter", e))?;
        let dxgi_fac: IDXGIFactory2 = unsafe { adapter.GetParent() }
            .map_err(|e| GraphicsError::from_win32("IDXGIAdapter::GetParent::<IDXGIFactory2>", e))?;

        let mut desc_text = describe_dxgi_adapter(&adapter);
        if matches!(backend_kind, GpuBackendKind::SoftwareWarp)
            && !desc_text.to_ascii_lowercase().contains("[warp]")
        {
            desc_text.push_str(" [WARP]");
        }

        // 回填能力中枢（仅当为全局默认上下文时更新，避免隔离测试污染全局快照）
        if self.force_warp_override.is_none() {
            let is_sw = matches!(backend_kind, GpuBackendKind::SoftwareWarp)
                || is_software_adapter_description(&desc_text);
            RuntimeCapabilitiesHub::global().update_detected_software_adapter(is_sw);
        }

        self.device_generation = self.device_generation.saturating_add(1);
        t3k_info!(
            "[INFO] SharedGpuContext initialized gen={} adapter={} backend={:?}",
            self.device_generation,
            desc_text,
            backend_kind
        );

        self.adapter_description = desc_text.clone();
        self.backend_kind = backend_kind;
        self.d3d_device = Some(SendCom(d3d.clone()));
        self.d3d_context = Some(SendCom(ctx.clone()));
        self.d2d_device = Some(SendCom(d2d_dev.clone()));
        self.dxgi_factory = Some(SendCom(dxgi_fac.clone()));

        // 丢弃临时中介 COM 包装后再采样纯闲置基线引用计数（此时仅 SharedGpuState 自身持有强引用）
        drop(dxgi_device);
        drop(adapter);
        // SAFETY: 全部对象为刚建成的有效 COM 接口；仅读取当前闲置基线引用计数。
        unsafe {
            self.baseline_d3d_context_rc = peek_com_refcount(&ctx).saturating_sub(1);
            self.baseline_d2d_device_rc = peek_com_refcount(&d2d_dev).saturating_sub(1);
            self.baseline_dxgi_factory_rc = peek_com_refcount(&dxgi_fac).saturating_sub(1);
            self.baseline_dcomp_device_rc = 1;
        }

        Ok(SharedD2dDeviceBundle {
            d3d_device: d3d,
            d3d_context: ctx,
            d2d_device: d2d_dev,
            dxgi_factory: dxgi_fac,
            adapter_description: desc_text,
            backend_kind,
        })
    }

    fn ensure_dcomposition_device(&mut self) -> Result<IDCompositionDevice, GraphicsError> {
        let bundle = self.ensure_d2d_device()?;
        if let Some(dcomp) = &self.dcomp_device {
            return Ok(dcomp.0.clone());
        }
        let proc =
            DLL_DCOMP.resolve_raw("DCompositionCreateDevice", c"DCompositionCreateDevice")?;
        // SAFETY: 符号签名与 Windows SDK dcomp.h 中 DCompositionCreateDevice 一致。
        let create_fn: FnDCompositionCreateDevice = unsafe { std::mem::transmute(proc) };

        // 在调用 DCompositionCreateDevice 前后采样引用增量，精准叠加 DComp 内部持有的设备基线
        let (before_ctx, before_d2d, before_dxgi) = unsafe {
            (
                self.d3d_context
                    .as_ref()
                    .map(|c| peek_com_refcount(&c.0))
                    .unwrap_or(0),
                self.d2d_device
                    .as_ref()
                    .map(|c| peek_com_refcount(&c.0))
                    .unwrap_or(0),
                self.dxgi_factory
                    .as_ref()
                    .map(|c| peek_com_refcount(&c.0))
                    .unwrap_or(0),
            )
        };

        let dxgi_device: IDXGIDevice = bundle
            .d3d_device
            .cast()
            .map_err(|e| GraphicsError::from_win32("ID3D11Device::cast::<IDXGIDevice>", e))?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        // SAFETY: 传入有效 IDXGIDevice 裸指针与 IDCompositionDevice::IID。
        let hr = unsafe { create_fn(dxgi_device.as_raw(), &IDCompositionDevice::IID, &mut raw) };
        if hr.is_err() || raw.is_null() {
            return Err(GraphicsError::from_hresult("DCompositionCreateDevice", hr));
        }
        // SAFETY: raw 经 DCompositionCreateDevice 创建且所有权已转移给 Rust。
        let dcomp = unsafe { IDCompositionDevice::from_raw(raw) };
        self.dcomp_device = Some(SendCom(dcomp.clone()));
        drop(dxgi_device);

        // SAFETY: bundle 与 before_* 期间保持完全一致的外部克隆数量，差值仅代表 DComp 内部新增引用。
        unsafe {
            let after_ctx = self
                .d3d_context
                .as_ref()
                .map(|c| peek_com_refcount(&c.0))
                .unwrap_or(0);
            let after_d2d = self
                .d2d_device
                .as_ref()
                .map(|c| peek_com_refcount(&c.0))
                .unwrap_or(0);
            let after_dxgi = self
                .dxgi_factory
                .as_ref()
                .map(|c| peek_com_refcount(&c.0))
                .unwrap_or(0);
            self.baseline_d3d_context_rc = self
                .baseline_d3d_context_rc
                .saturating_add(after_ctx.saturating_sub(before_ctx));
            self.baseline_d2d_device_rc = self
                .baseline_d2d_device_rc
                .saturating_add(after_d2d.saturating_sub(before_d2d));
            self.baseline_dxgi_factory_rc = self
                .baseline_dxgi_factory_rc
                .saturating_add(after_dxgi.saturating_sub(before_dxgi));
            // dcomp 当前仅被 self.dcomp_device 与局部变量 dcomp 各持有 1 份，去掉局部变量后基线为 1
            self.baseline_dcomp_device_rc = peek_com_refcount(&dcomp).saturating_sub(1).max(1);
        }

        Ok(dcomp)
    }

    fn ensure_dwrite_factory(&mut self) -> Result<IDWriteFactory, GraphicsError> {
        if self.shutting_down {
            return Err(GraphicsError::ShuttingDown);
        }
        if let Some(dw) = &self.dwrite_factory {
            return Ok(dw.0.clone());
        }
        let proc = DLL_DWRITE.resolve_raw("DWriteCreateFactory", c"DWriteCreateFactory")?;
        // SAFETY: 符号签名与 Windows SDK dwrite.h 中 DWriteCreateFactory 一致。
        let create_fn: FnDWriteCreateFactory = unsafe { std::mem::transmute(proc) };

        let mut raw: *mut c_void = std::ptr::null_mut();
        // SAFETY: 传入 DWRITE_FACTORY_TYPE_SHARED 与 IDWriteFactory::IID。
        let hr = unsafe { create_fn(DWRITE_FACTORY_TYPE_SHARED, &IDWriteFactory::IID, &mut raw) };
        if hr.is_err() || raw.is_null() {
            return Err(GraphicsError::from_hresult("DWriteCreateFactory", hr));
        }
        // SAFETY: raw 经 DWriteCreateFactory 创建且所有权已转移给 Rust。
        let dw = unsafe { IDWriteFactory::from_raw(raw) };
        self.dwrite_factory = Some(SendCom(dw.clone()));
        Ok(dw)
    }
}

fn try_create_d3d11_device_raw(
    create_fn: FnD3D11CreateDevice,
    adapter: Option<&IDXGIAdapter1>,
    driver_type: D3D_DRIVER_TYPE,
    flags: D3D11_CREATE_DEVICE_FLAG,
) -> Result<(ID3D11Device, ID3D11DeviceContext), HRESULT> {
    let mut raw_dev: *mut c_void = std::ptr::null_mut();
    let mut raw_ctx: *mut c_void = std::ptr::null_mut();
    let mut out_fl = D3D_FEATURE_LEVEL(0);
    let adapter_ptr = adapter.map_or(std::ptr::null_mut(), Interface::as_raw);

    // SAFETY: 参数数组与输出指针均合法；成功后 raw_dev 与 raw_ctx 分别持有引用计数 1。
    let hr = unsafe {
        create_fn(
            adapter_ptr,
            driver_type,
            HMODULE::default(),
            flags.0,
            FEATURE_LEVELS.as_ptr(),
            FEATURE_LEVELS.len() as u32,
            D3D11_SDK_VERSION,
            &mut raw_dev,
            &mut out_fl,
            &mut raw_ctx,
        )
    };
    if hr.is_ok() && !raw_dev.is_null() && !raw_ctx.is_null() {
        // SAFETY: D3D11CreateDevice 返回的 COM 接口指针所有权已转移给 Rust。
        let dev = unsafe { ID3D11Device::from_raw(raw_dev) };
        let ctx = unsafe { ID3D11DeviceContext::from_raw(raw_ctx) };
        Ok((dev, ctx))
    } else {
        if !raw_dev.is_null() {
            let _ = unsafe { ID3D11Device::from_raw(raw_dev) };
        }
        if !raw_ctx.is_null() {
            let _ = unsafe { ID3D11DeviceContext::from_raw(raw_ctx) };
        }
        Err(if hr.is_err() { hr } else { HRESULT(-1) })
    }
}

fn create_low_power_d3d11_device(
    d3d_create_fn: FnD3D11CreateDevice,
    dxgi_create_fn: FnCreateDXGIFactory1,
    force_warp: bool,
) -> Result<(ID3D11Device, ID3D11DeviceContext, GpuBackendKind), GraphicsError> {
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;

    if force_warp {
        let (dev, ctx) = try_create_d3d11_device_raw(d3d_create_fn, None, D3D_DRIVER_TYPE_WARP, flags)
            .map_err(|hr| GraphicsError::from_hresult("D3D11CreateDevice(WARP_FORCED)", hr))?;
        return Ok((dev, ctx, GpuBackendKind::SoftwareWarp));
    }

    // 两阶段低功耗硬件选卡（Pass 0 必须有活跃显示输出；Pass 1 任意非软件物理适配器）
    let mut raw_fac1: *mut c_void = std::ptr::null_mut();
    // SAFETY: 通过动态解析的 CreateDXGIFactory1 枚举物理适配器。
    let hr_fac = unsafe { dxgi_create_fn(&IDXGIFactory1::IID, &mut raw_fac1) };
    if hr_fac.is_ok() && !raw_fac1.is_null() {
        // SAFETY: raw_fac1 为有效 IDXGIFactory1 指针。
        let fac1 = unsafe { IDXGIFactory1::from_raw(raw_fac1) };
        if let Ok(fac6) = fac1.cast::<IDXGIFactory6>() {
            for pass in 0..2 {
                let require_active_output = pass == 0;
                let mut i = 0u32;
                loop {
                    // SAFETY: 按低功耗优先级顺序枚举适配器，DXGI_ERROR_NOT_FOUND 终止。
                    let Ok(adapter) = (unsafe {
                        fac6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                            i,
                            DXGI_GPU_PREFERENCE_MINIMUM_POWER,
                        )
                    }) else {
                        break;
                    };
                    i += 1;

                    let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                        continue;
                    };
                    if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0
                        || desc.VendorId == WARP_ADAPTER_VENDOR_ID
                    {
                        continue;
                    }
                    if require_active_output {
                        // SAFETY: 仅当适配器实际驱动至少一个活跃显示输出时 Pass 0 才采纳。
                        if unsafe { adapter.EnumOutputs(0) }.is_err() {
                            continue;
                        }
                    }
                    if let Ok((dev, ctx)) = try_create_d3d11_device_raw(
                        d3d_create_fn,
                        Some(&adapter),
                        D3D_DRIVER_TYPE_UNKNOWN,
                        flags,
                    ) {
                        let kind = if require_active_output {
                            GpuBackendKind::HardwareActiveOutput
                        } else {
                            GpuBackendKind::HardwareFallback
                        };
                        return Ok((dev, ctx, kind));
                    }
                }
            }
        }
    }

    // 回退默认硬件适配器
    if let Ok((dev, ctx)) =
        try_create_d3d11_device_raw(d3d_create_fn, None, D3D_DRIVER_TYPE_HARDWARE, flags)
    {
        return Ok((dev, ctx, GpuBackendKind::HardwareFallback));
    }

    // 最终兜底 WARP 软件光栅化
    let (dev, ctx) = try_create_d3d11_device_raw(d3d_create_fn, None, D3D_DRIVER_TYPE_WARP, flags)
        .map_err(|hr| GraphicsError::from_hresult("D3D11CreateDevice(WARP)", hr))?;
    Ok((dev, ctx, GpuBackendKind::SoftwareWarp))
}

/// 读取 DXGI 物理适配器描述并格式化为纯 ASCII 诊断文本。
pub fn describe_dxgi_adapter(adapter: &IDXGIAdapter) -> String {
    // SAFETY: GetDesc 为只读元数据查询。
    let Ok(desc) = (unsafe { adapter.GetDesc() }) else {
        return "unknown".to_string();
    };
    format_dxgi_adapter_ascii(&desc.Description, desc.VendorId, desc.DeviceId)
}

/// 进程级共享 Direct2D / D3D11 / DXGI / DirectComposition / DirectWrite 管理器。
pub struct SharedGpuContext {
    state: Mutex<SharedGpuState>,
}

impl SharedGpuContext {
    /// 获取进程级唯一惰性共享实例（绝不在模块加载期触发任何 GPU DLL 加载）。
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<SharedGpuContext> = OnceLock::new();
        GLOBAL.get_or_init(|| Self::new_with_warp_override(None))
    }

    /// 构造独立测试/沙箱实例（不污染进程全局状态，支持强制 WARP 混沌验证）。
    pub fn new_isolated(force_warp: Option<bool>) -> Self {
        Self::new_with_warp_override(force_warp)
    }

    fn new_with_warp_override(force_warp_override: Option<bool>) -> Self {
        Self {
            state: Mutex::new(SharedGpuState::new(force_warp_override)),
        }
    }

    /// 惰性获取共享多线程 `ID2D1Factory1`（零 Event 句柄泄漏）。
    pub fn acquire_d2d_factory(&self) -> Result<ID2D1Factory1, GraphicsError> {
        let mut guard = self.lock_state();
        guard.ensure_d2d_factory()
    }

    /// 惰性获取共享低功耗 D3D11 / D2D1 / DXGI 设备组（内建设备移除与拓扑过期自愈重建）。
    pub fn acquire_d2d_device(&self) -> Result<SharedD2dDeviceBundle, GraphicsError> {
        let mut guard = self.lock_state();
        guard.ensure_d2d_device()
    }

    /// 惰性获取与共享 D3D11 同源绑定的 `IDCompositionDevice`。
    pub fn acquire_dcomposition_device(&self) -> Result<IDCompositionDevice, GraphicsError> {
        let mut guard = self.lock_state();
        guard.ensure_dcomposition_device()
    }

    /// 惰性获取进程级共享 `IDWriteFactory`。
    pub fn acquire_dwrite_factory(&self) -> Result<IDWriteFactory, GraphicsError> {
        let mut guard = self.lock_state();
        guard.ensure_dwrite_factory()
    }

    /// 返回当前共享 GPU 设备适配器的纯 ASCII 描述。
    pub fn describe_adapter(&self) -> String {
        self.lock_state().adapter_description.clone()
    }

    /// 显式标记共享 GPU 设备失效（如遇到 `DXGI_ERROR_DEVICE_REMOVED` / `D2DERR_RECREATE_TARGET`），
    /// 下次 `acquire_d2d_device()` 自动重建干净设备（仍复用 `ID2D1Factory1`）。
    pub fn invalidate_device(&self) {
        let mut guard = self.lock_state();
        let _ = guard.reset_d2d_device();
    }

    /// 只读探针：当前是否仍持有活跃的 D3D11/D2D/DXGI/DComp 设备实例。
    pub fn has_live_devices(&self) -> bool {
        self.lock_state().has_live_devices()
    }

    /// 只读探针：当前已创建的设备代次（每次重建单调递增）。
    pub fn device_generation(&self) -> u64 {
        self.lock_state().device_generation
    }

    /// 只读探针：最近一次设备释放的 COM 引用计数归 0 快照。
    pub fn last_release_probe(&self) -> GpuDeviceReleaseProbe {
        self.lock_state().last_release_probe
    }

    /// 强制销毁并复位进程共享 D3D11 / D2D / DXGI / DComp 设备对象（保留 `ID2D1Factory1` / `IDWriteFactory` 以便按需无缝重建）。
    pub fn reset_d3d_d2d_dcomp(&self) -> GpuDeviceReleaseProbe {
        let mut guard = self.lock_state();
        guard.reset_d2d_device()
    }

    /// 阶段 2 冷路径空闲设备释放：仅当没有任何外部叠加层仍持有 D2D/DComp 设备引用时，
    /// 销毁全部 D3D11 / D2D / DXGI / DComp 设备使 COM 引用计数归 0；下次调用按需无缝重建。
    pub fn release_idle_devices_if_unused(&self) -> bool {
        let mut guard = self.lock_state();
        if !guard.has_live_devices() {
            return true;
        }
        if !guard.are_devices_unused() {
            return false;
        }
        let probe = guard.reset_d2d_device();
        !probe.has_live_devices
    }

    /// **冷路径专用**显存修剪（释放 SwapChain / 隐藏重型浮窗 / 截屏退场后调用；严禁在渲染热路径调用）。
    pub fn trim_cold_path(&self) {
        let (d2d_dev, d3d_dev, d3d_ctx) = {
            let guard = self.lock_state();
            if guard.shutting_down {
                return;
            }
            (
                guard.d2d_device.as_ref().map(|c| c.0.clone()),
                guard.d3d_device.as_ref().map(|c| c.0.clone()),
                guard.d3d_context.as_ref().map(|c| c.0.clone()),
            )
        };
        if let Some(d2d) = d2d_dev {
            // SAFETY: 冷路径清退 D2D1 内部纹理资源池。
            unsafe { d2d.ClearResources(0) };
        }
        if let Some(dev) = d3d_dev {
            trim_d3d11_device_resources(&dev, d3d_ctx.as_ref());
        }
    }

    /// 进程正常退出收尾前统一释放共享 GPU 单例 COM 对象（图形 DLL 按延迟加载语义随进程常驻，不卸载）。
    pub fn release_for_shutdown(&self) {
        let mut guard = self.lock_state();
        guard.shutting_down = true;
        let _ = guard.reset_d2d_device();
        guard.dwrite_factory = None;
        guard.d2d_factory = None;
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, SharedGpuState> {
        match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

/// **冷路径专用**：清理指定 `ID3D11Device` / `ID3D11DeviceContext` 管线状态并调用 `IDXGIDevice3::Trim()`。
pub fn trim_d3d11_device_resources(
    device: &ID3D11Device,
    context: Option<&ID3D11DeviceContext>,
) {
    if let Some(ctx) = context {
        // SAFETY: 冷路径清空管线状态并刷出命令队列。
        unsafe {
            ctx.ClearState();
            ctx.Flush();
        }
    }
    if let Ok(dxgi3) = device.cast::<IDXGIDevice3>() {
        // SAFETY: 冷路径通知 WDDM 驱动归还闲置表面池页。
        unsafe { dxgi3.Trim() };
    }
}

/// **冷路径专用**：清理指定 `ID2D1RenderTarget` 背后关联的 D2D 缓存与 `IDXGIDevice3::Trim()`。
pub fn trim_d2d_render_target_resources(render_target: &ID2D1RenderTarget) {
    let Ok(dc) = render_target.cast::<ID2D1DeviceContext>() else {
        return;
    };
    // SAFETY: GetDevice 返回所属共享 ID2D1Device。
    let Ok(d2d_device) = (unsafe { dc.GetDevice() }) else {
        return;
    };
    unsafe { d2d_device.ClearResources(0) };
    if let Ok(d2d_dev2) = d2d_device.cast::<ID2D1Device2>()
        && let Ok(dxgi_dev) = unsafe { d2d_dev2.GetDxgiDevice() }
        && let Ok(dxgi3) = dxgi_dev.cast::<IDXGIDevice3>()
    {
        unsafe { dxgi3.Trim() };
    }
}

/// 便捷诊断校验：判断 `HRESULT` 是否为 `S_OK`。
#[inline]
pub const fn is_hresult_s_ok(hr: HRESULT) -> bool {
    hr.0 == S_OK.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pass_low_power_adapter_selection_matches_issue_501_contract() {
        // 场景 A：台式机/独显直连本 —— 0 号是无输出核显，1 号是接显示器的独显 -> 必须选 1 号！
        let desktop_hybrid = vec![
            AdapterCandidate {
                description: "Intel(R) UHD Graphics 770".to_string(),
                vendor_id: 0x8086,
                device_id: 0x4680,
                is_software_flag: false,
                has_active_output: false,
            },
            AdapterCandidate {
                description: "NVIDIA GeForce RTX 4070".to_string(),
                vendor_id: 0x10DE,
                device_id: 0x2786,
                is_software_flag: false,
                has_active_output: true,
            },
            AdapterCandidate {
                description: "Microsoft Basic Render Driver".to_string(),
                vendor_id: WARP_ADAPTER_VENDOR_ID,
                device_id: WARP_ADAPTER_DEVICE_ID,
                is_software_flag: true,
                has_active_output: false,
            },
        ];
        let plan_a = select_adapter_plan(&desktop_hybrid, false);
        assert_eq!(plan_a.chosen_index, Some(1));
        assert_eq!(plan_a.backend_kind, GpuBackendKind::HardwareActiveOutput);

        // 场景 B：Optimus 笔记本 —— 低功耗核显直连内屏 -> 优先选核显省电且零跨 PCIe 拷贝
        let laptop_optimus = vec![
            AdapterCandidate {
                description: "Intel(R) Iris(R) Xe Graphics".to_string(),
                vendor_id: 0x8086,
                device_id: 0x9A49,
                is_software_flag: false,
                has_active_output: true,
            },
            AdapterCandidate {
                description: "NVIDIA RTX 4060 Laptop".to_string(),
                vendor_id: 0x10DE,
                device_id: 0x28A0,
                is_software_flag: false,
                has_active_output: false,
            },
        ];
        let plan_b = select_adapter_plan(&laptop_optimus, false);
        assert_eq!(plan_b.chosen_index, Some(0));
        assert_eq!(plan_b.backend_kind, GpuBackendKind::HardwareActiveOutput);

        // 场景 C：无头/RDP 环境（无任何活跃输出）-> Pass 1 退回首个物理硬件
        let headless = vec![
            AdapterCandidate {
                description: "NVIDIA T4".to_string(),
                vendor_id: 0x10DE,
                device_id: 0x1EB8,
                is_software_flag: false,
                has_active_output: false,
            },
            AdapterCandidate {
                description: "Microsoft Basic Render Driver".to_string(),
                vendor_id: WARP_ADAPTER_VENDOR_ID,
                device_id: WARP_ADAPTER_DEVICE_ID,
                is_software_flag: true,
                has_active_output: false,
            },
        ];
        let plan_c = select_adapter_plan(&headless, false);
        assert_eq!(plan_c.chosen_index, Some(0));
        assert_eq!(plan_c.backend_kind, GpuBackendKind::HardwareFallback);

        // 场景 D：强制 WARP 混沌仿真 -> 无论有多少块物理 GPU 必须直走 WARP
        let plan_warp = select_adapter_plan(&desktop_hybrid, true);
        assert_eq!(plan_warp.chosen_index, None);
        assert_eq!(plan_warp.backend_kind, GpuBackendKind::SoftwareWarp);

        // 场景 E：仅存在软件适配器 -> 退回 WARP
        let software_only = vec![AdapterCandidate {
            description: "Microsoft Basic Render Driver".to_string(),
            vendor_id: WARP_ADAPTER_VENDOR_ID,
            device_id: WARP_ADAPTER_DEVICE_ID,
            is_software_flag: true,
            has_active_output: true,
        }];
        let plan_sw = select_adapter_plan(&software_only, false);
        assert_eq!(plan_sw.chosen_index, None);
        assert_eq!(plan_sw.backend_kind, GpuBackendKind::SoftwareWarp);
    }

    #[test]
    fn adapter_ascii_formatting_and_software_detection() {
        let utf16: Vec<u16> = "NVIDIA RTX\u{2122}\0".encode_utf16().collect();
        let text = format_dxgi_adapter_ascii(&utf16, 0x10DE, 0x2704);
        assert_eq!(text, "NVIDIA RTX? (0x10DE:0x2704)");
        assert!(!is_software_adapter_description(&text));
        assert!(is_software_adapter_description(
            "Microsoft Basic Render Driver (0x1414:0x008C) [WARP]"
        ));
        assert!(is_software_dxgi_adapter(
            WARP_ADAPTER_VENDOR_ID,
            WARP_ADAPTER_DEVICE_ID,
            0
        ));
    }

    #[test]
    fn real_host_shared_gpu_context_acquires_trims_and_recovers_after_invalidation() {
        // 1. 常规实机创建（硬件优先或自动 WARP 回退）
        let ctx = SharedGpuContext::new_isolated(Some(false));
        let fac = ctx.acquire_d2d_factory().expect("acquire ID2D1Factory1");
        let bundle = ctx
            .acquire_d2d_device()
            .expect("acquire SharedD2dDeviceBundle");
        assert!(!bundle.adapter_description.is_empty());
        assert_ne!(bundle.adapter_description, "uninitialized");
        let _dwrite = ctx.acquire_dwrite_factory().expect("acquire IDWriteFactory");
        // DirectComposition 在精简/远程环境允许降级失败，常规桌面成功，绝不 panic
        let _dcomp = ctx.acquire_dcomposition_device();

        // 冷路径修剪必须安全无崩溃
        ctx.trim_cold_path();

        // 模拟设备丢失后重建：保留同源工厂并重新产出健康设备
        ctx.invalidate_device();
        assert_eq!(ctx.describe_adapter(), "uninitialized");
        let fac2 = ctx.acquire_d2d_factory().expect("re-acquire factory");
        assert_eq!(fac.as_raw(), fac2.as_raw());
        let rebuilt = ctx.acquire_d2d_device().expect("rebuild after invalidate");
        assert_ne!(rebuilt.adapter_description, "uninitialized");
        ctx.trim_cold_path();
        ctx.release_for_shutdown();
        assert!(matches!(
            ctx.acquire_d2d_device(),
            Err(GraphicsError::ShuttingDown)
        ));

        // 2. 混沌 WARP 仿真强制路径实机验证
        let warp_ctx = SharedGpuContext::new_isolated(Some(true));
        let warp_bundle = warp_ctx
            .acquire_d2d_device()
            .expect("WARP device must succeed on every Windows host");
        assert!(warp_bundle.is_warp());
        assert!(warp_bundle.adapter_description.contains("[WARP]"));
        warp_ctx.trim_cold_path();
        warp_ctx.release_for_shutdown();
    }

    #[test]
    fn release_idle_devices_if_unused_guards_active_consumers_then_zeros_refcounts_and_rebuilds() {
        let ctx = SharedGpuContext::new_isolated(Some(true));
        assert!(!ctx.has_live_devices());
        assert_eq!(ctx.device_generation(), 0);

        let bundle = ctx
            .acquire_d2d_device()
            .expect("WARP D3D11/D2D device must succeed");
        let dcomp = ctx.acquire_dcomposition_device();
        assert!(ctx.has_live_devices());
        assert_eq!(ctx.device_generation(), 1);

        // 外部仍持有 bundle.d2d_device / dcomp 强引用时，release_idle_devices_if_unused 绝不能误拆
        assert!(!ctx.release_idle_devices_if_unused());
        assert!(ctx.has_live_devices());

        // 归还全部外部引用后，空闲释放必须销毁全部设备且 D3D11/D2D/DComp Release() 计数归 0
        drop(dcomp);
        drop(bundle);
        assert!(ctx.release_idle_devices_if_unused());
        assert!(!ctx.has_live_devices());

        let probe = ctx.last_release_probe();
        assert_eq!(probe.device_generation, 1);
        assert!(!probe.has_live_devices);
        assert_eq!(probe.d2d_device_release_refcnt, Some(0));
        assert_eq!(probe.d3d_context_release_refcnt, Some(0));
        assert_eq!(probe.d3d_device_release_refcnt, Some(0));
        if let Some(dcomp_rc) = probe.dcomp_release_refcnt {
            assert_eq!(dcomp_rc, 0);
        }
        assert!(probe.all_zero_released);

        // 下次按需使用时无缝重建为第 2 代设备，进程壳保持可用
        let rebuilt = ctx
            .acquire_d2d_device()
            .expect("seamless rebuild after idle release");
        assert!(ctx.has_live_devices());
        assert_eq!(ctx.device_generation(), 2);
        drop(rebuilt);
        // 外部仅持有 ID2D1Device / D3D11DeviceContext / IDXGIFactory2 / SwapChain 时同样禁止误拆
        let held_d2d = ctx.acquire_d2d_device().expect("reacquire").d2d_device;
        assert!(
            !ctx.release_idle_devices_if_unused(),
            "外部仅持有 ID2D1Device 时不得释放共享 GPU 设备"
        );
        drop(held_d2d);

        let held_ctx = ctx.acquire_d2d_device().expect("reacquire").d3d_context;
        assert!(
            !ctx.release_idle_devices_if_unused(),
            "外部仅持有 ID3D11DeviceContext 时不得释放共享 GPU 设备"
        );
        drop(held_ctx);

        let held_fac = ctx.acquire_d2d_device().expect("reacquire").dxgi_factory;
        assert!(
            !ctx.release_idle_devices_if_unused(),
            "外部仅持有 IDXGIFactory2 时不得释放共享 GPU 设备"
        );
        drop(held_fac);

        assert!(ctx.release_idle_devices_if_unused());
        assert!(!ctx.has_live_devices());
        let probe3 = ctx.last_release_probe();
        assert_eq!(probe3.device_generation, 2);
        assert!(probe3.all_zero_released);

        ctx.release_for_shutdown();
    }

    #[test]
    fn real_hardware_dcomp_and_swapchain_drop_releases_idle_devices_to_zero() {
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
            D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
        };
        use windows::Win32::Graphics::Dxgi::{
            DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
            DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_DISCARD,
            DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface, IDXGISwapChain2,
        };

        let ctx = SharedGpuContext::new_isolated(Some(false));
        let bundle = ctx.acquire_d2d_device().expect("acquire hardware/fallback d2d");
        let dcomp = ctx.acquire_dcomposition_device();

        let d2d_ctx = unsafe {
            bundle
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .expect("CreateDeviceContext")
        };

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 64,
            Height: 64,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
        };
        let swap_chain = unsafe {
            bundle
                .dxgi_factory
                .CreateSwapChainForComposition(&bundle.d3d_device, &sc_desc, None)
        };
        let waitable = swap_chain.as_ref().ok().and_then(|sc| {
            let sc2 = sc.cast::<IDXGISwapChain2>().ok()?;
            unsafe {
                let _ = sc2.SetMaximumFrameLatency(1);
                Some(sc2.GetFrameLatencyWaitableObject())
            }
        });
        if let Ok(ref sc) = swap_chain
            && let Ok(back_buf) = unsafe { sc.GetBuffer::<IDXGISurface>(0) }
        {
            let bp = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            if let Ok(bmp) = unsafe { d2d_ctx.CreateBitmapFromDxgiSurface(&back_buf, Some(&bp)) } {
                unsafe {
                    d2d_ctx.SetTarget(&bmp);
                    d2d_ctx.BeginDraw();
                    d2d_ctx.Clear(Some(&D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    }));
                    let _ = d2d_ctx.EndDraw(None, None);
                    d2d_ctx.SetTarget(None);
                    let _ = sc.Present(0, DXGI_PRESENT(0));
                }
                drop(bmp);
            }
            drop(back_buf);
        }

        let dcomp_surf = dcomp.as_ref().ok().and_then(|dc| unsafe {
            dc.CreateSurface(
                64,
                64,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )
            .ok()
        });
        let eff = dcomp
            .as_ref()
            .ok()
            .and_then(|dc| unsafe { dc.CreateEffectGroup().ok() });
        let visual = dcomp.as_ref().ok().and_then(|dc| unsafe {
            let v = dc.CreateVisual().ok()?;
            if let Ok(ref sc) = swap_chain {
                let _ = v.SetContent(sc);
            }
            if let Some(ref e) = eff {
                let _ = v.SetEffect(e);
            }
            let _ = dc.Commit();
            Some(v)
        });

        // 外部持有 D2D DeviceContext / SwapChain / Visual 时绝不可释放
        assert!(!ctx.release_idle_devices_if_unused());

        if let (Ok(dc), Some(v)) = (&dcomp, visual) {
            unsafe {
                let _ = v.SetContent(None);
                let _ = dc.Commit();
            }
            drop(v);
            drop(eff);
            drop(dcomp_surf);
            unsafe {
                let _ = dc.Commit();
            }
        }
        if let Some(h) = waitable
            && !h.is_invalid()
            && !h.0.is_null()
        {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
        // 即使仅剩 SwapChain 仍存活，也必须阻止释放共享 GPU 设备
        drop(d2d_ctx);
        drop(dcomp);
        drop(bundle);
        if swap_chain.is_ok() {
            assert!(
                !ctx.release_idle_devices_if_unused(),
                "外部仍持有 IDXGISwapChain1 时不得释放共享 GPU 设备"
            );
        }
        drop(swap_chain);

        let released = ctx.release_idle_devices_if_unused();
        assert!(released, "释放全部 DComp/SwapChain/DeviceContext 后必须成功释放空闲 GPU 设备");
        let probe = ctx.last_release_probe();
        assert!(!ctx.has_live_devices());
        assert_eq!(probe.d2d_device_release_refcnt, Some(0));
        assert_eq!(probe.d3d_context_release_refcnt, Some(0));
        assert_eq!(probe.d3d_device_release_refcnt, Some(0));
        if let Some(dcomp_rc) = probe.dcomp_release_refcnt {
            assert_eq!(dcomp_rc, 0);
        }
        assert!(probe.all_zero_released);
        ctx.release_for_shutdown();
    }
}
