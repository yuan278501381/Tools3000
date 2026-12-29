use super::*;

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

