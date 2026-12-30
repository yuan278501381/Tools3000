//! 演播室原生 WASAPI `eRender` 音轨同步播放器 (`StudioAudioPlayer`)。
//!
//! 特性：
//! 1. **按需轻量化**：仅当有效 PCM 音频流打开时才启动事件驱动后台渲染线程；空流 0 线程 0 句柄；
//! 2. **纯原生 WASAPI 事件驱动渲染**：`IMMDeviceEnumerator` -> `IAudioClient` (`AUDCLNT_STREAMFLAGS_EVENTCALLBACK`)
//!    -> `IAudioRenderClient`，支持设备热插拔重连与无声卡/无头环境优雅降级；
//! 3. **磁性时间轴同步 (`sync_playback`)**：支持播放/暂停、Seek、倍速 (`0.5x..4.0x`) 线性重采样与
//!    声画漂移自动校准 (`> 160ms` 自动重对齐)；
//! 4. **确定性退场 (`close()`)**：唤醒并 `join()` 后台渲染线程，彻底释放全部 COM/WASAPI 句柄。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use t3k_logging::t3k_warn;

use crate::wasapi_capture::{WasapiSampleKind, classify_wave_format_fields};

const DEFAULT_STUDIO_AUDIO_VOLUME: f32 = 0.90;
const DRIFT_RESYNC_THRESHOLD_SEC: f64 = 0.16;
const SPEED_CHANGE_THRESHOLD: f32 = 0.02;
const MIN_PLAYBACK_SPEED: f32 = 0.5;
const MAX_PLAYBACK_SPEED: f32 = 4.0;
/// 80 ms 共享模式事件回调缓冲。
const RENDER_BUFFER_DURATION_HNS: i64 = 800_000;

/// 纯算法：校验并归一化 `sync_playback` 控制参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncDecision {
    pub playing: bool,
    pub target_sec: f64,
    pub speed: f32,
    pub should_seek: bool,
    pub should_wake: bool,
}

#[derive(Debug, Clone)]
struct PlaybackCtrlState {
    playing: bool,
    seek_pending: bool,
    seek_target_sec: f64,
    target_speed: f32,
    seek_generation: u64,
}

impl Default for PlaybackCtrlState {
    fn default() -> Self {
        Self {
            playing: false,
            seek_pending: false,
            seek_target_sec: 0.0,
            target_speed: 1.0,
            seek_generation: 0,
        }
    }
}

/// 纯函数：计算 `sync_playback` 状态迁移与是否需要 Seek。
pub fn evaluate_sync_transition(
    prev_playing: bool,
    prev_speed: f32,
    cur_audio_sec: f64,
    next_playing: bool,
    source_sec: f64,
    speed: f32,
    force_seek: bool,
) -> SyncDecision {
    let clamped_speed = if speed.is_finite() {
        speed.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
    } else {
        1.0
    };
    let clamped_sec = if source_sec.is_finite() {
        source_sec.max(0.0)
    } else {
        0.0
    };
    let state_changed = prev_playing != next_playing;
    let speed_changed = (prev_speed - clamped_speed).abs() > SPEED_CHANGE_THRESHOLD;
    let drift_too_large = next_playing && (cur_audio_sec - clamped_sec).abs() > DRIFT_RESYNC_THRESHOLD_SEC;
    let resuming_from_pause = !prev_playing && next_playing;
    let should_seek = force_seek || resuming_from_pause || speed_changed || drift_too_large;
    let should_wake = should_seek || state_changed;
    SyncDecision {
        playing: next_playing,
        target_sec: clamped_sec,
        speed: clamped_speed,
        should_seek,
        should_wake,
    }
}

/// PCM 内存流数据源（支持流式追加与无锁倍速线性插值采样）。
#[derive(Debug, Clone)]
pub struct PcmStreamBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples_f32: Vec<f32>,
}

