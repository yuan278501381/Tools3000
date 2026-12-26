//! `worker-ort` 专属按需动态 ONNX Runtime C-ABI 薄封装与 96×320 合成 Canary 自检。
//!
//! 物理隔离红线（方案 A+）：
//! - 仅在 `#[cfg(feature = "worker-ort")]` 下编译，供 `Tools3000_MediaWorker.exe` 独立子进程消费；
//! - 主宿主 `Tools3000.exe` / `Tools3000_GpuiHost.exe` 绝不开启 `worker-ort`，确保 0 链接 `onnxruntime`；
//! - 采用纯 Rust `LoadLibraryExW(LOAD_LIBRARY_SEARCH_APPLICATION_DIR)` + `GetProcAddress("OrtGetApiBase")`
//!   薄封装，零 C++ 工具链构建依赖，x64 与 ARM64 (`aarch64-pc-windows-msvc`) 均 100% 零阻力编译通过，且冷启 0 预载。

use std::ffi::{CStr, c_char, c_void};
use std::path::Path;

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

/// ONNX Runtime C-ABI `OrtApiBase` 结构体精确内存布局（与微软官方 `onnxruntime_c_api.h` 对齐）。
#[repr(C)]
pub struct OrtApiBase {
    pub get_api: Option<unsafe extern "system" fn(version: u32) -> *const c_void>,
    pub get_version_string: Option<unsafe extern "system" fn() -> *const c_char>,
}

type OrtGetApiBaseFn = unsafe extern "system" fn() -> *const OrtApiBase;

/// 兼容 ONNX Runtime 1.16+ 的 C-ABI 接口版本号。
pub const ORT_API_VERSION_MIN: u32 = 16;
pub const ORT_DEFAULT_DLL_NAME: &str = "onnxruntime.dll";

/// 已动态加载的 `onnxruntime.dll` 句柄与版本化 C-ABI 入口（Drop 时自动 `FreeLibrary` 释放内存）。
pub struct DynamicOrtRuntime {
    module: HMODULE,
    api_base: *const OrtApiBase,
    api_ptr: *const c_void,
    api_version: u32,
    version_string: String,
}

// 句柄与函数表指针只读共享，受外部锁或并发模型保护。
unsafe impl Send for DynamicOrtRuntime {}
unsafe impl Sync for DynamicOrtRuntime {}

impl DynamicOrtRuntime {
    /// 仅从应用自身目录（`LOAD_LIBRARY_SEARCH_APPLICATION_DIR`）安全按需加载 `onnxruntime.dll`，
    /// 彻底防御 DLL 劫持并保证冷启 0 预载。
    pub fn load_from_application_dir(api_version: u32) -> Result<Self, OcrError> {
        let wide = HSTRING::from(ORT_DEFAULT_DLL_NAME);
        let module = unsafe {
            LoadLibraryExW(&wide, None, LOAD_LIBRARY_SEARCH_APPLICATION_DIR)
                .map_err(|e| OcrError::EngineUnavailable(format!("LoadLibraryExW failed: {e}")))?
        };
        Self::bind_symbols(module, api_version)
    }

    /// 从显式指定的完整绝对路径安全加载 `onnxruntime.dll`（仅允许从该 DLL 所在目录解析依赖）。
    pub fn load_from_path(dll_path: &Path, api_version: u32) -> Result<Self, OcrError> {
        if !dll_path.is_file() {
            return Err(OcrError::EngineUnavailable(format!(
                "onnxruntime dll not found: {}",
                dll_path.display()
            )));
        }
        let wide = HSTRING::from(dll_path.as_os_str());
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_APPLICATION_DIR;
        let module = unsafe {
            LoadLibraryExW(&wide, None, flags)
                .map_err(|e| OcrError::EngineUnavailable(format!("LoadLibraryExW failed: {e}")))?
        };
        Self::bind_symbols(module, api_version)
    }

    fn bind_symbols(module: HMODULE, api_version: u32) -> Result<Self, OcrError> {
        let proc = unsafe { GetProcAddress(module, PCSTR(c"OrtGetApiBase".as_ptr().cast())) };
        let Some(sym) = proc else {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(OcrError::EngineUnavailable(
                "missing export OrtGetApiBase in onnxruntime.dll".to_string(),
            ));
        };

        let get_base: OrtGetApiBaseFn = unsafe { std::mem::transmute(sym) };
        let api_base = unsafe { get_base() };
        if api_base.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(OcrError::RuntimeFailure(
                "OrtGetApiBase returned null".to_string(),
            ));
        }

        let base_ref = unsafe { &*api_base };
        let version_string = if let Some(get_ver) = base_ref.get_version_string {
            let ptr = unsafe { get_ver() };
            if ptr.is_null() {
                "unknown".to_string()
            } else {
                unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
            }
        } else {
            "unknown".to_string()
        };

        let req_ver = api_version.max(ORT_API_VERSION_MIN);
        let api_ptr = if let Some(get_api) = base_ref.get_api {
            unsafe { get_api(req_ver) }
        } else {
            std::ptr::null()
        };
        if api_ptr.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(OcrError::RuntimeFailure(format!(
                "OrtApiBase::GetApi({req_ver}) returned null (runtime={version_string})"
            )));
        }

        Ok(Self {
            module,
            api_base,
            api_ptr,
            api_version: req_ver,
            version_string,
        })
    }

    #[inline]
    pub fn version_string(&self) -> &str {
        &self.version_string
    }

    #[inline]
    pub const fn api_version(&self) -> u32 {
        self.api_version
    }

    #[inline]
    pub const fn raw_api_base(&self) -> *const OrtApiBase {
        self.api_base
    }

    #[inline]
    pub const fn raw_api_ptr(&self) -> *const c_void {
        self.api_ptr
    }
}

