//! P1 录屏控制面、音画零点锁相、环境守卫与 `WorkerMode::RecordEncode` 单线程视频帧派发中枢 (`recording_inbound.rs`)。
//!
//! 从 `runtime_inbound/mod.rs` 拆出以严守 `STRICT_SPLIT_FILES <= 2200L`（目标 `mod.rs <= 2000L`），
//! 并根治以下全链路缺陷：
//! 1. **字段全面对齐**：`recording.startConfirm` 同步兼容 `captureSystemAudio`/`captureMicrophone`/`bitrate`/`countdownSec`
//!    与旧别名 `recordSysAudio`/`recordMic`/`bitrateMbps`/`countdownSeconds`；
//! 2. **倒计时零错位音画锁相**：`countdownSec > 0` 时以 `start_paused = true` 预热音频采集（0 音频包送编码器），
//!    收到 `recording.syncStart` 后调 `audio_bridge().reset_and_resume_for_sync_start()` 从 `pts = 0` 同步起推；
//! 3. **取消绝不新拉进程**：`WorkerMode::RecordEncode` 的 `"cancel"` 并入 `"stop" | "abort" | "finalize"` 走 `abort()`
//!    并 reap Worker，严禁误落 `dispatch_record_encode_pipe_worker`；
//! 4. **真实原子静音**：`"mutemic"` / `"unmutemic"` / `"mutesys"` / `"unmutesys"` 与 `recording.setAudio` 全部落地到
//!    `AudioBridge` -> `RecordSessionCoordinator` -> `WasapiAudioCapture` 实时原子静音；
//! 5. **消除每帧新建 OS 线程**：`video-frame` / `videoframe` 走常驻有界单线程工作队列 `RecordVideoFrameDispatcher`，
//!    每帧 0 OS 线程创建，且在 `finalize` 前自动排空在途帧；
//! 6. **桌面环境守卫与控制面补全**：全生命周期接入 `RecordingEnvironmentGuard`（隐藏桌面图标/任务栏/窗口置底）
//!    与 `recording.sendToBack` / `recording.openShortcuts`，并在停录/取消时 100% 幂等复位全部状态。

use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use serde_json::{Value, json};
use t3k_capture_record::{AudioCaptureOptions, RecordingEnvironmentGuard};
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::input_context_bits;
use t3k_ipc::{HostEnvelope, OutboundPriority, SharedMemoryMapping};
use t3k_logging::{flush_global_logger, t3k_info, t3k_warn};

use crate::audio_bridge::{
    AttachedRecordEncodeStream, RecordingMeterForwarder, build_record_encode_init_params,
    resolve_recording_audio_flags, resolve_recording_bool_flag, resolve_recording_countdown_sec,
    resolve_recording_str, send_record_encode_video_frame_rpc,
};
use crate::managed_registry::{ManagedChildRegistry, ResidentRole, WorkerMode};
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

use super::{accept_duplex_named_pipe, create_duplex_named_pipe_server};

/// 视频帧转发单线程工作队列有界深度（背压上限，防慢编码器无限堆积内存）。
const VIDEO_FRAME_QUEUE_CAPACITY: usize = 32;

struct ActiveRecordEncodeSession {
    worker_pid: u32,
    _shm: Option<SharedMemoryMapping>,
    stream: Option<AttachedRecordEncodeStream<std::fs::File>>,
}

static ACTIVE_RECORD_ENCODE_SESSION: OnceLock<Mutex<Option<ActiveRecordEncodeSession>>> =
    OnceLock::new();

fn active_record_encode_slot() -> &'static Mutex<Option<ActiveRecordEncodeSession>> {
    ACTIVE_RECORD_ENCODE_SESSION.get_or_init(|| Mutex::new(None))
}

static ACTIVE_RECORD_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);

#[cfg(not(test))]
fn recording_env_guard() -> &'static RecordingEnvironmentGuard {
    static GUARD: OnceLock<RecordingEnvironmentGuard> = OnceLock::new();
    GUARD.get_or_init(RecordingEnvironmentGuard::new)
}

#[cfg(test)]
fn recording_env_guard() -> &'static RecordingEnvironmentGuard {
    test_env_spy::guard()
}

// ── 常驻有界单线程视频帧转发工作队列（每帧 0 OS 线程创建） ────────────────────

enum VideoFrameRelayTask {
    Frame {
        reg: Arc<ManagedChildRegistry>,
        rpc_id: u64,
        target: String,
        method: String,
        trace_id: Option<String>,
        payload: Value,
    },
    Barrier(mpsc::Sender<()>),
}

struct RecordVideoFrameDispatcher {
    tx: Mutex<Option<SyncSender<VideoFrameRelayTask>>>,
    spawn_count: AtomicU64,
    frames_processed: AtomicU64,
}

impl RecordVideoFrameDispatcher {
    fn new() -> Self {
        Self {
            tx: Mutex::new(None),
            spawn_count: AtomicU64::new(0),
            frames_processed: AtomicU64::new(0),
        }
    }

