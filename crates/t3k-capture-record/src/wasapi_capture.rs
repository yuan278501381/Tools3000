//! WASAPI 双路音频采集引擎 (`eRender` 环回 + `eCapture` 麦克风) 与设备枚举 (`#P1-T4`)。
//!
//! 特性：
//! 1. **零启动开销设备枚举 (`enumerate_audio_devices`)**：仅经 `IMMDeviceEnumerator` 读取 `PKEY_Device_FriendlyName`，
//!    不激活任何音频流、不触发声卡唤醒；
//! 2. **事件驱动双路 WASAPI 采集 (`WasapiAudioCapture`)**：
//!    - 系统环回使用 `AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK`；
//!    - 麦克风使用 `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`（`eConsole` 优先，回退 `eCommunications`）；
//! 3. **热插拔自愈与零漂移静音补帧**：捕获 `AUDCLNT_E_DEVICE_INVALIDATED` / `AUDCLNT_E_RESOURCES_INVALIDATED`
//!    后按指数退避 (`1, 2, 4, 8, 16, 30s`) 重连，重连或欠载期间按单调时钟精准填充静音帧以防音画漂移；
//! 4. **任意硬件 `mix_format` -> 48kHz 立体声 f32 线性重采样** + `DualTrackAudioMixer` 混音与电平统计。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_info, t3k_warn};

use crate::audio_dsp::DualTrackAudioMixer;
use crate::constants::VOICE_DEFAULT_SAMPLE_RATE;

/// 标准输出采样率（48 kHz）。
pub const WASAPI_OUTPUT_SAMPLE_RATE: u32 = VOICE_DEFAULT_SAMPLE_RATE;
/// 标准输出声道数（立体声）。
pub const WASAPI_OUTPUT_CHANNELS: usize = 2;
/// 10 ms 混音块帧数（480 帧 = 960 f32 样本）。
pub const WASAPI_MIX_BLOCK_FRAMES: usize = (WASAPI_OUTPUT_SAMPLE_RATE as usize) / 100;
/// 2 秒环形输出缓冲上限（样本数）。
const MAX_QUEUED_SAMPLES: usize = WASAPI_OUTPUT_SAMPLE_RATE as usize * WASAPI_OUTPUT_CHANNELS * 2;
/// 1 ms 防咔哒微斜坡帧数。
const ANTI_CLICK_FADE_FRAMES: usize = 48;
/// 20 ms 初始抖动吸收垫。
const PRIMING_SAMPLES: usize = WASAPI_MIX_BLOCK_FRAMES * WASAPI_OUTPUT_CHANNELS * 2;

const WAVE_FORMAT_PCM_TAG: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;

/// 音频采集设备信息（供 `recording.getCapabilities` 与前端设备列表消费）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub system_audio: bool,
    pub default_device: bool,
}

/// WASAPI 双路采集配置项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioCaptureOptions {
    pub system_audio: bool,
    pub microphone: bool,
    /// 仅针对麦克风通道的播客级人声增强；电脑系统音频 100% 原样直通。
    pub voice_enhance: bool,
    pub system_device_id: String,
    pub microphone_device_id: String,
    pub system_volume: f32,
    pub microphone_volume: f32,
    pub target_process_id: u32,
    /// 是否以暂停预热态启动（用于倒计时期间预热 WASAPI 驱动管道但绝不输出任何音频帧，
    /// 直至 `reset_and_resume_for_sync_start()` 触发零点锁相）。
    #[serde(default)]
    pub start_paused: bool,
}

impl Default for AudioCaptureOptions {
    fn default() -> Self {
        Self {
            system_audio: true,
            microphone: false,
            voice_enhance: true,
            system_device_id: String::new(),
            microphone_device_id: String::new(),
            system_volume: 1.0,
            microphone_volume: 1.0,
            target_process_id: 0,
            start_paused: false,
        }
    }
}

/// WASAPI 双路采集运行态与电平快照。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioCaptureStatus {
    pub system_audio_active: bool,
    pub process_loopback_active: bool,
    pub microphone_active: bool,
    pub dropped_frames: u64,
    pub discontinuities: u64,
    pub system_peak: f32,
    pub microphone_peak: f32,
    pub mixed_peak: f32,
    pub system_muted: bool,
    pub microphone_muted: bool,
    pub reconnect_attempts: u64,
    pub reconnect_successes: u64,
    pub error: String,
}

/// 硬件音频样本格式分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasapiSampleKind {
    Float32,
    Int16,
    Int32,
    Uint8,
    Unsupported,
}

impl WasapiSampleKind {
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::Float32 | Self::Int32 => 4,
            Self::Int16 => 2,
            Self::Uint8 => 1,
            Self::Unsupported => 0,
        }
    }
}

/// 有状态线性音频重采样器（任意采样率/声道/位深 -> 48kHz 立体声交错 `f32`）。
#[derive(Debug, Clone)]
pub struct LinearAudioResampler {
    in_rate: u32,
    in_channels: u16,
    out_rate: u32,
    kind: WasapiSampleKind,
    phase: f64,
    prev_frame: [f32; 2],
    has_prev: bool,
    mono_scratch: Vec<f32>,
}

impl LinearAudioResampler {
    pub fn new(in_rate: u32, in_channels: u16, kind: WasapiSampleKind, out_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(1),
            in_channels: in_channels.max(1),
            out_rate: out_rate.max(1),
            kind,
            phase: 0.0,
            prev_frame: [0.0, 0.0],
            has_prev: false,
            mono_scratch: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.prev_frame = [0.0, 0.0];
        self.has_prev = false;
    }

    /// 将原始 WASAPI 字节块解包并线性重采样为目标采样率立体声 `f32`，追加写入 `out`。
    /// 返回本次追加的输出立体声帧数。
    pub fn process_bytes(&mut self, raw: &[u8], frame_count: usize, out: &mut Vec<f32>) -> usize {
        if frame_count == 0 || self.kind == WasapiSampleKind::Unsupported {
            return 0;
        }
        let ch = self.in_channels as usize;
        let bps = self.kind.bytes_per_sample();
        let bytes_per_frame = ch.saturating_mul(bps);
        if bytes_per_frame == 0 {
            return 0;
        }
        let avail_frames = frame_count.min(raw.len() / bytes_per_frame);
        if avail_frames == 0 {
            return 0;
        }

        // 先解包为交错立体声 f32
        self.mono_scratch.clear();
        self.mono_scratch.reserve(avail_frames * 2);
        for f in 0..avail_frames {
            let base = f * bytes_per_frame;
            let (l, r) = match ch {
                1 => {
                    let s = decode_sample_f32(&raw[base..base + bps], self.kind);
                    (s, s)
                }
                2 => {
                    let l = decode_sample_f32(&raw[base..base + bps], self.kind);
                    let r = decode_sample_f32(&raw[base + bps..base + 2 * bps], self.kind);
                    (l, r)
                }
                _ => {
                    // 多声道优先取前左/前右，若存在环绕声道则做温和混入避免能量丢失
                    let fl = decode_sample_f32(&raw[base..base + bps], self.kind);
                    let fr = decode_sample_f32(&raw[base + bps..base + 2 * bps], self.kind);
                    let mut extra_l = 0.0f32;
                    let mut extra_r = 0.0f32;
                    for c_idx in 2..ch {
                        let off = base + c_idx * bps;
                        let v = decode_sample_f32(&raw[off..off + bps], self.kind) * 0.35;
                        if c_idx % 2 == 0 {
                            extra_l += v;
                        } else {
                            extra_r += v;
                        }
                    }
                    ((fl + extra_l).clamp(-1.0, 1.0), (fr + extra_r).clamp(-1.0, 1.0))
                }
            };
            self.mono_scratch.push(l);
            self.mono_scratch.push(r);
        }

        // 同采样率零插值直接拷贝
        if self.in_rate == self.out_rate {
            out.extend_from_slice(&self.mono_scratch);
            if let Some(&last_r) = self.mono_scratch.last()
                && self.mono_scratch.len() >= 2
            {
                self.prev_frame = [self.mono_scratch[self.mono_scratch.len() - 2], last_r];
                self.has_prev = true;
            }
            return avail_frames;
        }

        let step = (self.in_rate as f64) / (self.out_rate as f64);
        let mut produced_frames = 0usize;

        let read_stereo = |idx: isize, prev: [f32; 2], cur: &[f32]| -> [f32; 2] {
            if idx < 0 {
                prev
            } else {
                let u = (idx as usize).min(avail_frames - 1);
                [cur[u * 2], cur[u * 2 + 1]]
            }
        };

        if !self.has_prev {
            self.prev_frame = [self.mono_scratch[0], self.mono_scratch[1]];
            self.has_prev = true;
        }

        let max_pos = (avail_frames - 1) as f64;
        while self.phase <= max_pos {
            let i0 = self.phase.floor() as isize;
            let frac = (self.phase - (i0 as f64)) as f32;
            let s0 = read_stereo(i0, self.prev_frame, &self.mono_scratch);
            let s1 = read_stereo(i0 + 1, self.prev_frame, &self.mono_scratch);
            out.push(s0[0] + (s1[0] - s0[0]) * frac);
            out.push(s0[1] + (s1[1] - s0[1]) * frac);
            produced_frames += 1;
            self.phase += step;
        }

        self.phase -= avail_frames as f64;
        self.prev_frame = [
            self.mono_scratch[(avail_frames - 1) * 2],
            self.mono_scratch[(avail_frames - 1) * 2 + 1],
        ];
        produced_frames
    }
}