impl PcmStreamBuffer {
    pub fn total_source_frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples_f32.len() / (self.channels as usize)
        }
    }

    pub fn duration_sec(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            (self.total_source_frames() as f64) / (self.sample_rate as f64)
        }
    }

    /// 从 `src_frame_pos` 处按倍速 `speed` 渲染 `out_frames` 帧至交错 `f32` 目标缓冲（目标采样率 `out_rate`、声道 `out_channels`），
    /// 返回推进后的最新源帧浮点游标及实际渲染非静音输出帧数。
    pub fn render_resampled_frames(
        &self,
        mut src_frame_pos: f64,
        out_frames: usize,
        out_rate: u32,
        out_channels: u16,
        speed: f32,
        out_buf: &mut Vec<f32>,
    ) -> (f64, usize) {
        out_buf.clear();
        let total_src = self.total_source_frames();
        let in_ch = self.channels as usize;
        let out_ch = out_channels.max(1) as usize;
        out_buf.resize(out_frames * out_ch, 0.0);

        if total_src == 0 || in_ch == 0 || out_frames == 0 || out_rate == 0 || self.sample_rate == 0 {
            return (src_frame_pos, 0);
        }

        let step = ((self.sample_rate as f64) * (speed as f64)) / (out_rate as f64);
        let mut rendered = 0usize;

        for frame_idx in 0..out_frames {
            if src_frame_pos < 0.0 {
                src_frame_pos = 0.0;
            }
            let i0 = src_frame_pos.floor() as usize;
            if i0 >= total_src {
                break;
            }
            let i1 = (i0 + 1).min(total_src - 1);
            let frac = (src_frame_pos - (i0 as f64)) as f32;

            let dst_off = frame_idx * out_ch;
            for c in 0..out_ch {
                let src_c = if in_ch == 1 { 0 } else { c.min(in_ch - 1) };
                let s0 = self.samples_f32[i0 * in_ch + src_c];
                let s1 = self.samples_f32[i1 * in_ch + src_c];
                let sample = s0 + (s1 - s0) * frac;
                out_buf[dst_off + c] = if sample.is_finite() {
                    sample.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
            }

            src_frame_pos += step;
            rendered += 1;
        }

        (src_frame_pos, rendered)
    }
}

struct SharedPlayerState {
    has_audio: AtomicBool,
    muted: AtomicBool,
    volume_bits: AtomicU32,
    audio_clock_bits: AtomicU64,
    stop_requested: AtomicBool,
    degraded_no_device: AtomicBool,
    ctrl: Mutex<PlaybackCtrlState>,
    ctrl_cv: Condvar,
    stream: Mutex<Option<PcmStreamBuffer>>,
}

impl SharedPlayerState {
    fn new() -> Self {
        Self {
            has_audio: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume_bits: AtomicU32::new(DEFAULT_STUDIO_AUDIO_VOLUME.to_bits()),
            audio_clock_bits: AtomicU64::new(0.0f64.to_bits()),
            stop_requested: AtomicBool::new(false),
            degraded_no_device: AtomicBool::new(false),
            ctrl: Mutex::new(PlaybackCtrlState::default()),
            ctrl_cv: Condvar::new(),
            stream: Mutex::new(None),
        }
    }
}

#[cfg(windows)]
mod win_render {
    use std::ffi::c_void;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::Media::Audio::{
        AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioRenderClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole,
        eRender,
    };
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::core::GUID;

    use super::*;

    const KSDATAFORMAT_SUBTYPE_PCM_GUID: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;

    struct ScopedComMta {
        should_uninit: bool,
    }