    fn ensure_sender(&self) -> Result<SyncSender<VideoFrameRelayTask>, String> {
        let mut slot = self.tx.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(ref existing) = *slot {
            return Ok(existing.clone());
        }
        let (tx, rx) = mpsc::sync_channel::<VideoFrameRelayTask>(VIDEO_FRAME_QUEUE_CAPACITY);
        let processed_counter = &self.frames_processed as *const AtomicU64 as usize;
        thread::Builder::new()
            .name("t3k-rec-vf-relay".to_string())
            .spawn(move || {
                // SAFETY: `RecordVideoFrameDispatcher` 托管在进程级 `OnceLock` 中，具有 `'static` 生命周期。
                let counter = unsafe { &*(processed_counter as *const AtomicU64) };
                while let Ok(task) = rx.recv() {
                    match task {
                        VideoFrameRelayTask::Frame {
                            reg,
                            rpc_id,
                            target,
                            method,
                            trace_id,
                            payload,
                        } => {
                            let g = active_record_encode_slot()
                                .lock()
                                .unwrap_or_else(|p| p.into_inner());
                            let res = send_record_encode_video_frame_rpc(
                                g.as_ref().and_then(|s| s.stream.as_ref()),
                                &payload,
                            );
                            drop(g);
                            counter.fetch_add(1, Ordering::AcqRel);
                            if rpc_id != 0 {
                                let _ = reg.send_resident_envelope(
                                    ResidentRole::OverlayHost,
                                    &HostEnvelope {
                                        kind: "rpc_resp".to_string(),
                                        id: rpc_id,
                                        target,
                                        method,
                                        payload: res,
                                        trace_id,
                                    },
                                    OutboundPriority::ControlHigh,
                                );
                            }
                        }
                        VideoFrameRelayTask::Barrier(ack_tx) => {
                            let _ = ack_tx.send(());
                        }
                    }
                }
            })
            .map_err(|e| format!("spawn video frame relay thread failed: {e}"))?;
        self.spawn_count.fetch_add(1, Ordering::AcqRel);
        *slot = Some(tx.clone());
        Ok(tx)
    }

    fn enqueue_frame(
        &self,
        reg: Arc<ManagedChildRegistry>,
        rpc_id: u64,
        target: String,
        method: String,
        trace_id: Option<String>,
        payload: Value,
    ) {
        let tx = match self.ensure_sender() {
            Ok(tx) => tx,
            Err(err) => {
                if rpc_id != 0 {
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope {
                            kind: "rpc_resp".to_string(),
                            id: rpc_id,
                            target,
                            method,
                            payload: json!({
                                "success": false,
                                "mode": "record-encode",
                                "action": "video-frame",
                                "error": err,
                            }),
                            trace_id,
                        },
                        OutboundPriority::ControlHigh,
                    );
                }
                return;
            }
        };

        let task = VideoFrameRelayTask::Frame {
            reg: Arc::clone(&reg),
            rpc_id,
            target: target.clone(),
            method: method.clone(),
            trace_id: trace_id.clone(),
            payload,
        };
        match tx.try_send(task) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                if rpc_id != 0 {
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope {
                            kind: "rpc_resp".to_string(),
                            id: rpc_id,
                            target,
                            method,
                            payload: json!({
                                "success": false,
                                "dropped": true,
                                "mode": "record-encode",
                                "action": "video-frame",
                                "error": "video_frame_queue_backpressure",
                            }),
                            trace_id,
                        },
                        OutboundPriority::ControlHigh,
                    );
                }
            }
            Err(TrySendError::Disconnected(VideoFrameRelayTask::Frame {
                reg: r,
                rpc_id: id,
                target: t,
                method: m,
                trace_id: tr,
                payload: p,
            })) => {
                // 工作线程异常退出时允许自愈重建一次
                *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if let Ok(new_tx) = self.ensure_sender() {
                    let _ = new_tx.try_send(VideoFrameRelayTask::Frame {
                        reg: r,
                        rpc_id: id,
                        target: t,
                        method: m,
                        trace_id: tr,
                        payload: p,
                    });
                }
            }
            Err(TrySendError::Disconnected(VideoFrameRelayTask::Barrier(_))) => {}
        }
    }

    fn flush_pending(&self) {
        let tx_opt = self.tx.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(tx) = tx_opt {
            let (ack_tx, ack_rx) = mpsc::channel();
            if tx.send(VideoFrameRelayTask::Barrier(ack_tx)).is_ok() {
                let _ = ack_rx.recv_timeout(std::time::Duration::from_millis(1500));
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn spawn_count(&self) -> u64 {
        self.spawn_count.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn frames_processed(&self) -> u64 {
        self.frames_processed.load(Ordering::Acquire)
    }
}

fn video_frame_dispatcher() -> &'static RecordVideoFrameDispatcher {
    static INST: OnceLock<RecordVideoFrameDispatcher> = OnceLock::new();
    INST.get_or_init(RecordVideoFrameDispatcher::new)
}

#[cfg(test)]
pub(crate) fn video_frame_dispatcher_stats_for_test() -> (u64, u64) {
    let d = video_frame_dispatcher();
    (d.spawn_count(), d.frames_processed())
}

#[cfg(test)]
pub(crate) fn flush_video_frame_dispatcher_for_test() {
    video_frame_dispatcher().flush_pending();
}

/// 判断录屏域 `kind == "rpc"` 上行信封是否由 `recording_inbound` 接管。
pub(crate) fn is_recording_inbound_handled_rpc(env: &HostEnvelope) -> bool {
    if env.kind != "rpc" {
        return false;
    }
    let target = env.target.as_str();
    let method = env.method.as_str();
    matches!(
        method,
        "recording.keycastToggle"
            | "recording.syncStart"
            | "recording.sendToBack"
            | "recording.openShortcuts"
    ) || (target == "recording"
        && matches!(
            method,
            "keycastToggle" | "syncStart" | "sendToBack" | "openShortcuts"
        ))
}

fn reply_overlay_rpc_if_needed(coord: &P1RuntimeCoordinator, env: &HostEnvelope, payload: Value) {
    if env.id == 0 {
        return;
    }
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope {
            kind: "rpc_resp".to_string(),
            id: env.id,
            target: env.target.clone(),
            method: env.method.clone(),
            payload,
            trace_id: env.trace_id.clone(),
        },
        OutboundPriority::ControlHigh,
    );
}

#[cfg(windows)]
fn resolve_window_pid(hwnd_raw: isize) -> u32 {
    if hwnd_raw == 0 {
        return 0;
    }
    let mut pid = 0u32;
    let hwnd = windows::Win32::Foundation::HWND(hwnd_raw as *mut std::ffi::c_void);
    let _ = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid))
    };
    pid
}