#[inline]
fn decode_sample_f32(bytes: &[u8], kind: WasapiSampleKind) -> f32 {
    match kind {
        WasapiSampleKind::Float32 => {
            let v = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
        }
        WasapiSampleKind::Int16 => {
            let v = i16::from_le_bytes([bytes[0], bytes[1]]);
            (v as f32) / 32768.0
        }
        WasapiSampleKind::Int32 => {
            let v = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            ((v as f64) / 2147483648.0) as f32
        }
        WasapiSampleKind::Uint8 => ((bytes[0] as f32) - 128.0) / 128.0,
        WasapiSampleKind::Unsupported => 0.0,
    }
}

/// 根据声卡硬件 `WAVEFORMATEX` 参数分类样本位深。
pub fn classify_wave_format_fields(
    format_tag: u16,
    bits_per_sample: u16,
    channels: u16,
    sample_rate: u32,
    extensible_is_float: Option<bool>,
) -> WasapiSampleKind {
    if channels == 0 || sample_rate == 0 {
        return WasapiSampleKind::Unsupported;
    }
    let effective_tag = if format_tag == WAVE_FORMAT_EXTENSIBLE_TAG {
        match extensible_is_float {
            Some(true) => WAVE_FORMAT_IEEE_FLOAT_TAG,
            Some(false) => WAVE_FORMAT_PCM_TAG,
            None => return WasapiSampleKind::Unsupported,
        }
    } else {
        format_tag
    };
    match (effective_tag, bits_per_sample) {
        (WAVE_FORMAT_IEEE_FLOAT_TAG, 32) => WasapiSampleKind::Float32,
        (WAVE_FORMAT_PCM_TAG, 16) => WasapiSampleKind::Int16,
        (WAVE_FORMAT_PCM_TAG, 32) => WasapiSampleKind::Int32,
        (WAVE_FORMAT_PCM_TAG, 8) => WasapiSampleKind::Uint8,
        _ => WasapiSampleKind::Unsupported,
    }
}

/// 计算交错 PCM 块的 RMS 均方根电平 `[0.0, 1.0]`。
pub fn compute_pcm_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for &s in samples {
        if s.is_finite() {
            let v = s as f64;
            sum_sq += v * v;
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        ((sum_sq / (count as f64)).sqrt() as f32).clamp(0.0, 1.0)
    }
}