    impl ScopedComMta {
        fn enter() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let should_uninit = hr == S_OK || hr == S_FALSE;
            let _ = RPC_E_CHANGED_MODE;
            Self { should_uninit }
        }
    }

    impl Drop for ScopedComMta {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct EventHandle(HANDLE);
    impl Drop for EventHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn classify_render_format(fmt: &WAVEFORMATEX) -> WasapiSampleKind {
        let ext_is_float = if fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE_TAG && fmt.cbSize >= 22 {
            let ext = unsafe { &*(fmt as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE) };
            let sub = unsafe { std::ptr::addr_of!(ext.SubFormat).read_unaligned() };
            if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                Some(true)
            } else if sub == KSDATAFORMAT_SUBTYPE_PCM_GUID {
                Some(false)
            } else {
                None
            }
        } else {
            None
        };
        classify_wave_format_fields(
            fmt.wFormatTag,
            fmt.wBitsPerSample,
            fmt.nChannels,
            fmt.nSamplesPerSec,
            ext_is_float,
        )
    }

    struct WasapiRenderEndpoint {
        client: Option<IAudioClient>,
        render_client: Option<IAudioRenderClient>,
        mix_format: *mut WAVEFORMATEX,
        event: Option<EventHandle>,
        sample_kind: WasapiSampleKind,
        buffer_frames: u32,
        sample_rate: u32,
        channels: u16,
        started: bool,
    }

    impl WasapiRenderEndpoint {
        fn new() -> Self {
            Self {
                client: None,
                render_client: None,
                mix_format: std::ptr::null_mut(),
                event: None,
                sample_kind: WasapiSampleKind::Unsupported,
                buffer_frames: 0,
                sample_rate: 48_000,
                channels: 2,
                started: false,
            }
        }

        fn release(&mut self) {
            if let Some(c) = self.client.as_ref()
                && self.started
            {
                unsafe {
                    let _ = c.Stop();
                }
            }
            self.started = false;
            self.render_client = None;
            self.client = None;
            self.event = None;
            if !self.mix_format.is_null() {
                unsafe { CoTaskMemFree(Some(self.mix_format.cast::<c_void>())) };
                self.mix_format = std::ptr::null_mut();
            }
            self.buffer_frames = 0;
            self.sample_kind = WasapiSampleKind::Unsupported;
        }

        fn init(&mut self) -> bool {
            self.release();
            let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
                (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
            else {
                return false;
            };
            let Ok(device): Result<IMMDevice, _> =
                (unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) })
            else {
                return false;
            };
            let Ok(client): Result<IAudioClient, _> = (unsafe { device.Activate(CLSCTX_ALL, None) })
            else {
                self.release();
                return false;
            };
            let Ok(fmt_ptr) = (unsafe { client.GetMixFormat() }) else {
                self.release();
                return false;
            };
            if fmt_ptr.is_null() {
                self.release();
                return false;
            }
            self.mix_format = fmt_ptr;

            let fmt_ref = unsafe { &*fmt_ptr };
            let kind = classify_render_format(fmt_ref);
            if !matches!(
                kind,
                WasapiSampleKind::Float32 | WasapiSampleKind::Int16 | WasapiSampleKind::Int32
            ) {
                self.release();
                return false;
            }
            self.sample_kind = kind;
            self.sample_rate = fmt_ref.nSamplesPerSec;
            self.channels = fmt_ref.nChannels;

            if unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    RENDER_BUFFER_DURATION_HNS,
                    0,
                    fmt_ptr,
                    None,
                )
            }
            .is_err()
            {
                self.release();
                return false;
            }

            let Ok(ev_handle) = (unsafe { CreateEventW(None, false, false, None) }) else {
                self.release();
                return false;
            };
            let ev = EventHandle(ev_handle);
            if unsafe { client.SetEventHandle(ev.0) }.is_err() {
                self.release();
                return false;
            }

            let Ok(buf_frames) = (unsafe { client.GetBufferSize() }) else {
                self.release();
                return false;
            };
            if buf_frames == 0 {
                self.release();
                return false;
            }
            let Ok(render_client): Result<IAudioRenderClient, _> = (unsafe { client.GetService() })
            else {
                self.release();
                return false;
            };

            self.buffer_frames = buf_frames;
            self.client = Some(client);
            self.render_client = Some(render_client);
            self.event = Some(ev);
            true
        }

        fn ensure_started(&mut self) {
            if let Some(c) = self.client.as_ref()
                && !self.started
                && unsafe { c.Start() }.is_ok()
            {
                self.started = true;
            }
        }

        fn ensure_stopped_and_reset(&mut self) {
            if let Some(c) = self.client.as_ref() {
                if self.started {
                    unsafe {
                        let _ = c.Stop();
                    }
                    self.started = false;
                }
                unsafe {
                    let _ = c.Reset();
                }
            }
        }
    }

    impl Drop for WasapiRenderEndpoint {
        fn drop(&mut self) {
            self.release();
        }
    }

    unsafe fn write_scaled_frames(
        dst: *mut u8,
        src_interleaved: &[f32],
        frames: usize,
        channels: usize,
        kind: WasapiSampleKind,
        gain: f32,
    ) {
        let total_samples = frames * channels;
        if gain <= 0.0001 {
            let bps = kind.bytes_per_sample().max(2);
            unsafe { std::ptr::write_bytes(dst, 0, total_samples * bps) };
            return;
        }
        match kind {
            WasapiSampleKind::Float32 => {
                let out = unsafe { std::slice::from_raw_parts_mut(dst.cast::<f32>(), total_samples) };
                for (d, &s) in out.iter_mut().zip(src_interleaved.iter().take(total_samples)) {
                    *d = (s * gain).clamp(-1.0, 1.0);
                }
            }
            WasapiSampleKind::Int16 => {
                let out = unsafe { std::slice::from_raw_parts_mut(dst.cast::<i16>(), total_samples) };
                for (d, &s) in out.iter_mut().zip(src_interleaved.iter().take(total_samples)) {
                    *d = ((s * gain).clamp(-1.0, 1.0) * 32767.0).round() as i16;
                }
            }
            WasapiSampleKind::Int32 => {
                let out = unsafe { std::slice::from_raw_parts_mut(dst.cast::<i32>(), total_samples) };
                for (d, &s) in out.iter_mut().zip(src_interleaved.iter().take(total_samples)) {
                    *d = (((s * gain).clamp(-1.0, 1.0) as f64) * 2_147_483_647.0).round() as i32;
                }
            }
            _ => {}
        }
    }

    pub(super) fn run_player_loop(shared: Arc<SharedPlayerState>) {
        let _com = ScopedComMta::enter();
        let mut endpoint = WasapiRenderEndpoint::new();
        let mut init_warned = false;
        let mut src_cursor_frames = 0.0f64;
        let mut render_scratch = Vec::new();
        let mut virtual_last_tick = Instant::now();

        while !shared.stop_requested.load(Ordering::Acquire) {
            let (playing_now, do_seek, seek_sec, speed_now) = {
                let mut guard = shared.ctrl.lock().unwrap_or_else(|e| e.into_inner());
                if !guard.playing
                    && !guard.seek_pending
                    && !shared.stop_requested.load(Ordering::Acquire)
                {
                    drop(guard);
                    endpoint.ensure_stopped_and_reset();
                    guard = shared.ctrl.lock().unwrap_or_else(|e| e.into_inner());
                    let (g, _) = shared
                        .ctrl_cv
                        .wait_timeout_while(guard, Duration::from_millis(40), |st| {
                            !shared.stop_requested.load(Ordering::Acquire)
                                && !st.playing
                                && !st.seek_pending
                        })
                        .unwrap_or_else(|e| e.into_inner());
                    guard = g;
                }
                if shared.stop_requested.load(Ordering::Acquire) {
                    break;
                }
                let do_seek = guard.seek_pending;
                let seek_sec = guard.seek_target_sec;
                guard.seek_pending = false;
                (guard.playing, do_seek, seek_sec, guard.target_speed)
            };

            if do_seek {
                let sr = shared
                    .stream
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .map_or(48_000, |s| s.sample_rate);
                src_cursor_frames = seek_sec.max(0.0) * (sr as f64);
                shared
                    .audio_clock_bits
                    .store(seek_sec.max(0.0).to_bits(), Ordering::Release);
                endpoint.ensure_stopped_and_reset();
                virtual_last_tick = Instant::now();
            }

            if !playing_now {
                endpoint.ensure_stopped_and_reset();
                virtual_last_tick = Instant::now();
                continue;
            }

            if endpoint.client.is_none() && !endpoint.init() {
                shared.degraded_no_device.store(true, Ordering::Release);
                if !init_warned {
                    t3k_warn!(
                        "StudioAudioPlayer: default WASAPI render endpoint unavailable, gracefully degrading to silent clock"
                    );
                    init_warned = true;
                }
                // 无声卡安全降级：按挂钟平滑推进源时钟，不阻塞 UI
                thread::sleep(Duration::from_millis(20));
                let dt = virtual_last_tick.elapsed().as_secs_f64();
                virtual_last_tick = Instant::now();
                if let Some(stream) = shared.stream.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let sr = stream.sample_rate.max(1) as f64;
                    src_cursor_frames = (src_cursor_frames + dt * (speed_now as f64) * sr)
                        .min(stream.total_source_frames() as f64);
                    shared
                        .audio_clock_bits
                        .store((src_cursor_frames / sr).to_bits(), Ordering::Release);
                }
                continue;
            }

            shared.degraded_no_device.store(false, Ordering::Release);
            let Some(client) = endpoint.client.as_ref() else {
                continue;
            };
            let padding = match unsafe { client.GetCurrentPadding() } {
                Ok(p) => p,
                Err(e) => {
                    let code = e.code();
                    if code == AUDCLNT_E_DEVICE_INVALIDATED
                        || code == AUDCLNT_E_RESOURCES_INVALIDATED
                    {
                        endpoint.release();
                    } else {
                        thread::sleep(Duration::from_millis(15));
                    }
                    continue;
                }
            };

            let avail_frames = endpoint.buffer_frames.saturating_sub(padding) as usize;
            if avail_frames > 0 {
                let mut stream_rate = 48_000u32;
                {
                    let stream_guard = shared.stream.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(stream) = stream_guard.as_ref() {
                        stream_rate = stream.sample_rate.max(1);
                        let (next_cursor, _) = stream.render_resampled_frames(
                            src_cursor_frames,
                            avail_frames,
                            endpoint.sample_rate,
                            endpoint.channels,
                            speed_now,
                            &mut render_scratch,
                        );
                        src_cursor_frames = next_cursor;
                    } else {
                        render_scratch.clear();
                        render_scratch.resize(avail_frames * (endpoint.channels as usize), 0.0);
                    }
                }

                let Some(render_client) = endpoint.render_client.as_ref() else {
                    continue;
                };
                let dst_ptr = match unsafe { render_client.GetBuffer(avail_frames as u32) } {
                    Ok(p) => p,
                    Err(e) => {
                        let code = e.code();
                        if code == AUDCLNT_E_DEVICE_INVALIDATED
                            || code == AUDCLNT_E_RESOURCES_INVALIDATED
                        {
                            endpoint.release();
                        }
                        continue;
                    }
                };
                if !dst_ptr.is_null() {
                    let gain = if shared.muted.load(Ordering::Acquire) {
                        0.0
                    } else {
                        f32::from_bits(shared.volume_bits.load(Ordering::Acquire))
                    };
                    unsafe {
                        write_scaled_frames(
                            dst_ptr,
                            &render_scratch,
                            avail_frames,
                            endpoint.channels as usize,
                            endpoint.sample_kind,
                            gain,
                        );
                        let _ = render_client.ReleaseBuffer(avail_frames as u32, 0);
                    }
                    endpoint.ensure_started();

                    let queued_out_sec =
                        ((padding as usize + avail_frames) as f64) / (endpoint.sample_rate.max(1) as f64);
                    let cursor_sec = src_cursor_frames / (stream_rate as f64);
                    let audible_sec = (cursor_sec - queued_out_sec * (speed_now as f64)).max(0.0);
                    shared
                        .audio_clock_bits
                        .store(audible_sec.to_bits(), Ordering::Release);
                }
            }

            if let Some(ev) = endpoint.event.as_ref() {
                unsafe {
                    let _ = WaitForSingleObject(ev.0, 20);
                }
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        }

        endpoint.release();
    }
}

