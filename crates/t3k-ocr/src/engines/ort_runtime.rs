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

// ── ONNX Runtime C-ABI 不透明句柄与枚举 ───────────────────────────────────────

#[repr(C)]
pub struct OrtEnv {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtStatus {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtMemoryInfo {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtIoBinding {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtSession {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtValue {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtRunOptions {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtTypeInfo {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtTensorTypeAndShapeInfo {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtSessionOptions {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtCustomOpDomain {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtModelMetadata {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtThreadingOptions {
    _private: [u8; 0],
}
#[repr(C)]
pub struct OrtAllocator {
    _private: [u8; 0],
}

pub type OrtStatusPtr = *mut OrtStatus;
/// Windows 平台 `ORTCHAR_T` 为 `wchar_t` (`u16`)。
#[cfg(windows)]
pub type OrtCharT = u16;
#[cfg(not(windows))]
pub type OrtCharT = c_char;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum OrtErrorCode {
    Ok = 0,
    Fail = 1,
    InvalidArgument = 2,
    NoSuchFile = 3,
    NoModel = 4,
    EngineError = 5,
    RuntimeException = 6,
    InvalidProtobuf = 7,
    ModelLoaded = 8,
    NotImplemented = 9,
    InvalidGraph = 10,
    EpFail = 11,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum OrtLoggingLevel {
    Verbose = 0,
    Info = 1,
    Warning = 2,
    Error = 3,
    Fatal = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum GraphOptimizationLevel {
    DisableAll = 0,
    EnableBasic = 1,
    EnableExtended = 2,
    EnableAll = 99,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ExecutionMode {
    Sequential = 0,
    Parallel = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum OrtAllocatorType {
    Invalid = -1,
    DeviceAllocator = 0,
    ArenaAllocator = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum OrtMemType {
    CpuInput = -2,
    CpuOutput = -1,
    Default = 0,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum OnnxTensorElementDataType {
    Undefined = 0,
    Float = 1,
    Uint8 = 2,
    Int8 = 3,
    Uint16 = 4,
    Int16 = 5,
    Int32 = 6,
    Int64 = 7,
    String = 8,
    Bool = 9,
    Float16 = 10,
    Double = 11,
    Uint32 = 12,
    Uint64 = 13,
    Complex64 = 14,
    Complex128 = 15,
    Bfloat16 = 16,
}

impl OnnxTensorElementDataType {
    pub const fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Float,
            2 => Self::Uint8,
            3 => Self::Int8,
            4 => Self::Uint16,
            5 => Self::Int16,
            6 => Self::Int32,
            7 => Self::Int64,
            8 => Self::String,
            9 => Self::Bool,
            10 => Self::Float16,
            11 => Self::Double,
            12 => Self::Uint32,
            13 => Self::Uint64,
            14 => Self::Complex64,
            15 => Self::Complex128,
            16 => Self::Bfloat16,
            _ => Self::Undefined,
        }
    }
}

/// ONNX Runtime C-ABI `OrtApiBase` 结构体精确内存布局。
#[repr(C)]
pub struct OrtApiBase {
    pub get_api: Option<unsafe extern "system" fn(version: u32) -> *const OrtApiV16>,
    pub get_version_string: Option<unsafe extern "system" fn() -> *const c_char>,
}

type OrtGetApiBaseFn = unsafe extern "system" fn() -> *const OrtApiBase;
type OrtAppendDmlFn =
    unsafe extern "system" fn(options: *mut OrtSessionOptions, device_id: c_int) -> OrtStatusPtr;
type OrtOpaqueSlotFn = Option<unsafe extern "system" fn()>;

/// 微软官方 `onnxruntime_c_api.h` (`ORT_API_VERSION >= 16`) `OrtApi` 函数指针表精确内存映射（槽位 0..=218）。
///
/// 每个字段与 `onnxruntime_c_api.h` v1.16.3 的成员顺序 1:1 对齐，禁止重排。
#[repr(C)]
pub struct OrtApiV16 {
    // [0..=2] OrtStatus
    pub create_status: Option<unsafe extern "system" fn(code: i32, msg: *const c_char) -> OrtStatusPtr>,
    pub get_error_code: Option<unsafe extern "system" fn(status: *const OrtStatus) -> i32>,
    pub get_error_message: Option<unsafe extern "system" fn(status: *const OrtStatus) -> *const c_char>,

    // [3..=6] OrtEnv
    pub create_env: Option<
        unsafe extern "system" fn(
            log_severity_level: i32,
            logid: *const c_char,
            out: *mut *mut OrtEnv,
        ) -> OrtStatusPtr,
    >,
    pub create_env_with_custom_logger: OrtOpaqueSlotFn,
    pub enable_telemetry_events: Option<unsafe extern "system" fn(env: *const OrtEnv) -> OrtStatusPtr>,
    pub disable_telemetry_events:
        Option<unsafe extern "system" fn(env: *const OrtEnv) -> OrtStatusPtr>,

    // [7..=9] OrtSession Create & Run
    pub create_session: Option<
        unsafe extern "system" fn(
            env: *const OrtEnv,
            model_path: *const OrtCharT,
            options: *const OrtSessionOptions,
            out: *mut *mut OrtSession,
        ) -> OrtStatusPtr,
    >,
    pub create_session_from_array: Option<
        unsafe extern "system" fn(
            env: *const OrtEnv,
            model_data: *const c_void,
            model_data_length: usize,
            options: *const OrtSessionOptions,
            out: *mut *mut OrtSession,
        ) -> OrtStatusPtr,
    >,
    pub run: Option<
        unsafe extern "system" fn(
            session: *mut OrtSession,
            run_options: *const OrtRunOptions,
            input_names: *const *const c_char,
            inputs: *const *const OrtValue,
            input_len: usize,
            output_names: *const *const c_char,
            output_names_len: usize,
            outputs: *mut *mut OrtValue,
        ) -> OrtStatusPtr,
    >,

    // [10..=25] OrtSessionOptions
    pub create_session_options:
        Option<unsafe extern "system" fn(options: *mut *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub set_optimized_model_file_path: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            optimized_model_filepath: *const OrtCharT,
        ) -> OrtStatusPtr,
    >,
    pub clone_session_options: Option<
        unsafe extern "system" fn(
            in_options: *const OrtSessionOptions,
            out_options: *mut *mut OrtSessionOptions,
        ) -> OrtStatusPtr,
    >,
    pub set_session_execution_mode: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            execution_mode: i32,
        ) -> OrtStatusPtr,
    >,
    pub enable_profiling: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            profile_file_prefix: *const OrtCharT,
        ) -> OrtStatusPtr,
    >,
    pub disable_profiling:
        Option<unsafe extern "system" fn(options: *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub enable_mem_pattern:
        Option<unsafe extern "system" fn(options: *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub disable_mem_pattern:
        Option<unsafe extern "system" fn(options: *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub enable_cpu_mem_arena:
        Option<unsafe extern "system" fn(options: *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub disable_cpu_mem_arena:
        Option<unsafe extern "system" fn(options: *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub set_session_log_id: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            logid: *const c_char,
        ) -> OrtStatusPtr,
    >,
    pub set_session_log_verbosity_level: Option<
        unsafe extern "system" fn(options: *mut OrtSessionOptions, level: c_int) -> OrtStatusPtr,
    >,
    pub set_session_log_severity_level: Option<
        unsafe extern "system" fn(options: *mut OrtSessionOptions, level: c_int) -> OrtStatusPtr,
    >,
    pub set_session_graph_optimization_level: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            graph_optimization_level: i32,
        ) -> OrtStatusPtr,
    >,
    pub set_intra_op_num_threads: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            intra_op_num_threads: c_int,
        ) -> OrtStatusPtr,
    >,
    pub set_inter_op_num_threads: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            inter_op_num_threads: c_int,
        ) -> OrtStatusPtr,
    >,

    // [26..=29] CustomOpDomain
    pub create_custom_op_domain: OrtOpaqueSlotFn,
    pub custom_op_domain_add: OrtOpaqueSlotFn,
    pub add_custom_op_domain: OrtOpaqueSlotFn,
    pub register_custom_ops_library: OrtOpaqueSlotFn,

    // [30..=38] OrtSession IO Introspection
    pub session_get_input_count:
        Option<unsafe extern "system" fn(session: *const OrtSession, out: *mut usize) -> OrtStatusPtr>,
    pub session_get_output_count:
        Option<unsafe extern "system" fn(session: *const OrtSession, out: *mut usize) -> OrtStatusPtr>,
    pub session_get_overridable_initializer_count:
        Option<unsafe extern "system" fn(session: *const OrtSession, out: *mut usize) -> OrtStatusPtr>,
    pub session_get_input_type_info: Option<
        unsafe extern "system" fn(
            session: *const OrtSession,
            index: usize,
            type_info: *mut *mut OrtTypeInfo,
        ) -> OrtStatusPtr,
    >,
    pub session_get_output_type_info: Option<
        unsafe extern "system" fn(
            session: *const OrtSession,
            index: usize,
            type_info: *mut *mut OrtTypeInfo,
        ) -> OrtStatusPtr,
    >,
    pub session_get_overridable_initializer_type_info: OrtOpaqueSlotFn,
    pub session_get_input_name: Option<
        unsafe extern "system" fn(
            session: *const OrtSession,
            index: usize,
            allocator: *mut OrtAllocator,
            value: *mut *mut c_char,
        ) -> OrtStatusPtr,
    >,
    pub session_get_output_name: Option<
        unsafe extern "system" fn(
            session: *const OrtSession,
            index: usize,
            allocator: *mut OrtAllocator,
            value: *mut *mut c_char,
        ) -> OrtStatusPtr,
    >,
    pub session_get_overridable_initializer_name: OrtOpaqueSlotFn,

    // [39..=47] OrtRunOptions
    pub create_run_options:
        Option<unsafe extern "system" fn(out: *mut *mut OrtRunOptions) -> OrtStatusPtr>,
    pub run_options_set_run_log_verbosity_level: OrtOpaqueSlotFn,
    pub run_options_set_run_log_severity_level: OrtOpaqueSlotFn,
    pub run_options_set_run_tag: OrtOpaqueSlotFn,
    pub run_options_get_run_log_verbosity_level: OrtOpaqueSlotFn,
    pub run_options_get_run_log_severity_level: OrtOpaqueSlotFn,
    pub run_options_get_run_tag: OrtOpaqueSlotFn,
    pub run_options_set_terminate:
        Option<unsafe extern "system" fn(options: *mut OrtRunOptions) -> OrtStatusPtr>,
    pub run_options_unset_terminate:
        Option<unsafe extern "system" fn(options: *mut OrtRunOptions) -> OrtStatusPtr>,

    // [48..=54] OrtValue Tensor
    pub create_tensor_as_ort_value: Option<
        unsafe extern "system" fn(
            allocator: *mut OrtAllocator,
            shape: *const i64,
            shape_len: usize,
            elem_type: i32,
            out: *mut *mut OrtValue,
        ) -> OrtStatusPtr,
    >,
    pub create_tensor_with_data_as_ort_value: Option<
        unsafe extern "system" fn(
            info: *const OrtMemoryInfo,
            p_data: *mut c_void,
            p_data_len: usize,
            shape: *const i64,
            shape_len: usize,
            elem_type: i32,
            out: *mut *mut OrtValue,
        ) -> OrtStatusPtr,
    >,
    pub is_tensor:
        Option<unsafe extern "system" fn(value: *const OrtValue, out: *mut c_int) -> OrtStatusPtr>,
    pub get_tensor_mutable_data: Option<
        unsafe extern "system" fn(value: *mut OrtValue, out: *mut *mut c_void) -> OrtStatusPtr,
    >,
    pub fill_string_tensor: OrtOpaqueSlotFn,
    pub get_string_tensor_data_length: OrtOpaqueSlotFn,
    pub get_string_tensor_content: OrtOpaqueSlotFn,

    // [55..=67] TypeInfo & TensorTypeAndShapeInfo
    pub cast_type_info_to_tensor_info: OrtOpaqueSlotFn,
    pub get_onnx_type_from_type_info: OrtOpaqueSlotFn,
    pub create_tensor_type_and_shape_info: Option<
        unsafe extern "system" fn(out: *mut *mut OrtTensorTypeAndShapeInfo) -> OrtStatusPtr,
    >,
    pub set_tensor_element_type: Option<
        unsafe extern "system" fn(
            info: *mut OrtTensorTypeAndShapeInfo,
            elem_type: i32,
        ) -> OrtStatusPtr,
    >,
    pub set_dimensions: Option<
        unsafe extern "system" fn(
            info: *mut OrtTensorTypeAndShapeInfo,
            dim_values: *const i64,
            dim_count: usize,
        ) -> OrtStatusPtr,
    >,
    pub get_tensor_element_type: Option<
        unsafe extern "system" fn(
            info: *const OrtTensorTypeAndShapeInfo,
            out: *mut i32,
        ) -> OrtStatusPtr,
    >,
    pub get_dimensions_count: Option<
        unsafe extern "system" fn(
            info: *const OrtTensorTypeAndShapeInfo,
            out: *mut usize,
        ) -> OrtStatusPtr,
    >,
    pub get_dimensions: Option<
        unsafe extern "system" fn(
            info: *const OrtTensorTypeAndShapeInfo,
            dim_values: *mut i64,
            dim_values_length: usize,
        ) -> OrtStatusPtr,
    >,
    pub get_symbolic_dimensions: OrtOpaqueSlotFn,
    pub get_tensor_shape_element_count: Option<
        unsafe extern "system" fn(
            info: *const OrtTensorTypeAndShapeInfo,
            out: *mut usize,
        ) -> OrtStatusPtr,
    >,
    pub get_tensor_type_and_shape: Option<
        unsafe extern "system" fn(
            value: *const OrtValue,
            out: *mut *mut OrtTensorTypeAndShapeInfo,
        ) -> OrtStatusPtr,
    >,
    pub get_type_info: Option<
        unsafe extern "system" fn(
            value: *const OrtValue,
            out: *mut *mut OrtTypeInfo,
        ) -> OrtStatusPtr,
    >,
    pub get_value_type:
        Option<unsafe extern "system" fn(value: *const OrtValue, out: *mut i32) -> OrtStatusPtr>,

    // [68..=74] OrtMemoryInfo
    pub create_memory_info: Option<
        unsafe extern "system" fn(
            name: *const c_char,
            alloc_type: i32,
            id: c_int,
            mem_type: i32,
            out: *mut *mut OrtMemoryInfo,
        ) -> OrtStatusPtr,
    >,
    pub create_cpu_memory_info: Option<
        unsafe extern "system" fn(
            alloc_type: i32,
            mem_type: i32,
            out: *mut *mut OrtMemoryInfo,
        ) -> OrtStatusPtr,
    >,
    pub compare_memory_info: OrtOpaqueSlotFn,
    pub memory_info_get_name: OrtOpaqueSlotFn,
    pub memory_info_get_id: OrtOpaqueSlotFn,
    pub memory_info_get_mem_type: OrtOpaqueSlotFn,
    pub memory_info_get_type: OrtOpaqueSlotFn,

    // [75..=78] OrtAllocator
    pub allocator_alloc: Option<
        unsafe extern "system" fn(
            ort_allocator: *mut OrtAllocator,
            size: usize,
            out: *mut *mut c_void,
        ) -> OrtStatusPtr,
    >,
    pub allocator_free: Option<
        unsafe extern "system" fn(ort_allocator: *mut OrtAllocator, p: *mut c_void) -> OrtStatusPtr,
    >,
    pub allocator_get_info: Option<
        unsafe extern "system" fn(
            ort_allocator: *const OrtAllocator,
            out: *mut *const OrtMemoryInfo,
        ) -> OrtStatusPtr,
    >,
    pub get_allocator_with_default_options:
        Option<unsafe extern "system" fn(out: *mut *mut OrtAllocator) -> OrtStatusPtr>,

    // [79..=91] FreeDim / Value / Kernel
    pub add_free_dimension_override: OrtOpaqueSlotFn,
    pub get_value: OrtOpaqueSlotFn,
    pub get_value_count: OrtOpaqueSlotFn,
    pub create_value: OrtOpaqueSlotFn,
    pub create_opaque_value: OrtOpaqueSlotFn,
    pub get_opaque_value: OrtOpaqueSlotFn,
    pub kernel_info_get_attribute_float: OrtOpaqueSlotFn,
    pub kernel_info_get_attribute_int64: OrtOpaqueSlotFn,
    pub kernel_info_get_attribute_string: OrtOpaqueSlotFn,
    pub kernel_context_get_input_count: OrtOpaqueSlotFn,
    pub kernel_context_get_output_count: OrtOpaqueSlotFn,
    pub kernel_context_get_input: OrtOpaqueSlotFn,
    pub kernel_context_get_output: OrtOpaqueSlotFn,

    // [92..=101] Release* Core Destructors
    pub release_env: Option<unsafe extern "system" fn(input: *mut OrtEnv)>,
    pub release_status: Option<unsafe extern "system" fn(input: *mut OrtStatus)>,
    pub release_memory_info: Option<unsafe extern "system" fn(input: *mut OrtMemoryInfo)>,
    pub release_session: Option<unsafe extern "system" fn(input: *mut OrtSession)>,
    pub release_value: Option<unsafe extern "system" fn(input: *mut OrtValue)>,
    pub release_run_options: Option<unsafe extern "system" fn(input: *mut OrtRunOptions)>,
    pub release_type_info: Option<unsafe extern "system" fn(input: *mut OrtTypeInfo)>,
    pub release_tensor_type_and_shape_info:
        Option<unsafe extern "system" fn(input: *mut OrtTensorTypeAndShapeInfo)>,
    pub release_session_options: Option<unsafe extern "system" fn(input: *mut OrtSessionOptions)>,
    pub release_custom_op_domain:
        Option<unsafe extern "system" fn(input: *mut OrtCustomOpDomain)>,

    // [102..=109] Map/Sequence TypeInfo
    pub get_denotation_from_type_info: OrtOpaqueSlotFn,
    pub cast_type_info_to_map_type_info: OrtOpaqueSlotFn,
    pub cast_type_info_to_sequence_type_info: OrtOpaqueSlotFn,
    pub get_map_key_type: OrtOpaqueSlotFn,
    pub get_map_value_type: OrtOpaqueSlotFn,
    pub get_sequence_element_type: OrtOpaqueSlotFn,
    pub release_map_type_info: OrtOpaqueSlotFn,
    pub release_sequence_type_info: OrtOpaqueSlotFn,

    // [110..=118] Profiling & ModelMetadata
    pub session_end_profiling: OrtOpaqueSlotFn,
    pub session_get_model_metadata: Option<
        unsafe extern "system" fn(
            session: *const OrtSession,
            out: *mut *mut OrtModelMetadata,
        ) -> OrtStatusPtr,
    >,
    pub model_metadata_get_producer_name: OrtOpaqueSlotFn,
    pub model_metadata_get_graph_name: OrtOpaqueSlotFn,
    pub model_metadata_get_domain: OrtOpaqueSlotFn,
    pub model_metadata_get_description: OrtOpaqueSlotFn,
    pub model_metadata_lookup_custom_metadata_map: Option<
        unsafe extern "system" fn(
            model_metadata: *const OrtModelMetadata,
            allocator: *mut OrtAllocator,
            key: *const c_char,
            value: *mut *mut c_char,
        ) -> OrtStatusPtr,
    >,
    pub model_metadata_get_version: OrtOpaqueSlotFn,
    pub release_model_metadata: Option<unsafe extern "system" fn(input: *mut OrtModelMetadata)>,

    // [119..=126] Global ThreadPools & Providers
    pub create_env_with_global_thread_pools: OrtOpaqueSlotFn,
    pub disable_per_session_threads:
        Option<unsafe extern "system" fn(options: *mut OrtSessionOptions) -> OrtStatusPtr>,
    pub create_threading_options:
        Option<unsafe extern "system" fn(out: *mut *mut OrtThreadingOptions) -> OrtStatusPtr>,
    pub release_threading_options:
        Option<unsafe extern "system" fn(input: *mut OrtThreadingOptions)>,
    pub model_metadata_get_custom_metadata_map_keys: Option<
        unsafe extern "system" fn(
            model_metadata: *const OrtModelMetadata,
            allocator: *mut OrtAllocator,
            keys: *mut *mut *mut c_char,
            num_keys: *mut i64,
        ) -> OrtStatusPtr,
    >,
    pub add_free_dimension_override_by_name: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            dim_name: *const c_char,
            dim_value: i64,
        ) -> OrtStatusPtr,
    >,
    pub get_available_providers: Option<
        unsafe extern "system" fn(
            out_ptr: *mut *mut *mut c_char,
            provider_length: *mut c_int,
        ) -> OrtStatusPtr,
    >,
    pub release_available_providers:
        Option<unsafe extern "system" fn(ptr: *mut *mut c_char, providers_length: c_int) -> OrtStatusPtr>,

    // [127..=132] String Tensor, SessionConfig & Allocator
    pub get_string_tensor_element_length: OrtOpaqueSlotFn,
    pub get_string_tensor_element: OrtOpaqueSlotFn,
    pub fill_string_tensor_element: OrtOpaqueSlotFn,
    pub add_session_config_entry: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            config_key: *const c_char,
            config_value: *const c_char,
        ) -> OrtStatusPtr,
    >,
    pub create_allocator: OrtOpaqueSlotFn,
    pub release_allocator: Option<unsafe extern "system" fn(input: *mut OrtAllocator)>,

    // [133..=215] IoBinding & EP Specific Slots
    pub _reserved_133_215: [OrtOpaqueSlotFn; 83],

    // [216] Generic ExecutionProvider Registration (v1.11+)
    pub session_options_append_execution_provider: Option<
        unsafe extern "system" fn(
            options: *mut OrtSessionOptions,
            provider_name: *const c_char,
            provider_options_keys: *const *const c_char,
            provider_options_values: *const *const c_char,
            num_keys: usize,
        ) -> OrtStatusPtr,
    >,
}

// ── 动态 ORT 运行时句柄 ───────────────────────────────────────────────────────

/// 已动态加载的 `onnxruntime.dll` 句柄与版本化 C-ABI 入口（Drop 时自动 `FreeLibrary` 释放内存）。
pub struct DynamicOrtRuntime {
    module: HMODULE,
    dml_module: Option<HMODULE>,
    owns_modules: bool,
    append_dml_fn: Option<OrtAppendDmlFn>,
    api_base: *const OrtApiBase,
    api_ptr: *const OrtApiV16,
    api_version: u32,
    version_string: String,
    dll_dir: Option<PathBuf>,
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
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        Self::bind_symbols(module, api_version, exe_dir)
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
        Self::bind_symbols(module, api_version, dll_path.parent().map(Path::to_path_buf))
    }

    fn bind_symbols(
        module: HMODULE,
        api_version: u32,
        dll_dir: Option<PathBuf>,
    ) -> Result<Self, OcrError> {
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
            ptr::null()
        };
        if api_ptr.is_null() {
            unsafe {
                let _ = FreeLibrary(module);
            }
            return Err(OcrError::RuntimeFailure(format!(
                "OrtApiBase::GetApi({req_ver}) returned null (runtime={version_string})"
            )));
        }

        // 探测 DirectML EP 导出符号（优先 onnxruntime.dll 本体，其次同目录 onnxruntime_providers_dml.dll）
        let (dml_module, append_dml_fn) = Self::probe_dml_symbol(module, dll_dir.as_deref());

        Ok(Self {
            module,
            dml_module,
            owns_modules: true,
            append_dml_fn,
            api_base,
            api_ptr,
            api_version: req_ver,
            version_string,
            dll_dir,
        })
    }