#[cfg(not(windows))]
fn resolve_window_pid(_hwnd_raw: isize) -> u32 {
    0
}

fn extract_hwnd_from_payload(payload: &Value) -> isize {
    payload
        .get("hwnd")
        .or_else(|| payload.get("targetHwnd"))
        .or_else(|| payload.get("targetWindowHwnd"))
        .or_else(|| payload.get("windowHwnd"))
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_u64().map(|u| u as i64))
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
        })
        .unwrap_or(0) as isize
}

/// 幂等清理录制会话全部状态：
/// 1. 停止音频采集桥接；
/// 2. 还原桌面环境守卫（桌面图标/任务栏/置底窗口）；
/// 3. 复位 `input_context_bits::RECORDING` 与捕获浮层位；
/// 4. 复位全局热键 `set_recording_active(false)`；
/// 5. 复位 `CaptureRecordFeatureModule` 状态为 `RecordState::Idle`。
pub(crate) fn cleanup_recording_session_state(
    coord: &P1RuntimeCoordinator,
    trace_id: Option<&str>,
    payload: Value,
) {
    coord.audio_bridge().stop();
    recording_env_guard().restore_all();
    ACTIVE_RECORD_TARGET_HWND.store(0, Ordering::Release);
    coord.arbitrator().set_context_bit(
        input_context_bits::RECORDING
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::CAPTURE_FREEZE,
        false,
    );
    let _ = coord.hotkeys().set_recording_active(false);
    let _ = coord.bridge().dispatch_sync(RpcRequest {
        method: "captureRecord.stopSession".to_string(),
        trace_id: trace_id.unwrap_or_default().to_string(),
        payload,
    });
}