#[cfg(not(windows))]
mod win_render {
    use super::*;
    pub(super) fn run_player_loop(_shared: Arc<SharedPlayerState>) {}
}

/// 演播室 WASAPI 音频播放器。
pub struct StudioAudioPlayer {
    shared: Arc<SharedPlayerState>,
    worker: Option<JoinHandle<()>>,
}

impl Default for StudioAudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioAudioPlayer {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(SharedPlayerState::new()),
            worker: None,
        }
    }

    /// 打开内存 PCM 交错 `f32` 音频流并启动 WASAPI 后台播放线程（初始暂停态）。
    ///
    /// 若采样率/声道非法或样本为空，直接返回 `false`（0 线程 0 句柄）。
    pub fn open_pcm_stream(
        &mut self,
        sample_rate: u32,
        channels: u16,
        pcm_interleaved_f32: Vec<f32>,
    ) -> bool {
        self.close();
        if sample_rate == 0 || channels == 0 || pcm_interleaved_f32.is_empty() {
            return false;
        }
        let ch = channels as usize;
        let aligned_len = pcm_interleaved_f32.len() - (pcm_interleaved_f32.len() % ch);
        if aligned_len == 0 {
            return false;
        }
        let mut samples = pcm_interleaved_f32;
        samples.truncate(aligned_len);

        *self.shared.stream.lock().unwrap_or_else(|e| e.into_inner()) = Some(PcmStreamBuffer {
            sample_rate,
            channels,
            samples_f32: samples,
        });
        {
            let mut ctrl = self.shared.ctrl.lock().unwrap_or_else(|e| e.into_inner());
            ctrl.playing = false;
            ctrl.seek_pending = true;
            ctrl.seek_target_sec = 0.0;
            ctrl.target_speed = 1.0;
            ctrl.seek_generation = ctrl.seek_generation.saturating_add(1);
        }
        self.shared.stop_requested.store(false, Ordering::Release);
        self.shared
            .audio_clock_bits
            .store(0.0f64.to_bits(), Ordering::Release);
        self.shared.has_audio.store(true, Ordering::Release);

        let shared_bg = Arc::clone(&self.shared);
        match thread::Builder::new()
            .name("t3k-studio-audio-player".to_string())
            .spawn(move || win_render::run_player_loop(shared_bg))
        {
            Ok(h) => {
                self.worker = Some(h);
                true
            }
            Err(_) => {
                self.shared.has_audio.store(false, Ordering::Release);
                *self.shared.stream.lock().unwrap_or_else(|e| e.into_inner()) = None;
                false
            }
        }
    }

    /// 确定性停止后台线程并释放全部 WASAPI 句柄。
    pub fn close(&mut self) {
        self.shared.stop_requested.store(true, Ordering::Release);
        {
            let mut ctrl = self.shared.ctrl.lock().unwrap_or_else(|e| e.into_inner());
            ctrl.playing = false;
        }
        self.shared.ctrl_cv.notify_all();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.shared.has_audio.store(false, Ordering::Release);
        self.shared
            .audio_clock_bits
            .store(0.0f64.to_bits(), Ordering::Release);
        *self.shared.stream.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn has_audio(&self) -> bool {
        self.shared.has_audio.load(Ordering::Acquire)
    }

    pub fn is_degraded_without_device(&self) -> bool {
        self.shared.degraded_no_device.load(Ordering::Acquire)
    }

    /// 同步播放状态、源媒体秒数与倍速；漂移超过 160ms、恢复播放、倍速变化或 `force_seek` 时精准 Seek。
    pub fn sync_playback(&self, playing: bool, source_sec: f64, speed: f32, force_seek: bool) {
        if !self.has_audio() {
            return;
        }
        let cur_audio_sec = self.playback_source_sec();
        let need_wake = {
            let mut ctrl = self.shared.ctrl.lock().unwrap_or_else(|e| e.into_inner());
            let dec = evaluate_sync_transition(
                ctrl.playing,
                ctrl.target_speed,
                cur_audio_sec,
                playing,
                source_sec,
                speed,
                force_seek,
            );
            ctrl.playing = dec.playing;
            ctrl.target_speed = dec.speed;
            if dec.should_seek {
                ctrl.seek_target_sec = dec.target_sec;
                ctrl.seek_pending = true;
                ctrl.seek_generation = ctrl.seek_generation.saturating_add(1);
            }
            dec.should_wake
        };
        if need_wake {
            self.shared.ctrl_cv.notify_all();
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Release);
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Acquire)
    }

    pub fn set_volume(&self, volume01: f32) {
        let clamped = if volume01.is_finite() {
            volume01.clamp(0.0, 1.0)
        } else {
            DEFAULT_STUDIO_AUDIO_VOLUME
        };
        self.shared
            .volume_bits
            .store(clamped.to_bits(), Ordering::Release);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume_bits.load(Ordering::Acquire))
    }

    pub fn playback_source_sec(&self) -> f64 {
        f64::from_bits(self.shared.audio_clock_bits.load(Ordering::Acquire))
    }

    pub fn is_playing(&self) -> bool {
        self.shared
            .ctrl
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .playing
    }
}