// ── Win32 COM / WASAPI 端点枚举与双路采集实现 ────────────────────────────────

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;
    use std::sync::OnceLock;

    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{
        CloseHandle, E_FAIL, E_NOINTERFACE, E_POINTER, HANDLE, RPC_E_CHANGED_MODE, S_FALSE, S_OK,
        WAIT_OBJECT_0,
    };
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
        DEVICE_STATE_ACTIVE, EDataFlow, ERole, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Vtbl,
        IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture, eCommunications, eConsole, eRender,
    };
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
    use windows::Win32::System::Com::{
        BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc,
        CoTaskMemFree, CoUninitialize, IAgileObject, STGM_READ,
    };
    use windows::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        LoadLibraryW,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    };
    use windows::Win32::System::Variant::{VT_BLOB, VT_LPWSTR};
    use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCSTR, PCWSTR, PWSTR};

    use super::*;

    type FnActivateAudioInterfaceAsync = unsafe extern "system" fn(
        PCWSTR,
        *const GUID,
        *const PROPVARIANT,
        *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT;

    fn load_activate_audio_interface_async_fn() -> Option<FnActivateAudioInterfaceAsync> {
        static CACHED: OnceLock<Option<FnActivateAudioInterfaceAsync>> = OnceLock::new();
        *CACHED.get_or_init(|| {
            let wide: Vec<u16> = "mmdevapi.dll"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let hmod = unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) }
                .or_else(|_| unsafe {
                    LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                })
                .or_else(|_| unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) })
                .ok()?;
            let proc_addr = unsafe {
                GetProcAddress(hmod, PCSTR(c"ActivateAudioInterfaceAsync".as_ptr().cast()))
            }?;
            Some(unsafe {
                std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    FnActivateAudioInterfaceAsync,
                >(proc_addr)
            })
        })
    }

    pub(super) fn build_process_loopback_activation_params(
        target_pid: u32,
    ) -> AUDIOCLIENT_ACTIVATION_PARAMS {
        AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: target_pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        }
    }

    struct ProcessLoopbackOutcome {
        activate_hr: HRESULT,
        client: Option<IAudioClient>,
    }

    // SAFETY: `IAudioClient` 在 MTA COM 线程间可安全移交所有权，并受 `Mutex` 严格串行访问保护。
    unsafe impl Send for ProcessLoopbackOutcome {}

    struct ProcessLoopbackHandlerState {
        done_event: Option<SendHandle>,
        outcome: Mutex<ProcessLoopbackOutcome>,
    }

    impl ProcessLoopbackHandlerState {
        fn new() -> Arc<Self> {
            // 手动复位事件，确保在 wait 之前已触发也能立即返回。
            let done_event = unsafe { CreateEventW(None, true, false, None) }
                .ok()
                .map(SendHandle);
            Arc::new(Self {
                done_event,
                outcome: Mutex::new(ProcessLoopbackOutcome {
                    activate_hr: E_FAIL,
                    client: None,
                }),
            })
        }

        fn wait(&self, timeout_ms: u32) -> bool {
            let Some(ev) = self.done_event.as_ref() else {
                return false;
            };
            unsafe { WaitForSingleObject(ev.0, timeout_ms) == WAIT_OBJECT_0 }
        }

        fn take_result(&self) -> (HRESULT, Option<IAudioClient>) {
            let mut g = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
            (g.activate_hr, g.client.take())
        }
    }

    /// 零宏黑盒的标准 COM `IActivateAudioInterfaceCompletionHandler` + `IAgileObject` 实现。
    #[repr(C)]
    struct ProcessLoopbackHandlerCom {
        vtbl: *const IActivateAudioInterfaceCompletionHandler_Vtbl,
        ref_count: AtomicU32,
        state: Arc<ProcessLoopbackHandlerState>,
    }

    static PROCESS_LOOPBACK_HANDLER_VTBL: IActivateAudioInterfaceCompletionHandler_Vtbl =
        IActivateAudioInterfaceCompletionHandler_Vtbl {
            base__: IUnknown_Vtbl {
                QueryInterface: plh_query_interface,
                AddRef: plh_add_ref,
                Release: plh_release,
            },
            ActivateCompleted: plh_activate_completed,
        };

    unsafe extern "system" fn plh_query_interface(
        this: *mut c_void,
        iid: *const GUID,
        interface: *mut *mut c_void,
    ) -> HRESULT {
        if interface.is_null() {
            return E_POINTER;
        }
        unsafe { *interface = std::ptr::null_mut() };
        if this.is_null() || iid.is_null() {
            return E_NOINTERFACE;
        }
        let requested = unsafe { *iid };
        if requested == IUnknown::IID
            || requested == IActivateAudioInterfaceCompletionHandler::IID
            || requested == IAgileObject::IID
        {
            unsafe { plh_add_ref(this) };
            unsafe { *interface = this };
            S_OK
        } else {
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn plh_add_ref(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ProcessLoopbackHandlerCom) };
        obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn plh_release(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ProcessLoopbackHandlerCom) };
        let prev = obj.ref_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(unsafe { Box::from_raw(this as *mut ProcessLoopbackHandlerCom) });
        }
        prev.saturating_sub(1)
    }

    unsafe extern "system" fn plh_activate_completed(
        this: *mut c_void,
        activate_operation: *mut c_void,
    ) -> HRESULT {
        if this.is_null() {
            return S_OK;
        }
        let obj = unsafe { &*(this as *const ProcessLoopbackHandlerCom) };
        if !activate_operation.is_null() {
            // 仅借用调用方传入的 COM 指针（不消耗引用计数）。
            let op = ManuallyDrop::new(unsafe {
                IActivateAudioInterfaceAsyncOperation::from_raw(activate_operation)
            });
            let mut hr_res = E_FAIL;
            let mut unk: Option<IUnknown> = None;
            if unsafe { op.GetActivateResult(&mut hr_res, &mut unk) }.is_ok() {
                let client = if hr_res.is_ok() {
                    unk.and_then(|u| u.cast::<IAudioClient>().ok())
                } else {
                    None
                };
                let mut g = obj.state.outcome.lock().unwrap_or_else(|e| e.into_inner());
                g.activate_hr = hr_res;
                g.client = client;
            }
        }
        signal_wake_event(&obj.state.done_event);
        S_OK
    }

    fn create_process_loopback_handler() -> (
        IActivateAudioInterfaceCompletionHandler,
        Arc<ProcessLoopbackHandlerState>,
    ) {
        let state = ProcessLoopbackHandlerState::new();
        let raw = Box::into_raw(Box::new(ProcessLoopbackHandlerCom {
            vtbl: &PROCESS_LOOPBACK_HANDLER_VTBL,
            ref_count: AtomicU32::new(1),
            state: Arc::clone(&state),
        }));
        // SAFETY: `raw` 指向符合 COM 布局的堆对象，初始引用计数为 1，由 `from_raw` 托管 Drop 释放。
        let iface = unsafe { IActivateAudioInterfaceCompletionHandler::from_raw(raw.cast()) };
        (iface, state)
    }

    const KSDATAFORMAT_SUBTYPE_PCM_GUID: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    pub(super) struct ScopedComMta {
        should_uninit: bool,
        usable: bool,
    }

    impl ScopedComMta {
        pub(super) fn enter() -> Self {
            // SAFETY: 线程局部初始化 MTA COM；若当前线程已以 STA 初始化则返回 RPC_E_CHANGED_MODE。
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Self {
                    should_uninit: true,
                    usable: true,
                }
            } else if hr == RPC_E_CHANGED_MODE {
                Self {
                    should_uninit: false,
                    usable: true,
                }
            } else {
                Self {
                    should_uninit: false,
                    usable: false,
                }
            }
        }

        pub(super) const fn usable(&self) -> bool {
            self.usable
        }
    }

    impl Drop for ScopedComMta {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: 仅与本次成功的 CoInitializeEx 配对执行。
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe fn pwstr_to_string_and_free(ptr: PWSTR) -> String {
        if ptr.is_null() {
            return String::new();
        }
        // SAFETY: ptr 由 COM CoTaskMemAlloc 分配且以 NUL 结尾。
        let s = unsafe { ptr.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(ptr.0.cast::<c_void>())) };
        s
    }

    fn hr_hex(hr: HRESULT) -> String {
        format!("0x{:08X}", hr.0 as u32)
    }

    fn classify_wave_format(fmt: &WAVEFORMATEX) -> WasapiSampleKind {
        let ext_is_float = if fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE_TAG && fmt.cbSize >= 22 {
            // SAFETY: cbSize >= 22 保证后续字节构成合法 WAVEFORMATEXTENSIBLE。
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

    /// 零流启动开销枚举全部活跃的渲染（环回）与采集（麦克风）音频设备。
    pub(super) fn enumerate_audio_devices_win32() -> Vec<AudioDeviceInfo> {
        let mut out = Vec::new();
        let com = ScopedComMta::enter();
        if !com.usable() {
            return out;
        }
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
        else {
            return out;
        };

        let mut append_flow = |flow: EDataFlow, role: ERole, system_audio: bool| {
            let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }
                .ok()
                .and_then(|dev| unsafe { dev.GetId() }.ok())
                .map(|raw| unsafe { pwstr_to_string_and_free(raw) })
                .unwrap_or_default();

            let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) })
            else {
                return;
            };
            let Ok(count) = (unsafe { collection.GetCount() }) else {
                return;
            };
            for idx in 0..count {
                let Ok(device) = (unsafe { collection.Item(idx) }) else {
                    continue;
                };
                let Ok(raw_id) = (unsafe { device.GetId() }) else {
                    continue;
                };
                let id = unsafe { pwstr_to_string_and_free(raw_id) };
                if id.is_empty() {
                    continue;
                }

                let mut name = id.clone();
                if let Ok(props) = unsafe { device.OpenPropertyStore(STGM_READ) }
                    && let Ok(mut pv) = (unsafe { props.GetValue(&PKEY_Device_FriendlyName) })
                {
                    unsafe {
                        if pv.Anonymous.Anonymous.vt == VT_LPWSTR {
                            let pwsz = pv.Anonymous.Anonymous.Anonymous.pwszVal;
                            if !pwsz.is_null()
                                && let Ok(friendly) = pwsz.to_string()
                                && !friendly.is_empty()
                            {
                                name = friendly;
                            }
                        }
                        let _ = PropVariantClear(&mut pv);
                    }
                }

                out.push(AudioDeviceInfo {
                    default_device: !default_id.is_empty() && id == default_id,
                    id,
                    name,
                    system_audio,
                });
            }
        };

        append_flow(eRender, eConsole, true);
        append_flow(eCapture, eConsole, false);

        out.sort_by(|a, b| {
            b.system_audio
                .cmp(&a.system_audio)
                .then_with(|| b.default_device.cmp(&a.default_device))
                .then_with(|| a.name.cmp(&b.name))
        });
        out
    }

    pub(super) struct SendHandle(pub(super) HANDLE);
    // SAFETY: Win32 Event HANDLE 可安全跨线程 SetEvent / WaitForMultipleObjects / CloseHandle。
    unsafe impl Send for SendHandle {}
    unsafe impl Sync for SendHandle {}

    impl Drop for SendHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
                self.0 = HANDLE::default();
            }
        }
    }

    pub(super) fn create_wake_event() -> Option<SendHandle> {
        // SAFETY: 创建自动复位未触发事件对象。
        unsafe { CreateEventW(None, false, false, None) }
            .ok()
            .map(SendHandle)
    }

    pub(super) fn signal_wake_event(ev: &Option<SendHandle>) {
        if let Some(h) = ev
            && !h.0.is_invalid()
            && !h.0.0.is_null()
        {
            unsafe {
                let _ = SetEvent(h.0);
            }
        }
    }

    struct WasapiEndpoint {
        client: Option<IAudioClient>,
        capture: Option<IAudioCaptureClient>,
        format: *mut WAVEFORMATEX,
        block_align: usize,
        sample_kind: WasapiSampleKind,
        resampler: Option<LinearAudioResampler>,
        event: Option<SendHandle>,
        fifo: Vec<f32>,
        read_offset: usize,
        last_sample: [f32; WASAPI_OUTPUT_CHANNELS],
        primed: bool,
        in_underrun: bool,
        active: bool,
        process_loopback: bool,
    }

    impl WasapiEndpoint {
        fn new() -> Self {
            Self {
                client: None,
                capture: None,
                format: std::ptr::null_mut(),
                block_align: 0,
                sample_kind: WasapiSampleKind::Unsupported,
                resampler: None,
                event: None,
                fifo: Vec::new(),
                read_offset: 0,
                last_sample: [0.0; WASAPI_OUTPUT_CHANNELS],
                primed: false,
                in_underrun: true,
                active: false,
                process_loopback: false,
            }
        }

        fn reset_buffer_state(&mut self) {
            self.fifo.clear();
            self.read_offset = 0;
            self.last_sample = [0.0; WASAPI_OUTPUT_CHANNELS];
            self.primed = false;
            self.in_underrun = true;
            if let Some(r) = self.resampler.as_mut() {
                r.reset();
            }
        }

        fn close(&mut self) {
            if let Some(client) = self.client.as_ref() {
                unsafe {
                    let _ = client.Stop();
                }
            }
            self.capture = None;
            self.client = None;
            if !self.format.is_null() {
                unsafe { CoTaskMemFree(Some(self.format.cast::<c_void>())) };
                self.format = std::ptr::null_mut();
            }
            self.event = None;
            self.resampler = None;
            self.block_align = 0;
            self.sample_kind = WasapiSampleKind::Unsupported;
            self.reset_buffer_state();
            self.active = false;
            self.process_loopback = false;
        }

        fn init(
            &mut self,
            enumerator: &IMMDeviceEnumerator,
            flow: EDataFlow,
            role: ERole,
            loopback: bool,
            requested_id: &str,
        ) -> Result<(), String> {
            self.close();

            let mut device: Option<IMMDevice> = None;
            if !requested_id.trim().is_empty() {
                let wide: Vec<u16> = requested_id
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                if let Ok(d) = unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) } {
                    device = Some(d);
                }
            }
            if device.is_none() {
                device = Some(
                    unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }
                        .map_err(|e| format!("default audio endpoint unavailable ({})", hr_hex(e.code())))?,
                );
            }
            let device = device.ok_or_else(|| "audio device unavailable".to_string())?;

            let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
                .map_err(|e| format!("IAudioClient activation failed ({})", hr_hex(e.code())))?;

            let fmt_ptr = unsafe { client.GetMixFormat() }
                .map_err(|e| format!("GetMixFormat failed ({})", hr_hex(e.code())))?;
            if fmt_ptr.is_null() {
                return Err("GetMixFormat returned null".to_string());
            }
            self.format = fmt_ptr;

            // SAFETY: fmt_ptr 由 GetMixFormat 成功分配。
            let fmt_ref = unsafe { &*fmt_ptr };
            let sample_kind = classify_wave_format(fmt_ref);
            if sample_kind == WasapiSampleKind::Unsupported
                || fmt_ref.nChannels == 0
                || fmt_ref.nSamplesPerSec == 0
            {
                self.close();
                return Err("unsupported WASAPI mix format".to_string());
            }
            self.sample_kind = sample_kind;
            self.block_align = (fmt_ref.nBlockAlign as usize)
                .max((fmt_ref.nChannels as usize) * sample_kind.bytes_per_sample());

            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | if loopback {
                    AUDCLNT_STREAMFLAGS_LOOPBACK
                } else {
                    0
                };
            if let Err(e) = unsafe {
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, fmt_ptr, None)
            } {
                self.close();
                return Err(format!(
                    "WASAPI shared stream initialization failed ({})",
                    hr_hex(e.code())
                ));
            }

            let ev = create_wake_event().ok_or_else(|| {
                self.close();
                "CreateEventW failed".to_string()
            })?;
            if unsafe { client.SetEventHandle(ev.0) }.is_err() {
                self.close();
                return Err("WASAPI SetEventHandle failed".to_string());
            }

            let capture: IAudioCaptureClient = unsafe { client.GetService() }.map_err(|e| {
                self.close();
                format!("IAudioCaptureClient unavailable ({})", hr_hex(e.code()))
            })?;

            self.resampler = Some(LinearAudioResampler::new(
                fmt_ref.nSamplesPerSec,
                fmt_ref.nChannels,
                sample_kind,
                WASAPI_OUTPUT_SAMPLE_RATE,
            ));

            if let Err(e) = unsafe { client.Start() } {
                self.close();
                return Err(format!("WASAPI stream start failed ({})", hr_hex(e.code())));
            }

            self.client = Some(client);
            self.capture = Some(capture);
            self.event = Some(ev);
            self.active = true;
            self.process_loopback = false;
            Ok(())
        }

        /// Win10 2004+ WASAPI Process Loopback：经 `ActivateAudioInterfaceAsync` +
        /// `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` + `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`
        /// 仅采集指定目标进程树音频，不混入其他应用声音。
        fn init_process_loopback(&mut self, target_pid: u32) -> Result<(), String> {
            self.close();
            if target_pid == 0 {
                return Err("invalid target process id".to_string());
            }
            let Some(activate_async) = load_activate_audio_interface_async_fn() else {
                return Err("ActivateAudioInterfaceAsync unavailable".to_string());
            };

            let mut activation_params = build_process_loopback_activation_params(target_pid);
            let mut activate_prop = ManuallyDrop::new(PROPVARIANT::default());
            unsafe {
                let inner = &mut *activate_prop.Anonymous.Anonymous;
                inner.vt = VT_BLOB;
                inner.Anonymous.blob = BLOB {
                    cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                    pBlobData: (&mut activation_params as *mut AUDIOCLIENT_ACTIVATION_PARAMS)
                        .cast::<u8>(),
                };
            }

            let (handler_iface, handler_state) = create_process_loopback_handler();
            let mut async_op_raw: *mut c_void = std::ptr::null_mut();

            // SAFETY: 参数指针与 COM 接口均在本调用与等待期间保持存活有效；
            // `activate_prop` 包裹在 `ManuallyDrop` 中，绝不对栈地址触发 `PropVariantClear`。
            let hr = unsafe {
                activate_async(
                    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                    &IAudioClient::IID,
                    &*activate_prop as *const PROPVARIANT,
                    handler_iface.as_raw(),
                    &mut async_op_raw,
                )
            };
            let _async_op: Option<IActivateAudioInterfaceAsyncOperation> = if !async_op_raw.is_null() {
                Some(unsafe { IActivateAudioInterfaceAsyncOperation::from_raw(async_op_raw) })
            } else {
                None
            };
            if hr.is_err() {
                return Err(format!(
                    "ActivateAudioInterfaceAsync(process loopback) failed ({})",
                    hr_hex(hr)
                ));
            }
            if !handler_state.wait(1500) {
                return Err("process loopback activation timed out".to_string());
            }
            let (activate_hr, client_opt) = handler_state.take_result();
            if activate_hr.is_err() {
                return Err(format!(
                    "process loopback result failed ({})",
                    hr_hex(activate_hr)
                ));
            }
            let Some(client) = client_opt else {
                return Err("process loopback returned null IAudioClient".to_string());
            };

            // VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK 不支持 GetMixFormat()，
            // 必须显式分配标准 48kHz 立体声 32-bit IEEE Float 格式并通过 AUTOCONVERTPCM 初始化。
            let fmt_raw = unsafe { CoTaskMemAlloc(std::mem::size_of::<WAVEFORMATEX>()) }
                .cast::<WAVEFORMATEX>();
            if fmt_raw.is_null() {
                return Err("failed to allocate process loopback WAVEFORMATEX".to_string());
            }
            let block_align = (WASAPI_OUTPUT_CHANNELS as u16) * 4;
            unsafe {
                std::ptr::write(
                    fmt_raw,
                    WAVEFORMATEX {
                        wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
                        nChannels: WASAPI_OUTPUT_CHANNELS as u16,
                        nSamplesPerSec: WASAPI_OUTPUT_SAMPLE_RATE,
                        nAvgBytesPerSec: WASAPI_OUTPUT_SAMPLE_RATE * (block_align as u32),
                        nBlockAlign: block_align,
                        wBitsPerSample: 32,
                        cbSize: 0,
                    },
                );
            }
            self.format = fmt_raw;
            self.sample_kind = WasapiSampleKind::Float32;
            self.block_align = block_align as usize;

            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if let Err(e) = unsafe {
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, fmt_raw, None)
            } {
                self.close();
                return Err(format!(
                    "process loopback IAudioClient::Initialize failed ({})",
                    hr_hex(e.code())
                ));
            }

            let ev = create_wake_event().ok_or_else(|| {
                self.close();
                "process loopback CreateEventW failed".to_string()
            })?;
            if unsafe { client.SetEventHandle(ev.0) }.is_err() {
                self.close();
                return Err("process loopback SetEventHandle failed".to_string());
            }

            let capture: IAudioCaptureClient = unsafe { client.GetService() }.map_err(|e| {
                self.close();
                format!(
                    "process loopback IAudioCaptureClient unavailable ({})",
                    hr_hex(e.code())
                )
            })?;

            self.resampler = Some(LinearAudioResampler::new(
                WASAPI_OUTPUT_SAMPLE_RATE,
                WASAPI_OUTPUT_CHANNELS as u16,
                WasapiSampleKind::Float32,
                WASAPI_OUTPUT_SAMPLE_RATE,
            ));

            if let Err(e) = unsafe { client.Start() } {
                self.close();
                return Err(format!(
                    "process loopback stream start failed ({})",
                    hr_hex(e.code())
                ));
            }

            self.client = Some(client);
            self.capture = Some(capture);
            self.event = Some(ev);
            self.active = true;
            self.process_loopback = true;
            t3k_info!(
                "WASAPI Process Loopback 已激活，仅采集目标进程音频: target_pid={}",
                target_pid
            );
            Ok(())
        }

        fn drain(&mut self, discontinuities: &mut u64) -> Result<(), String> {
            if !self.active {
                return Ok(());
            }
            let Some(capture) = self.capture.as_ref() else {
                return Ok(());
            };
            let Some(resampler) = self.resampler.as_mut() else {
                return Ok(());
            };

            loop {
                let packet_frames = match unsafe { capture.GetNextPacketSize() } {
                    Ok(n) => n,
                    Err(e) => {
                        let code = e.code();
                        if code == AUDCLNT_E_DEVICE_INVALIDATED
                            || code == AUDCLNT_E_RESOURCES_INVALIDATED
                        {
                            self.close();
                            return Err("audio device invalidated".to_string());
                        }
                        return Err(format!("GetNextPacketSize failed ({})", hr_hex(code)));
                    }
                };
                if packet_frames == 0 {
                    return Ok(());
                }

                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                let hr = unsafe {
                    capture.GetBuffer(
                        &mut data_ptr,
                        &mut num_frames,
                        &mut flags,
                        None,
                        None,
                    )
                };
                if let Err(e) = hr {
                    let code = e.code();
                    if code == AUDCLNT_E_DEVICE_INVALIDATED
                        || code == AUDCLNT_E_RESOURCES_INVALIDATED
                    {
                        self.close();
                        return Err("audio device invalidated".to_string());
                    }
                    return Err(format!("GetBuffer failed ({})", hr_hex(code)));
                }

                if (flags & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32)) != 0 {
                    *discontinuities = discontinuities.saturating_add(1);
                }

                let frames_usize = num_frames as usize;
                let byte_len = frames_usize.saturating_mul(self.block_align);
                let is_silent =
                    (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null();

                if is_silent || byte_len == 0 {
                    let out_est = ((frames_usize as u64)
                        .saturating_mul(WASAPI_OUTPUT_SAMPLE_RATE as u64)
                        / (resampler.in_rate as u64).max(1))
                        as usize;
                    let silence_samples = out_est * WASAPI_OUTPUT_CHANNELS;
                    self.fifo
                        .resize(self.fifo.len() + silence_samples, 0.0f32);
                } else {
                    // SAFETY: GetBuffer 成功返回 num_frames * block_align 可读字节。
                    let slice = unsafe { std::slice::from_raw_parts(data_ptr, byte_len) };
                    resampler.process_bytes(slice, frames_usize, &mut self.fifo);
                }

                let _ = unsafe { capture.ReleaseBuffer(num_frames) };
            }
        }
    }

    impl Drop for WasapiEndpoint {
        fn drop(&mut self) {
            self.close();
        }
    }

    #[derive(Default)]
    struct ReconnectState {
        previously_active: bool,
        scheduled: bool,
        failed_attempts: u32,
        next_attempt: Option<Instant>,
    }

    impl ReconnectState {
        fn schedule_if_needed(&mut self, active: bool, now: Instant) {
            if active {
                self.previously_active = true;
                self.scheduled = false;
                self.failed_attempts = 0;
                self.next_attempt = None;
            } else if self.previously_active && !self.scheduled {
                self.scheduled = true;
                self.next_attempt = Some(now);
            }
        }

        fn should_attempt(&self, active: bool, now: Instant) -> bool {
            self.scheduled && !active && self.next_attempt.is_some_and(|t| now >= t)
        }

        fn mark_success(&mut self) {
            self.scheduled = false;
            self.failed_attempts = 0;
            self.previously_active = true;
            self.next_attempt = None;
        }

        fn mark_failure(&mut self, now: Instant) -> u64 {
            let exp = self.failed_attempts.min(5);
            let delay_secs = (1u64 << exp).min(30);
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            self.next_attempt = Some(now + Duration::from_secs(delay_secs));
            delay_secs
        }
    }

    fn extract_endpoint_block(
        ep: &mut WasapiEndpoint,
        gain: f32,
        out_samples: &mut [f32; WASAPI_MIX_BLOCK_FRAMES * WASAPI_OUTPUT_CHANNELS],
        dropped_frames: &mut u64,
    ) {
        out_samples.fill(0.0);
        if !ep.active {
            if ep.last_sample[0].abs() > 1e-6 || ep.last_sample[1].abs() > 1e-6 {
                for f in 0..ANTI_CLICK_FADE_FRAMES {
                    let w = 1.0 - ((f + 1) as f32) / (ANTI_CLICK_FADE_FRAMES as f32);
                    for ch in 0..WASAPI_OUTPUT_CHANNELS {
                        out_samples[f * WASAPI_OUTPUT_CHANNELS + ch] = ep.last_sample[ch] * w * gain;
                    }
                }
                ep.last_sample = [0.0; WASAPI_OUTPUT_CHANNELS];
            }
            ep.in_underrun = true;
            ep.primed = false;
            return;
        }

        let available = ep.fifo.len().saturating_sub(ep.read_offset);
        let block_samples = WASAPI_MIX_BLOCK_FRAMES * WASAPI_OUTPUT_CHANNELS;

        if !ep.primed {
            if available >= PRIMING_SAMPLES {
                ep.primed = true;
            } else {
                ep.in_underrun = true;
                return;
            }
        }

        if available < block_samples {
            let avail_frames = available / WASAPI_OUTPUT_CHANNELS;
            let fading_in = ep.in_underrun;
            for f in 0..avail_frames {
                let fade_in = if fading_in && f < ANTI_CLICK_FADE_FRAMES {
                    ((f + 1) as f32) / (ANTI_CLICK_FADE_FRAMES as f32)
                } else {
                    1.0
                };
                for ch in 0..WASAPI_OUTPUT_CHANNELS {
                    let raw = ep.fifo[ep.read_offset + f * WASAPI_OUTPUT_CHANNELS + ch] * fade_in;
                    ep.last_sample[ch] = raw;
                    out_samples[f * WASAPI_OUTPUT_CHANNELS + ch] = raw * gain;
                }
            }
            let remain_frames = WASAPI_MIX_BLOCK_FRAMES - avail_frames;
            let ramp_frames = ANTI_CLICK_FADE_FRAMES.min(remain_frames);
            if ep.last_sample[0].abs() > 1e-6 || ep.last_sample[1].abs() > 1e-6 {
                for r in 0..ramp_frames {
                    let w = 1.0 - ((r + 1) as f32) / (ramp_frames as f32);
                    let dst_frame = avail_frames + r;
                    for ch in 0..WASAPI_OUTPUT_CHANNELS {
                        out_samples[dst_frame * WASAPI_OUTPUT_CHANNELS + ch] =
                            ep.last_sample[ch] * w * gain;
                    }
                }
            }
            ep.last_sample = [0.0; WASAPI_OUTPUT_CHANNELS];
            ep.fifo.clear();
            ep.read_offset = 0;
            ep.primed = false;
            ep.in_underrun = true;
            return;
        }

        let apply_fade_in = ep.in_underrun;
        for f in 0..WASAPI_MIX_BLOCK_FRAMES {
            let fade = if apply_fade_in && f < ANTI_CLICK_FADE_FRAMES {
                ((f + 1) as f32) / (ANTI_CLICK_FADE_FRAMES as f32)
            } else {
                1.0
            };
            for ch in 0..WASAPI_OUTPUT_CHANNELS {
                let raw = ep.fifo[ep.read_offset + f * WASAPI_OUTPUT_CHANNELS + ch] * fade;
                ep.last_sample[ch] = raw;
                out_samples[f * WASAPI_OUTPUT_CHANNELS + ch] = raw * gain;
            }
        }
        ep.in_underrun = false;
        ep.read_offset += block_samples;

        if ep.read_offset > MAX_QUEUED_SAMPLES / 4 {
            ep.fifo.drain(..ep.read_offset);
            ep.read_offset = 0;
        }
        let remaining = ep.fifo.len().saturating_sub(ep.read_offset);
        if remaining > MAX_QUEUED_SAMPLES {
            let dropped = remaining - MAX_QUEUED_SAMPLES;
            let aligned = dropped - (dropped % WASAPI_OUTPUT_CHANNELS);
            ep.read_offset += aligned;
            ep.in_underrun = true;
            *dropped_frames = dropped_frames.saturating_add((aligned / WASAPI_OUTPUT_CHANNELS) as u64);
        }
    }

    pub(super) fn run_capture_worker(shared: Arc<super::SharedCaptureState>) {
        let com = ScopedComMta::enter();
        let enumerator: Option<IMMDeviceEnumerator> = if com.usable() {
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()
        } else {
            None
        };

        let opts = shared.options.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut system_ep = WasapiEndpoint::new();
        let mut mic_ep = WasapiEndpoint::new();
        let mut sys_err = String::new();
        let mut mic_err = String::new();

        let init_sys = |ep: &mut WasapiEndpoint, err_out: &mut String| -> bool {
            if opts.target_process_id != 0 {
                match ep.init_process_loopback(opts.target_process_id) {
                    Ok(()) => {
                        err_out.clear();
                        return true;
                    }
                    Err(proc_err) => {
                        t3k_warn!(
                            "WASAPI Process Loopback 不可用 (target_pid={})，平滑降级为全局系统环回: {}",
                            opts.target_process_id,
                            proc_err
                        );
                    }
                }
            }
            let Some(enum_ref) = enumerator.as_ref() else {
                *err_out = "audio endpoint enumerator unavailable".to_string();
                return false;
            };
            match ep.init(enum_ref, eRender, eConsole, true, &opts.system_device_id) {
                Ok(()) => {
                    err_out.clear();
                    true
                }
                Err(e) => {
                    *err_out = e;
                    false
                }
            }
        };

        let init_mic = |ep: &mut WasapiEndpoint, err_out: &mut String| -> bool {
            let Some(enum_ref) = enumerator.as_ref() else {
                *err_out = "audio endpoint enumerator unavailable".to_string();
                return false;
            };
            match ep.init(enum_ref, eCapture, eConsole, false, &opts.microphone_device_id) {
                Ok(()) => {
                    err_out.clear();
                    true
                }
                Err(_) => match ep.init(
                    enum_ref,
                    eCapture,
                    eCommunications,
                    false,
                    &opts.microphone_device_id,
                ) {
                    Ok(()) => {
                        err_out.clear();
                        true
                    }
                    Err(e) => {
                        *err_out = e;
                        false
                    }
                },
            }
        };

        if opts.system_audio {
            init_sys(&mut system_ep, &mut sys_err);
        }
        if opts.microphone {
            init_mic(&mut mic_ep, &mut mic_err);
        }

        let mut sys_reconnect = ReconnectState::default();
        let mut mic_reconnect = ReconnectState::default();
        sys_reconnect.previously_active = system_ep.active;
        mic_reconnect.previously_active = mic_ep.active;

        {
            let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
            st.system_audio_active = system_ep.active;
            st.process_loopback_active = system_ep.active && system_ep.process_loopback;
            st.microphone_active = mic_ep.active;
            st.error = combine_errors(&sys_err, &mic_err);
        }
        {
            let mut started = shared.startup_done.lock().unwrap_or_else(|e| e.into_inner());
            *started = true;
            shared.startup_cv.notify_all();
        }

        let mut mixer = DualTrackAudioMixer::new(WASAPI_OUTPUT_SAMPLE_RATE, opts.voice_enhance);
        let mut sys_block = [0.0f32; WASAPI_MIX_BLOCK_FRAMES * WASAPI_OUTPUT_CHANNELS];
        let mut mic_block = [0.0f32; WASAPI_MIX_BLOCK_FRAMES * WASAPI_OUTPUT_CHANNELS];
        let mut mixed_block = [0.0f32; WASAPI_MIX_BLOCK_FRAMES * WASAPI_OUTPUT_CHANNELS];

        let mut observed_sync_epoch = shared.sync_reset_epoch.load(Ordering::Acquire);
        let mut sync_origin = Instant::now();
        let mut total_mixed_frames: u64 = 0;

        while !shared.stop_requested.load(Ordering::Acquire) {
            let mut handles = [HANDLE::default(); 3];
            let mut handle_count = 0u32;
            {
                let wk = shared.wake_event.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(h) = wk.as_ref() {
                    handles[handle_count as usize] = h.0;
                    handle_count += 1;
                }
            }
            if system_ep.active
                && let Some(ev) = system_ep.event.as_ref()
            {
                handles[handle_count as usize] = ev.0;
                handle_count += 1;
            }
            if mic_ep.active
                && let Some(ev) = mic_ep.event.as_ref()
            {
                handles[handle_count as usize] = ev.0;
                handle_count += 1;
            }

            let next_block_us = ((total_mixed_frames + WASAPI_MIX_BLOCK_FRAMES as u64) * 1_000_000)
                / (WASAPI_OUTPUT_SAMPLE_RATE as u64);
            let elapsed_us = sync_origin.elapsed().as_micros() as u64;
            let wait_ms = ((next_block_us.saturating_sub(elapsed_us)) / 1000).clamp(1, 10) as u32;

            if handle_count > 0 {
                // SAFETY: handles[..handle_count] 为当前有效 Win32 Event 句柄数组。
                let _ = unsafe { WaitForMultipleObjects(&handles[..handle_count as usize], false, wait_ms) };
            } else {
                thread::sleep(Duration::from_millis(wait_ms as u64));
            }
            if shared.stop_requested.load(Ordering::Acquire) {
                break;
            }

            let mut discont_delta = 0u64;
            if let Err(e) = system_ep.drain(&mut discont_delta) {
                sys_err = e;
            }
            if let Err(e) = mic_ep.drain(&mut discont_delta) {
                mic_err = e;
            }

            let now = Instant::now();
            if opts.system_audio {
                sys_reconnect.schedule_if_needed(system_ep.active, now);
                if sys_reconnect.should_attempt(system_ep.active, now) {
                    {
                        let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                        st.reconnect_attempts = st.reconnect_attempts.saturating_add(1);
                    }
                    if init_sys(&mut system_ep, &mut sys_err) {
                        sys_reconnect.mark_success();
                        let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                        st.reconnect_successes = st.reconnect_successes.saturating_add(1);
                        t3k_info!("WASAPI system audio endpoint reconnected");
                    } else {
                        let delay = sys_reconnect.mark_failure(now);
                        t3k_warn!(
                            "WASAPI system audio reconnect failed; retry in {}s: {}",
                            delay,
                            sys_err
                        );
                    }
                }
            }
            if opts.microphone {
                mic_reconnect.schedule_if_needed(mic_ep.active, now);
                if mic_reconnect.should_attempt(mic_ep.active, now) {
                    {
                        let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                        st.reconnect_attempts = st.reconnect_attempts.saturating_add(1);
                    }
                    if init_mic(&mut mic_ep, &mut mic_err) {
                        mic_reconnect.mark_success();
                        let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                        st.reconnect_successes = st.reconnect_successes.saturating_add(1);
                        t3k_info!("WASAPI microphone endpoint reconnected");
                    } else {
                        let delay = mic_reconnect.mark_failure(now);
                        t3k_warn!(
                            "WASAPI microphone reconnect failed; retry in {}s: {}",
                            delay,
                            mic_err
                        );
                    }
                }
            }

            {
                let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                st.system_audio_active = system_ep.active;
                st.process_loopback_active = system_ep.active && system_ep.process_loopback;
                st.microphone_active = mic_ep.active;
                st.discontinuities = st.discontinuities.saturating_add(discont_delta);
                st.error = combine_errors(&sys_err, &mic_err);
            }

            let latest_epoch = shared.sync_reset_epoch.load(Ordering::Acquire);
            if latest_epoch != observed_sync_epoch {
                observed_sync_epoch = latest_epoch;
                system_ep.reset_buffer_state();
                mic_ep.reset_buffer_state();
                mixer.set_voice_enhance_enabled(opts.voice_enhance);
                {
                    let mut ob = shared.output.lock().unwrap_or_else(|e| e.into_inner());
                    ob.samples.clear();
                    ob.offset = 0;
                }
                {
                    let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.dropped_frames = 0;
                    st.system_peak = 0.0;
                    st.microphone_peak = 0.0;
                    st.mixed_peak = 0.0;
                }
                sync_origin = Instant::now();
                total_mixed_frames = 0;
            }

            if shared.paused.load(Ordering::Acquire) {
                system_ep.reset_buffer_state();
                mic_ep.reset_buffer_state();
                {
                    let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.system_peak = 0.0;
                    st.microphone_peak = 0.0;
                    st.mixed_peak = 0.0;
                }
                sync_origin = Instant::now();
                total_mixed_frames = 0;
                continue;
            }

            let expected_frames = ((sync_origin.elapsed().as_secs_f64())
                * (WASAPI_OUTPUT_SAMPLE_RATE as f64))
                .floor() as u64;
            const MAX_CATCHUP_BLOCKS: u64 = 200;
            let mut blocks_mixed = 0u64;

            let sys_vol = f32::from_bits(shared.system_volume_bits.load(Ordering::Relaxed));
            let mic_vol = f32::from_bits(shared.microphone_volume_bits.load(Ordering::Relaxed));
            let sys_muted = shared.system_muted.load(Ordering::Relaxed);
            let mic_muted = shared.microphone_muted.load(Ordering::Relaxed);
            mixer.set_volumes(sys_vol, mic_vol);
            mixer.set_system_muted(sys_muted);
            mixer.set_microphone_muted(mic_muted);

            while total_mixed_frames + (WASAPI_MIX_BLOCK_FRAMES as u64) <= expected_frames
                && blocks_mixed < MAX_CATCHUP_BLOCKS
            {
                let mut ep_dropped = 0u64;
                extract_endpoint_block(&mut system_ep, 1.0, &mut sys_block, &mut ep_dropped);
                extract_endpoint_block(&mut mic_ep, 1.0, &mut mic_block, &mut ep_dropped);

                let sys_opt = system_ep.active.then_some(sys_block.as_slice());
                let mic_opt = mic_ep.active.then_some(mic_block.as_slice());
                let meter = mixer.mix_interleaved_stereo(sys_opt, mic_opt, &mut mixed_block);

                let mut queue_dropped = 0u64;
                {
                    let mut ob = shared.output.lock().unwrap_or_else(|e| e.into_inner());
                    ob.samples.extend_from_slice(&mixed_block);
                    let queued = ob.samples.len().saturating_sub(ob.offset);
                    if queued > MAX_QUEUED_SAMPLES {
                        let drop_n = queued - MAX_QUEUED_SAMPLES;
                        let aligned = drop_n - (drop_n % WASAPI_OUTPUT_CHANNELS);
                        ob.offset += aligned;
                        queue_dropped = (aligned / WASAPI_OUTPUT_CHANNELS) as u64;
                    }
                    if ob.offset > MAX_QUEUED_SAMPLES / 4 {
                        let off = ob.offset;
                        ob.samples.drain(..off);
                        ob.offset = 0;
                    }
                }

                {
                    let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    const DECAY: f32 = 0.82;
                    st.dropped_frames = st
                        .dropped_frames
                        .saturating_add(ep_dropped)
                        .saturating_add(queue_dropped);
                    st.system_peak = if system_ep.active && !sys_muted {
                        meter.system_peak.max(st.system_peak * DECAY)
                    } else {
                        0.0
                    };
                    st.microphone_peak = if mic_ep.active && !mic_muted {
                        meter.microphone_peak.max(st.microphone_peak * DECAY)
                    } else {
                        0.0
                    };
                    st.mixed_peak = meter.mixed_peak.max(st.mixed_peak * DECAY);
                }

                total_mixed_frames += WASAPI_MIX_BLOCK_FRAMES as u64;
                blocks_mixed += 1;
            }

            if total_mixed_frames + (WASAPI_MIX_BLOCK_FRAMES as u64) <= expected_frames {
                let skipped = expected_frames - total_mixed_frames;
                let block_f = WASAPI_MIX_BLOCK_FRAMES as u64;
                let aligned_skipped = (skipped / block_f) * block_f;
                if aligned_skipped > 0 {
                    total_mixed_frames += aligned_skipped;
                    let mut st = shared.status.lock().unwrap_or_else(|e| e.into_inner());
                    st.dropped_frames = st.dropped_frames.saturating_add(aligned_skipped);
                }
            }
        }

        system_ep.close();
        mic_ep.close();
    }

    fn combine_errors(a: &str, b: &str) -> String {
        match (a.is_empty(), b.is_empty()) {
            (true, true) => String::new(),
            (false, true) => a.to_string(),
            (true, false) => b.to_string(),
            (false, false) => format!("{a}; {b}"),
        }
    }

    // 供外部验证 WAIT_OBJECT_0 常量的占位（避免未使用告警）
    #[allow(dead_code)]
    const _CHECK_WAIT_OBJECT: u32 = WAIT_OBJECT_0.0;
}