/// 统一分发 P3 `OverlayHost` 上行的 `recording.*` 事件与 RPC。
pub(crate) fn try_handle_recording_inbound(
    coord: &Arc<P1RuntimeCoordinator>,
    env: &HostEnvelope,
) -> bool {
    let target = env.target.as_str();
    let method = env.method.as_str();

    if method == "recording.startConfirm" || (target == "recording" && method == "startConfirm") {
        handle_recording_start_confirm(coord, env);
        return true;
    }

    if method == "recording.configPatch" || (target == "recording" && method == "configPatch") {
        let patch_obj = env
            .payload
            .get("patch")
            .and_then(Value::as_object)
            .or_else(|| env.payload.as_object());
        if let Some(map) = patch_obj {
            let cfg = coord.config_store();
            let mut applied = 0usize;
            for (k, v) in map {
                let key = k.trim();
                if key.is_empty()
                    || matches!(key, "traceId" | "requestId" | "source" | "patch" | "windowId")
                {
                    continue;
                }
                let ptr = if key.starts_with('/') {
                    key.to_string()
                } else {
                    format!("/recording/{key}")
                };
                if v.is_null() {
                    let _ = cfg.remove(&ptr);
                } else {
                    let _ = cfg.set_value(&ptr, v.clone());
                }
                applied += 1;
            }
            if applied > 0 {
                coord.flush_persisted_config_now();
                if coord.registry().resident_pid(ResidentRole::GpuiHost).is_some() {
                    let _ = coord.registry().send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &HostEnvelope::event("recording", "recording:configChanged", env.payload.clone()),
                        OutboundPriority::Normal,
                    );
                }
            }
        }
        reply_overlay_rpc_if_needed(coord, env, json!({ "success": true }));
        return true;
    }

    if method == "recording.syncStart" || (target == "recording" && method == "syncStart") {
        coord.audio_bridge().reset_and_resume_for_sync_start();
        recording_env_guard().keep_hidden_if_active();
        let session_id = env
            .payload
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("active_rec");
        t3k_info!(
            "录屏倒计时结束，音频零点锁相已启动 (pts=0): session={}",
            session_id
        );
        flush_global_logger();
        reply_overlay_rpc_if_needed(
            coord,
            env,
            json!({ "success": true, "synced": true, "sessionId": session_id }),
        );
        return true;
    }

    if method == "recording.encoderReady" || (target == "recording" && method == "encoderReady") {
        let session_id = env
            .payload
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("active_rec");
        t3k_info!(
            "RecordEncodeWorker: isolated encoder started: session={}",
            session_id
        );
        flush_global_logger();
        return true;
    }

    if matches!(
        method,
        "recording.stop" | "recording.stopped" | "recording.cancel" | "recording.cancelled"
    ) || (target == "recording"
        && matches!(method, "stop" | "stopped" | "cancel" | "cancelled"))
    {
        cleanup_recording_session_state(coord, env.trace_id.as_deref(), env.payload.clone());
        reply_overlay_rpc_if_needed(coord, env, json!({ "success": true, "stopped": true }));
        return true;
    }

    if method == "recording.pause" || (target == "recording" && method == "pause") {
        coord.audio_bridge().pause();
        let _ = coord.bridge().dispatch_sync(RpcRequest {
            method: "captureRecord.pauseSession".to_string(),
            trace_id: env.trace_id.clone().unwrap_or_default(),
            payload: env.payload.clone(),
        });
        return true;
    }

    if method == "recording.resume" || (target == "recording" && method == "resume") {
        coord.audio_bridge().resume();
        recording_env_guard().keep_hidden_if_active();
        let _ = coord.bridge().dispatch_sync(RpcRequest {
            method: "captureRecord.resumeSession".to_string(),
            trace_id: env.trace_id.clone().unwrap_or_default(),
            payload: env.payload.clone(),
        });
        return true;
    }

    if method == "recording.setAudio" || (target == "recording" && method == "setAudio") {
        if let (Some(sv), Some(mv)) = (
            env.payload.get("systemVolume").and_then(Value::as_f64),
            env.payload.get("microphoneVolume").and_then(Value::as_f64),
        ) {
            coord.audio_bridge().set_volumes(sv as f32, mv as f32);
        }
        if let Some(sm) = env
            .payload
            .get("systemMuted")
            .or_else(|| env.payload.get("sysMuted"))
            .and_then(Value::as_bool)
        {
            coord.audio_bridge().set_system_muted(sm);
        }
        if let Some(mm) = env
            .payload
            .get("microphoneMuted")
            .or_else(|| env.payload.get("micMuted"))
            .and_then(Value::as_bool)
        {
            coord.audio_bridge().set_microphone_muted(mm);
        }
        return true;
    }

    if method == "recording.sendToBack" || (target == "recording" && method == "sendToBack") {
        let mut hwnd = extract_hwnd_from_payload(&env.payload);
        if hwnd == 0 {
            hwnd = ACTIVE_RECORD_TARGET_HWND.load(Ordering::Acquire);
        }
        let background_opt = env
            .payload
            .get("background")
            .or_else(|| env.payload.get("sendToBack"))
            .and_then(Value::as_bool);
        let in_background = if hwnd != 0 {
            match background_opt {
                Some(bg) => recording_env_guard().set_window_background(hwnd, bg),
                None => recording_env_guard().toggle_background_window(hwnd),
            }
        } else {
            false
        };
        reply_overlay_rpc_if_needed(
            coord,
            env,
            json!({
                "success": hwnd != 0,
                "hwnd": hwnd as i64,
                "inBackground": in_background,
            }),
        );
        return true;
    }

    if method == "recording.openShortcuts" || (target == "recording" && method == "openShortcuts") {
        let now = monotonic_ms();
        let _ = coord.registry().ensure_resident(
            ResidentRole::GpuiHost,
            Some(Arc::clone(coord.bridge())),
            None,
            false,
            now,
        );
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
        let mut nav_payload = json!({
            "page": "capture",
            "navId": "capture",
            "subTab": "shortcuts",
            "scope": "record",
        });
        if let Some(src_obj) = env.payload.as_object()
            && let Some(dst_obj) = nav_payload.as_object_mut()
        {
            for (k, v) in src_obj {
                dst_obj.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        let dispatched = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd("settings", "navigate", nav_payload),
            OutboundPriority::ControlHigh,
        );
        reply_overlay_rpc_if_needed(
            coord,
            env,
            json!({ "success": true, "dispatched": dispatched, "page": "capture", "subTab": "shortcuts" }),
        );
        return true;
    }

    false
}