impl Drop for DynamicOrtRuntime {
    fn drop(&mut self) {
        if !self.module.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.module);
            }
        }
    }
}

/// 96×320 合成 Canary 探针自检结果。
#[derive(Debug, Clone, PartialEq)]
pub struct CanarySelfTestReport {
    pub passed: bool,
    pub det_peak_prob: f32,
    pub decoded_text: String,
    pub failure_reason: String,
}

/// 执行 96×320 合成 Canary 自检：生成确定性高对比 `"TOOLS 2026"` 合成图，
/// 调用注入的检测/识别推理闭包并严格验证 DBNet 概率图峰值、动态范围与 CTC 有效非空白解码。
pub fn run_canary_self_test<FDet, FRec>(run_det: FDet, run_rec: FRec) -> CanarySelfTestReport
where
    FDet: FnOnce(&OcrImage) -> Result<(Vec<f32>, usize, usize), String>,
    FRec: FnOnce(&OcrImage) -> Result<CtcDecodeOutput, String>,
{
    let canary = build_synthetic_ocr_canary_image();
    if !has_strong_text_like_edge_contrast(&canary) {
        return CanarySelfTestReport {
            passed: false,
            det_peak_prob: 0.0,
            decoded_text: String::new(),
            failure_reason: "synthetic_canary_lacks_edge_contrast".to_string(),
        };
    }

    let (prob_map, map_w, map_h) = match run_det(&canary) {
        Ok(v) => v,
        Err(reason) => {
            return CanarySelfTestReport {
                passed: false,
                det_peak_prob: 0.0,
                decoded_text: String::new(),
                failure_reason: format!("det_eval_failed:{reason}"),
            };
        }
    };

    let det_peak_prob = match validate_det_probe_probability_map(&prob_map, map_w, map_h) {
        Ok(peak) => peak,
        Err(reason) => {
            return CanarySelfTestReport {
                passed: false,
                det_peak_prob: 0.0,
                decoded_text: String::new(),
                failure_reason: reason,
            };
        }
    };

    let decoded = match run_rec(&canary) {
        Ok(d) => d,
        Err(reason) => {
            return CanarySelfTestReport {
                passed: false,
                det_peak_prob,
                decoded_text: String::new(),
                failure_reason: format!("rec_eval_failed:{reason}"),
            };
        }
    };

    if let Err(reason) = validate_rec_probe_decoded_output(&decoded) {
        return CanarySelfTestReport {
            passed: false,
            det_peak_prob,
            decoded_text: decoded.text,
            failure_reason: reason,
        };
    }

    CanarySelfTestReport {
        passed: true,
        det_peak_prob,
        decoded_text: decoded.text,
        failure_reason: String::new(),
    }
}

/// 轻量校验 ONNX ModelProto 二进制头部（Protobuf varint `ir_version` tag=0x08 与最小体积）。
pub fn is_valid_onnx_buffer(data: &[u8], min_bytes: usize) -> bool {
    if data.len() < min_bytes.max(16) {
        return false;
    }
    // ModelProto 首字段通常为 field 1 (ir_version, wire type 0 -> 0x08) 或 field 2 (producer_name -> 0x12)
    matches!(data[0], 0x08 | 0x12 | 0x1A | 0x3A | 0x42)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CtcDecodedChar;

    #[test]
    fn missing_onnxruntime_path_fails_cleanly_without_panic() {
        let err = DynamicOrtRuntime::load_from_path(
            Path::new(r"C:\nonexistent_t3k_dir\onnxruntime.dll"),
            ORT_API_VERSION_MIN,
        );
        assert!(matches!(err, Err(OcrError::EngineUnavailable(_))));
    }

    #[test]
    fn canary_self_test_rejects_flat_zero_det_and_accepts_healthy_backend() {
        let failed = run_canary_self_test(
            |_img| Ok((vec![0.0f32; 32 * 96], 96, 32)),
            |_img| Ok(CtcDecodeOutput::default()),
        );
        assert!(!failed.passed);
        assert!(failed.failure_reason.contains("det_prob_peak_too_low"));

        let ok = run_canary_self_test(
            |_img| {
                let mut map = vec![0.01f32; 32 * 96];
                for y in 8..24 {
                    for x in 10..80 {
                        map[y * 96 + x] = 0.88;
                    }
                }
                Ok((map, 96, 32))
            },
            |_img| {
                Ok(CtcDecodeOutput {
                    text: "TOOLS 2026".into(),
                    confidence: 0.96,
                    chars: vec![
                        CtcDecodedChar {
                            utf8_char: "T".into(),
                            confidence: 0.97,
                            ..Default::default()
                        },
                        CtcDecodedChar {
                            utf8_char: "O".into(),
                            confidence: 0.95,
                            ..Default::default()
                        },
                    ],
                })
            },
        );
        assert!(ok.passed);
        assert!(ok.det_peak_prob > 0.85);
        assert_eq!(ok.decoded_text, "TOOLS 2026");
    }
}
