//! `worker-ort` 专属按需动态 ONNX Runtime v16+ C-ABI 完整映射与 RAII 安全封装。
//!
//! 物理隔离红线（方案 A+）：
//! - 仅在 `#[cfg(feature = "worker-ort")]` 下编译，供 `Tools3000_Worker.exe` 独立子进程消费；
//! - 主宿主 `Tools3000.exe` / `Tools3000_GpuiHost.exe` 绝不开启 `worker-ort`，确保 0 链接 `onnxruntime`；
//! - 采用纯 Rust `LoadLibraryExW(LOAD_LIBRARY_SEARCH_APPLICATION_DIR)` + `GetProcAddress("OrtGetApiBase")`
//!   薄封装，零 C++ 工具链构建依赖，x64 与 ARM64 (`aarch64-pc-windows-msvc`) 均 100% 零阻力编译通过，且冷启 0 预载。

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};
use std::sync::Arc;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR};

use crate::engines::deep_postprocess::{
    build_synthetic_ocr_canary_image, validate_det_probe_probability_map,
    validate_rec_probe_decoded_output,
};
use crate::policy::compute::has_strong_text_like_edge_contrast;
use crate::types::{CtcDecodeOutput, OcrError, OcrImage};

/// 兼容 ONNX Runtime 1.16+ 的 C-ABI 接口版本号。
pub const ORT_API_VERSION_MIN: u32 = 16;
pub const ORT_DEFAULT_DLL_NAME: &str = "onnxruntime.dll";
pub const ORT_DML_PROVIDER_DLL_NAME: &str = "onnxruntime_providers_dml.dll";


mod abi;
mod canary;
mod guards;
mod loader;
#[cfg(test)]
mod tests;

pub use abi::*;
pub use canary::*;
pub use guards::*;
pub use loader::*;