fn handle_recording_start_confirm(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) {
    coord.arbitrator().set_context_bit(
        input_context_bits::CAPTURE_OVERLAY | input_context_bits::CAPTURE_FREEZE,
        false,
    );
    coord
        .arbitrator()
        .set_context_bit(input_context_bits::RECORDING, true);
    let _ = coord.hotkeys().set_recording_active(true);
    crate::pin_ledger_bridge::sync_capture_modal_suspended_on_host_thread(coord, false);
    let _ = coord.bridge().dispatch_sync(RpcRequest {
        method: "captureRecord.startSession".to_string(),
        trace_id: env.trace_id.clone().unwrap_or_default(),
        payload: env.payload.clone(),
    });

    let rec_cfg = coord
        .config_store()
        .get_value("/recording")
        .unwrap_or_else(|| json!({}));
    let (sys_audio, mic_audio) = resolve_recording_audio_flags(&env.payload, &rec_cfg);
    let voice_enhance = resolve_recording_bool_flag(&env.payload, &rec_cfg, &["voiceEnhance"], true);
    let hide_desktop_icons =
        resolve_recording_bool_flag(&env.payload, &rec_cfg, &["hideDesktopIcons"], false);
    let hide_taskbar = resolve_recording_bool_flag(&env.payload, &rec_cfg, &["hideTaskbar"], false);
    let countdown_sec = resolve_recording_countdown_sec(&env.payload, &rec_cfg);

    let target_hwnd = extract_hwnd_from_payload(&env.payload);
    ACTIVE_RECORD_TARGET_HWND.store(target_hwnd, Ordering::Release);

    let target_app_audio_only = resolve_recording_bool_flag(
        &env.payload,
        &rec_cfg,
        &["targetAppAudioOnly"],
        false,
    );
    let mut target_pid = env
        .payload
        .get("targetProcessId")
        .or_else(|| env.payload.get("targetPid"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    if target_pid == 0 && target_app_audio_only && target_hwnd != 0 {
        target_pid = resolve_window_pid(target_hwnd);
    }

    recording_env_guard().apply_for_session(hide_desktop_icons, hide_taskbar);

    let sys_vol = env
        .payload
        .get("systemAudioVolume")
        .and_then(Value::as_f64)
        .map(|v| (v / 100.0) as f32)
        .or_else(|| {
            rec_cfg
                .get("systemAudioVolume")
                .and_then(Value::as_f64)
                .map(|v| (v / 100.0) as f32)
        })
        .or_else(|| {
            rec_cfg
                .get("systemVolume")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
        })
        .unwrap_or(1.0);
    let mic_vol = env
        .payload
        .get("microphoneVolume")
        .and_then(Value::as_f64)
        .map(|v| (v / 100.0) as f32)
        .or_else(|| {
            rec_cfg
                .get("microphoneVolume")
                .and_then(Value::as_f64)
                .map(|v| (v / 100.0) as f32)
        })
        .unwrap_or(1.0);
    let audio_opts = AudioCaptureOptions {
        system_audio: sys_audio,
        microphone: mic_audio,
        voice_enhance,
        system_device_id: resolve_recording_str(
            &env.payload,
            &rec_cfg,
            &["systemAudioDeviceId", "sysDeviceId"],
        )
        .unwrap_or("")
        .to_string(),
        microphone_device_id: resolve_recording_str(
            &env.payload,
            &rec_cfg,
            &["microphoneDeviceId", "micDeviceId"],
        )
        .unwrap_or("")
        .to_string(),
        system_volume: sys_vol,
        microphone_volume: mic_vol,
        target_process_id: target_pid,
        // 倒计时期间以暂停预热态启动，绝不向编码器推流，直至 P3 发出 recording.syncStart 锁相！
        start_paused: countdown_sec > 0,
    };

    if let (Some(read_p), Some(write_p)) = (
        env.payload
            .get("readPipeName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        env.payload
            .get("writePipeName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) && let (Ok(r), Ok(w)) = (
        std::fs::OpenOptions::new().read(true).open(read_p),
        std::fs::OpenOptions::new().write(true).open(write_p),
    ) {
        let _ = coord.audio_bridge().attach_record_encode_duplex(r, w, None);
    } else if let Some(pipe_path) = env
        .payload
        .get("pipeName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        && let Ok(stream) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe_path)
    {
        let _ = coord.audio_bridge().attach_record_encode_stream(stream, None);
    }

    let reg_meter = Arc::clone(coord.registry());
    let forwarder: RecordingMeterForwarder = Arc::new(move |meter| {
        let _ = reg_meter.send_resident_envelope(
            ResidentRole::OverlayHost,
            &meter.to_update_timer_envelope(),
            OutboundPriority::Normal,
        );
    });
    let session_id = env
        .payload
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("active_rec");
    let _ = coord
        .audio_bridge()
        .start_with_options(session_id, audio_opts, None, Some(forwarder));

    coord.compliance().record_audit(
        "recording.startConfirm",
        "Tools3000_Overlay.exe",
        "confirmed",
        "L0",
    );
    t3k_info!(
        "录制会话已确认: session={}, countdown={}s, sysAudio={}, mic={}, targetPid={}, hideIcons={}, hideTaskbar={}",
        session_id,
        countdown_sec,
        sys_audio,
        mic_audio,
        target_pid,
        hide_desktop_icons,
        hide_taskbar
    );
    flush_global_logger();
}

/// 处理 `overlay.delegateWorker("record-encode", action, params)` 全量控制与帧派发。
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_record_encode_worker_delegation(
    coord: &Arc<P1RuntimeCoordinator>,
    reg: Arc<ManagedChildRegistry>,
    rpc_id: u64,
    target: String,
    method: String,
    trace_id: Option<String>,
    action_str: &str,
    job_payload: Value,
) {
    let act_low = action_str.trim().to_ascii_lowercase();

    // 1. 停机/取消/收尾（严格将 "cancel" 并入停机分支，绝不允许落入新拉 Worker！）
    if matches!(act_low.as_str(), "stop" | "abort" | "cancel" | "finalize") {
        if act_low == "finalize" {
            // 先排空常驻视频帧队列，确保最后已入队帧先于 Finalize 写入管道
            video_frame_dispatcher().flush_pending();
        }
        coord.audio_bridge().stop();
        let active = active_record_encode_slot()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let mut worker_pid = None;
        let mut finalize_ok = act_low != "finalize";
        if let Some(ref sess) = active {
            worker_pid = Some(sess.worker_pid);
            if let Some(ref stream_handle) = sess.stream {
                if act_low == "finalize" {
                    finalize_ok = stream_handle.finalize().is_ok_and(|(fin, _)| fin);
                } else {
                    let _ = stream_handle.abort();
                }
            }
        }
        coord.audio_bridge().detach_record_encode_duplex();
        drop(active);
        if let Some(pid) = worker_pid {
            if act_low == "finalize" {
                let _ = coord.registry().wait_for_pid_exit(pid, 5000);
            } else {
                coord.registry().reap_pid(pid);
            }
        }
        cleanup_recording_session_state(coord, trace_id.as_deref(), job_payload);
        if rpc_id != 0 {
            let p = json!({
                "success": true,
                "mode": "record-encode",
                "action": act_low,
                "stopped": true,
                "cancelled": act_low == "cancel",
                "finalized": act_low == "finalize" && finalize_ok,
            });
            let _ = reg.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: rpc_id,
                    target,
                    method,
                    payload: p,
                    trace_id,
                },
                OutboundPriority::ControlHigh,
            );
        }
        return;
    }

    // 2. 实时暂停/恢复与双轨原子静音控制
    if matches!(
        act_low.as_str(),
        "pause" | "resume" | "mutemic" | "unmutemic" | "mutesys" | "unmutesys"
    ) {
        match act_low.as_str() {
            "pause" => coord.audio_bridge().pause(),
            "resume" => {
                coord.audio_bridge().resume();
                recording_env_guard().keep_hidden_if_active();
            }
            "mutemic" => coord.audio_bridge().set_microphone_muted(true),
            "unmutemic" => coord.audio_bridge().set_microphone_muted(false),
            "mutesys" => coord.audio_bridge().set_system_muted(true),
            "unmutesys" => coord.audio_bridge().set_system_muted(false),
            _ => {}
        }
        if rpc_id != 0 {
            let st = coord.audio_bridge().capture_status();
            let p = json!({
                "success": true,
                "mode": "record-encode",
                "action": act_low,
                "microphoneMuted": st.microphone_muted,
                "systemMuted": st.system_muted,
            });
            let _ = reg.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: rpc_id,
                    target,
                    method,
                    payload: p,
                    trace_id,
                },
                OutboundPriority::ControlHigh,
            );
        }
        return;
    }

    // 3. 视频帧转发：复用常驻有界单线程工作队列（每帧 0 新建 OS 线程）
    if matches!(act_low.as_str(), "video-frame" | "videoframe") {
        video_frame_dispatcher().enqueue_frame(reg, rpc_id, target, method, trace_id, job_payload);
        return;
    }

    // 4. 启动隔离编码 Worker（仅 "start" 等显式启动指令到达此处）
    let coord_rec = Arc::clone(coord);
    let _ = thread::Builder::new()
        .name(format!("t3k-p3-rec-{rpc_id}"))
        .spawn(move || {
            let result = dispatch_record_encode_pipe_worker(&coord_rec, &job_payload);
            if rpc_id != 0 {
                let _ = reg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope {
                        kind: "rpc_resp".to_string(),
                        id: rpc_id,
                        target,
                        method,
                        payload: result,
                        trace_id,
                    },
                    OutboundPriority::ControlHigh,
                );
            }
        });
}