    #[cfg(test)]
    pub(crate) fn from_mock_api_for_test(
        api_base: *const OrtApiBase,
        api_ptr: *const OrtApiV16,
        append_dml_fn: Option<OrtAppendDmlFn>,
    ) -> Self {
        Self {
            module: HMODULE::default(),
            dml_module: None,
            owns_modules: false,
            append_dml_fn,
            api_base,
            api_ptr,
            api_version: ORT_API_VERSION_MIN,
            version_string: "1.16.3-mock".to_string(),
            dll_dir: None,
        }
    }

    fn probe_dml_symbol(
        main_module: HMODULE,
        dll_dir: Option<&Path>,
    ) -> (Option<HMODULE>, Option<OrtAppendDmlFn>) {
        if let Some(sym) = unsafe {
            GetProcAddress(
                main_module,
                PCSTR(c"OrtSessionOptionsAppendExecutionProvider_DML".as_ptr().cast()),
            )
        } {
            let f: OrtAppendDmlFn = unsafe { std::mem::transmute(sym) };
            return (None, Some(f));
        }
        if let Some(dir) = dll_dir {
            let dml_path = dir.join(ORT_DML_PROVIDER_DLL_NAME);
            if dml_path.is_file() {
                let wide = HSTRING::from(dml_path.as_os_str());
                let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_APPLICATION_DIR;
                if let Ok(dml_mod) = unsafe { LoadLibraryExW(&wide, None, flags) } {
                    if let Some(sym) = unsafe {
                        GetProcAddress(
                            dml_mod,
                            PCSTR(c"OrtSessionOptionsAppendExecutionProvider_DML".as_ptr().cast()),
                        )
                    } {
                        let f: OrtAppendDmlFn = unsafe { std::mem::transmute(sym) };
                        return (Some(dml_mod), Some(f));
                    }
                    unsafe {
                        let _ = FreeLibrary(dml_mod);
                    }
                }
            }
        }
        (None, None)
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
        self.api_ptr.cast()
    }