impl Drop for StudioAudioPlayer {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_audio_player_rejects_empty_stream_with_zero_threads() {
        let mut player = StudioAudioPlayer::new();
        assert!(!player.open_pcm_stream(48_000, 2, Vec::new()));
        assert!(!player.has_audio());
        assert!(!player.open_pcm_stream(0, 2, vec![0.1, 0.2]));
        assert!(!player.open_pcm_stream(48_000, 0, vec![0.1, 0.2]));
        player.close();
    }

    #[test]
    fn studio_audio_player_state_machine_and_deterministic_close() {
        let mut player = StudioAudioPlayer::new();
        // 0.2 秒 48kHz 立体声 PCM
        let samples = vec![0.25f32; 48_000 * 2 / 5];
        assert!(player.open_pcm_stream(48_000, 2, samples));
        assert!(player.has_audio());
        assert!(!player.is_playing());

        player.set_volume(0.65);
        assert!((player.volume() - 0.65).abs() < 1e-6);
        player.set_muted(true);
        assert!(player.is_muted());
        player.set_muted(false);
        assert!(!player.is_muted());

        player.sync_playback(true, 0.05, 1.5, true);
        assert!(player.is_playing());
        thread::sleep(Duration::from_millis(25));

        player.sync_playback(false, 0.08, 1.5, false);
        assert!(!player.is_playing());

        player.close();
        assert!(!player.has_audio());
        assert_eq!(player.playback_source_sec(), 0.0);
    }