fn dispatch_record_encode_pipe_worker(
    coord: &Arc<P1RuntimeCoordinator>,
    job_payload: &Value,
) -> Value {
    let bin_dir = crate::supervisor::resolve_host_bin_dir();
    let worker_exe = bin_dir.join(crate::constants::EXE_WORKER);
    let explicit_pipe = job_payload
        .get("pipeName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let ns_prefix = coord.namespace_prefix();
    let pipe_name = explicit_pipe
        .map(str::to_string)
        .unwrap_or_else(|| format!(r"\\.\pipe\{}_rec_encode_{}", ns_prefix, std::process::id()));

    if !worker_exe.is_file() {
        return json!({
            "success": false,
            "ranOutOfProcess": false,
            "workerAvailable": false,
            "mode": "record-encode",
            "pipeName": pipe_name,
            "error": "Tools3000_Worker.exe not present in bin directory",
        });
    }

    let rec_cfg = coord
        .config_store()
        .get_value("/recording")
        .unwrap_or_else(|| json!({}));
    let init_params =
        build_record_encode_init_params(ns_prefix, coord.data_dir(), &rec_cfg, job_payload);
    let shm_guard = SharedMemoryMapping::create_named_rw_exclusive(
        &init_params.shm_name,
        init_params.shm_total_bytes,
    )
    .ok();

    let sid = t3k_isolation::query_current_process_user_sid().unwrap_or_default();
    let sddl = if sid.is_empty() {
        String::new()
    } else {
        t3k_isolation::build_current_user_pipe_sddl(&sid, true)
    };
    let extra = vec![format!("--pipe={pipe_name}")];

    // 若目标命名管道尚不存在，由 P1 创建双工服务端供 Worker(--pipe=...) 连入，避免两端同时当客户端失败；
    // 若外部已预先创建服务端，则 P1 作为客户端连入并发送 RecCommand::Init 完成编码器初始化。
    match create_duplex_named_pipe_server(&pipe_name, &sddl) {
        Ok(raw_pipe) => {
            match coord
                .registry()
                .spawn_ephemeral_worker(WorkerMode::RecordEncode, &extra)
            {
                Ok(outcome) => match accept_duplex_named_pipe(raw_pipe) {
                    Ok(stream) => match coord
                        .audio_bridge()
                        .attach_record_encode_stream(stream, Some(init_params.as_duplex_init()))
                    {
                        Ok(attached) => {
                            *active_record_encode_slot()
                                .lock()
                                .unwrap_or_else(|p| p.into_inner()) =
                                Some(ActiveRecordEncodeSession {
                                    worker_pid: outcome.pid,
                                    _shm: shm_guard,
                                    stream: Some(attached),
                                });
                            json!({
                                "success": true,
                                "ranOutOfProcess": true,
                                "workerPid": outcome.pid,
                                "mode": "record-encode", "pipeName": pipe_name,
                                "shmName": init_params.shm_name, "frameSlotBytes": init_params.init_wire.frame_slot_bytes,
                                "width": init_params.init_wire.width, "height": init_params.init_wire.height,
                                "fps": init_params.init_wire.fps, "initSent": true,
                            })
                        }
                        Err(err) => {
                            t3k_warn!(
                                "RecordEncodeWorker Init 握手失败: pid={}, err={}",
                                outcome.pid,
                                err
                            );
                            json!({
                                "success": false,
                                "ranOutOfProcess": true,
                                "workerPid": outcome.pid,
                                "mode": "record-encode",
                                "pipeName": pipe_name,
                                "error": err,
                            })
                        }
                    },
                    Err(err) => json!({
                        "success": false,
                        "ranOutOfProcess": true,
                        "workerPid": outcome.pid,
                        "mode": "record-encode",
                        "pipeName": pipe_name,
                        "error": err,
                    }),
                },
                Err(err) => {
                    unsafe {
                        let _ = windows::Win32::Foundation::CloseHandle(raw_pipe);
                    }
                    json!({
                        "success": false,
                        "ranOutOfProcess": false,
                        "mode": "record-encode",
                        "pipeName": pipe_name,
                        "error": err,
                    })
                }
            }
        }
        Err(_) if explicit_pipe.is_some() => {
            match coord
                .registry()
                .spawn_ephemeral_worker(WorkerMode::RecordEncode, &extra)
            {
                Ok(outcome) => {
                    let mut attached_opt = None;
                    let mut attach_err = None;
                    if let Ok(stream) = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&pipe_name)
                    {
                        match coord
                            .audio_bridge()
                            .attach_record_encode_stream(stream, Some(init_params.as_duplex_init()))
                        {
                            Ok(attached) => attached_opt = Some(attached),
                            Err(e) => attach_err = Some(e),
                        }
                    }
                    if let Some(attached) = attached_opt {
                        *active_record_encode_slot()
                            .lock()
                            .unwrap_or_else(|p| p.into_inner()) = Some(ActiveRecordEncodeSession {
                            worker_pid: outcome.pid,
                            _shm: shm_guard,
                            stream: Some(attached),
                        });
                    }
                    json!({
                        "success": attach_err.is_none(),
                        "ranOutOfProcess": true,
                        "workerPid": outcome.pid,
                        "mode": "record-encode", "pipeName": pipe_name,
                        "shmName": init_params.shm_name, "frameSlotBytes": init_params.init_wire.frame_slot_bytes,
                        "width": init_params.init_wire.width, "height": init_params.init_wire.height,
                        "fps": init_params.init_wire.fps, "initSent": attach_err.is_none(),
                        "error": attach_err,
                    })
                }
                Err(err) => json!({
                    "success": false,
                    "ranOutOfProcess": false,
                    "mode": "record-encode",
                    "pipeName": pipe_name,
                    "error": err,
                }),
            }
        }
        Err(err) => json!({
            "success": false,
            "ranOutOfProcess": false,
            "mode": "record-encode",
            "pipeName": pipe_name,
            "error": err,
        }),
    }
}

