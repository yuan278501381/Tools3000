use super::*;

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

pub(super) type OrtGetApiBaseFn = unsafe extern "system" fn() -> *const OrtApiBase;
pub(super) type OrtAppendDmlFn =
    unsafe extern "system" fn(options: *mut OrtSessionOptions, device_id: c_int) -> OrtStatusPtr;
pub(super) type OrtOpaqueSlotFn = Option<unsafe extern "system" fn()>;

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

