//! `Tools3000_MediaWorker` 端到端集成测试（真实本地隔离 Named Pipe + SHM + CancelEvent + JobObject + Watchdog）。

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use t3k_capture_record::{
    ExportProgressState, MediaProbeRequest, MediaProbeResult, RecInitWire, RecWirePixelFormat,
    RecordEncoderMode, RecordEncoderProbeCache, RecordFormat, StudioExportFormat,
    StudioExportJobPayload, StudioExportOptions, StudioTimelineData,
    compute_shm_layout_with_probe_slot, encode_frames_to_gif89a,
};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_isolation::RuntimeNamespace;
use t3k_media_worker::*;

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "t3k_worker_e2e_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn cli_parser_supports_all_five_modes_and_roundtrips() {
    for &(flag, expected) in &[
        ("record-encode", WorkerMode::RecordEncode),
        ("studio-export", WorkerMode::StudioExport),
        ("media-probe", WorkerMode::MediaProbe),
        ("ocr", WorkerMode::Ocr),
        ("inpaint", WorkerMode::Inpaint),
    ] {
        let args = WorkerCliArgs::parse_from_iter([
            format!("--worker={flag}"),
            "--pipe=\\\\.\\pipe\\test_pipe".to_string(),
            "--parent-pid=12345".to_string(),
            "--job=C:\\tmp\\job.json".to_string(),
            "--cancel-event=Local\\cancel_ev".to_string(),
            "--trace-id=trace-abc".to_string(),
        ])
        .expect("parse valid cli args");
        assert_eq!(args.mode, expected);
        assert_eq!(args.parent_pid, Some(12345));
        assert_eq!(args.cancel_event_name.as_deref(), Some("Local\\cancel_ev"));
        let reparsed = WorkerCliArgs::parse_from_iter(args.to_argv()).expect("reparse");
        assert_eq!(reparsed, args);
    }
    assert!(WorkerCliArgs::parse_from_iter(["--pipe=x"]).is_err());
    assert!(WorkerCliArgs::parse_from_iter(["--worker=unknown"]).is_err());
}

#[test]
fn win32_job_object_sets_kill_on_close_and_die_on_unhandled_exception() {
    let job = WorkerJobObject::create().expect("create Win32 Job Object");
    assert_eq!(job.limit_flags(), WorkerJobObject::REQUIRED_LIMIT_FLAGS);
}