    #[test]
    fn evaluate_sync_transition_detects_drift_speed_and_resume() {
        // 暂停 -> 播放 自动触发 Seek 对齐
        let d1 = evaluate_sync_transition(false, 1.0, 0.0, true, 1.25, 1.0, false);
        assert!(d1.should_seek && d1.should_wake && d1.playing);
        assert!((d1.target_sec - 1.25).abs() < 1e-9);

        // 播放中微小漂移 (<160ms) 不重 Seek
        let d2 = evaluate_sync_transition(true, 1.0, 1.20, true, 1.25, 1.0, false);
        assert!(!d2.should_seek && !d2.should_wake);

        // 播放中大漂移 (>160ms) 自动重 Seek
        let d3 = evaluate_sync_transition(true, 1.0, 1.00, true, 1.50, 1.0, false);
        assert!(d3.should_seek && d3.should_wake);

        // 倍速夹紧 [0.5, 4.0]
        let d4 = evaluate_sync_transition(true, 1.0, 1.0, true, 1.0, 9.0, false);
        assert_eq!(d4.speed, 4.0);
        assert!(d4.should_seek);
    }

    #[test]
    fn pcm_stream_buffer_resamples_with_speed_multiplier() {
        let buf = PcmStreamBuffer {
            sample_rate: 48_000,
            channels: 1,
            samples_f32: (0..4800).map(|i| (i as f32) / 4800.0).collect(),
        };
        let mut out = Vec::new();
        // 2.0x 倍速输出 480 帧，应消费约 960 源帧
        let (next_pos, rendered) = buf.render_resampled_frames(0.0, 480, 48_000, 2, 2.0, &mut out);
        assert_eq!(rendered, 480);
        assert_eq!(out.len(), 960);
        assert!((next_pos - 960.0).abs() < 1e-4);
        assert!((out[0] - out[1]).abs() < 1e-6);
    }
}