/// 枚举当前活跃音频输入/输出设备（零流启动开销）。
pub fn enumerate_audio_devices() -> Vec<AudioDeviceInfo> {
    #[cfg(windows)]
    {
        win_impl::enumerate_audio_devices_win32()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[derive(Default)]
struct OutputRingBuffer {
    samples: Vec<f32>,
    offset: usize,
}

struct SharedCaptureState {
    options: Mutex<AudioCaptureOptions>,
    status: Mutex<AudioCaptureStatus>,
    output: Mutex<OutputRingBuffer>,
    paused: AtomicBool,
    stop_requested: AtomicBool,
    sync_reset_epoch: AtomicU64,
    system_volume_bits: AtomicU32,
    microphone_volume_bits: AtomicU32,
    system_muted: AtomicBool,
    microphone_muted: AtomicBool,
    #[cfg(windows)]
    wake_event: Mutex<Option<win_impl::SendHandle>>,
    startup_done: Mutex<bool>,
    startup_cv: Condvar,
}

impl SharedCaptureState {
    fn new() -> Self {
        Self {
            options: Mutex::new(AudioCaptureOptions::default()),
            status: Mutex::new(AudioCaptureStatus::default()),
            output: Mutex::new(OutputRingBuffer::default()),
            paused: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            sync_reset_epoch: AtomicU64::new(0),
            system_volume_bits: AtomicU32::new(1.0f32.to_bits()),
            microphone_volume_bits: AtomicU32::new(1.0f32.to_bits()),
            system_muted: AtomicBool::new(false),
            microphone_muted: AtomicBool::new(false),
            #[cfg(windows)]
            wake_event: Mutex::new(None),
            startup_done: Mutex::new(false),
            startup_cv: Condvar::new(),
        }
    }
}

/// WASAPI 双路音频采集控制器（系统环回 + 麦克风 48kHz 立体声 f32）。
pub struct WasapiAudioCapture {
    shared: Arc<SharedCaptureState>,
    worker: Option<JoinHandle<()>>,
}

impl Default for WasapiAudioCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl WasapiAudioCapture {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(SharedCaptureState::new()),
            worker: None,
        }
    }

    /// 零流启动开销枚举设备。
    pub fn devices() -> Vec<AudioDeviceInfo> {
        enumerate_audio_devices()
    }

    /// 启动请求的 WASAPI 端点（允许仅单路成功；双路均不可用时返回 `false` 并清理线程）。
    pub fn start(&mut self, options: AudioCaptureOptions) -> bool {
        self.stop();

        if !options.system_audio && !options.microphone {
            return false;
        }

        *self.shared.options.lock().unwrap_or_else(|e| e.into_inner()) = options.clone();
        self.shared
            .paused
            .store(options.start_paused, Ordering::Release);
        self.shared.stop_requested.store(false, Ordering::Release);
        self.shared.sync_reset_epoch.store(0, Ordering::Release);
        self.shared
            .system_volume_bits
            .store(options.system_volume.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
        self.shared
            .microphone_volume_bits
            .store(options.microphone_volume.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
        self.shared.system_muted.store(false, Ordering::Relaxed);
        self.shared.microphone_muted.store(false, Ordering::Relaxed);

        {
            let mut ob = self.shared.output.lock().unwrap_or_else(|e| e.into_inner());
            ob.samples.clear();
            ob.offset = 0;
        }
        {
            let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
            *st = AudioCaptureStatus::default();
        }
        {
            let mut done = self.shared.startup_done.lock().unwrap_or_else(|e| e.into_inner());
            *done = false;
        }

        #[cfg(windows)]
        {
            *self.shared.wake_event.lock().unwrap_or_else(|e| e.into_inner()) =
                win_impl::create_wake_event();
            let shared_bg = Arc::clone(&self.shared);
            let Ok(handle) = thread::Builder::new()
                .name("t3k-wasapi-capture".to_string())
                .spawn(move || win_impl::run_capture_worker(shared_bg))
            else {
                return false;
            };
            self.worker = Some(handle);

            let guard = self.shared.startup_done.lock().unwrap_or_else(|e| e.into_inner());
            let (guard, timeout) = self
                .shared
                .startup_cv
                .wait_timeout_while(guard, Duration::from_secs(3), |done| !*done)
                .unwrap_or_else(|e| e.into_inner());
            let started = *guard && !timeout.timed_out();
            drop(guard);

            if !started {
                self.stop();
                return false;
            }
            let st = self.status();
            let active = st.system_audio_active || st.microphone_active;
            if !active {
                self.stop();
            }
            active
        }

        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn stop(&mut self) {
        self.shared.stop_requested.store(true, Ordering::Release);
        #[cfg(windows)]
        {
            let guard = self.shared.wake_event.lock().unwrap_or_else(|e| e.into_inner());
            win_impl::signal_wake_event(&guard);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        #[cfg(windows)]
        {
            *self.shared.wake_event.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
        if paused {
            let mut ob = self.shared.output.lock().unwrap_or_else(|e| e.into_inner());
            ob.samples.clear();
            ob.offset = 0;
        }
        #[cfg(windows)]
        {
            let guard = self.shared.wake_event.lock().unwrap_or_else(|e| e.into_inner());
            win_impl::signal_wake_event(&guard);
        }
    }

    /// 清空预缓冲并原子复位同步时钟起点，对齐首帧录屏。
    pub fn reset_and_resume_for_sync_start(&self) {
        {
            let mut ob = self.shared.output.lock().unwrap_or_else(|e| e.into_inner());
            ob.samples.clear();
            ob.offset = 0;
        }
        {
            let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
            st.dropped_frames = 0;
        }
        self.shared.sync_reset_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.paused.store(false, Ordering::Release);
        #[cfg(windows)]
        {
            let guard = self.shared.wake_event.lock().unwrap_or_else(|e| e.into_inner());
            win_impl::signal_wake_event(&guard);
        }
    }

    pub fn set_volumes(&self, system_volume: f32, microphone_volume: f32) {
        self.shared
            .system_volume_bits
            .store(system_volume.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
        self.shared
            .microphone_volume_bits
            .store(microphone_volume.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_system_muted(&self, muted: bool) {
        self.shared.system_muted.store(muted, Ordering::Relaxed);
        let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
        st.system_muted = muted;
        if muted {
            st.system_peak = 0.0;
        }
    }

    pub fn set_microphone_muted(&self, muted: bool) {
        self.shared.microphone_muted.store(muted, Ordering::Relaxed);
        let mut st = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
        st.microphone_muted = muted;
        if muted {
            st.microphone_peak = 0.0;
        }
    }

    /// 读取精确 `frame_count` 帧交错立体声 f32 样本；缓冲不足时返回 `false`。
    pub fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool {
        if frame_count == 0 {
            return false;
        }
        let sample_count = frame_count.saturating_mul(WASAPI_OUTPUT_CHANNELS);
        let mut ob = self.shared.output.lock().unwrap_or_else(|e| e.into_inner());
        let avail = ob.samples.len().saturating_sub(ob.offset);
        if avail < sample_count {
            return false;
        }
        output.clear();
        output.extend_from_slice(&ob.samples[ob.offset..ob.offset + sample_count]);
        ob.offset += sample_count;
        true
    }

    /// 便捷读取接口：若可用则分配并返回 `Vec<f32>`。
    pub fn read_frames_vec(&self, frame_count: usize) -> Option<Vec<f32>> {
        let mut buf = Vec::with_capacity(frame_count * WASAPI_OUTPUT_CHANNELS);
        if self.read_frames(frame_count, &mut buf) {
            Some(buf)
        } else {
            None
        }
    }

    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::Acquire)
    }

    pub fn status(&self) -> AudioCaptureStatus {
        let mut st = self
            .shared
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        st.system_muted = self.shared.system_muted.load(Ordering::Relaxed);
        st.microphone_muted = self.shared.microphone_muted.load(Ordering::Relaxed);
        if st.system_muted {
            st.system_peak = 0.0;
        }
        if st.microphone_muted {
            st.microphone_peak = 0.0;
        }
        st
    }
}

impl Drop for WasapiAudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerate_audio_devices_is_safe_and_consistent() {
        let devices = enumerate_audio_devices();
        for d in &devices {
            assert!(!d.id.is_empty());
            assert!(!d.name.is_empty());
        }
        // 验证 AudioCapture::devices() 委托一致
        assert_eq!(devices, WasapiAudioCapture::devices());
    }

    #[test]
    fn classify_wave_format_supports_pcm_float_and_extensible() {
        assert_eq!(
            classify_wave_format_fields(WAVE_FORMAT_IEEE_FLOAT_TAG, 32, 2, 48_000, None),
            WasapiSampleKind::Float32
        );
        assert_eq!(
            classify_wave_format_fields(WAVE_FORMAT_PCM_TAG, 16, 2, 44_100, None),
            WasapiSampleKind::Int16
        );
        assert_eq!(
            classify_wave_format_fields(WAVE_FORMAT_PCM_TAG, 32, 1, 96_000, None),
            WasapiSampleKind::Int32
        );
        assert_eq!(
            classify_wave_format_fields(WAVE_FORMAT_EXTENSIBLE_TAG, 32, 6, 48_000, Some(true)),
            WasapiSampleKind::Float32
        );
        assert_eq!(
            classify_wave_format_fields(WAVE_FORMAT_EXTENSIBLE_TAG, 24, 2, 48_000, Some(false)),
            WasapiSampleKind::Unsupported
        );
        assert_eq!(
            classify_wave_format_fields(WAVE_FORMAT_PCM_TAG, 16, 0, 48_000, None),
            WasapiSampleKind::Unsupported
        );
    }

    #[test]
    fn linear_resampler_converts_44k_mono_int16_to_48k_stereo_f32_and_mixes_rms() {
        // 生成 44.1kHz 单声道 16-bit 440Hz 正弦波 (100ms = 4410 帧)
        let in_rate = 44_100u32;
        let in_frames = 4410usize;
        let mut raw = Vec::with_capacity(in_frames * 2);
        for i in 0..in_frames {
            let t = (i as f64) / (in_rate as f64);
            let s = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.5;
            let q = (s * 32767.0).round() as i16;
            raw.extend_from_slice(&q.to_le_bytes());
        }

        let mut resampler = LinearAudioResampler::new(in_rate, 1, WasapiSampleKind::Int16, 48_000);
        let mut out_stereo = Vec::new();
        let produced_frames = resampler.process_bytes(&raw, in_frames, &mut out_stereo);
        // 100ms @ 48kHz 约 4800 帧（允许边界 +-2 帧）
        assert!((4798..=4802).contains(&produced_frames));
        assert_eq!(out_stereo.len(), produced_frames * 2);

        // 校验左右声道一致且 RMS 接近 0.5 / sqrt(2) ~= 0.3535
        let rms = compute_pcm_rms(&out_stereo);
        assert!((rms - 0.3535).abs() < 0.02, "unexpected rms={rms}");
        assert!((out_stereo[20] - out_stereo[21]).abs() < 1e-6);

        // 与 DualTrackAudioMixer 联动校验电平与独立静音
        let mut mixer = DualTrackAudioMixer::new(48_000, false);
        let sys_tone = vec![0.25f32; out_stereo.len()];
        let mut mixed = vec![0.0f32; out_stereo.len()];
        let snap = mixer.mix_interleaved_stereo(Some(&sys_tone), Some(&out_stereo), &mut mixed);
        assert!((snap.system_peak - 0.25).abs() < 1e-4);
        assert!(snap.microphone_peak > 0.45);
        assert!(snap.mixed_peak > 0.65 && snap.mixed_peak <= 1.0);
        let mixed_rms = compute_pcm_rms(&mixed);
        assert!(mixed_rms > 0.30);
    }

    #[test]
    fn wasapi_capture_start_without_sources_fails_gracefully() {
        let mut cap = WasapiAudioCapture::new();
        assert!(!cap.start(AudioCaptureOptions {
            system_audio: false,
            microphone: false,
            ..AudioCaptureOptions::default()
        }));
        cap.stop();
    }

    #[test]
    fn atomic_mute_flags_zero_out_only_muted_track_and_status_reflects_immediately() {
        let cap = WasapiAudioCapture::new();
        cap.set_microphone_muted(true);
        assert!(cap.status().microphone_muted);
        assert!(!cap.status().system_muted);
        cap.set_system_muted(true);
        assert!(cap.status().system_muted);
        cap.set_microphone_muted(false);
        assert!(!cap.status().microphone_muted);

        let mut mixer = DualTrackAudioMixer::new(48_000, false);
        let sys_tone = vec![0.4f32; 960];
        let mic_tone = vec![0.3f32; 960];
        let mut mixed = vec![0.0f32; 960];

        // 仅静音麦克风：输出严格等于系统音轨
        mixer.set_microphone_muted(true);
        mixer.set_system_muted(false);
        let snap_mic_muted = mixer.mix_interleaved_stereo(Some(&sys_tone), Some(&mic_tone), &mut mixed);
        assert_eq!(snap_mic_muted.microphone_peak, 0.0);
        assert!((snap_mic_muted.system_peak - 0.4).abs() < 1e-4);
        assert!(mixed.iter().all(|&s| (s - 0.4).abs() < 1e-4));

        // 仅静音系统声：输出严格等于麦克风轨
        mixer.set_microphone_muted(false);
        mixer.set_system_muted(true);
        let snap_sys_muted = mixer.mix_interleaved_stereo(Some(&sys_tone), Some(&mic_tone), &mut mixed);
        assert_eq!(snap_sys_muted.system_peak, 0.0);
        assert!((snap_sys_muted.microphone_peak - 0.3).abs() < 1e-4);
        assert!(mixed.iter().all(|&s| (s - 0.3).abs() < 1e-4));

        // 双轨同时静音：输出全 0 静音帧
        mixer.set_microphone_muted(true);
        mixer.set_system_muted(true);
        let snap_both_muted = mixer.mix_interleaved_stereo(Some(&sys_tone), Some(&mic_tone), &mut mixed);
        assert_eq!(snap_both_muted.mixed_peak, 0.0);
        assert!(mixed.iter().all(|&s| s == 0.0));
    }

    #[cfg(windows)]
    #[test]
    fn process_loopback_activation_params_match_win10_2004_abi() {
        use windows::Win32::Media::Audio::{
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
        };
        let params = win_impl::build_process_loopback_activation_params(4242);
        assert_eq!(
            params.ActivationType,
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
        );
        let pl = unsafe { params.Anonymous.ProcessLoopbackParams };
        assert_eq!(pl.TargetProcessId, 4242);
        assert_eq!(
            pl.ProcessLoopbackMode,
            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
        );
    }
}
