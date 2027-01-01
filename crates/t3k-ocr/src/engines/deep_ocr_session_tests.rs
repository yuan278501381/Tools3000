use super::*;
use crate::types::OcrPixelFormat;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "t3k_deep_ocr_test_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn encode_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn append_ld_field(out: &mut Vec<u8>, field: u32, payload: &[u8]) {
    encode_varint(out, (u64::from(field) << 3) | 2);
    encode_varint(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

fn build_synthetic_model_proto(ir_version: u64, opset: u64, dict_text: Option<&str>) -> Vec<u8> {
    let mut proto = Vec::new();
    // field 1: ir_version
    encode_varint(&mut proto, 1 << 3);
    encode_varint(&mut proto, ir_version);
    // field 7: graph (dummy non-empty)
    append_ld_field(&mut proto, 7, b"\x12\x04main");
    // field 8: opset_import { version = opset }
    let mut opset_msg = Vec::new();
    encode_varint(&mut opset_msg, 2 << 3);
    encode_varint(&mut opset_msg, opset);
    append_ld_field(&mut proto, 8, &opset_msg);
    // field 14 (0x72): metadata_props
    if let Some(dict) = dict_text {
        let mut entry = Vec::new();
        append_ld_field(&mut entry, 1, b"character");
        append_ld_field(&mut entry, 2, dict.as_bytes());
        append_ld_field(&mut proto, 14, &entry);
    }
    proto
}

#[test]
fn model_proto_extracts_embedded_dict_and_prepends_blank_and_clamps_ir_version() {
    let keys_src: String = (0..24)
        .map(|i| format!("{}", char::from(b'A' + (i as u8))))
        .collect::<Vec<_>>()
        .join("\n");
    let mut proto = build_synthetic_model_proto(10, 14, Some(&keys_src));

    let summary = inspect_onnx_model_proto(&proto).expect("valid model proto");
    assert_eq!(summary.ir_version, 10);
    assert_eq!(summary.max_default_opset, 14);
    assert!(summary.has_graph);
    assert!(summary.has_embedded_dict);

    let extracted = extract_embedded_character_dict_from_onnx(&proto).expect("dict extracted");
    assert_eq!(extracted.len(), 24);
    assert_eq!(extracted[0], "A");
    assert_eq!(extracted[23], "X");

    let vocab = build_ctc_vocab_with_blank(&extracted);
    assert_eq!(vocab.len(), 25);
    assert_eq!(vocab[0], "");
    assert_eq!(vocab[1], "A");

    assert!(clamp_onnx_ir_version(&mut proto));
    let after = inspect_onnx_model_proto(&proto).unwrap();
    assert_eq!(after.ir_version, 8);
}

#[test]
fn model_pack_discovery_finds_base_and_multi_language_scripts() {
    let dir = temp_dir("pack");
    let proto = build_synthetic_model_proto(8, 12, None);
    fs::write(dir.join("ch_PP-OCRv5_det.onnx"), &proto).unwrap();
    fs::write(dir.join("ch_ppocr_mobile_v2.0_cls.onnx"), &proto).unwrap();
    fs::write(dir.join("ch_PP-OCRv5_rec.onnx"), &proto).unwrap();
    fs::write(
        dir.join("ppocr_keys_v1.txt"),
        "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\nA\nB\nC\nD\nE\nF\nG\n",
    )
    .unwrap();

    for s in ["latin", "cyrillic", "arabic", "devanagari"] {
        let sd = dir.join("scripts").join(s);
        fs::create_dir_all(&sd).unwrap();
        fs::write(sd.join(format!("{s}.onnx")), &proto).unwrap();
    }

    let pack = discover_ocr_model_pack(&dir).expect("discover pack");
    assert_eq!(pack.generation, "v5");
    assert!(pack.cls_model_path.is_some());
    assert_eq!(pack.script_packs.len(), 4);

    let (keys, vocab) =
        load_ocr_dictionary(&pack.rec_model_path, pack.dict_path.as_deref()).unwrap();
    assert_eq!(keys.len(), 17);
    assert_eq!(vocab[0], "");
    assert_eq!(vocab[1], "0");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn preprocessing_32_aligned_det_48x192_cls_48px_rec_and_ctc_decode() {
    let img = OcrImage::filled(100, 50, OcrPixelFormat::Bgr8, [255, 128, 0, 255]).unwrap();

    let (det_buf, det_shape, rw, rh) = preprocess_det_bgr_nchw_f32(&img, 1280).unwrap();
    assert_eq!(det_shape[0], 1);
    assert_eq!(det_shape[1], 3);
    assert_eq!(det_shape[2] % 32, 0);
    assert_eq!(det_shape[3] % 32, 0);
    assert_eq!(det_buf.len(), (3 * det_shape[2] * det_shape[3]) as usize);
    assert!(rw > 1.0 && rh > 1.0);
    // Channel 0 (B=255 -> 1.0): (1.0 - 0.485) / 0.229 ~= 2.2489
    assert!((det_buf[0] - (1.0 - 0.485) / 0.229).abs() < 1e-3);

    let (cls_buf, cls_shape) = preprocess_cls_bgr_nchw_f32(&img).unwrap();
    assert_eq!(cls_shape, [1, 3, 48, 192]);
    assert_eq!(cls_buf.len(), 3 * 48 * 192);
    // Channel 0 (B=255): 255 * 2/255 - 1 = 1.0
    assert!((cls_buf[0] - 1.0).abs() < 1e-3);

    assert_eq!(compute_rec_scaled_width_48(100, 25), 192);
    let (rec_buf, rec_shape, ratios) = preprocess_rec_batch_bgr_nchw_f32(&[&img]).unwrap();
    assert_eq!(rec_shape, [1, 3, 48, 96]);
    assert_eq!(rec_buf.len(), 3 * 48 * 96);
    assert!((ratios[0] - 1.0).abs() < 1e-5);

    let dict = vec!["T".into(), "3".into(), "K".into()];
    let mut probs = vec![0.0f32; 6 * 4];
    for (t, &cls) in [0usize, 1, 1, 2, 0, 3].iter().enumerate() {
        probs[t * 4 + cls] = 0.95;
        probs[t * 4 + ((cls + 1) % 4)] = 0.05;
    }
    let line = decode_ctc_greedy_line(&probs, 6, 4, &dict, 1.0);
    assert_eq!(line.text, "T3K");
    assert_eq!(line.chars.len(), 3);
}

#[test]
fn try_open_missing_dll_or_models_returns_clean_error_without_panic() {
    let dir = temp_dir("empty_models");
    let err = DeepOcrSession::try_open(&dir, None, true);
    assert!(err.is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deep_ocr_session_dml_canary_fallback_and_three_stage_pipeline_with_mock_ort() {
    use crate::engines::ort_runtime::{
        OrtAllocator, OrtApiBase, OrtApiV16, OrtCharT, OrtEnv, OrtMemoryInfo, OrtSession,
        OrtSessionOptions, OrtStatus, OrtStatusPtr, OrtTensorTypeAndShapeInfo, OrtValue,
    };
    use std::collections::HashMap;
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::ptr;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

    static DML_SELECTED: AtomicBool = AtomicBool::new(false);
    static LIVE_SESSIONS: AtomicIsize = AtomicIsize::new(0);
    static LIVE_MEM_INFOS: AtomicIsize = AtomicIsize::new(0);
    static LIVE_ENVS: AtomicIsize = AtomicIsize::new(0);
    static LIFECYCLE_STATE: std::sync::OnceLock<Mutex<HashMap<usize, usize>>> =
        std::sync::OnceLock::new();

    fn env_sessions_map() -> &'static Mutex<HashMap<usize, usize>> {
        LIFECYCLE_STATE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SessionRole {
        Det,
        Cls,
        Rec,
    }
    struct MockSession {
        role: SessionRole,
        is_dml: bool,
        env_addr: usize,
    }
    struct MockOpts {
        is_dml: bool,
    }
    struct MockTensor {
        dims: Vec<i64>,
        data: Vec<f32>,
    }

    unsafe extern "system" fn create_env(
        _lvl: i32,
        _id: *const c_char,
        out: *mut *mut OrtEnv,
    ) -> OrtStatusPtr {
        let ptr = Box::into_raw(Box::new(1usize));
        LIVE_ENVS.fetch_add(1, Ordering::SeqCst);
        env_sessions_map().lock().unwrap().insert(ptr as usize, 0);
        unsafe { *out = ptr.cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_env(p: *mut OrtEnv) {
        if !p.is_null() {
            let addr = p as usize;
            let remaining_sessions = env_sessions_map()
                .lock()
                .unwrap()
                .remove(&addr)
                .expect("ReleaseEnv called on unknown or already-freed OrtEnv");
            assert_eq!(
                remaining_sessions, 0,
                "OrtEnv released while {remaining_sessions} bound OrtSession(s) still alive!"
            );
            assert_eq!(
                LIVE_MEM_INFOS.load(Ordering::SeqCst),
                0,
                "OrtEnv released before OrtMemoryInfo"
            );
            LIVE_ENVS.fetch_sub(1, Ordering::SeqCst);
            unsafe { drop(Box::from_raw(p.cast::<usize>())) };
        }
    }
    unsafe extern "system" fn disable_tel(_env: *const OrtEnv) -> OrtStatusPtr {
        ptr::null_mut()
    }
    unsafe extern "system" fn create_opts(out: *mut *mut OrtSessionOptions) -> OrtStatusPtr {
        DML_SELECTED.store(false, Ordering::SeqCst);
        unsafe { *out = Box::into_raw(Box::new(MockOpts { is_dml: false })).cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_opts(p: *mut OrtSessionOptions) {
        if !p.is_null() {
            unsafe { drop(Box::from_raw(p.cast::<MockOpts>())) };
        }
    }
    unsafe extern "system" fn opt_noop_i32(_o: *mut OrtSessionOptions, _v: i32) -> OrtStatusPtr {
        ptr::null_mut()
    }
    unsafe extern "system" fn opt_noop(_o: *mut OrtSessionOptions) -> OrtStatusPtr {
        ptr::null_mut()
    }
    unsafe extern "system" fn append_dml(
        o: *mut OrtSessionOptions,
        _dev: c_int,
    ) -> OrtStatusPtr {
        unsafe { (*o.cast::<MockOpts>()).is_dml = true };
        DML_SELECTED.store(true, Ordering::SeqCst);
        ptr::null_mut()
    }
    unsafe extern "system" fn create_sess(
        env: *const OrtEnv,
        path: *const OrtCharT,
        opts: *const OrtSessionOptions,
        out: *mut *mut OrtSession,
    ) -> OrtStatusPtr {
        let env_addr = env as usize;
        {
            let mut map = env_sessions_map().lock().unwrap();
            let cnt = map
                .get_mut(&env_addr)
                .expect("CreateSession called with freed/unknown OrtEnv");
            *cnt += 1;
        }
        LIVE_SESSIONS.fetch_add(1, Ordering::SeqCst);

        let mut len = 0usize;
        while unsafe { *path.add(len) } != 0 {
            len += 1;
        }
        let wide = unsafe { std::slice::from_raw_parts(path, len) };
        let s = String::from_utf16_lossy(wide).to_ascii_lowercase();
        let role = if s.contains("cls") {
            SessionRole::Cls
        } else if s.contains("rec") || s.contains("scripts") {
            SessionRole::Rec
        } else {
            SessionRole::Det
        };
        let is_dml = unsafe { (*opts.cast::<MockOpts>()).is_dml };
        unsafe {
            *out = Box::into_raw(Box::new(MockSession {
                role,
                is_dml,
                env_addr,
            }))
            .cast()
        };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_sess(p: *mut OrtSession) {
        if !p.is_null() {
            let boxed = unsafe { Box::from_raw(p.cast::<MockSession>()) };
            {
                let mut map = env_sessions_map().lock().unwrap();
                let cnt = map
                    .get_mut(&boxed.env_addr)
                    .expect("OrtEnv already released before OrtSession::drop (UAF)");
                *cnt -= 1;
            }
            LIVE_SESSIONS.fetch_sub(1, Ordering::SeqCst);
        }
    }
    unsafe extern "system" fn get_count(_s: *const OrtSession, out: *mut usize) -> OrtStatusPtr {
        unsafe { *out = 1 };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_alloc(out: *mut *mut OrtAllocator) -> OrtStatusPtr {
        static mut ALLOC: usize = 1;
        unsafe { *out = (&raw mut ALLOC).cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_name(
        _s: *const OrtSession,
        _idx: usize,
        _alloc: *mut OrtAllocator,
        out: *mut *mut c_char,
    ) -> OrtStatusPtr {
        unsafe { *out = CString::new("tensor").unwrap().into_raw() };
        ptr::null_mut()
    }
    unsafe extern "system" fn alloc_free(_a: *mut OrtAllocator, p: *mut c_void) -> OrtStatusPtr {
        if !p.is_null() {
            unsafe { drop(CString::from_raw(p.cast())) };
        }
        ptr::null_mut()
    }
    unsafe extern "system" fn create_cpu_mem(
        _at: i32,
        _mt: i32,
        out: *mut *mut OrtMemoryInfo,
    ) -> OrtStatusPtr {
        LIVE_MEM_INFOS.fetch_add(1, Ordering::SeqCst);
        unsafe { *out = Box::into_raw(Box::new(2usize)).cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_mem(p: *mut OrtMemoryInfo) {
        if !p.is_null() {
            LIVE_MEM_INFOS.fetch_sub(1, Ordering::SeqCst);
            unsafe { drop(Box::from_raw(p.cast::<usize>())) };
        }
    }
    unsafe extern "system" fn create_tensor(
        _info: *const OrtMemoryInfo,
        p_data: *mut c_void,
        p_bytes: usize,
        shape: *const i64,
        shape_len: usize,
        _elem_type: i32,
        out: *mut *mut OrtValue,
    ) -> OrtStatusPtr {
        let dims = unsafe { std::slice::from_raw_parts(shape, shape_len) }.to_vec();
        let data = unsafe {
            std::slice::from_raw_parts(
                p_data.cast::<f32>(),
                p_bytes / std::mem::size_of::<f32>(),
            )
        }
        .to_vec();
        unsafe { *out = Box::into_raw(Box::new(MockTensor { dims, data })).cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_val(p: *mut OrtValue) {
        if !p.is_null() {
            unsafe { drop(Box::from_raw(p.cast::<MockTensor>())) };
        }
    }
    unsafe extern "system" fn run(
        s: *mut OrtSession,
        _ro: *const crate::engines::ort_runtime::OrtRunOptions,
        _in_names: *const *const c_char,
        inputs: *const *const OrtValue,
        _in_len: usize,
        _out_names: *const *const c_char,
        _out_len: usize,
        outputs: *mut *mut OrtValue,
    ) -> OrtStatusPtr {
        let sess = unsafe { &*s.cast::<MockSession>() };
        assert!(
            env_sessions_map().lock().unwrap().contains_key(&sess.env_addr),
            "OrtSession::run executed while its bound OrtEnv was already freed"
        );
        let in_t = unsafe { &*(*inputs).cast::<MockTensor>() };
        let out_t = match sess.role {
            SessionRole::Det => {
                let h = in_t.dims[2] as usize;
                let w = in_t.dims[3] as usize;
                let mut map = vec![0.01f32; h * w];
                // DML 模式故意返回全 0 退化概率图，触发 Canary 自检失败并自动降级至 CPU EP！
                if !sess.is_dml {
                    for y in (h / 5)..(h / 5 + 16).min(h) {
                        for x in (w / 10)..(w * 9 / 10).min(w) {
                            map[y * w + x] = 0.92;
                        }
                    }
                }
                MockTensor {
                    dims: vec![1, 1, h as i64, w as i64],
                    data: map,
                }
            }
            SessionRole::Cls => MockTensor {
                dims: vec![1, 2],
                data: vec![0.99, 0.01],
            },
            SessionRole::Rec => {
                let b = in_t.dims[0] as usize;
                let t_steps = 8usize;
                let num_cls = 19usize; // blank + 17 keys + space
                let mut logits = vec![0.0f32; b * t_steps * num_cls];
                for bi in 0..b {
                    let base = bi * t_steps * num_cls;
                    // 编码 "AB" (dict[10]="A" -> cls 11, dict[11]="B" -> cls 12)
                    for (t, &cls) in [0usize, 11, 11, 0, 12, 12, 0, 0].iter().enumerate() {
                        logits[base + t * num_cls + cls] = 0.96;
                        logits[base + t * num_cls + ((cls + 1) % num_cls)] = 0.04;
                    }
                }
                MockTensor {
                    dims: vec![b as i64, t_steps as i64, num_cls as i64],
                    data: logits,
                }
            }
        };
        unsafe { *outputs = Box::into_raw(Box::new(out_t)).cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn is_tensor(_v: *const OrtValue, out: *mut c_int) -> OrtStatusPtr {
        unsafe { *out = 1 };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_shape_info(
        v: *const OrtValue,
        out: *mut *mut OrtTensorTypeAndShapeInfo,
    ) -> OrtStatusPtr {
        let t = unsafe { &*v.cast::<MockTensor>() };
        unsafe { *out = Box::into_raw(Box::new(t.dims.clone())).cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_shape_info(p: *mut OrtTensorTypeAndShapeInfo) {
        if !p.is_null() {
            unsafe { drop(Box::from_raw(p.cast::<Vec<i64>>())) };
        }
    }
    unsafe extern "system" fn get_elem_type(
        _i: *const OrtTensorTypeAndShapeInfo,
        out: *mut i32,
    ) -> OrtStatusPtr {
        unsafe { *out = 1 };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_dims_count(
        i: *const OrtTensorTypeAndShapeInfo,
        out: *mut usize,
    ) -> OrtStatusPtr {
        unsafe { *out = (*i.cast::<Vec<i64>>()).len() };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_dims(
        i: *const OrtTensorTypeAndShapeInfo,
        out: *mut i64,
        len: usize,
    ) -> OrtStatusPtr {
        let d = unsafe { &*i.cast::<Vec<i64>>() };
        unsafe { ptr::copy_nonoverlapping(d.as_ptr(), out, len.min(d.len())) };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_elem_count(
        i: *const OrtTensorTypeAndShapeInfo,
        out: *mut usize,
    ) -> OrtStatusPtr {
        let d = unsafe { &*i.cast::<Vec<i64>>() };
        unsafe { *out = d.iter().map(|&x| x as usize).product() };
        ptr::null_mut()
    }
    unsafe extern "system" fn get_mut_data(
        v: *mut OrtValue,
        out: *mut *mut c_void,
    ) -> OrtStatusPtr {
        let t = unsafe { &mut *v.cast::<MockTensor>() };
        unsafe { *out = t.data.as_mut_ptr().cast() };
        ptr::null_mut()
    }
    unsafe extern "system" fn release_status(_p: *mut OrtStatus) {}

    let mut api: OrtApiV16 = unsafe { std::mem::zeroed() };
    api.create_env = Some(create_env);
    api.disable_telemetry_events = Some(disable_tel);
    api.create_session = Some(create_sess);
    api.run = Some(run);
    api.create_session_options = Some(create_opts);
    api.set_session_execution_mode = Some(opt_noop_i32);
    api.disable_mem_pattern = Some(opt_noop);
    api.set_session_graph_optimization_level = Some(opt_noop_i32);
    api.set_intra_op_num_threads = Some(opt_noop_i32);
    api.set_inter_op_num_threads = Some(opt_noop_i32);
    api.session_get_input_count = Some(get_count);
    api.session_get_output_count = Some(get_count);
    api.session_get_input_name = Some(get_name);
    api.session_get_output_name = Some(get_name);
    api.create_tensor_with_data_as_ort_value = Some(create_tensor);
    api.is_tensor = Some(is_tensor);
    api.get_tensor_mutable_data = Some(get_mut_data);
    api.get_tensor_element_type = Some(get_elem_type);
    api.get_dimensions_count = Some(get_dims_count);
    api.get_dimensions = Some(get_dims);
    api.get_tensor_shape_element_count = Some(get_elem_count);
    api.get_tensor_type_and_shape = Some(get_shape_info);
    api.create_cpu_memory_info = Some(create_cpu_mem);
    api.allocator_free = Some(alloc_free);
    api.get_allocator_with_default_options = Some(get_alloc);
    api.release_env = Some(release_env);
    api.release_status = Some(release_status);
    api.release_memory_info = Some(release_mem);
    api.release_session = Some(release_sess);
    api.release_value = Some(release_val);
    api.release_tensor_type_and_shape_info = Some(release_shape_info);
    api.release_session_options = Some(release_opts);

    let dir = temp_dir("mock_ort_3stage");
    let keys_txt = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\nA\nB\nC\nD\nE\nF\nG\n";
    let rec_proto = build_synthetic_model_proto(8, 12, Some(keys_txt));
    let base_proto = build_synthetic_model_proto(8, 12, None);
    fs::write(dir.join("ch_PP-OCRv5_det.onnx"), &base_proto).unwrap();
    fs::write(dir.join("ch_ppocr_mobile_v2.0_cls.onnx"), &base_proto).unwrap();
    fs::write(dir.join("ch_PP-OCRv5_rec.onnx"), &rec_proto).unwrap();
    let latin_dir = dir.join("scripts").join("latin");
    fs::create_dir_all(&latin_dir).unwrap();
    fs::write(latin_dir.join("latin.onnx"), &rec_proto).unwrap();

    let api_base = OrtApiBase {
        get_api: None,
        get_version_string: None,
    };
    let rt = Arc::new(DynamicOrtRuntime::from_mock_api_for_test(
        &api_base,
        &api,
        Some(append_dml),
    ));

    {
        // 1. DML 返回全 0 概率图 -> Canary 失败 -> 自动降级至 CPU EP 且 CPU Canary 通过，同时锁存 SafeCpuCooldownLatch！
        let mut sess = DeepOcrSession::try_open_with_runtime(Arc::clone(&rt), &dir, Some("latin"), true)
            .expect("DML canary failure must gracefully fall back to CPU EP");
        assert_eq!(sess.backend_kind(), DeepOcrBackendKind::OrtCpu);
        assert_eq!(sess.active_tier(), "ort_ppocr_cpu");
        assert_eq!(sess.vocab_with_blank()[0], "");
        assert!(sess.is_safe_cpu_latched(unix_now_seconds()));
        sess.set_model_tier(Some("mobile"));
        assert_eq!(sess.model_tier(), "mobile");

        // 2. 运行真实 3-Stage 推理闭环（含 script_session 与同一 OrtEnv 绑定）
        let img =
            OcrImage::filled(320, 120, OcrPixelFormat::Bgr8, [255, 255, 255, 255]).unwrap();
        let page = sess.recognize(&img, Some("latin")).expect("recognize succeeds");
        assert_eq!(page.tier, "ort_ppocr_cpu");
        assert_eq!(page.lines.len(), 1);
        assert_eq!(page.lines[0].text, "AB");
        assert_eq!(page.lines[0].char_boxes.len(), 2);
        assert_eq!(page.merged_text, "AB");
        assert_eq!(page.stats.active_backend, "ort_cpu");
    }

    // 3. 严格验证：全部 Session 先于各自 OrtEnv 释放，无任何泄漏或 UAF
    assert_eq!(LIVE_SESSIONS.load(Ordering::SeqCst), 0);
    assert_eq!(LIVE_MEM_INFOS.load(Ordering::SeqCst), 0);
    assert_eq!(LIVE_ENVS.load(Ordering::SeqCst), 0);
    assert!(env_sessions_map().lock().unwrap().is_empty());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dml_bucket_preprocessing_uses_fixed_det_and_svtr_rec_buckets() {
    use crate::policy::compute::{SVTR_DML_REC_BUCKETS, select_det_canvas_bucket};

    let img = OcrImage::filled(640, 320, OcrPixelFormat::Bgr8, [240, 240, 240, 255]).unwrap();
    let bucket = select_det_canvas_bucket(img.width, img.height);
    assert_eq!(bucket.label, "960x640");
    let (det_buf, det_shape, rw, rh) = preprocess_det_bgr_bucket_nchw_f32(&img, bucket).unwrap();
    assert_eq!(det_shape, [1, 3, 640, 960]);
    assert_eq!(det_buf.len(), 3 * 640 * 960);
    assert!(rw > 1.0 && rh > 1.0);

    let crop = OcrImage::filled(120, 48, OcrPixelFormat::Bgr8, [200, 200, 200, 255]).unwrap();
    let rec_bucket = SVTR_DML_REC_BUCKETS[1];
    let (rec_buf, rec_shape, ratios) =
        preprocess_rec_batch_bgr_nchw_f32_fixed_width(&[&crop], rec_bucket.width).unwrap();
    assert_eq!(rec_shape, [1, 3, 48, 320]);
    assert_eq!(rec_buf.len(), 3 * 48 * 320);
    assert!((ratios[0] - (120.0 / 320.0)).abs() < 0.02);
}