    #[inline]
    pub fn api(&self) -> &OrtApiV16 {
        unsafe { &*self.api_ptr }
    }

    #[inline]
    pub fn dll_dir(&self) -> Option<&Path> {
        self.dll_dir.as_deref()
    }

    #[inline]
    pub const fn has_dml_symbol(&self) -> bool {
        self.append_dml_fn.is_some()
    }

    /// 检查当前 `onnxruntime.dll` 返回的可用 Execution Provider 列表（包含 CPU / DML 等）。
    pub fn available_providers(&self) -> Vec<String> {
        let Some(get_eps) = self.api().get_available_providers else {
            return Vec::new();
        };
        let mut ptr: *mut *mut c_char = ptr::null_mut();
        let mut len: c_int = 0;
        let status = unsafe { get_eps(&mut ptr, &mut len) };
        if let Err(err) = self.check_status(status) {
            t3k_logging::t3k_warn!("ORT GetAvailableProviders 失败: {}", err);
            return Vec::new();
        }
        let mut out = Vec::new();
        if !ptr.is_null() && len > 0 {
            let slice = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
            for &p in slice {
                if !p.is_null() {
                    out.push(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned());
                }
            }
            if let Some(rel) = self.api().release_available_providers {
                let rel_st = unsafe { rel(ptr, len) };
                let _ = self.check_status(rel_st);
            }
        }
        out
    }