#[test]
fn real_isolated_pipe_and_shm_t3re_v1_record_encode_end_to_end() {
    let dir = unique_temp_dir("record_e2e");
    let out_gif = dir.join("recorded_e2e.gif");
    let ns = RuntimeNamespace::from_lookup(|_| None);
    let endpoints =
        IsolatedWorkerEndpoints::for_current_session(&ns, "rec_e2e").expect("endpoints");

    let width = 48u32;
    let height = 32u32;
    let (frame_slot_bytes, _total) = compute_shm_layout_with_probe_slot(width, height).unwrap();

    let server_pipe = IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl)
        .expect("create isolated named pipe server");
    let host_shm = SharedFrameRegion::create(&endpoints.shm_name, &endpoints.sddl, frame_slot_bytes)
        .expect("create isolated shm with 48B probe tail");

    // 后台线程运行 Worker 侧 RecordEncodeHandler（连接同一隔离管道与 SHM）
    let worker_pipe_name = endpoints.pipe_name.clone();
    let worker_thread = thread::spawn(move || {
        let cli = WorkerCliArgs {
            mode: WorkerMode::RecordEncode,
            pipe_name: Some(worker_pipe_name),
            parent_pid: None,
            job_file: None,
            cancel_event_name: None,
            idle_seconds: None,
            trace_id: Some("trace-e2e-rec".to_string()),
        };
        let ctx = build_worker_context(cli);
        let handler = RecordEncodeHandler::default();
        handler.run(&ctx)
    });

    server_pipe.accept().expect("accept worker pipe connection");
    let mut client = RecordEncodeHostClient::new(server_pipe, host_shm);

    let init_wire = RecInitWire {
        format: RecordFormat::Gif.to_wire_i32(),
        width: width as i32,
        height: height as i32,
        fps: 15,
        bitrate_mbps: 4,
        enable_audio: 0,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        frame_slot_bytes: frame_slot_bytes as u64,
        encoder_mode: RecordEncoderMode::Auto.to_wire_i32(),
        reserved: 0,
    };

    let (reply, enc_name, _audio_name) = client
        .init(
            &init_wire,
            &endpoints.shm_name,
            &out_gif.to_string_lossy(),
            "trace-e2e-rec",
            "",
        )
        .expect("init handshake");
    assert_eq!(reply.ok, 1);
    assert_eq!(reply.hardware_encoder, 0);
    assert_eq!(enc_name, "gif_inproc");
    // 初始化成功后 SHM 尾部 48B 探针槽必须已清零
    assert_eq!(client.read_probe_codec_from_shm_tail(), "");

    // 提交第 1 帧新像素 + 第 2 帧静止重复零拷贝复用 + 第 3 帧新像素
    let frame1 = vec![0x40u8; (width * height * 4) as usize];
    assert!(
        client
            .send_video_frame(
                &frame1,
                width,
                height,
                (width * 4) as usize,
                RecWirePixelFormat::Bgra32,
                0,
                true,
            )
            .expect("frame 1")
    );
    assert!(
        client
            .send_repeated_video_frame(1, false)
            .expect("zero-copy repeated frame")
    );
    let frame3 = vec![0xB0u8; (width * height * 4) as usize];
    assert!(
        client
            .send_video_frame(
                &frame3,
                width,
                height,
                (width * 4) as usize,
                RecWirePixelFormat::Bgra32,
                2,
                false,
            )
            .expect("frame 3")
    );

    let (fin_ok, close_ok) = client.finalize().expect("finalize");
    assert!(fin_ok && close_ok);
    drop(client);

    let worker_exit = worker_thread.join().expect("join worker thread").expect("worker ok");
    assert_eq!(worker_exit, 0);

    // 验证产物为真实合法 GIF89a 文件
    let gif_bytes = std::fs::read(&out_gif).expect("read output gif");
    assert!(gif_bytes.starts_with(b"GIF89a"));
    assert_eq!(*gif_bytes.last().unwrap(), 0x3B);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_pipe_and_shm_captures_crashed_codec_from_48b_tail_slot() {
    struct FailingProbeFactory;
    impl RecordEncoderFactory for FailingProbeFactory {
        fn create_session(
            &self,
            _params: &RecordInitParams,
            on_probe_codec: &mut dyn FnMut(&str),
        ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String> {
            // 模拟探测 h264_nvenc 时卡死/崩溃，尾部 48B 槽保留罪魁祸首编码器名
            on_probe_codec("h264_nvenc");
            Err("simulated_nvenc_driver_hang".to_string())
        }
    }

    let dir = unique_temp_dir("probe_crash");
    let ns = RuntimeNamespace::from_lookup(|_| None);
    let endpoints =
        IsolatedWorkerEndpoints::for_current_session(&ns, "rec_crash").expect("endpoints");
    let (slot_bytes, _) = compute_shm_layout_with_probe_slot(32, 32).unwrap();

    let server_pipe = IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl)
        .expect("server pipe");
    let host_shm =
        SharedFrameRegion::create(&endpoints.shm_name, &endpoints.sddl, slot_bytes).expect("shm");

    let worker_pipe_name = endpoints.pipe_name.clone();
    let worker_thread = thread::spawn(move || {
        let cli = WorkerCliArgs {
            mode: WorkerMode::RecordEncode,
            pipe_name: Some(worker_pipe_name),
            parent_pid: None,
            job_file: None,
            cancel_event_name: None,
            idle_seconds: None,
            trace_id: None,
        };
        let ctx = build_worker_context(cli);
        let handler = RecordEncodeHandler::new(Arc::new(FailingProbeFactory));
        handler.run(&ctx)
    });

    server_pipe.accept().expect("accept");
    let mut client = RecordEncodeHostClient::new(server_pipe, host_shm);
    let init = RecInitWire {
        format: RecordFormat::Mp4H264.to_wire_i32(),
        width: 32,
        height: 32,
        fps: 30,
        bitrate_mbps: 4,
        enable_audio: 0,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        frame_slot_bytes: slot_bytes as u64,
        encoder_mode: RecordEncoderMode::Auto.to_wire_i32(),
        reserved: 0,
    };
    let (reply, _, _) = client
        .init(&init, &endpoints.shm_name, "dummy.mp4", "", "")
        .expect("init reply");
    assert_eq!(reply.ok, 0);
    // 从 SHM 尾部 48B 槽位精准抓取崩溃编码器名并写入持久化黑名单
    let hung = client.read_probe_codec_from_shm_tail();
    assert_eq!(hung, "h264_nvenc");

    let cache = RecordEncoderProbeCache::in_directory(&dir);
    let mut slot = t3k_capture_record::RecProbeStatusSlot::new();
    slot.write_active_codec(&hung);
    assert_eq!(
        cache.record_crash_from_probe_slot("env_test", &slot, "hang", 1_700_000_000).as_deref(),
        Some("h264_nvenc")
    );
    assert_eq!(
        cache.get_blocked_codecs("env_test", 1_800_000_000),
        vec!["h264_nvenc".to_string()]
    );

    drop(client);
    assert_eq!(worker_thread.join().unwrap().unwrap(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_isolated_pipe_studio_export_progress_and_millisecond_cancel() {
    let dir = unique_temp_dir("studio_export_e2e");
    let ns = RuntimeNamespace::from_lookup(|_| None);

    // 场景 A：完整导出 + 进度回传 + GIF89a 产出
    {
        let endpoints =
            IsolatedWorkerEndpoints::for_current_session(&ns, "exp_ok").expect("endpoints");
        let job_path = dir.join("job_ok.json");
        let out_gif = dir.join("studio_out.gif");
        let payload = StudioExportJobPayload {
            raw_input_path_utf8: String::new(),
            final_output_path_utf8: out_gif.to_string_lossy().into_owned(),
            trace_id: "trace-exp-ok".to_string(),
            timeline: StudioTimelineData {
                source_width: 64,
                source_height: 48,
                fps: 10,
                duration_ms: 400,
                ..StudioTimelineData::default()
            },
            export_opts: StudioExportOptions {
                format: StudioExportFormat::GifWeChat,
                fps: 10,
                ..StudioExportOptions::default()
            },
            ..StudioExportJobPayload::default()
        };
        std::fs::write(&job_path, payload.to_json_string().unwrap()).unwrap();

        let mut server =
            IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl).unwrap();
        let _cancel_ev =
            NamedCancelEvent::create(&endpoints.cancel_event_name, &endpoints.sddl).unwrap();

        let jp = job_path.clone();
        let pn = endpoints.pipe_name.clone();
        let cn = endpoints.cancel_event_name.clone();
        let worker = thread::spawn(move || {
            let ctx = build_worker_context(WorkerCliArgs {
                mode: WorkerMode::StudioExport,
                pipe_name: Some(pn),
                parent_pid: None,
                job_file: Some(jp),
                cancel_event_name: Some(cn),
                idle_seconds: None,
                trace_id: None,
            });
            StudioExportHandler::new().run(&ctx)
        });

        server.accept().unwrap();
        let outcome = StudioExportHostReceiver::read_until_terminal(&mut server, |_| {}).unwrap();
        assert_eq!(outcome.terminal_state, ExportProgressState::DoneOk);
        assert!(!outcome.progress_samples.is_empty());
        assert!((*outcome.progress_samples.last().unwrap() - 1.0).abs() < 1e-6);
        assert_eq!(worker.join().unwrap().unwrap(), 0);
        assert!(std::fs::read(&out_gif).unwrap().starts_with(b"GIF89a"));
    }

    // 场景 B：通过 NamedCancelEvent 毫秒级取消长作业
    {
        let endpoints =
            IsolatedWorkerEndpoints::for_current_session(&ns, "exp_cancel").expect("endpoints");
        let job_path = dir.join("job_cancel.json");
        let out_gif = dir.join("studio_canceled.gif");
        let payload = StudioExportJobPayload {
            raw_input_path_utf8: String::new(),
            final_output_path_utf8: out_gif.to_string_lossy().into_owned(),
            trace_id: "trace-exp-cancel".to_string(),
            timeline: StudioTimelineData {
                source_width: 64,
                source_height: 48,
                fps: 20,
                duration_ms: 4000, // 80 帧，每帧 15ms 便于中途取消
                ..StudioTimelineData::default()
            },
            export_opts: StudioExportOptions {
                format: StudioExportFormat::GifWeChat,
                fps: 20,
                ..StudioExportOptions::default()
            },
            ..StudioExportJobPayload::default()
        };
        std::fs::write(&job_path, payload.to_json_string().unwrap()).unwrap();

        let mut server =
            IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl).unwrap();
        let cancel_ev =
            NamedCancelEvent::create(&endpoints.cancel_event_name, &endpoints.sddl).unwrap();

        let jp = job_path.clone();
        let pn = endpoints.pipe_name.clone();
        let cn = endpoints.cancel_event_name.clone();
        let worker = thread::spawn(move || {
            let ctx = build_worker_context(WorkerCliArgs {
                mode: WorkerMode::StudioExport,
                pipe_name: Some(pn),
                parent_pid: None,
                job_file: Some(jp),
                cancel_event_name: Some(cn),
                idle_seconds: None,
                trace_id: None,
            });
            StudioExportHandler::with_per_frame_delay(Duration::from_millis(15)).run(&ctx)
        });

        server.accept().unwrap();
        let started = Instant::now();
        let signaled = AtomicBool::new(false);
        let outcome = StudioExportHostReceiver::read_until_terminal(&mut server, |_| {
            if !signaled.swap(true, Ordering::SeqCst) {
                cancel_ev.signal().expect("signal cancel event");
            }
        })
        .unwrap();
        assert_eq!(outcome.terminal_state, ExportProgressState::Canceled);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel must complete within milliseconds, not full export duration"
        );
        assert_eq!(worker.join().unwrap(), Err(WorkerError::Canceled));
        assert!(!out_gif.exists());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn media_probe_worker_extracts_gif_and_mp4_metadata_json() {
    let dir = unique_temp_dir("media_probe_e2e");
    let sample_gif = dir.join("sample.gif");
    let f1 = ImageBuf::filled_bgra(64, 40, PixelFormat::Bgra8Straight, [10, 80, 200, 255]).unwrap();
    let gif_bytes = encode_frames_to_gif89a(&[f1.clone(), f1], 10, 0, false).unwrap();
    std::fs::write(&sample_gif, &gif_bytes).unwrap();

    let job_file = dir.join("probe_job.json");
    let out_json = dir.join("probe_result.json");
    let req = MediaProbeRequest {
        input_path: sample_gif.to_string_lossy().into_owned(),
        output_path: out_json.to_string_lossy().into_owned(),
        max_frames: 4,
        max_thumb_width: 320,
    };
    std::fs::write(&job_file, serde_json::to_string(&req).unwrap()).unwrap();

    let ctx = build_worker_context(WorkerCliArgs {
        mode: WorkerMode::MediaProbe,
        pipe_name: None,
        parent_pid: None,
        job_file: Some(job_file),
        cancel_event_name: None,
        idle_seconds: None,
        trace_id: None,
    });
    let dispatcher = build_default_dispatcher();
    assert_eq!(dispatcher.dispatch(&ctx).unwrap(), 0);

    let result: MediaProbeResult =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert!(result.ok);
    assert_eq!(result.width, 64);
    assert_eq!(result.height, 40);
    assert_eq!(result.container_format, "gif");
    assert_eq!(result.video_codec, "gif");
    assert!(result.duration_sec >= 0.19);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ocr_and_inpaint_extension_slots_are_extensible_via_worker_handler_trait() {
    let mut dispatcher = build_default_dispatcher();
    assert!(dispatcher.has_handler(WorkerMode::Ocr));
    assert!(dispatcher.has_handler(WorkerMode::Inpaint));
    assert_eq!(dispatcher.handler_name(WorkerMode::Ocr), Some("t3k_ocr_worker"));
    assert_eq!(
        dispatcher.handler_name(WorkerMode::Inpaint),
        Some("t3k_inpaint_worker")
    );

    let ocr_ctx = build_worker_context(WorkerCliArgs {
        mode: WorkerMode::Ocr,
        pipe_name: None,
        parent_pid: None,
        job_file: None,
        cancel_event_name: None,
        idle_seconds: None,
        trace_id: None,
    });
    assert_eq!(
        dispatcher.dispatch(&ocr_ctx),
        Err(WorkerError::MissingRequiredArg("--pipe or --job"))
    );

    // 验证空槽位占位实现返回 HandlerNotInstalled
    dispatcher.register(OcrWorkerSlot);
    assert_eq!(
        dispatcher.dispatch(&ocr_ctx),
        Err(WorkerError::HandlerNotInstalled(WorkerMode::Ocr))
    );

    // 注入自定义强类型 OCR 扩展处理器，验证 OCP 零侵入热替换
    struct CustomOcrHandler;
    impl WorkerHandler for CustomOcrHandler {
        fn mode(&self) -> WorkerMode {
            WorkerMode::Ocr
        }
        fn name(&self) -> &'static str {
            "custom_t3k_ocr_handler"
        }
        fn run(&self, _ctx: &WorkerContext) -> Result<i32, WorkerError> {
            Ok(42)
        }
    }
    dispatcher.register(CustomOcrHandler);
    assert_eq!(dispatcher.handler_name(WorkerMode::Ocr), Some("custom_t3k_ocr_handler"));
    assert_eq!(dispatcher.dispatch(&ocr_ctx), Ok(42));
}

#[test]
fn real_isolated_pipe_t3or_v4_ocr_worker_ping_recognize_and_shutdown() {
    use std::io::Write;
    use t3k_ocr::{
        RecognizeMeta, RequestHeader, WorkerCommand, generate_qr_code_image,
        read_ocr_results_with_stages, write_recognize_meta, write_request_header,
    };

    let ns = RuntimeNamespace::from_lookup(|_| None);
    let endpoints = IsolatedWorkerEndpoints::for_current_session(&ns, "ocr_e2e").unwrap();
    let mut server =
        IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl).unwrap();

    let pipe_name = endpoints.pipe_name.clone();
    let worker = thread::spawn(move || {
        let ctx = build_worker_context(WorkerCliArgs {
            mode: WorkerMode::Ocr,
            pipe_name: Some(pipe_name),
            parent_pid: None,
            job_file: None,
            cancel_event_name: None,
            idle_seconds: Some(30),
            trace_id: Some("trace-ocr-e2e".to_string()),
        });
        build_default_dispatcher().dispatch(&ctx)
    });

    server.accept().unwrap();

    // 1. Ping 握手
    write_request_header(&mut server, RequestHeader::new(WorkerCommand::Ping)).unwrap();
    server.flush().unwrap();
    let (ping_resp, _) = read_ocr_results_with_stages(&mut server, |_| {}).unwrap();
    assert!(!ping_resp.active_tier.is_empty());

    // 2. 生成纯 Rust QR 二维码并经 T3OR v4 发送 Recognize 验证端到端解码回传
    let qr_img = generate_qr_code_image("https://tools3000.local/rust-e2e", 220).unwrap();
    write_request_header(&mut server, RequestHeader::new(WorkerCommand::Recognize)).unwrap();
    write_recognize_meta(
        &mut server,
        RecognizeMeta {
            width: qr_img.width as i32,
            height: qr_img.height as i32,
            channels: qr_img.format.channels() as i32,
            step_bytes: (qr_img.width as usize * qr_img.format.channels()) as i32,
            image_bytes: qr_img.data.len() as u64,
        },
    )
    .unwrap();
    server.write_all(&qr_img.data).unwrap();
    server.flush().unwrap();

    let (rec_resp, _) = read_ocr_results_with_stages(&mut server, |_| {}).unwrap();
    assert!(
        rec_resp
            .lines
            .iter()
            .any(|l| l.text.contains("https://tools3000.local/rust-e2e")),
        "expected QR text in T3OR v4 response, got: {:?}",
        rec_resp.lines
    );

    // 3. Shutdown 优雅退出
    write_request_header(&mut server, RequestHeader::new(WorkerCommand::Shutdown)).unwrap();
    server.flush().unwrap();
    drop(server);
    assert_eq!(worker.join().unwrap().unwrap(), 0);
}

#[test]
fn real_inpaint_worker_repairs_masked_png_atomically() {
    use t3k_capture_markup::{decode_png_bytes_to_bgra, encode_image_png_bytes};

    let dir = unique_temp_dir("inpaint_e2e");
    let input_path = dir.join("input.png");
    let mask_path = dir.join("mask.png");
    let output_path = dir.join("repaired.png");
    let job_path = dir.join("inpaint_job.json");

    // 构造 64x48 纯色蓝底图并在中心 (26..38, 18..30) 涂黑污点
    let mut input =
        ImageBuf::filled_bgra(64, 48, PixelFormat::Bgra8Straight, [200, 140, 80, 255]).unwrap();
    let mut mask =
        ImageBuf::filled_bgra(64, 48, PixelFormat::Bgra8Straight, [0, 0, 0, 255]).unwrap();
    for y in 18..30 {
        let in_row = input.row_mut(y);
        let mk_row = mask.row_mut(y);
        for x in 26..38 {
            let o = (x as usize) * 4;
            in_row[o..o + 4].copy_from_slice(&[0, 0, 0, 255]);
            mk_row[o..o + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }

    std::fs::write(
        &input_path,
        encode_image_png_bytes(&input, png::Compression::Fast).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &mask_path,
        encode_image_png_bytes(&mask, png::Compression::Fast).unwrap(),
    )
    .unwrap();

    let contract = InpaintJobContract {
        input_image_path: input_path.to_string_lossy().into_owned(),
        mask_image_path: mask_path.to_string_lossy().into_owned(),
        output_image_path: output_path.to_string_lossy().into_owned(),
        trace_id: "trace-inpaint-e2e".to_string(),
    };
    std::fs::write(&job_path, serde_json::to_string(&contract).unwrap()).unwrap();

    let ctx = build_worker_context(WorkerCliArgs {
        mode: WorkerMode::Inpaint,
        pipe_name: None,
        parent_pid: None,
        job_file: Some(job_path),
        cancel_event_name: None,
        idle_seconds: None,
        trace_id: Some("trace-inpaint-e2e".to_string()),
    });
    assert_eq!(build_default_dispatcher().dispatch(&ctx).unwrap(), 0);

    let out_bytes = std::fs::read(&output_path).unwrap();
    let repaired = decode_png_bytes_to_bgra(&out_bytes).unwrap();
    let center_row = repaired.row(24);
    let o = 32 * 4;
    assert!((center_row[o] as i32 - 200).abs() <= 10);
    assert!((center_row[o + 1] as i32 - 140).abs() <= 10);
    assert!((center_row[o + 2] as i32 - 80).abs() <= 10);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parent_process_watchdog_detects_process_exit_within_milliseconds() {
    // 使用系统自带短命 cmd.exe（严禁启停任何 Tools3000*.exe）验证父进程退出内核看门狗
    let mut child = Command::new("cmd.exe")
        .args(["/C", "exit", "0"])
        .spawn()
        .expect("spawn short-lived cmd.exe");
    let pid = child.id();

    let triggered = Arc::new(AtomicBool::new(false));
    let t_clone = Arc::clone(&triggered);
    let mut wd = ParentProcessWatchdog::start(
        pid,
        WatchdogExitPolicy::CallbackOnly,
        Some(Arc::new(move || {
            t_clone.store(true, Ordering::SeqCst);
        })),
    );

    let _ = child.wait();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !triggered.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(triggered.load(Ordering::Acquire));
    assert!(wd.has_parent_died());
    wd.stop();
}

#[test]
fn media_probe_parses_synthetic_mp4_hevc_boxes() {
    fn make_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(size as usize);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(fourcc);
        out.extend_from_slice(payload);
        out
    }

    let ftyp = make_box(b"ftyp", b"isom\x00\x00\x02\x00isommp41");

    // mvhd v0: timescale=1000, duration=5500 -> 5.5s
    let mut mvhd_payload = vec![0u8; 24];
    mvhd_payload[12..16].copy_from_slice(&1000u32.to_be_bytes());
    mvhd_payload[16..20].copy_from_slice(&5500u32.to_be_bytes());
    let mvhd = make_box(b"mvhd", &mvhd_payload);

    // tkhd v0: width=1920<<16 at offset 76, height=1080<<16 at offset 80
    let mut tkhd_payload = vec![0u8; 84];
    tkhd_payload[76..80].copy_from_slice(&(1920u32 << 16).to_be_bytes());
    tkhd_payload[80..84].copy_from_slice(&(1080u32 << 16).to_be_bytes());
    let tkhd = make_box(b"tkhd", &tkhd_payload);
    let hvc1_marker = make_box(b"hvc1", &[0u8; 8]);
    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd);
    trak_body.extend_from_slice(&hvc1_marker);
    let trak = make_box(b"trak", &trak_body);

    let mut moov_body = Vec::new();
    moov_body.extend_from_slice(&mvhd);
    moov_body.extend_from_slice(&trak);
    let moov = make_box(b"moov", &moov_body);

    let mut mp4 = Vec::new();
    mp4.extend_from_slice(&ftyp);
    mp4.extend_from_slice(&moov);

    let dir = unique_temp_dir("mp4_probe");
    let mp4_path = dir.join("synthetic.mp4");
    std::fs::write(&mp4_path, &mp4).unwrap();

    let res = probe_media_file_metadata(&mp4_path);
    assert!(res.ok);
    assert_eq!(res.container_format, "mp4");
    assert_eq!(res.video_codec, "hevc");
    assert_eq!(res.width, 1920);
    assert_eq!(res.height, 1080);
    assert!((res.duration_sec - 5.5).abs() < 0.05);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_pipe_and_shm_t3re_v1_streams_video_and_audio_chunks_end_to_end() {
    use std::sync::Mutex;
    use t3k_capture_record::{RecAudioChunkWire, RecVideoFrameWire};

    #[derive(Default)]
    struct CountingStats {
        video_frames: u64,
        reused_frames: u64,
        audio_chunks: u64,
        audio_samples: u64,
        finalized: bool,
    }
    struct CountingBackend {
        stats: Arc<Mutex<CountingStats>>,
    }
    impl RecordEncoderBackend for CountingBackend {
        fn encode_video_frame(
            &mut self,
            _shm_pixels: &[u8],
            frame: &RecVideoFrameWire,
        ) -> Result<(), String> {
            let mut g = self.stats.lock().unwrap();
            g.video_frames += 1;
            if frame.reuse_previous_frame != 0 {
                g.reused_frames += 1;
            }
            Ok(())
        }
        fn encode_audio_chunk(
            &mut self,
            interleaved_f32_pcm: &[f32],
            chunk: &RecAudioChunkWire,
        ) -> Result<(), String> {
            assert_eq!(
                interleaved_f32_pcm.len(),
                (chunk.nb_samples * chunk.channels) as usize
            );
            let mut g = self.stats.lock().unwrap();
            g.audio_chunks += 1;
            g.audio_samples += chunk.nb_samples as u64;
            Ok(())
        }
        fn finalize(&mut self) -> Result<bool, String> {
            self.stats.lock().unwrap().finalized = true;
            Ok(true)
        }
        fn abort(&mut self) {}
    }
    struct CountingFactory {
        stats: Arc<Mutex<CountingStats>>,
    }
    impl RecordEncoderFactory for CountingFactory {
        fn create_session(
            &self,
            _params: &RecordInitParams,
            on_probe_codec: &mut dyn FnMut(&str),
        ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String> {
            on_probe_codec("h264_d3d11_mf");
            on_probe_codec("");
            Ok((
                Box::new(CountingBackend {
                    stats: Arc::clone(&self.stats),
                }),
                RecordInitOutcome {
                    encoder_name: "h264_d3d11_mf".to_string(),
                    hardware_encoder: true,
                    audio_enabled: true,
                    audio_encoder_name: "mf_aac".to_string(),
                    audio_frame_samples: 1024,
                },
            ))
        }
    }

    let ns = RuntimeNamespace::from_lookup(|_| None);
    let endpoints = IsolatedWorkerEndpoints::for_current_session(&ns, "rec_av").unwrap();
    let (slot_bytes, _) = compute_shm_layout_with_probe_slot(32, 32).unwrap();
    let server_pipe = IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl).unwrap();
    let host_shm = SharedFrameRegion::create(&endpoints.shm_name, &endpoints.sddl, slot_bytes).unwrap();

    let stats = Arc::new(Mutex::new(CountingStats::default()));
    let worker_stats = Arc::clone(&stats);
    let worker_pipe = endpoints.pipe_name.clone();
    let worker = thread::spawn(move || {
        let ctx = build_worker_context(WorkerCliArgs {
            mode: WorkerMode::RecordEncode,
            pipe_name: Some(worker_pipe),
            parent_pid: None,
            job_file: None,
            cancel_event_name: None,
            idle_seconds: None,
            trace_id: Some("trace-av-1".to_string()),
        });
        RecordEncodeHandler::new(Arc::new(CountingFactory {
            stats: worker_stats,
        }))
        .run(&ctx)
    });

    server_pipe.accept().unwrap();
    let mut client = RecordEncodeHostClient::new(server_pipe, host_shm);
    let init = RecInitWire {
        format: RecordFormat::Mp4H264.to_wire_i32(),
        width: 32,
        height: 32,
        fps: 30,
        bitrate_mbps: 8,
        enable_audio: 1,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        frame_slot_bytes: slot_bytes as u64,
        encoder_mode: RecordEncoderMode::Auto.to_wire_i32(),
        reserved: 0,
    };
    let (reply, enc, aenc) = client
        .init(&init, &endpoints.shm_name, "av.mp4", "trace-av-1", "")
        .unwrap();
    assert_eq!(reply.ok, 1);
    assert_eq!(reply.hardware_encoder, 1);
    assert_eq!(reply.audio_enabled, 1);
    assert_eq!(enc, "h264_d3d11_mf");
    assert_eq!(aenc, "mf_aac");

    let px = vec![0x55u8; 32 * 32 * 4];
    assert!(
        client
            .send_video_frame(&px, 32, 32, 32 * 4, RecWirePixelFormat::Bgra32, 0, true)
            .unwrap()
    );
    assert!(client.send_repeated_video_frame(1, false).unwrap());

    let pcm = vec![0.125f32; 1024 * 2];
    assert!(client.send_audio_chunk(&pcm, 1024, 2, 0).unwrap());
    assert!(client.send_audio_chunk(&pcm, 1024, 2, 1024).unwrap());

    let (fin_ok, close_ok) = client.finalize().unwrap();
    assert!(fin_ok && close_ok);
    drop(client);
    assert_eq!(worker.join().unwrap().unwrap(), 0);

    let g = stats.lock().unwrap();
    assert_eq!(g.video_frames, 2);
    assert_eq!(g.reused_frames, 1);
    assert_eq!(g.audio_chunks, 2);
    assert_eq!(g.audio_samples, 2048);
    assert!(g.finalized);
}