#[cfg(test)]
pub(crate) mod test_env_spy {
    use std::sync::{Arc, Mutex, OnceLock};

    use t3k_capture_record::{
        EnvShowWindowCmd, EnvWindowZOrder, RecordingEnvOps, RecordingEnvironmentGuard,
    };

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum SpyEnvEvent {
        Show(isize, EnvShowWindowCmd, bool),
        ZOrder(isize, EnvWindowZOrder),
        Foreground(isize),
        AppBarSet(u32),
    }

    pub(crate) struct TestRecordingEnvSpy {
        pub(crate) events: Mutex<Vec<SpyEnvEvent>>,
        pub(crate) visible: Mutex<std::collections::HashMap<isize, bool>>,
        pub(crate) appbar: Mutex<u32>,
    }

    impl TestRecordingEnvSpy {
        fn new() -> Arc<Self> {
            let mut visible = std::collections::HashMap::new();
            visible.insert(9001, true);
            visible.insert(9002, true);
            Arc::new(Self {
                events: Mutex::new(Vec::new()),
                visible: Mutex::new(visible),
                appbar: Mutex::new(0),
            })
        }

        pub(crate) fn clear_events(&self) {
            self.events.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }

        pub(crate) fn snapshot_events(&self) -> Vec<SpyEnvEvent> {
            self.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }
    }

