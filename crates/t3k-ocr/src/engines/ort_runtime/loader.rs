use super::*;

// ── 动态 ORT 运行时句柄 ───────────────────────────────────────────────────────

/// 已动态加载的 `onnxruntime.dll` 句柄与版本化 C-ABI 入口（Drop 时自动 `FreeLibrary` 释放内存）。
pub struct DynamicOrtRuntime {
    module: HMODULE,
    dml_module: Option<HMODULE>,
    owns_modules: bool,
    pub(super) append_dml_fn: Option<OrtAppendDmlFn>,
    api_base: *const OrtApiBase,
    api_ptr: *const OrtApiV16,
    api_version: u32,
    version_string: String,
    dll_dir: Option<PathBuf>,
}

// 句柄与函数表指针只读共享，受外部锁或并发模型保护。
unsafe impl Send for DynamicOrtRuntime {}
unsafe impl Sync for DynamicOrtRuntime {}

/// 校验 DLL 文件是否具备合法的 Windows PE 头与宿主匹配架构（`x86_64` / `aarch64`）。
pub fn is_valid_pe_dll_file(dll_path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(dll_path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < 64 {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(dll_path) else {
        return false;
    };
    use std::io::Read;
    let to_read = (meta.len() as usize).min(4096);
    let mut buf = vec![0u8; to_read];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    let data = &buf[..n];
    if data.len() < 64 || &data[0..2] != b"MZ" {
        return false;
    }
    let lfanew = u32::from_le_bytes([data[0x3C], data[0x3D], data[0x3E], data[0x3F]]) as usize;
    if lfanew + 6 > data.len() || &data[lfanew..lfanew + 4] != b"PE\0\0" {
        return false;
    }
    let machine = u16::from_le_bytes([data[lfanew + 4], data[lfanew + 5]]);
    #[cfg(target_arch = "x86_64")]
    const EXPECTED_MACHINE: u16 = 0x8664;
    #[cfg(target_arch = "aarch64")]
    const EXPECTED_MACHINE: u16 = 0xAA64;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const EXPECTED_MACHINE: u16 = 0;

    EXPECTED_MACHINE == 0 || machine == EXPECTED_MACHINE
}

impl DynamicOrtRuntime {
    /// 按 `<app_dir>/onnxruntime.dll` -> `<models_dir>/runtime/onnxruntime.dll` 顺序探测可用运行时路径。
    pub fn resolve_dll_path_with_dirs(
        app_dir: Option<&Path>,
        model_dir: Option<&Path>,
    ) -> Option<PathBuf> {
        if let Some(app) = app_dir {
            let candidate = app.join(ORT_DEFAULT_DLL_NAME);
            if is_valid_pe_dll_file(&candidate) {
                return Some(candidate);
            }
        }
        if let Some(mdir) = model_dir {
            let candidate = mdir.join("runtime").join(ORT_DEFAULT_DLL_NAME);
            if is_valid_pe_dll_file(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    /// 按当前可执行文件目录 -> `<models_dir>/runtime/onnxruntime.dll` 顺序探测可用运行时路径。
    pub fn resolve_dll_path(model_dir: Option<&Path>) -> Option<PathBuf> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        Self::resolve_dll_path_with_dirs(exe_dir.as_deref(), model_dir)
    }

    /// 优先从应用目录按需安全加载 `onnxruntime.dll`；若应用目录未部署则回退至 `<models_dir>/runtime/onnxruntime.dll`。
    pub fn load_from_application_or_model_dir(
        model_dir: Option<&Path>,
        api_version: u32,
    ) -> Result<Self, OcrError> {
        if let Ok(rt) = Self::load_from_application_dir(api_version) {
            return Ok(rt);
        }
        if let Some(mdir) = model_dir {
            let runtime_dll = mdir.join("runtime").join(ORT_DEFAULT_DLL_NAME);
            if is_valid_pe_dll_file(&runtime_dll) {
                return Self::load_from_path(&runtime_dll, api_version);
            }
        }
        Err(OcrError::EngineUnavailable(
            "onnxruntime.dll not found in application directory or models/ocr/runtime".to_string(),
        ))
    }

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

