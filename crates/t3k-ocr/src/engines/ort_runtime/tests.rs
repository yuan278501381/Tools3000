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

    #[test]
    fn resolve_dll_path_prioritizes_app_dir_then_models_runtime_dir_and_validates_pe() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("t3k_ort_resolve_{nanos}"));
        let app_dir = base.join("app");
        let model_dir = base.join("models_ocr");
        let runtime_dir = model_dir.join("runtime");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&runtime_dir).unwrap();

        let mut valid_pe = vec![0u8; 128];
        valid_pe[0..2].copy_from_slice(b"MZ");
        valid_pe[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        valid_pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        #[cfg(target_arch = "x86_64")]
        let arch: u16 = 0x8664;
        #[cfg(target_arch = "aarch64")]
        let arch: u16 = 0xAA64;
        valid_pe[0x44..0x46].copy_from_slice(&arch.to_le_bytes());

        // 1. 无效 PE/空文本绝不被接受
        let runtime_dll = runtime_dir.join(ORT_DEFAULT_DLL_NAME);
        std::fs::write(&runtime_dll, b"not_a_pe_file").unwrap();
        assert!(
            DynamicOrtRuntime::resolve_dll_path_with_dirs(Some(&app_dir), Some(&model_dir))
                .is_none()
        );

        // 2. runtime/onnxruntime.dll 为有效 PE 时命中回退路径
        std::fs::write(&runtime_dll, &valid_pe).unwrap();
        assert_eq!(
            DynamicOrtRuntime::resolve_dll_path_with_dirs(Some(&app_dir), Some(&model_dir)),
            Some(runtime_dll)
        );

        // 3. app_dir/onnxruntime.dll 存在且有效时优先返回 app_dir
        let app_dll = app_dir.join(ORT_DEFAULT_DLL_NAME);
        std::fs::write(&app_dll, &valid_pe).unwrap();
        assert_eq!(
            DynamicOrtRuntime::resolve_dll_path_with_dirs(Some(&app_dir), Some(&model_dir)),
            Some(app_dll)
        );

        let _ = std::fs::remove_dir_all(&base);
    }