    impl RecordingEnvOps for TestRecordingEnvSpy {
        fn is_window(&self, hwnd: isize) -> bool {
            hwnd != 0
        }
        fn is_window_visible(&self, hwnd: isize) -> bool {
            self.visible
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&hwnd)
                .copied()
                .unwrap_or(false)
        }
        fn is_iconic(&self, _hwnd: isize) -> bool {
            false
        }
        fn collect_desktop_icon_views(&self) -> Vec<isize> {
            vec![9001]
        }
        fn collect_taskbar_windows(&self) -> Vec<isize> {
            vec![9002]
        }
        fn find_primary_taskbar(&self) -> Option<isize> {
            Some(9002)
        }
        fn get_taskbar_appbar_state(&self, _primary_tray: isize) -> u32 {
            *self.appbar.lock().unwrap_or_else(|e| e.into_inner())
        }
        fn set_taskbar_appbar_state(&self, _primary_tray: isize, state: u32) {
            *self.appbar.lock().unwrap_or_else(|e| e.into_inner()) = state;
            self.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(SpyEnvEvent::AppBarSet(state));
        }
        fn show_window(&self, hwnd: isize, cmd: EnvShowWindowCmd) {
            let mut v = self.visible.lock().unwrap_or_else(|e| e.into_inner());
            v.insert(hwnd, !matches!(cmd, EnvShowWindowCmd::Hide));
            self.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(SpyEnvEvent::Show(hwnd, cmd, false));
        }
        fn show_window_async(&self, hwnd: isize, cmd: EnvShowWindowCmd) {
            let mut v = self.visible.lock().unwrap_or_else(|e| e.into_inner());
            v.insert(hwnd, !matches!(cmd, EnvShowWindowCmd::Hide));
            self.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(SpyEnvEvent::Show(hwnd, cmd, true));
        }
        fn set_window_zorder(&self, hwnd: isize, zorder: EnvWindowZOrder) {
            self.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(SpyEnvEvent::ZOrder(hwnd, zorder));
        }
        fn set_foreground_window(&self, hwnd: isize) {
            self.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(SpyEnvEvent::Foreground(hwnd));
        }
        fn dwm_flush(&self) {}
    }

    pub(crate) fn spy() -> &'static Arc<TestRecordingEnvSpy> {
        static SPY: OnceLock<Arc<TestRecordingEnvSpy>> = OnceLock::new();
        SPY.get_or_init(TestRecordingEnvSpy::new)
    }

    pub(crate) fn guard() -> &'static RecordingEnvironmentGuard {
        static GUARD: OnceLock<RecordingEnvironmentGuard> = OnceLock::new();
        GUARD.get_or_init(|| {
            let concrete: Arc<TestRecordingEnvSpy> = Arc::clone(spy());
            let ops: Arc<dyn RecordingEnvOps> = concrete;
            RecordingEnvironmentGuard::with_ops(ops)
        })
    }
}