    /// 校验 `OrtStatusPtr`：非空则提取错误消息并立即 `ReleaseStatus` 防泄漏。
    pub fn check_status(&self, status: OrtStatusPtr) -> Result<(), OcrError> {
        if status.is_null() {
            return Ok(());
        }
        let guard = OrtStatusGuard {
            runtime: self,
            ptr: status,
        };
        Err(OcrError::RuntimeFailure(guard.message()))
    }
}

impl Drop for DynamicOrtRuntime {
    fn drop(&mut self) {
        if !self.owns_modules {
            return;
        }
        if let Some(dml) = self.dml_module
            && !dml.is_invalid()
        {
            unsafe {
                let _ = FreeLibrary(dml);
            }
        }
        if !self.module.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.module);
            }
        }
    }
}

struct OrtStatusGuard<'a> {
    runtime: &'a DynamicOrtRuntime,
    ptr: *mut OrtStatus,
}

impl<'a> OrtStatusGuard<'a> {
    fn message(&self) -> String {
        let api = self.runtime.api();
        let code = api
            .get_error_code
            .map(|f| unsafe { f(self.ptr) })
            .unwrap_or(-1);
        let msg = api
            .get_error_message
            .and_then(|f| {
                let p = unsafe { f(self.ptr) };
                if p.is_null() {
                    None
                } else {
                    Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
                }
            })
            .unwrap_or_else(|| "unknown ort error".to_string());
        format!("ORT(code={code}): {msg}")
    }
}

impl Drop for OrtStatusGuard<'_> {
    fn drop(&mut self) {
        if !self.ptr.is_null()
            && let Some(release) = self.runtime.api().release_status
        {
            unsafe { release(self.ptr) };
        }
    }
}

// ── 安全 RAII 句柄封装（全部持有 Arc<DynamicOrtRuntime> 保障逆序析构安全）──────

/// `OrtEnv` 安全 RAII 封装。
pub struct OrtEnvGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtEnv>,
}

unsafe impl Send for OrtEnvGuard {}
unsafe impl Sync for OrtEnvGuard {}

impl OrtEnvGuard {
    pub fn create(
        runtime: Arc<DynamicOrtRuntime>,
        level: OrtLoggingLevel,
        log_id: &str,
    ) -> Result<Self, OcrError> {
        let create_env = runtime
            .api()
            .create_env
            .ok_or_else(|| OcrError::RuntimeFailure("OrtApi::CreateEnv missing".into()))?;
        let c_log_id = CString::new(log_id)
            .map_err(|_| OcrError::InvalidInput("log_id contains NUL".into()))?;
        let mut out: *mut OrtEnv = ptr::null_mut();
        let st = unsafe { create_env(level as i32, c_log_id.as_ptr(), &mut out) };
        runtime.check_status(st)?;
        let ptr = NonNull::new(out)
            .ok_or_else(|| OcrError::RuntimeFailure("CreateEnv returned null".into()))?;
        if let Some(disable_tel) = runtime.api().disable_telemetry_events {
            let tel_st = unsafe { disable_tel(ptr.as_ptr()) };
            let _ = runtime.check_status(tel_st);
        }
        Ok(Self { runtime, ptr })
    }

    #[inline]
    pub fn runtime(&self) -> &Arc<DynamicOrtRuntime> {
        &self.runtime
    }

    #[inline]
    pub fn as_ptr(&self) -> *const OrtEnv {
        self.ptr.as_ptr()
    }
}

impl Drop for OrtEnvGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_env {
            unsafe { release(self.ptr.as_ptr()) };
        }
    }
}

/// `OrtSessionOptions` 安全 RAII 封装。
pub struct OrtSessionOptionsGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtSessionOptions>,
}

unsafe impl Send for OrtSessionOptionsGuard {}
unsafe impl Sync for OrtSessionOptionsGuard {}

impl OrtSessionOptionsGuard {
    pub fn create(runtime: Arc<DynamicOrtRuntime>) -> Result<Self, OcrError> {
        let create = runtime.api().create_session_options.ok_or_else(|| {
            OcrError::RuntimeFailure("OrtApi::CreateSessionOptions missing".into())
        })?;
        let mut out: *mut OrtSessionOptions = ptr::null_mut();
        let st = unsafe { create(&mut out) };
        runtime.check_status(st)?;
        let ptr = NonNull::new(out).ok_or_else(|| {
            OcrError::RuntimeFailure("CreateSessionOptions returned null".into())
        })?;
        Ok(Self { runtime, ptr })
    }

    pub fn set_graph_optimization_level(
        &mut self,
        level: GraphOptimizationLevel,
    ) -> Result<(), OcrError> {
        let f = self
            .runtime
            .api()
            .set_session_graph_optimization_level
            .ok_or_else(|| {
                OcrError::RuntimeFailure("SetSessionGraphOptimizationLevel missing".into())
            })?;
        let st = unsafe { f(self.ptr.as_ptr(), level as i32) };
        self.runtime.check_status(st)
    }

    pub fn set_intra_op_num_threads(&mut self, threads: i32) -> Result<(), OcrError> {
        let f = self
            .runtime
            .api()
            .set_intra_op_num_threads
            .ok_or_else(|| OcrError::RuntimeFailure("SetIntraOpNumThreads missing".into()))?;
        let st = unsafe { f(self.ptr.as_ptr(), threads) };
        self.runtime.check_status(st)
    }

    pub fn set_inter_op_num_threads(&mut self, threads: i32) -> Result<(), OcrError> {
        let f = self
            .runtime
            .api()
            .set_inter_op_num_threads
            .ok_or_else(|| OcrError::RuntimeFailure("SetInterOpNumThreads missing".into()))?;
        let st = unsafe { f(self.ptr.as_ptr(), threads) };
        self.runtime.check_status(st)
    }

    pub fn disable_mem_pattern(&mut self) -> Result<(), OcrError> {
        let f = self
            .runtime
            .api()
            .disable_mem_pattern
            .ok_or_else(|| OcrError::RuntimeFailure("DisableMemPattern missing".into()))?;
        let st = unsafe { f(self.ptr.as_ptr()) };
        self.runtime.check_status(st)
    }

    pub fn set_execution_mode(&mut self, mode: ExecutionMode) -> Result<(), OcrError> {
        let f = self
            .runtime
            .api()
            .set_session_execution_mode
            .ok_or_else(|| OcrError::RuntimeFailure("SetSessionExecutionMode missing".into()))?;
        let st = unsafe { f(self.ptr.as_ptr(), mode as i32) };
        self.runtime.check_status(st)
    }

    pub fn add_session_config_entry(&mut self, key: &str, value: &str) -> Result<(), OcrError> {
        let f = self
            .runtime
            .api()
            .add_session_config_entry
            .ok_or_else(|| OcrError::RuntimeFailure("AddSessionConfigEntry missing".into()))?;
        let c_key = CString::new(key)
            .map_err(|_| OcrError::InvalidInput("config key contains NUL".into()))?;
        let c_val = CString::new(value)
            .map_err(|_| OcrError::InvalidInput("config value contains NUL".into()))?;
        let st = unsafe { f(self.ptr.as_ptr(), c_key.as_ptr(), c_val.as_ptr()) };
        self.runtime.check_status(st)
    }

    /// 尝试追加 DirectML Execution Provider（失败时返回清晰错误以便调用方无缝回退 CPU EP）。
    pub fn try_append_execution_provider_dml(&mut self, device_id: i32) -> Result<(), OcrError> {
        if let Some(append_dml) = self.runtime.append_dml_fn {
            // DirectML 要求关闭内存模式并设为顺序执行，防止异步 GPU 缓冲冲突
            let _ = self.disable_mem_pattern();
            let _ = self.set_execution_mode(ExecutionMode::Sequential);
            let st = unsafe { append_dml(self.ptr.as_ptr(), device_id) };
            return self.runtime.check_status(st);
        }
        if let Some(generic_ep) = self.runtime.api().session_options_append_execution_provider {
            let _ = self.disable_mem_pattern();
            let _ = self.set_execution_mode(ExecutionMode::Sequential);
            let ep_name = CString::new("DML").unwrap();
            let key = CString::new("device_id").unwrap();
            let val = CString::new(device_id.to_string()).unwrap();
            let keys = [key.as_ptr()];
            let vals = [val.as_ptr()];
            let st = unsafe {
                generic_ep(
                    self.ptr.as_ptr(),
                    ep_name.as_ptr(),
                    keys.as_ptr(),
                    vals.as_ptr(),
                    1,
                )
            };
            return self.runtime.check_status(st);
        }
        Err(OcrError::EngineUnavailable(
            "DirectML execution provider symbol unavailable in onnxruntime".into(),
        ))
    }

    #[inline]
    pub fn as_ptr(&self) -> *const OrtSessionOptions {
        self.ptr.as_ptr()
    }
}

impl Drop for OrtSessionOptionsGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_session_options {
            unsafe { release(self.ptr.as_ptr()) };
        }
    }
}

/// `OrtMemoryInfo` 安全 RAII 封装。
pub struct OrtMemoryInfoGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtMemoryInfo>,
}

unsafe impl Send for OrtMemoryInfoGuard {}
unsafe impl Sync for OrtMemoryInfoGuard {}

impl OrtMemoryInfoGuard {
    pub fn create_cpu(
        runtime: Arc<DynamicOrtRuntime>,
        alloc_type: OrtAllocatorType,
        mem_type: OrtMemType,
    ) -> Result<Self, OcrError> {
        let f = runtime
            .api()
            .create_cpu_memory_info
            .ok_or_else(|| OcrError::RuntimeFailure("CreateCpuMemoryInfo missing".into()))?;
        let mut out: *mut OrtMemoryInfo = ptr::null_mut();
        let st = unsafe { f(alloc_type as i32, mem_type as i32, &mut out) };
        runtime.check_status(st)?;
        let ptr = NonNull::new(out)
            .ok_or_else(|| OcrError::RuntimeFailure("CreateCpuMemoryInfo returned null".into()))?;
        Ok(Self { runtime, ptr })
    }

    #[inline]
    pub fn as_ptr(&self) -> *const OrtMemoryInfo {
        self.ptr.as_ptr()
    }
}

impl Drop for OrtMemoryInfoGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_memory_info {
            unsafe { release(self.ptr.as_ptr()) };
        }
    }
}

/// `OrtTensorTypeAndShapeInfo` 安全 RAII 封装。
pub struct OrtTensorTypeAndShapeInfoGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtTensorTypeAndShapeInfo>,
}

impl OrtTensorTypeAndShapeInfoGuard {
    pub fn dimensions_count(&self) -> Result<usize, OcrError> {
        let f = self
            .runtime
            .api()
            .get_dimensions_count
            .ok_or_else(|| OcrError::RuntimeFailure("GetDimensionsCount missing".into()))?;
        let mut count = 0usize;
        let st = unsafe { f(self.ptr.as_ptr(), &mut count) };
        self.runtime.check_status(st)?;
        Ok(count)
    }

