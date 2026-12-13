// ─────────────────────────────────────────────────────────────────────────────
// hardware_probe.rs — 跨引擎 Windows GPU / 虚拟机 / RDP / WARP 软渲染探测底座
//
// 面向 Win10 / Win11 / 独显 / 核显 / VMware / Hyper-V / VirtualBox / RDP：
//   - 通过 DXGI 真实枚举物理/软件适配器，判定当前主机是否具备可靠硬件 DX11 能力；
//   - 在无 3D 加速虚拟机或 Microsoft Basic Render Driver 场景下输出安全的 WARP 策略，
//     供 GPUI / Slint / Direct2D 统一读取，杜绝黑屏或设备初始化崩溃。
// ─────────────────────────────────────────────────────────────────────────────

use serde::{Deserialize, Serialize};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuAdapterClass {
    DiscreteGpu,
    IntegratedGpu,
    VirtualGpu,
    SoftwareWarp,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderFallbackPolicy {
    HardwareDx11,
    SoftwareWarp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuEnvironmentReport {
    pub primary_adapter_name: String,
    pub vendor_id: u32,
    pub dedicated_vram_mb: u64,
    pub adapter_class: GpuAdapterClass,
    pub is_remote_session: bool,
    pub recommended_policy: RenderFallbackPolicy,
}

/// 纯函数：根据 DXGI 适配器名称、Vendor ID 与软件标志分类显卡类型
pub fn classify_adapter_name(
    name: &str,
    vendor_id: u32,
    is_software_flag: bool,
    dedicated_vram_mb: u64,
) -> GpuAdapterClass {
    let lower = name.to_ascii_lowercase();
    if is_software_flag
        || lower.contains("microsoft basic render")
        || lower.contains("warp")
        || lower.contains("software")
    {
        return GpuAdapterClass::SoftwareWarp;
    }
    if lower.contains("vmware")
        || lower.contains("virtualbox")
        || lower.contains("hyper-v")
        || lower.contains("qemu")
        || lower.contains("red hat qxl")
        || lower.contains("parallels")
        || lower.contains("virtio")
        || lower.contains("citrix")
        || lower.contains("remote display")
    {
        return GpuAdapterClass::VirtualGpu;
    }
    // NVIDIA (0x10DE), AMD (0x1002), Intel (0x8086)
    if vendor_id == 0x10DE {
        return GpuAdapterClass::DiscreteGpu;
    }
    if vendor_id == 0x1002 {
        if dedicated_vram_mb >= 1024 || lower.contains("rx ") || lower.contains("radeon pro") {
            return GpuAdapterClass::DiscreteGpu;
        }
        return GpuAdapterClass::IntegratedGpu;
    }
    if vendor_id == 0x8086 {
        if lower.contains("arc ") && dedicated_vram_mb >= 2048 {
            return GpuAdapterClass::DiscreteGpu;
        }
        return GpuAdapterClass::IntegratedGpu;
    }
    if dedicated_vram_mb >= 1024 {
        GpuAdapterClass::DiscreteGpu
    } else if !name.trim().is_empty() {
        GpuAdapterClass::IntegratedGpu
    } else {
        GpuAdapterClass::Unknown
    }
}

pub fn select_render_policy(
    adapter_class: GpuAdapterClass,
    dedicated_vram_mb: u64,
    is_remote_session: bool,
    force_warp_env: bool,
) -> RenderFallbackPolicy {
    if force_warp_env {
        return RenderFallbackPolicy::SoftwareWarp;
    }
    match adapter_class {
        GpuAdapterClass::SoftwareWarp | GpuAdapterClass::Unknown => {
            RenderFallbackPolicy::SoftwareWarp
        }
        GpuAdapterClass::VirtualGpu => {
            // 未分配足够虚拟显存的虚拟机适配器或 RDP 场景，保守优先回退 WARP 防止黑屏
            if dedicated_vram_mb < 128 || is_remote_session {
                RenderFallbackPolicy::SoftwareWarp
            } else {
                RenderFallbackPolicy::HardwareDx11
            }
        }
        GpuAdapterClass::DiscreteGpu | GpuAdapterClass::IntegratedGpu => {
            RenderFallbackPolicy::HardwareDx11
        }
    }
}

fn wide_desc_to_string(raw: &[u16]) -> String {
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..end]).trim().to_string()
}

/// 探测本机 DXGI 图形适配器与 RDP 会话状态
pub fn probe_windows_gpu_environment() -> GpuEnvironmentReport {
    let is_remote_session = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    let force_warp_env = std::env::var("TOOLS3000_FORCE_WARP")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    let mut primary_name = String::new();
    let mut vendor_id: u32 = 0;
    let mut vram_mb: u64 = 0;
    let mut class = GpuAdapterClass::SoftwareWarp;

    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut idx: u32 = 0;
            while let Ok(adapter) = factory.EnumAdapters1(idx) {
                let adapter: IDXGIAdapter1 = adapter;
                if let Ok(desc) = adapter.GetDesc1() {
                    let desc: DXGI_ADAPTER_DESC1 = desc;
                    let name = wide_desc_to_string(&desc.Description);
                    let is_sw = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;
                    let cur_vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
                    let cur_class = classify_adapter_name(&name, desc.VendorId, is_sw, cur_vram_mb);
                    if idx == 0 || matches!(class, GpuAdapterClass::SoftwareWarp) {
                        primary_name = name;
                        vendor_id = desc.VendorId;
                        vram_mb = cur_vram_mb;
                        class = cur_class;
                    }
                    if matches!(cur_class, GpuAdapterClass::DiscreteGpu | GpuAdapterClass::IntegratedGpu) {
                        break;
                    }
                }
                idx += 1;
                if idx > 16 {
                    break;
                }
            }
        }
    }

    if primary_name.is_empty() {
        primary_name = "Microsoft Basic Render Driver (Fallback)".to_string();
    }

    let recommended_policy = select_render_policy(class, vram_mb, is_remote_session, force_warp_env);
    GpuEnvironmentReport {
        primary_adapter_name: primary_name,
        vendor_id,
        dedicated_vram_mb: vram_mb,
        adapter_class: class,
        is_remote_session,
        recommended_policy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_discrete_integrated_virtual_and_warp_correctly() {
        assert_eq!(
            classify_adapter_name("NVIDIA GeForce RTX 4070", 0x10DE, false, 12288),
            GpuAdapterClass::DiscreteGpu
        );
        assert_eq!(
            classify_adapter_name("Intel(R) Iris(R) Xe Graphics", 0x8086, false, 128),
            GpuAdapterClass::IntegratedGpu
        );
        assert_eq!(
            classify_adapter_name("VMware SVGA 3D", 0x15AD, false, 64),
            GpuAdapterClass::VirtualGpu
        );
        assert_eq!(
            classify_adapter_name("Microsoft Basic Render Driver", 0x1414, true, 0),
            GpuAdapterClass::SoftwareWarp
        );
    }

    #[test]
    fn low_vram_vm_and_software_adapters_fall_back_to_warp() {
        assert_eq!(
            select_render_policy(GpuAdapterClass::VirtualGpu, 64, false, false),
            RenderFallbackPolicy::SoftwareWarp
        );
        assert_eq!(
            select_render_policy(GpuAdapterClass::VirtualGpu, 512, false, false),
            RenderFallbackPolicy::HardwareDx11
        );
        assert_eq!(
            select_render_policy(GpuAdapterClass::DiscreteGpu, 8192, false, true),
            RenderFallbackPolicy::SoftwareWarp
        );
    }
}
