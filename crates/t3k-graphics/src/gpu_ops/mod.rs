//! 纯通用 GPU 硬件视觉加速层 (`t3k-graphics::gpu_ops`)。
//!
//! 架构铁律：
//! 1. **零业务反向依赖**：仅接受几何/光学纯值参数与 `ImageBuf`/`ID2D1Bitmap`/`ID3D11Texture2D`，
//!    不依赖任何截图/录屏/贴图/演播室业务类型；
//! 2. **零冷启动 GPU DLL 预载**：全部 D3D11 / D2D1 设备统一经 `SharedGpuContext::global()` 按需懒加载获取；
//! 3. **WARP / 无独显无感回退**：软件光栅化环境自动返回 `None`，由上层无缝回退至 `crate::ops` SIMD CPU 算子。

pub mod frame_compositor_gpu;
pub mod glass_gpu;

pub use frame_compositor_gpu::{GpuFrameComposeRequest, GpuFrameCompositor};
pub use glass_gpu::{
    build_frosted_backdrop_from_bitmap_gpu, build_frosted_backdrop_from_image_gpu,
    build_frosted_color_matrix_5x4,
};

use t3k_system::RuntimeCapabilitiesHub;

use crate::gpu_context::is_warp_simulation_env_enabled;

/// 判断当前运行期是否允许走硬件 GPU 视觉加速管线。
///
/// 在 `TOOLS3000_SIMULATE_WARP=1` 混沌仿真或系统探测到纯软件光栅适配器时返回 `false`，
/// 避免 Direct2D Effect 落到低效软件光栅，直接走 `crate::ops` AVX2+FMA / NEON 多线程路径。
#[inline]
pub fn is_hardware_gpu_ops_allowed() -> bool {
    if is_warp_simulation_env_enabled() {
        return false;
    }
    !RuntimeCapabilitiesHub::global()
        .snapshot()
        .is_software_adapter
}