    pub fn dimensions(&self) -> Result<Vec<i64>, OcrError> {
        let count = self.dimensions_count()?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let f = self
            .runtime
            .api()
            .get_dimensions
            .ok_or_else(|| OcrError::RuntimeFailure("GetDimensions missing".into()))?;
        let mut dims = vec![0i64; count];
        let st = unsafe { f(self.ptr.as_ptr(), dims.as_mut_ptr(), count) };
        self.runtime.check_status(st)?;
        Ok(dims)
    }

    pub fn element_type(&self) -> Result<OnnxTensorElementDataType, OcrError> {
        let f = self
            .runtime
            .api()
            .get_tensor_element_type
            .ok_or_else(|| OcrError::RuntimeFailure("GetTensorElementType missing".into()))?;
        let mut raw = 0i32;
        let st = unsafe { f(self.ptr.as_ptr(), &mut raw) };
        self.runtime.check_status(st)?;
        Ok(OnnxTensorElementDataType::from_i32(raw))
    }

    pub fn shape_element_count(&self) -> Result<usize, OcrError> {
        let f = self
            .runtime
            .api()
            .get_tensor_shape_element_count
            .ok_or_else(|| OcrError::RuntimeFailure("GetTensorShapeElementCount missing".into()))?;
        let mut count = 0usize;
        let st = unsafe { f(self.ptr.as_ptr(), &mut count) };
        self.runtime.check_status(st)?;
        Ok(count)
    }
}

impl Drop for OrtTensorTypeAndShapeInfoGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_tensor_type_and_shape_info {
            unsafe { release(self.ptr.as_ptr()) };
        }
    }
}

/// `OrtValue` 张量安全 RAII 封装：若由外部 `Box<[f32]>` 零拷贝构造，确保先 `ReleaseValue` 再释放后端数据缓冲。
pub struct OrtValueGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtValue>,
    _owned_f32_backing: Option<Box<[f32]>>,
}

unsafe impl Send for OrtValueGuard {}

impl OrtValueGuard {
    /// 基于堆固定切片创建 `FLOAT` 张量，生命周期由 `OrtValueGuard` 唯一托管。
    pub fn from_f32_vec(
        runtime: Arc<DynamicOrtRuntime>,
        mem_info: &OrtMemoryInfoGuard,
        data: Vec<f32>,
        shape: &[i64],
    ) -> Result<Self, OcrError> {
        let expected: usize = shape
            .iter()
            .try_fold(1usize, |acc, &d| {
                if d < 0 {
                    None
                } else {
                    acc.checked_mul(d as usize)
                }
            })
            .ok_or_else(|| OcrError::InvalidInput("invalid tensor shape".into()))?;
        if data.len() != expected {
            return Err(OcrError::InvalidInput(format!(
                "tensor data len {} != shape product {}",
                data.len(),
                expected
            )));
        }

        let create = runtime
            .api()
            .create_tensor_with_data_as_ort_value
            .ok_or_else(|| {
                OcrError::RuntimeFailure("CreateTensorWithDataAsOrtValue missing".into())
            })?;

        let mut boxed = data.into_boxed_slice();
        let data_bytes = boxed.len() * std::mem::size_of::<f32>();
        let mut out: *mut OrtValue = ptr::null_mut();
        let st = unsafe {
            create(
                mem_info.as_ptr(),
                boxed.as_mut_ptr().cast(),
                data_bytes,
                shape.as_ptr(),
                shape.len(),
                OnnxTensorElementDataType::Float as i32,
                &mut out,
            )
        };
        runtime.check_status(st)?;
        let ptr = NonNull::new(out).ok_or_else(|| {
            OcrError::RuntimeFailure("CreateTensorWithDataAsOrtValue returned null".into())
        })?;
        Ok(Self {
            runtime,
            ptr,
            _owned_f32_backing: Some(boxed),
        })
    }

    pub fn from_raw(runtime: Arc<DynamicOrtRuntime>, ptr: NonNull<OrtValue>) -> Self {
        Self {
            runtime,
            ptr,
            _owned_f32_backing: None,
        }
    }

    #[inline]
    pub fn as_ptr(&self) -> *const OrtValue {
        self.ptr.as_ptr()
    }

    pub fn is_tensor(&self) -> Result<bool, OcrError> {
        let f = self
            .runtime
            .api()
            .is_tensor
            .ok_or_else(|| OcrError::RuntimeFailure("IsTensor missing".into()))?;
        let mut flag = 0 as c_int;
        let st = unsafe { f(self.ptr.as_ptr(), &mut flag) };
        self.runtime.check_status(st)?;
        Ok(flag != 0)
    }

    pub fn tensor_type_and_shape(&self) -> Result<OrtTensorTypeAndShapeInfoGuard, OcrError> {
        let f = self
            .runtime
            .api()
            .get_tensor_type_and_shape
            .ok_or_else(|| OcrError::RuntimeFailure("GetTensorTypeAndShape missing".into()))?;
        let mut out: *mut OrtTensorTypeAndShapeInfo = ptr::null_mut();
        let st = unsafe { f(self.ptr.as_ptr(), &mut out) };
        self.runtime.check_status(st)?;
        let ptr = NonNull::new(out).ok_or_else(|| {
            OcrError::RuntimeFailure("GetTensorTypeAndShape returned null".into())
        })?;
        Ok(OrtTensorTypeAndShapeInfoGuard {
            runtime: Arc::clone(&self.runtime),
            ptr,
        })
    }

    pub fn extract_f32_tensor(&self) -> Result<(Vec<i64>, Vec<f32>), OcrError> {
        if !self.is_tensor()? {
            return Err(OcrError::RuntimeFailure("OrtValue is not a tensor".into()));
        }
        let info = self.tensor_type_and_shape()?;
        let elem_type = info.element_type()?;
        if elem_type != OnnxTensorElementDataType::Float {
            return Err(OcrError::RuntimeFailure(format!(
                "expected Float tensor, got {elem_type:?}"
            )));
        }
        let dims = info.dimensions()?;
        let count = info.shape_element_count()?;
        if count == 0 {
            return Ok((dims, Vec::new()));
        }
        let f = self
            .runtime
            .api()
            .get_tensor_mutable_data
            .ok_or_else(|| OcrError::RuntimeFailure("GetTensorMutableData missing".into()))?;
        let mut data_ptr: *mut c_void = ptr::null_mut();
        let st = unsafe { f(self.ptr.as_ptr(), &mut data_ptr) };
        self.runtime.check_status(st)?;
        if data_ptr.is_null() {
            return Err(OcrError::RuntimeFailure(
                "GetTensorMutableData returned null".into(),
            ));
        }
        let slice = unsafe { std::slice::from_raw_parts(data_ptr.cast::<f32>(), count) };
        Ok((dims, slice.to_vec()))
    }
}

impl Drop for OrtValueGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_value {
            unsafe { release(self.ptr.as_ptr()) };
        }
        // `_owned_f32_backing` 在 `ReleaseValue` 之后自动 drop
    }
}

/// `OrtModelMetadata` 安全 RAII 封装。
pub struct OrtModelMetadataGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtModelMetadata>,
}

impl OrtModelMetadataGuard {
    pub fn lookup_custom_metadata(&self, key: &str) -> Result<Option<String>, OcrError> {
        let get_alloc = self
            .runtime
            .api()
            .get_allocator_with_default_options
            .ok_or_else(|| {
                OcrError::RuntimeFailure("GetAllocatorWithDefaultOptions missing".into())
            })?;
        let mut alloc: *mut OrtAllocator = ptr::null_mut();
        let st = unsafe { get_alloc(&mut alloc) };
        self.runtime.check_status(st)?;
        if alloc.is_null() {
            return Err(OcrError::RuntimeFailure("default allocator null".into()));
        }

        let lookup = self
            .runtime
            .api()
            .model_metadata_lookup_custom_metadata_map
            .ok_or_else(|| {
                OcrError::RuntimeFailure("ModelMetadataLookupCustomMetadataMap missing".into())
            })?;
        let c_key = CString::new(key)
            .map_err(|_| OcrError::InvalidInput("metadata key contains NUL".into()))?;
        let mut val_ptr: *mut c_char = ptr::null_mut();
        let st = unsafe { lookup(self.ptr.as_ptr(), alloc, c_key.as_ptr(), &mut val_ptr) };
        self.runtime.check_status(st)?;
        if val_ptr.is_null() {
            return Ok(None);
        }
        let s = unsafe { CStr::from_ptr(val_ptr) }
            .to_string_lossy()
            .into_owned();
        if let Some(free_fn) = self.runtime.api().allocator_free {
            let fst = unsafe { free_fn(alloc, val_ptr.cast()) };
            let _ = self.runtime.check_status(fst);
        }
        Ok(Some(s))
    }
}

impl Drop for OrtModelMetadataGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_model_metadata {
            unsafe { release(self.ptr.as_ptr()) };
        }
    }
}

/// `OrtSession` 安全 RAII 封装。
pub struct OrtSessionGuard {
    runtime: Arc<DynamicOrtRuntime>,
    ptr: NonNull<OrtSession>,
    input_names: Vec<CString>,
    output_names: Vec<CString>,
}

unsafe impl Send for OrtSessionGuard {}
unsafe impl Sync for OrtSessionGuard {}

impl OrtSessionGuard {
    pub fn from_file(
        env: &OrtEnvGuard,
        model_path: &Path,
        options: &OrtSessionOptionsGuard,
    ) -> Result<Self, OcrError> {
        let runtime = Arc::clone(env.runtime());
        let create = runtime
            .api()
            .create_session
            .ok_or_else(|| OcrError::RuntimeFailure("OrtApi::CreateSession missing".into()))?;
        #[cfg(windows)]
        let wide_path: Vec<u16> = {
            use std::os::windows::ffi::OsStrExt;
            model_path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let mut out: *mut OrtSession = ptr::null_mut();
        #[cfg(windows)]
        let st = unsafe {
            create(
                env.as_ptr(),
                wide_path.as_ptr(),
                options.as_ptr(),
                &mut out,
            )
        };
        runtime.check_status(st)?;
        let ptr = NonNull::new(out)
            .ok_or_else(|| OcrError::RuntimeFailure("CreateSession returned null".into()))?;
        Self::finish_init(runtime, ptr)
    }

    pub fn from_memory(
        env: &OrtEnvGuard,
        model_bytes: &[u8],
        options: &OrtSessionOptionsGuard,
    ) -> Result<Self, OcrError> {
        let runtime = Arc::clone(env.runtime());
        let create = runtime.api().create_session_from_array.ok_or_else(|| {
            OcrError::RuntimeFailure("OrtApi::CreateSessionFromArray missing".into())
        })?;
        let mut out: *mut OrtSession = ptr::null_mut();
        let st = unsafe {
            create(
                env.as_ptr(),
                model_bytes.as_ptr().cast(),
                model_bytes.len(),
                options.as_ptr(),
                &mut out,
            )
        };
        runtime.check_status(st)?;
        let ptr = NonNull::new(out).ok_or_else(|| {
            OcrError::RuntimeFailure("CreateSessionFromArray returned null".into())
        })?;
        Self::finish_init(runtime, ptr)
    }

    fn finish_init(
        runtime: Arc<DynamicOrtRuntime>,
        ptr: NonNull<OrtSession>,
    ) -> Result<Self, OcrError> {
        let get_alloc = runtime
            .api()
            .get_allocator_with_default_options
            .ok_or_else(|| {
                OcrError::RuntimeFailure("GetAllocatorWithDefaultOptions missing".into())
            })?;
        let mut alloc: *mut OrtAllocator = ptr::null_mut();
        let st = unsafe { get_alloc(&mut alloc) };
        runtime.check_status(st)?;
        if alloc.is_null() {
            if let Some(rel) = runtime.api().release_session {
                unsafe { rel(ptr.as_ptr()) };
            }
            return Err(OcrError::RuntimeFailure("default allocator null".into()));
        }

        let in_count = {
            let f = runtime
                .api()
                .session_get_input_count
                .ok_or_else(|| OcrError::RuntimeFailure("SessionGetInputCount missing".into()))?;
            let mut c = 0usize;
            let st = unsafe { f(ptr.as_ptr(), &mut c) };
            if let Err(e) = runtime.check_status(st) {
                if let Some(rel) = runtime.api().release_session {
                    unsafe { rel(ptr.as_ptr()) };
                }
                return Err(e);
            }
            c
        };
        let out_count = {
            let f = runtime
                .api()
                .session_get_output_count
                .ok_or_else(|| OcrError::RuntimeFailure("SessionGetOutputCount missing".into()))?;
            let mut c = 0usize;
            let st = unsafe { f(ptr.as_ptr(), &mut c) };
            if let Err(e) = runtime.check_status(st) {
                if let Some(rel) = runtime.api().release_session {
                    unsafe { rel(ptr.as_ptr()) };
                }
                return Err(e);
            }
            c
        };

        let mut input_names = Vec::with_capacity(in_count);
        let get_in_name = runtime
            .api()
            .session_get_input_name
            .ok_or_else(|| OcrError::RuntimeFailure("SessionGetInputName missing".into()))?;
        for idx in 0..in_count {
            let mut name_ptr: *mut c_char = ptr::null_mut();
            let st = unsafe { get_in_name(ptr.as_ptr(), idx, alloc, &mut name_ptr) };
            if let Err(e) = runtime.check_status(st) {
                if let Some(rel) = runtime.api().release_session {
                    unsafe { rel(ptr.as_ptr()) };
                }
                return Err(e);
            }
            if name_ptr.is_null() {
                if let Some(rel) = runtime.api().release_session {
                    unsafe { rel(ptr.as_ptr()) };
                }
                return Err(OcrError::RuntimeFailure(format!(
                    "SessionGetInputName({idx}) returned null pointer"
                )));
            }
            let cstr = unsafe { CStr::from_ptr(name_ptr) }.to_owned();
            if let Some(free_fn) = runtime.api().allocator_free {
                let fst = unsafe { free_fn(alloc, name_ptr.cast()) };
                let _ = runtime.check_status(fst);
            }
            input_names.push(cstr);
        }

        let mut output_names = Vec::with_capacity(out_count);
        let get_out_name = runtime
            .api()
            .session_get_output_name
            .ok_or_else(|| OcrError::RuntimeFailure("SessionGetOutputName missing".into()))?;
        for idx in 0..out_count {
            let mut name_ptr: *mut c_char = ptr::null_mut();
            let st = unsafe { get_out_name(ptr.as_ptr(), idx, alloc, &mut name_ptr) };
            if let Err(e) = runtime.check_status(st) {
                if let Some(rel) = runtime.api().release_session {
                    unsafe { rel(ptr.as_ptr()) };
                }
                return Err(e);
            }
            if name_ptr.is_null() {
                if let Some(rel) = runtime.api().release_session {
                    unsafe { rel(ptr.as_ptr()) };
                }
                return Err(OcrError::RuntimeFailure(format!(
                    "SessionGetOutputName({idx}) returned null pointer"
                )));
            }
            let cstr = unsafe { CStr::from_ptr(name_ptr) }.to_owned();
            if let Some(free_fn) = runtime.api().allocator_free {
                let fst = unsafe { free_fn(alloc, name_ptr.cast()) };
                let _ = runtime.check_status(fst);
            }
            output_names.push(cstr);
        }

        Ok(Self {
            runtime,
            ptr,
            input_names,
            output_names,
        })
    }

    #[inline]
    pub fn primary_input_name(&self) -> Option<&CStr> {
        self.input_names.first().map(CString::as_c_str)
    }

    #[inline]
    pub fn primary_output_name(&self) -> Option<&CStr> {
        self.output_names.first().map(CString::as_c_str)
    }

    pub fn input_count(&self) -> usize {
        self.input_names.len()
    }

    pub fn output_count(&self) -> usize {
        self.output_names.len()
    }

    pub fn model_metadata(&self) -> Result<OrtModelMetadataGuard, OcrError> {
        let f = self
            .runtime
            .api()
            .session_get_model_metadata
            .ok_or_else(|| OcrError::RuntimeFailure("SessionGetModelMetadata missing".into()))?;
        let mut out: *mut OrtModelMetadata = ptr::null_mut();
        let st = unsafe { f(self.ptr.as_ptr(), &mut out) };
        self.runtime.check_status(st)?;
        let ptr = NonNull::new(out).ok_or_else(|| {
            OcrError::RuntimeFailure("SessionGetModelMetadata returned null".into())
        })?;
        Ok(OrtModelMetadataGuard {
            runtime: Arc::clone(&self.runtime),
            ptr,
        })
    }

    /// 执行模型单输入 -> 主输出推理并返回托管 `OrtValueGuard`。
    pub fn run_single(&mut self, input: &OrtValueGuard) -> Result<OrtValueGuard, OcrError> {
        let in_name = self
            .primary_input_name()
            .ok_or_else(|| OcrError::RuntimeFailure("session has no input".into()))?;
        let out_name = self
            .primary_output_name()
            .ok_or_else(|| OcrError::RuntimeFailure("session has no output".into()))?;
        let run_fn = self
            .runtime
            .api()
            .run
            .ok_or_else(|| OcrError::RuntimeFailure("OrtApi::Run missing".into()))?;

        let in_names = [in_name.as_ptr()];
        let in_vals = [input.as_ptr()];
        let out_names = [out_name.as_ptr()];
        let mut out_vals: [*mut OrtValue; 1] = [ptr::null_mut()];

        let st = unsafe {
            run_fn(
                self.ptr.as_ptr(),
                ptr::null(),
                in_names.as_ptr(),
                in_vals.as_ptr(),
                1,
                out_names.as_ptr(),
                1,
                out_vals.as_mut_ptr(),
            )
        };
        self.runtime.check_status(st)?;
        let out_ptr = NonNull::new(out_vals[0])
            .ok_or_else(|| OcrError::RuntimeFailure("OrtApi::Run produced null output".into()))?;
        Ok(OrtValueGuard::from_raw(
            Arc::clone(&self.runtime),
            out_ptr,
        ))
    }
}

impl Drop for OrtSessionGuard {
    fn drop(&mut self) {
        if let Some(release) = self.runtime.api().release_session {
            unsafe { release(self.ptr.as_ptr()) };
        }
    }
}

// ── 96×320 Canary 探针自检 ────────────────────────────────────────────────────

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
    let first_non_ws = data
        .iter()
        .take(16)
        .copied()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
    if matches!(first_non_ws, Some(b'<' | b'{' | b'[')) {
        return false;
    }
    let tag = data[0];
    let wire = tag & 0x07;
    let field = tag >> 3;
    (1..=20).contains(&field) && (wire == 0 || wire == 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CtcDecodedChar;
    use std::mem::{offset_of, size_of};

    #[test]
    fn ort_api_v16_c_abi_slot_offsets_match_official_header() {
        let ptr_sz = size_of::<*const c_void>();
        assert_eq!(offset_of!(OrtApiV16, create_status), 0);
        assert_eq!(offset_of!(OrtApiV16, get_error_code), ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, get_error_message), 2 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, create_env), 3 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, disable_telemetry_events), 6 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, create_session), 7 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, create_session_from_array), 8 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, run), 9 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, create_session_options), 10 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, set_session_graph_optimization_level),
            23 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, set_intra_op_num_threads), 24 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, set_inter_op_num_threads), 25 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, session_get_input_count), 30 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, session_get_output_count), 31 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, session_get_input_name), 36 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, session_get_output_name), 37 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, create_tensor_with_data_as_ort_value),
            49 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, is_tensor), 50 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, get_tensor_mutable_data), 51 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, get_tensor_element_type), 60 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, get_dimensions_count), 61 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, get_dimensions), 62 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, get_tensor_shape_element_count),
            64 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, get_tensor_type_and_shape), 65 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, create_cpu_memory_info), 69 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, allocator_free), 76 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, get_allocator_with_default_options),
            78 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, release_env), 92 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, release_status), 93 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, release_memory_info), 94 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, release_session), 95 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, release_value), 96 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, release_tensor_type_and_shape_info),
            99 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, release_session_options), 100 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, session_get_model_metadata),
            111 * ptr_sz
        );
        assert_eq!(
            offset_of!(OrtApiV16, model_metadata_lookup_custom_metadata_map),
            116 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, release_model_metadata), 118 * ptr_sz);
        assert_eq!(offset_of!(OrtApiV16, get_available_providers), 125 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, release_available_providers),
            126 * ptr_sz
        );
        assert_eq!(offset_of!(OrtApiV16, release_allocator), 132 * ptr_sz);
        assert_eq!(
            offset_of!(OrtApiV16, session_options_append_execution_provider),
            216 * ptr_sz
        );
        assert_eq!(size_of::<OrtApiV16>(), 217 * ptr_sz);
    }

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

    #[test]
    fn ort_raii_guards_invoke_c_abi_slots_and_release_all_resources_without_leak() {
        use std::sync::atomic::{AtomicIsize, Ordering};

        static LIVE_ENVS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_OPTS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_SESSIONS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_MEM_INFOS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_VALUES: AtomicIsize = AtomicIsize::new(0);
        static LIVE_SHAPES: AtomicIsize = AtomicIsize::new(0);
        static LIVE_STATUSES: AtomicIsize = AtomicIsize::new(0);

        struct MockTensor {
            dims: Vec<i64>,
            data: Vec<f32>,
            owned: bool,
        }

        unsafe extern "system" fn mock_create_env(
            _lvl: i32,
            _id: *const c_char,
            out: *mut *mut OrtEnv,
        ) -> OrtStatusPtr {
            LIVE_ENVS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(0x11usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_env(p: *mut OrtEnv) {
            if !p.is_null() {
                LIVE_ENVS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_disable_tel(_env: *const OrtEnv) -> OrtStatusPtr {
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_create_opts(
            out: *mut *mut OrtSessionOptions,
        ) -> OrtStatusPtr {
            LIVE_OPTS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(0x22usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_opts(p: *mut OrtSessionOptions) {
            if !p.is_null() {
                LIVE_OPTS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_opt_i32(
            _o: *mut OrtSessionOptions,
            _v: i32,
        ) -> OrtStatusPtr {
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_create_sess(
            _env: *const OrtEnv,
            _path: *const OrtCharT,
            _opts: *const OrtSessionOptions,
            out: *mut *mut OrtSession,
        ) -> OrtStatusPtr {
            LIVE_SESSIONS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(0x33usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_sess(p: *mut OrtSession) {
            if !p.is_null() {
                LIVE_SESSIONS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_get_count(
            _s: *const OrtSession,
            out: *mut usize,
        ) -> OrtStatusPtr {
            unsafe { *out = 1 };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_alloc(out: *mut *mut OrtAllocator) -> OrtStatusPtr {
            static mut DUMMY_ALLOC: usize = 0xAA;
            unsafe { *out = (&raw mut DUMMY_ALLOC).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_in_name(
            _s: *const OrtSession,
            _idx: usize,
            _alloc: *mut OrtAllocator,
            out: *mut *mut c_char,
        ) -> OrtStatusPtr {
            let s = CString::new("x").unwrap();
            unsafe { *out = s.into_raw() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_out_name(
            _s: *const OrtSession,
            _idx: usize,
            _alloc: *mut OrtAllocator,
            out: *mut *mut c_char,
        ) -> OrtStatusPtr {
            let s = CString::new("y").unwrap();
            unsafe { *out = s.into_raw() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_alloc_free(
            _alloc: *mut OrtAllocator,
            p: *mut c_void,
        ) -> OrtStatusPtr {
            if !p.is_null() {
                unsafe { drop(CString::from_raw(p.cast())) };
            }
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_create_cpu_mem(
            _at: i32,
            _mt: i32,
            out: *mut *mut OrtMemoryInfo,
        ) -> OrtStatusPtr {
            LIVE_MEM_INFOS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(0x44usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_mem(p: *mut OrtMemoryInfo) {
            if !p.is_null() {
                LIVE_MEM_INFOS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_create_tensor_with_data(
            _info: *const OrtMemoryInfo,
            p_data: *mut c_void,
            p_bytes: usize,
            shape: *const i64,
            shape_len: usize,
            _elem_type: i32,
            out: *mut *mut OrtValue,
        ) -> OrtStatusPtr {
            LIVE_VALUES.fetch_add(1, Ordering::SeqCst);
            let dims = unsafe { std::slice::from_raw_parts(shape, shape_len) }.to_vec();
            let floats = unsafe {
                std::slice::from_raw_parts(p_data.cast::<f32>(), p_bytes / size_of::<f32>())
            }
            .to_vec();
            let t = Box::new(MockTensor {
                dims,
                data: floats,
                owned: false,
            });
            unsafe { *out = Box::into_raw(t).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_run(
            _s: *mut OrtSession,
            _ro: *const OrtRunOptions,
            _in_names: *const *const c_char,
            inputs: *const *const OrtValue,
            _in_len: usize,
            _out_names: *const *const c_char,
            _out_len: usize,
            outputs: *mut *mut OrtValue,
        ) -> OrtStatusPtr {
            LIVE_VALUES.fetch_add(1, Ordering::SeqCst);
            let in_t = unsafe { &*(*inputs).cast::<MockTensor>() };
            let doubled: Vec<f32> = in_t.data.iter().map(|v| v * 2.0).collect();
            let out_t = Box::new(MockTensor {
                dims: in_t.dims.clone(),
                data: doubled,
                owned: true,
            });
            unsafe { *outputs = Box::into_raw(out_t).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_val(p: *mut OrtValue) {
            if !p.is_null() {
                LIVE_VALUES.fetch_sub(1, Ordering::SeqCst);
                let _ = unsafe { Box::from_raw(p.cast::<MockTensor>()) };
            }
        }
        unsafe extern "system" fn mock_is_tensor(
            _v: *const OrtValue,
            out: *mut c_int,
        ) -> OrtStatusPtr {
            unsafe { *out = 1 };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_shape_info(
            v: *const OrtValue,
            out: *mut *mut OrtTensorTypeAndShapeInfo,
        ) -> OrtStatusPtr {
            LIVE_SHAPES.fetch_add(1, Ordering::SeqCst);
            let t = unsafe { &*v.cast::<MockTensor>() };
            let dims = Box::new(t.dims.clone());
            unsafe { *out = Box::into_raw(dims).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_shape_info(p: *mut OrtTensorTypeAndShapeInfo) {
            if !p.is_null() {
                LIVE_SHAPES.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<Vec<i64>>())) };
            }
        }
        unsafe extern "system" fn mock_get_elem_type(
            _info: *const OrtTensorTypeAndShapeInfo,
            out: *mut i32,
        ) -> OrtStatusPtr {
            unsafe { *out = OnnxTensorElementDataType::Float as i32 };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_dims_count(
            info: *const OrtTensorTypeAndShapeInfo,
            out: *mut usize,
        ) -> OrtStatusPtr {
            let dims = unsafe { &*info.cast::<Vec<i64>>() };
            unsafe { *out = dims.len() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_dims(
            info: *const OrtTensorTypeAndShapeInfo,
            out: *mut i64,
            len: usize,
        ) -> OrtStatusPtr {
            let dims = unsafe { &*info.cast::<Vec<i64>>() };
            unsafe { ptr::copy_nonoverlapping(dims.as_ptr(), out, len.min(dims.len())) };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_elem_count(
            info: *const OrtTensorTypeAndShapeInfo,
            out: *mut usize,
        ) -> OrtStatusPtr {
            let dims = unsafe { &*info.cast::<Vec<i64>>() };
            unsafe { *out = dims.iter().map(|&d| d as usize).product() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_mut_data(
            v: *mut OrtValue,
            out: *mut *mut c_void,
        ) -> OrtStatusPtr {
            let t = unsafe { &mut *v.cast::<MockTensor>() };
            let _ = t.owned;
            unsafe { *out = t.data.as_mut_ptr().cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_dml_fail(
            _opts: *mut OrtSessionOptions,
            _dev: c_int,
        ) -> OrtStatusPtr {
            LIVE_STATUSES.fetch_add(1, Ordering::SeqCst);
            Box::into_raw(Box::new(0x55usize)).cast()
        }
        unsafe extern "system" fn mock_err_code(_s: *const OrtStatus) -> i32 {
            OrtErrorCode::EpFail as i32
        }
        unsafe extern "system" fn mock_err_msg(_s: *const OrtStatus) -> *const c_char {
            c"mock_dml_unavailable".as_ptr()
        }
        unsafe extern "system" fn mock_release_status(p: *mut OrtStatus) {
            if !p.is_null() {
                LIVE_STATUSES.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }

        let mut api: OrtApiV16 = unsafe { std::mem::zeroed() };
        api.get_error_code = Some(mock_err_code);
        api.get_error_message = Some(mock_err_msg);
        api.create_env = Some(mock_create_env);
        api.disable_telemetry_events = Some(mock_disable_tel);
        api.create_session = Some(mock_create_sess);
        api.run = Some(mock_run);
        api.create_session_options = Some(mock_create_opts);
        api.set_session_graph_optimization_level = Some(mock_opt_i32);
        api.set_intra_op_num_threads = Some(mock_opt_i32);
        api.set_inter_op_num_threads = Some(mock_opt_i32);
        api.session_get_input_count = Some(mock_get_count);
        api.session_get_output_count = Some(mock_get_count);
        api.session_get_input_name = Some(mock_get_in_name);
        api.session_get_output_name = Some(mock_get_out_name);
        api.create_tensor_with_data_as_ort_value = Some(mock_create_tensor_with_data);
        api.is_tensor = Some(mock_is_tensor);
        api.get_tensor_mutable_data = Some(mock_get_mut_data);
        api.get_tensor_element_type = Some(mock_get_elem_type);
        api.get_dimensions_count = Some(mock_get_dims_count);
        api.get_dimensions = Some(mock_get_dims);
        api.get_tensor_shape_element_count = Some(mock_get_elem_count);
        api.get_tensor_type_and_shape = Some(mock_get_shape_info);
        api.create_cpu_memory_info = Some(mock_create_cpu_mem);
        api.allocator_free = Some(mock_alloc_free);
        api.get_allocator_with_default_options = Some(mock_get_alloc);
        api.release_env = Some(mock_release_env);
        api.release_status = Some(mock_release_status);
        api.release_memory_info = Some(mock_release_mem);
        api.release_session = Some(mock_release_sess);
        api.release_value = Some(mock_release_val);
        api.release_tensor_type_and_shape_info = Some(mock_release_shape_info);
        api.release_session_options = Some(mock_release_opts);

        let api_base = OrtApiBase {
            get_api: None,
            get_version_string: None,
        };
        let rt = Arc::new(DynamicOrtRuntime::from_mock_api_for_test(
            &api_base,
            &api,
            Some(mock_dml_fail),
        ));
        assert!(rt.has_dml_symbol());

        {
            let env = OrtEnvGuard::create(Arc::clone(&rt), OrtLoggingLevel::Warning, "test")
                .unwrap();
            let mut opts = OrtSessionOptionsGuard::create(Arc::clone(&rt)).unwrap();
            opts.set_graph_optimization_level(GraphOptimizationLevel::EnableAll)
                .unwrap();
            // DML 探测失败后正确释放 OrtStatus 并返回错误，而不泄漏任何资源
            assert!(opts.try_append_execution_provider_dml(0).is_err());
            assert_eq!(LIVE_STATUSES.load(Ordering::SeqCst), 0);

            let mem = OrtMemoryInfoGuard::create_cpu(
                Arc::clone(&rt),
                OrtAllocatorType::ArenaAllocator,
                OrtMemType::Default,
            )
            .unwrap();
            let mut sess =
                OrtSessionGuard::from_file(&env, Path::new("model.onnx"), &opts).unwrap();
            assert_eq!(sess.input_count(), 1);
            assert_eq!(sess.output_count(), 1);

            let in_val =
                OrtValueGuard::from_f32_vec(Arc::clone(&rt), &mem, vec![1.5, 2.5], &[1, 2])
                    .unwrap();
            let out_val = sess.run_single(&in_val).unwrap();
            let (dims, data) = out_val.extract_f32_tensor().unwrap();
            assert_eq!(dims, vec![1, 2]);
            assert_eq!(data, vec![3.0, 5.0]);
        }

        assert_eq!(LIVE_ENVS.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_OPTS.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_SESSIONS.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_MEM_INFOS.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_VALUES.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_SHAPES.load(Ordering::SeqCst), 0);
        assert_eq!(LIVE_STATUSES.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn finish_init_null_tensor_name_returns_error_and_releases_session() {
        use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

        static LIVE_ENVS: AtomicIsize = AtomicIsize::new(0);
        static LIVE_SESSIONS: AtomicIsize = AtomicIsize::new(0);
        static RETURN_NULL_INPUT_NAME: AtomicBool = AtomicBool::new(true);

        unsafe extern "system" fn mock_create_env(
            _lvl: i32,
            _id: *const c_char,
            out: *mut *mut OrtEnv,
        ) -> OrtStatusPtr {
            LIVE_ENVS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(1usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_env(p: *mut OrtEnv) {
            if !p.is_null() {
                LIVE_ENVS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_disable_tel(_env: *const OrtEnv) -> OrtStatusPtr {
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_create_opts(
            out: *mut *mut OrtSessionOptions,
        ) -> OrtStatusPtr {
            unsafe { *out = Box::into_raw(Box::new(2usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_opts(p: *mut OrtSessionOptions) {
            if !p.is_null() {
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_create_sess(
            _env: *const OrtEnv,
            _path: *const OrtCharT,
            _opts: *const OrtSessionOptions,
            out: *mut *mut OrtSession,
        ) -> OrtStatusPtr {
            LIVE_SESSIONS.fetch_add(1, Ordering::SeqCst);
            unsafe { *out = Box::into_raw(Box::new(3usize)).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_release_sess(p: *mut OrtSession) {
            if !p.is_null() {
                LIVE_SESSIONS.fetch_sub(1, Ordering::SeqCst);
                unsafe { drop(Box::from_raw(p.cast::<usize>())) };
            }
        }
        unsafe extern "system" fn mock_get_count(
            _s: *const OrtSession,
            out: *mut usize,
        ) -> OrtStatusPtr {
            unsafe { *out = 1 };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_alloc(out: *mut *mut OrtAllocator) -> OrtStatusPtr {
            static mut ALLOC: usize = 1;
            unsafe { *out = (&raw mut ALLOC).cast() };
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_alloc_free(
            _a: *mut OrtAllocator,
            p: *mut c_void,
        ) -> OrtStatusPtr {
            if !p.is_null() {
                unsafe { drop(std::ffi::CString::from_raw(p.cast())) };
            }
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_in_name(
            _s: *const OrtSession,
            _i: usize,
            _a: *mut OrtAllocator,
            out: *mut *mut c_char,
        ) -> OrtStatusPtr {
            if RETURN_NULL_INPUT_NAME.load(Ordering::SeqCst) {
                unsafe { *out = ptr::null_mut() };
            } else {
                unsafe { *out = std::ffi::CString::new("in").unwrap().into_raw() };
            }
            ptr::null_mut()
        }
        unsafe extern "system" fn mock_get_out_name(
            _s: *const OrtSession,
            _i: usize,
            _a: *mut OrtAllocator,
            out: *mut *mut c_char,
        ) -> OrtStatusPtr {
            unsafe { *out = ptr::null_mut() };
            ptr::null_mut()
        }

        let mut api: OrtApiV16 = unsafe { std::mem::zeroed() };
        api.create_env = Some(mock_create_env);
        api.release_env = Some(mock_release_env);
        api.disable_telemetry_events = Some(mock_disable_tel);
        api.create_session_options = Some(mock_create_opts);
        api.release_session_options = Some(mock_release_opts);
        api.create_session = Some(mock_create_sess);
        api.release_session = Some(mock_release_sess);
        api.session_get_input_count = Some(mock_get_count);
        api.session_get_output_count = Some(mock_get_count);
        api.session_get_input_name = Some(mock_get_in_name);
        api.session_get_output_name = Some(mock_get_out_name);
        api.get_allocator_with_default_options = Some(mock_get_alloc);
        api.allocator_free = Some(mock_alloc_free);

        let api_base = OrtApiBase {
            get_api: None,
            get_version_string: None,
        };
        let rt = Arc::new(DynamicOrtRuntime::from_mock_api_for_test(&api_base, &api, None));
        let env = OrtEnvGuard::create(Arc::clone(&rt), OrtLoggingLevel::Warning, "null_test")
            .unwrap();
        let opts = OrtSessionOptionsGuard::create(Arc::clone(&rt)).unwrap();

        RETURN_NULL_INPUT_NAME.store(true, Ordering::SeqCst);
        let err_in = OrtSessionGuard::from_file(&env, Path::new("m.onnx"), &opts);
        assert!(matches!(err_in, Err(OcrError::RuntimeFailure(_))));
        assert_eq!(LIVE_SESSIONS.load(Ordering::SeqCst), 0);

        RETURN_NULL_INPUT_NAME.store(false, Ordering::SeqCst);
        let err_out = OrtSessionGuard::from_file(&env, Path::new("m.onnx"), &opts);
        assert!(matches!(err_out, Err(OcrError::RuntimeFailure(_))));
        assert_eq!(LIVE_SESSIONS.load(Ordering::SeqCst), 0);

        drop(opts);
        drop(env);
        assert_eq!(LIVE_ENVS.load(Ordering::SeqCst), 0);
    }
}
