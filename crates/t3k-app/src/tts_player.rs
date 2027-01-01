//! 语音朗读播放器 (`tts_player.rs`)：
//! 1. 离线按需 STA 后台线程 Windows SAPI5 (`ISpVoice`) 按语种 Token 异步朗读与实时打断；
//! 2. 在线 Edge/Google TTS（严格受 `network.airgapMode` 拦截），经动态 `winmm.dll` (`mciSendStringW`) 异步播放；
//! 3. 无声卡环境（如 CI 虚拟机）优雅降级、零崩溃、零冷启动静态导入与零线程句柄泄漏。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_config::ConfigStore;
use t3k_logging::t3k_warn;
use t3k_translate::{
    is_loopback_http_url, parse_safe_endpoint_url, percent_encode_utf8, redact_sensitive_text,
};

use crate::compliance_guard::ComplianceGuard;
use crate::http_client::{HttpRequestOptions, http_request_with_options};

static TTS_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static MCI_ALIAS_SEQ: AtomicU64 = AtomicU64::new(1);
const ONLINE_MCI_ALIAS_PREFIX: &str = "t3k_tts_online";
const MAX_SPEAK_UTF16_UNITS: usize = 2_000;

/// TTS 朗读请求参数。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsRequest {
    pub text: String,
    pub lang_hint: String,
    pub rate: i32,
    pub online: bool,
    pub provider: String,
    pub endpoint_override: Option<String>,
    pub timeout_ms: i32,
}

/// TTS 执行结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsSpeakOutcome {
    pub success: bool,
    pub mode: String,
    pub degraded_no_audio: bool,
    pub error_code: String,
    pub error_message: String,
}

/// TTS 播放器运行状态快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsPlayerState {
    pub speaking: bool,
    pub worker_started: bool,
    pub online_active: bool,
    pub last_mode: String,
    pub last_error: String,
}

enum SapiCmd {
    None,
    Speak {
        text_wide: Vec<u16>,
        lang_hint: String,
        rate: i32,
    },
    Stop,
    Exit,
}

struct SapiShared {
    pending: SapiCmd,
    has_pending: bool,
    shutting_down: bool,
}

/// 根据语种提示或文本脚本推断 Windows LCID。
pub fn resolve_target_lcid(lang_hint: &str, text: &str) -> u16 {
    let low = lang_hint.trim().to_ascii_lowercase();
    if !low.is_empty() && low != "auto" {
        if low == "en-gb" || low == "en_gb" {
            return 0x0809;
        }
        if low == "en" || low.starts_with("en-") || low.starts_with("en_") {
            return 0x0409;
        }
        if low == "zh-tw" || low == "zh_tw" || low == "zh-hant" || low == "zh-hk" {
            return 0x0404;
        }
        if low == "zh" || low.starts_with("zh-") || low.starts_with("zh_") {
            return 0x0804;
        }
        if low == "ja" || low.starts_with("ja-") {
            return 0x0411;
        }
        if low == "ko" || low.starts_with("ko-") {
            return 0x0412;
        }
        if low == "fr" || low.starts_with("fr-") {
            return 0x040C;
        }
        if low == "de" || low.starts_with("de-") {
            return 0x0407;
        }
        if low == "es" || low.starts_with("es-") {
            return 0x0C0A;
        }
        if low == "ru" || low.starts_with("ru-") {
            return 0x0419;
        }
        if low == "pt" || low.starts_with("pt-") {
            return 0x0416;
        }
        if low == "it" || low.starts_with("it-") {
            return 0x0410;
        }
        if low == "ar" || low.starts_with("ar-") {
            return 0x0401;
        }
    }

    let (mut han, mut kana, mut hangul, mut latin) = (0usize, 0usize, 0usize, 0usize);
    for ch in text.chars() {
        let cp = ch as u32;
        if (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp) {
            han += 1;
        } else if (0x3040..=0x30FF).contains(&cp) || (0x31F0..=0x31FF).contains(&cp) {
            kana += 1;
        } else if (0xAC00..=0xD7AF).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
            hangul += 1;
        } else if ch.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if kana > 0 {
        0x0411
    } else if hangul > 0 {
        0x0412
    } else if han > 0 && han * 3 >= (han + latin) {
        0x0804
    } else if latin > 0 {
        0x0409
    } else {
        0
    }
}

/// 构造在线 Google / Edge TTS 请求 URL（支持测试覆盖端点）。
pub fn build_online_tts_url(req: &TtsRequest) -> String {
    if let Some(ref ov) = req.endpoint_override {
        let trimmed = ov.trim();
        if !trimmed.is_empty() {
            let sep = if trimmed.contains('?') { '&' } else { '?' };
            return format!(
                "{trimmed}{sep}q={}",
                percent_encode_utf8(req.text.trim())
            );
        }
    }
    let tl = if req.lang_hint.trim().is_empty() || req.lang_hint.eq_ignore_ascii_case("auto") {
        match resolve_target_lcid("", &req.text) {
            0x0804 => "zh-CN",
            0x0404 => "zh-TW",
            0x0411 => "ja",
            0x0412 => "ko",
            _ => "en",
        }
    } else {
        req.lang_hint.trim()
    };
    format!(
        "https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob&tl={}&q={}",
        percent_encode_utf8(tl),
        percent_encode_utf8(req.text.trim())
    )
}

#[cfg(windows)]
mod winmm_dyn {
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex, OnceLock, mpsc};

    use super::{MCI_ALIAS_SEQ, ONLINE_MCI_ALIAS_PREFIX};

    use windows::Win32::Foundation::{HMODULE, S_FALSE, S_OK};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{PCSTR, PCWSTR};

    type MciSendStringWFn = unsafe extern "system" fn(*const u16, *mut u16, u32, *mut c_void) -> u32;
    type MciGetErrorStringWFn = unsafe extern "system" fn(u32, *mut u16, u32) -> i32;

    struct WinMmApi {
        _module: usize,
        mci_send_string: MciSendStringWFn,
        mci_get_error_string: MciGetErrorStringWFn,
    }

    unsafe impl Send for WinMmApi {}
    unsafe impl Sync for WinMmApi {}

    unsafe fn resolve_fn<T>(hmod: HMODULE, name: &std::ffi::CStr) -> Result<T, String> {
        let proc = unsafe { GetProcAddress(hmod, PCSTR(name.as_ptr().cast())) }
            .ok_or_else(|| format!("GetProcAddress({name:?}) failed"))?;
        Ok(unsafe { std::mem::transmute_copy(&proc) })
    }

    fn api() -> Result<&'static WinMmApi, String> {
        static API: OnceLock<Result<WinMmApi, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let dll: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
            let hmod = LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|e| format!("LoadLibraryExW(winmm.dll) failed: {e}"))?;
            Ok(WinMmApi {
                _module: hmod.0 as usize,
                mci_send_string: resolve_fn(hmod, c"mciSendStringW")?,
                mci_get_error_string: resolve_fn(hmod, c"mciGetErrorStringW")?,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    pub fn send_command(cmd: &str) -> Result<(), String> {
        let api = api()?;
        let cmd_w: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let err = unsafe {
            (api.mci_send_string)(cmd_w.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut())
        };
        if err == 0 {
            return Ok(());
        }
        let mut msg_buf = [0u16; 256];
        let got = unsafe {
            (api.mci_get_error_string)(err, msg_buf.as_mut_ptr(), msg_buf.len() as u32)
        };
        if got != 0 {
            let end = msg_buf.iter().position(|&c| c == 0).unwrap_or(msg_buf.len());
            let detail = String::from_utf16_lossy(&msg_buf[..end]);
            Err(format!("mci_err_{err}: {detail}"))
        } else {
            Err(format!("mci_err_{err}"))
        }
    }

    pub enum MciCmd {
        Play {
            path: PathBuf,
            mci_type: &'static str,
            reply: mpsc::SyncSender<Result<(), String>>,
        },
        Stop {
            reply: Option<mpsc::SyncSender<()>>,
        },
        Shutdown,
    }

    pub struct OwnedWakeEvent(windows::Win32::Foundation::HANDLE);
    unsafe impl Send for OwnedWakeEvent {}
    unsafe impl Sync for OwnedWakeEvent {}
    impl Drop for OwnedWakeEvent {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = windows::Win32::Foundation::CloseHandle(self.0);
                }
            }
        }
    }

    pub struct MciMailbox {
        pub alias: String,
        pub queue: Mutex<VecDeque<MciCmd>>,
        pub wake_event: OwnedWakeEvent,
    }

    impl MciMailbox {
        pub fn new() -> Result<Self, String> {
            let h = unsafe { windows::Win32::System::Threading::CreateEventW(None, false, false, None) }
                .map_err(|e| format!("CreateEventW failed: {e}"))?;
            let id = MCI_ALIAS_SEQ.fetch_add(1, Ordering::Relaxed);
            Ok(Self {
                alias: format!("{ONLINE_MCI_ALIAS_PREFIX}_{id}"),
                queue: Mutex::new(VecDeque::new()),
                wake_event: OwnedWakeEvent(h),
            })
        }

        pub fn push(&self, cmd: MciCmd) {
            self.queue.lock().unwrap_or_else(|p| p.into_inner()).push_back(cmd);
            unsafe {
                let _ = windows::Win32::System::Threading::SetEvent(self.wake_event.0);
            }
        }
    }

    fn stop_and_close_current(alias: &str, active_file: &mut Option<PathBuf>) {
        if let Some(old_path) = active_file.take() {
            let _ = send_command(&format!("stop {alias}"));
            let _ = send_command(&format!("close {alias}"));
            let _ = std::fs::remove_file(old_path);
        }
    }

    pub fn run_mci_actor_loop(mailbox: Arc<MciMailbox>) {
        use windows::Win32::System::Threading::INFINITE;
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_NOREMOVE,
            PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
        };

        // 为 MCI 线程初始化 STA COM（mpegvideo / DirectShow 解码器依赖），并在退出时成对反初始化
        let co_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let need_co_uninit = co_hr == S_OK || co_hr == S_FALSE;

        // 强制初始化线程消息队列以保障 MCI 异步播放与跨线程安全控制
        let mut msg = MSG::default();
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }

        let alias = mailbox.alias.as_str();
        let mut active_file: Option<PathBuf> = None;
        let handles = [mailbox.wake_event.0];

        loop {
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            let mut should_exit = false;
            loop {
                let cmd_opt = mailbox.queue.lock().unwrap_or_else(|p| p.into_inner()).pop_front();
                let Some(cmd) = cmd_opt else { break };
                match cmd {
                    MciCmd::Play { path, mci_type, reply } => {
                        stop_and_close_current(alias, &mut active_file);
                        let open_cmd = format!(
                            "open \"{}\" type {} alias {}",
                            path.display(),
                            mci_type,
                            alias
                        );
                        let res = send_command(&open_cmd).and_then(|()| {
                            send_command(&format!("play {alias}")).inspect_err(|_| {
                                let _ = send_command(&format!("close {alias}"));
                            })
                        });
                        match res {
                            Ok(()) => {
                                active_file = Some(path);
                                let _ = reply.send(Ok(()));
                            }
                            Err(err) => {
                                let _ = std::fs::remove_file(&path);
                                let _ = reply.send(Err(err));
                            }
                        }
                    }
                    MciCmd::Stop { reply } => {
                        stop_and_close_current(alias, &mut active_file);
                        if let Some(tx) = reply {
                            let _ = tx.send(());
                        }
                    }
                    MciCmd::Shutdown => {
                        stop_and_close_current(alias, &mut active_file);
                        should_exit = true;
                        break;
                    }
                }
            }
            if should_exit {
                break;
            }

            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }

        if need_co_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(windows)]
mod sapi_sta {
    use windows::Win32::Media::Speech::{
        ISpObjectToken, ISpObjectTokenCategory, ISpVoice, SPCAT_VOICES, SPF_ASYNC, SPF_IS_NOT_XML,
        SPF_PURGEBEFORESPEAK, SpObjectTokenCategory, SpVoice,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::core::PCWSTR;

    use super::*;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn parse_lcid_list_matches(lang_str: &str, target_lcid: u16) -> (bool, bool) {
        let target_primary = target_lcid & 0x03FF;
        let mut exact = false;
        let mut primary = false;
        for part in lang_str.split([';', ' ']) {
            let clean = part.trim();
            if clean.is_empty() {
                continue;
            }
            if let Ok(val) = u32::from_str_radix(clean, 16) {
                let lcid = (val & 0xFFFF) as u16;
                if lcid == target_lcid {
                    exact = true;
                    break;
                }
                if (lcid & 0x03FF) == target_primary {
                    primary = true;
                }
            }
        }
        (exact, primary)
    }

    unsafe fn select_best_voice_token(voice: &ISpVoice, target_lcid: u16) {
        if target_lcid == 0 {
            let _ = unsafe { voice.SetVoice(None) };
            return;
        }
        let Ok(category) =
            (unsafe { CoCreateInstance::<_, ISpObjectTokenCategory>(&SpObjectTokenCategory, None, CLSCTX_ALL) })
        else {
            return;
        };
        if unsafe { category.SetId(SPCAT_VOICES, false) }.is_err() {
            return;
        }
        let Ok(enum_tokens) = (unsafe { category.EnumTokens(PCWSTR::null(), PCWSTR::null()) }) else {
            return;
        };

        let attr_key_name = to_wide_null("Attributes");
        let lang_val_name = to_wide_null("Language");
        let mut exact_match: Option<ISpObjectToken> = None;
        let mut primary_match: Option<ISpObjectToken> = None;

        loop {
            let mut token_opt: Option<ISpObjectToken> = None;
            let mut fetched: u32 = 0;
            if unsafe { enum_tokens.Next(1, &mut token_opt, Some(&mut fetched)) }.is_err()
                || fetched == 0
            {
                break;
            }
            let Some(token) = token_opt else {
                break;
            };
            let Ok(attr_key) = (unsafe { token.OpenKey(PCWSTR(attr_key_name.as_ptr())) }) else {
                continue;
            };
            let Ok(pw) = (unsafe { attr_key.GetStringValue(PCWSTR(lang_val_name.as_ptr())) }) else {
                continue;
            };
            if !pw.is_null() {
                let s = unsafe { pw.to_string() }.unwrap_or_default();
                unsafe { CoTaskMemFree(Some(pw.0.cast())) };
                let (is_exact, is_primary) = parse_lcid_list_matches(&s, target_lcid);
                if is_exact {
                    exact_match = Some(token);
                    break;
                }
                if is_primary && primary_match.is_none() {
                    primary_match = Some(token);
                }
            }
        }

        if let Some(tok) = exact_match.or(primary_match) {
            let _ = unsafe { voice.SetVoice(&tok) };
        } else {
            let _ = unsafe { voice.SetVoice(None) };
        }
    }

    pub fn run_sta_loop(
        shared: Arc<(Mutex<SapiShared>, Condvar)>,
        sapi_available: Arc<AtomicBool>,
        speaking_flag: Arc<AtomicBool>,
    ) {
        let co_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let need_uninit = co_hr.is_ok();

        let voice_res =
            unsafe { CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) };
        let voice = match voice_res {
            Ok(v) => {
                sapi_available.store(true, Ordering::Release);
                Some(v)
            }
            Err(err) => {
                sapi_available.store(false, Ordering::Release);
                t3k_warn!("[WARN] SAPI5 SpVoice 初始化失败，将以无语音降级模式运行: {err}");
                None
            }
        };

        let mut last_lcid: u16 = 0xFFFF;
        loop {
            let cmd = {
                let (lock, cv) = &*shared;
                let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
                while !g.has_pending {
                    g = cv.wait(g).unwrap_or_else(|p| p.into_inner());
                }
                g.has_pending = false;
                std::mem::replace(&mut g.pending, SapiCmd::None)
            };

            match cmd {
                SapiCmd::None => {}
                SapiCmd::Exit => {
                    if let Some(ref v) = voice {
                        let empty = [0u16];
                        let flags = SPF_PURGEBEFORESPEAK.0 as u32;
                        let _ = unsafe { v.Speak(PCWSTR(empty.as_ptr()), flags, None) };
                        // 必须等待 SAPI5 内部合成线程彻底排空后再 drop COM 对象与 CoUninitialize，
                        // 防止快速建销期间 sapi.dll 后台线程访问已释放对象引发 0xc0000005。
                        let _ = unsafe { v.WaitUntilDone(500) };
                    }
                    speaking_flag.store(false, Ordering::Release);
                    break;
                }
                SapiCmd::Stop => {
                    if let Some(ref v) = voice {
                        let empty = [0u16];
                        let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32;
                        let _ = unsafe { v.Speak(PCWSTR(empty.as_ptr()), flags, None) };
                    }
                    speaking_flag.store(false, Ordering::Release);
                }
                SapiCmd::Speak {
                    text_wide,
                    lang_hint,
                    rate,
                } => {
                    let Some(ref v) = voice else {
                        speaking_flag.store(false, Ordering::Release);
                        continue;
                    };
                    let text_utf8 = String::from_utf16_lossy(
                        &text_wide[..text_wide.len().saturating_sub(1)],
                    );
                    let target_lcid = resolve_target_lcid(&lang_hint, &text_utf8);
                    if target_lcid != last_lcid {
                        unsafe { select_best_voice_token(v, target_lcid) };
                        last_lcid = target_lcid;
                    }
                    let _ = unsafe { v.SetRate(rate.clamp(-5, 5)) };
                    let flags =
                        (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32;
                    let res = unsafe { v.Speak(PCWSTR(text_wide.as_ptr()), flags, None) };
                    if res.is_err() {
                        speaking_flag.store(false, Ordering::Release);
                    }
                }
            }
        }

        drop(voice);
        if need_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

/// 跨模块混合 TTS 播放器（离线 SAPI5 STA 线程 + 在线 Edge/Google `winmm.dll` 流式播放）。
pub struct TtsPlayer {
    config: Arc<ConfigStore>,
    compliance: Option<Arc<ComplianceGuard>>,
    sapi_shared: Arc<(Mutex<SapiShared>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
    #[cfg(windows)]
    mci_mailbox: Mutex<Option<Arc<winmm_dyn::MciMailbox>>>,
    mci_worker: Mutex<Option<JoinHandle<()>>>,
    mci_shutting_down: AtomicBool,
    sapi_available: Arc<AtomicBool>,
    speaking: Arc<AtomicBool>,
    online_active: AtomicBool,
    last_mode: Mutex<String>,
    last_error: Mutex<String>,
}

impl TtsPlayer {
    pub fn new(config: Arc<ConfigStore>, compliance: Option<Arc<ComplianceGuard>>) -> Self {
        Self {
            config,
            compliance,
            sapi_shared: Arc::new((
                Mutex::new(SapiShared {
                    pending: SapiCmd::None,
                    has_pending: false,
                    shutting_down: false,
                }),
                Condvar::new(),
            )),
            worker: Mutex::new(None),
            #[cfg(windows)]
            mci_mailbox: Mutex::new(None),
            mci_worker: Mutex::new(None),
            mci_shutting_down: AtomicBool::new(false),
            sapi_available: Arc::new(AtomicBool::new(true)),
            speaking: Arc::new(AtomicBool::new(false)),
            online_active: AtomicBool::new(false),
            last_mode: Mutex::new(String::new()),
            last_error: Mutex::new(String::new()),
        }
    }

    pub fn global(
        config: Arc<ConfigStore>,
        compliance: Option<Arc<ComplianceGuard>>,
    ) -> &'static Arc<TtsPlayer> {
        static GLOBAL: OnceLock<Arc<TtsPlayer>> = OnceLock::new();
        GLOBAL.get_or_init(|| Arc::new(Self::new(config, compliance)))
    }

    pub fn state(&self) -> TtsPlayerState {
        let worker_started = self
            .worker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some();
        TtsPlayerState {
            speaking: self.speaking.load(Ordering::Acquire),
            worker_started,
            online_active: self.online_active.load(Ordering::Acquire),
            last_mode: self
                .last_mode
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
            last_error: self
                .last_error
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        }
    }

    fn ensure_sapi_worker(&self) -> Result<(), String> {
        let mut wg = self.worker.lock().unwrap_or_else(|p| p.into_inner());
        if wg.is_some() {
            return Ok(());
        }
        {
            let (lock, _) = &*self.sapi_shared;
            let g = lock.lock().unwrap_or_else(|p| p.into_inner());
            if g.shutting_down {
                return Err("tts_player_shutting_down".to_string());
            }
        }
        let shared = Arc::clone(&self.sapi_shared);
        let avail = Arc::clone(&self.sapi_available);
        let speaking = Arc::clone(&self.speaking);
        let handle = std::thread::Builder::new()
            .name("t3k-tts-sapi".to_string())
            .spawn(move || {
                #[cfg(windows)]
                sapi_sta::run_sta_loop(shared, avail, speaking);
                #[cfg(not(windows))]
                {
                    let _ = (shared, avail, speaking);
                }
            })
            .map_err(|e| format!("spawn SAPI worker failed: {e}"))?;
        *wg = Some(handle);
        Ok(())
    }

    #[cfg(windows)]
    fn ensure_mci_worker(&self) -> Result<Arc<winmm_dyn::MciMailbox>, String> {
        let mut wg = self.mci_worker.lock().unwrap_or_else(|p| p.into_inner());
        let mut mg = self.mci_mailbox.lock().unwrap_or_else(|p| p.into_inner());
        if self.mci_shutting_down.load(Ordering::Acquire) {
            return Err("tts_mci_shutting_down".to_string());
        }
        if let Some(ref mb) = *mg
            && wg.is_some()
        {
            return Ok(Arc::clone(mb));
        }
        let mailbox = Arc::new(winmm_dyn::MciMailbox::new()?);
        let mb_clone = Arc::clone(&mailbox);
        let handle = std::thread::Builder::new()
            .name("t3k-tts-mci".to_string())
            .spawn(move || winmm_dyn::run_mci_actor_loop(mb_clone))
            .map_err(|e| format!("spawn MCI worker failed: {e}"))?;
        *mg = Some(Arc::clone(&mailbox));
        *wg = Some(handle);
        Ok(mailbox)
    }

    fn stop_online_playback(&self) {
        self.online_active.store(false, Ordering::Release);
        #[cfg(windows)]
        {
            let mb_opt = self
                .mci_mailbox
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
                .map(Arc::clone);
            if let Some(mb) = mb_opt {
                let (tx, rx) = mpsc::sync_channel(1);
                mb.push(winmm_dyn::MciCmd::Stop { reply: Some(tx) });
                let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
            }
        }
    }

    fn set_last_status(&self, mode: &str, err: &str) {
        *self.last_mode.lock().unwrap_or_else(|p| p.into_inner()) = mode.to_string();
        *self.last_error.lock().unwrap_or_else(|p| p.into_inner()) = err.to_string();
    }

    fn is_airgap_blocked(&self, url: &str) -> bool {
        let airgap = match self.compliance {
            Some(ref c) => c.is_airgap_mode_enabled(&self.config),
            None => self.config.is_airgap_mode_enabled(),
        };
        if !airgap {
            return false;
        }
        let allow_loopback = self.config.get_or("/network/allowLoopbackInAirgap", false)
            || self.config.get_or("/translate/allowLocalInAirgap", false);
        !(allow_loopback && is_loopback_http_url(url))
    }

    /// 异步朗读文本（`online = true` 走 WinHTTP + `winmm.dll`，受 `airgap_mode` 拦截；`online = false` 走本地 SAPI5）。
    pub fn speak(&self, req: &TtsRequest) -> TtsSpeakOutcome {
        let trimmed = req.text.trim();
        if trimmed.is_empty() {
            return TtsSpeakOutcome {
                success: false,
                mode: "none".to_string(),
                error_code: "EMPTY_INPUT".to_string(),
                error_message: "TTS text must not be empty".to_string(),
                ..Default::default()
            };
        }

        if req.online {
            return self.speak_online(req);
        }

        self.stop_online_playback();

        let mut wide: Vec<u16> = trimmed.encode_utf16().collect();
        if wide.len() > MAX_SPEAK_UTF16_UNITS {
            let mut cut = MAX_SPEAK_UTF16_UNITS;
            if cut > 0 && (0xD800..=0xDBFF).contains(&wide[cut - 1]) {
                cut -= 1;
            }
            wide.truncate(cut);
        }
        wide.push(0);

        if let Err(err) = self.ensure_sapi_worker() {
            self.set_last_status("sapi5_offline", &err);
            return TtsSpeakOutcome {
                success: false,
                mode: "sapi5_offline".to_string(),
                degraded_no_audio: true,
                error_code: "SAPI_WORKER_UNAVAILABLE".to_string(),
                error_message: err,
            };
        }

        self.speaking.store(true, Ordering::Release);
        {
            let (lock, cv) = &*self.sapi_shared;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            g.pending = SapiCmd::Speak {
                text_wide: wide,
                lang_hint: req.lang_hint.clone(),
                rate: req.rate.clamp(-5, 5),
            };
            g.has_pending = true;
            cv.notify_one();
        }

        self.set_last_status("sapi5_offline", "");
        TtsSpeakOutcome {
            success: true,
            mode: "sapi5_offline".to_string(),
            degraded_no_audio: !self.sapi_available.load(Ordering::Acquire),
            ..Default::default()
        }
    }

    fn speak_online(&self, req: &TtsRequest) -> TtsSpeakOutcome {
        let url = build_online_tts_url(req);
        if self.is_airgap_blocked(&url) {
            if let Some(ref c) = self.compliance {
                c.record_audit("translate.speakTts", &url, "E_AIRGAP_BLOCKED", "L0");
            }
            self.set_last_status("online", "E_AIRGAP_BLOCKED");
            return TtsSpeakOutcome {
                success: false,
                mode: "online".to_string(),
                error_code: "E_AIRGAP_BLOCKED".to_string(),
                error_message: "airgap mode blocks online TTS request".to_string(),
                ..Default::default()
            };
        }
        if let Err(err) = parse_safe_endpoint_url(&url, true) {
            self.set_last_status("online", &err);
            return TtsSpeakOutcome {
                success: false,
                mode: "online".to_string(),
                error_code: "INVALID_ENDPOINT".to_string(),
                error_message: err,
                ..Default::default()
            };
        }

        self.stop();

        let timeout = if req.timeout_ms > 0 {
            req.timeout_ms.clamp(2_000, 30_000)
        } else {
            10_000
        };
        let proxy = {
            let p = self.config.get_or("/network/proxyUrl", String::new());
            if p.trim().is_empty() {
                None
            } else {
                Some(p.trim().to_string())
            }
        };
        let opts = HttpRequestOptions {
            timeout_ms: timeout,
            user_agent: Some(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36".to_string(),
            ),
            proxy_url: proxy,
            max_response_bytes: 2 * 1024 * 1024,
            ..Default::default()
        };
        let resp = match http_request_with_options("GET", &url, &[], None, &opts) {
            Ok(r) => r,
            Err(err) => {
                let safe = redact_sensitive_text(&err, &[]);
                self.set_last_status("online", &safe);
                return TtsSpeakOutcome {
                    success: false,
                    mode: "online".to_string(),
                    error_code: "NETWORK_ERROR".to_string(),
                    error_message: safe,
                    ..Default::default()
                };
            }
        };
        if !(200..300).contains(&resp.status_code) || resp.body.is_empty() {
            let msg = format!("online_tts_http_{}", resp.status_code);
            self.set_last_status("online", &msg);
            return TtsSpeakOutcome {
                success: false,
                mode: "online".to_string(),
                error_code: "HTTP_ERROR".to_string(),
                error_message: msg,
                ..Default::default()
            };
        }

        let ext = if resp.body.starts_with(b"RIFF") {
            "wav"
        } else {
            "mp3"
        };
        let seq = TTS_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let tmp_path = std::env::temp_dir().join(format!(
            "t3k_tts_{}_{}_{}.{ext}",
            std::process::id(),
            ts,
            seq
        ));
        if let Err(err) = std::fs::write(&tmp_path, &resp.body) {
            let msg = format!("write temp audio failed: {err}");
            self.set_last_status("online", &msg);
            return TtsSpeakOutcome {
                success: false,
                mode: "online".to_string(),
                error_code: "AUDIO_WRITE_FAILED".to_string(),
                error_message: msg,
                ..Default::default()
            };
        }

        #[cfg(windows)]
        {
            let mci_type = if ext == "wav" { "waveaudio" } else { "mpegvideo" };
            let mailbox = match self.ensure_mci_worker() {
                Ok(mb) => mb,
                Err(err) => {
                    let _ = std::fs::remove_file(&tmp_path);
                    self.set_last_status("online", &err);
                    return TtsSpeakOutcome {
                        success: false,
                        mode: "online".to_string(),
                        degraded_no_audio: true,
                        error_code: "NO_AUDIO_DEVICE".to_string(),
                        error_message: err,
                    };
                }
            };
            let (tx, rx) = mpsc::sync_channel(1);
            mailbox.push(winmm_dyn::MciCmd::Play {
                path: tmp_path.clone(),
                mci_type,
                reply: tx,
            });
            let play_res = rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap_or_else(|_| Err("mci_worker_timeout".to_string()));
            if let Err(err) = play_res {
                let _ = std::fs::remove_file(&tmp_path);
                self.set_last_status("online", &err);
                return TtsSpeakOutcome {
                    success: false,
                    mode: "online".to_string(),
                    degraded_no_audio: true,
                    error_code: "NO_AUDIO_DEVICE".to_string(),
                    error_message: err,
                };
            }
            self.online_active.store(true, Ordering::Release);
            self.speaking.store(true, Ordering::Release);
            self.set_last_status("online", "");
            TtsSpeakOutcome {
                success: true,
                mode: "online".to_string(),
                ..Default::default()
            }
        }
        #[cfg(not(windows))]
        {
            let _ = std::fs::remove_file(&tmp_path);
            TtsSpeakOutcome {
                success: false,
                mode: "online".to_string(),
                degraded_no_audio: true,
                error_code: "UNSUPPORTED_OS".to_string(),
                error_message: "winmm playback is only supported on Windows".to_string(),
            }
        }
    }

    /// 立即中断当前离线或在线朗读。
    pub fn stop(&self) {
        self.stop_online_playback();
        self.speaking.store(false, Ordering::Release);

        let worker_started = self
            .worker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some();
        if worker_started {
            let (lock, cv) = &*self.sapi_shared;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            if !g.shutting_down {
                g.pending = SapiCmd::Stop;
                g.has_pending = true;
                cv.notify_one();
            }
        }
    }

    /// 优雅退出后台 STA/MCI 线程并释放全部音频资源。
    pub fn shutdown(&self) {
        self.stop_online_playback();
        self.speaking.store(false, Ordering::Release);
        self.mci_shutting_down.store(true, Ordering::Release);

        #[cfg(windows)]
        {
            if let Some(mb) = self
                .mci_mailbox
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                mb.push(winmm_dyn::MciCmd::Shutdown);
            }
            if let Some(h) = self
                .mci_worker
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                let _ = h.join();
            }
        }

        let handle_opt = {
            let (lock, cv) = &*self.sapi_shared;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            g.shutting_down = true;
            g.pending = SapiCmd::Exit;
            g.has_pending = true;
            cv.notify_one();
            self.worker
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
        };
        if let Some(h) = handle_opt {
            let _ = h.join();
        }
    }
}

impl Drop for TtsPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use serde_json::json;

    use super::*;

    /// 构造一个最小有效静音 PCM WAV（1 帧 8kHz mono 8-bit），供无声卡/有声卡优雅实测。
    fn minimal_silent_wav_bytes() -> Vec<u8> {
        let mut wav = Vec::with_capacity(60);
        let data_len: u32 = 16;
        let riff_len: u32 = 36 + data_len;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_len.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&8000u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&8000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&1u16.to_le_bytes()); // block align
        wav.extend_from_slice(&8u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.extend_from_slice(&[128u8; 16]);
        wav
    }

    #[test]
    fn lcid_resolution_and_offline_sapi_lifecycle_are_safe() {
        assert_eq!(resolve_target_lcid("en-US", "hello"), 0x0409);
        assert_eq!(resolve_target_lcid("en-GB", "hello"), 0x0809);
        assert_eq!(resolve_target_lcid("zh-TW", "繁體"), 0x0404);
        assert_eq!(resolve_target_lcid("auto", "こんにちは"), 0x0411);
        assert_eq!(resolve_target_lcid("auto", "안녕하세요"), 0x0412);
        assert_eq!(resolve_target_lcid("auto", "你好世界"), 0x0804);

        let cfg = Arc::new(ConfigStore::new());
        let player = TtsPlayer::new(cfg, None);
        assert!(!player.state().worker_started);

        let res = player.speak(&TtsRequest {
            text: "Hello Tools3000".to_string(),
            lang_hint: "en".to_string(),
            rate: 1,
            online: false,
            ..Default::default()
        });
        assert!(res.success);
        assert_eq!(res.mode, "sapi5_offline");
        assert!(player.state().worker_started);

        player.stop();
        assert!(!player.state().speaking);
        player.shutdown();
        assert!(!player.state().worker_started);
    }

    #[test]
    fn online_tts_respects_airgap_and_gracefully_handles_loopback_audio() {
        let cfg = Arc::new(ConfigStore::new());
        cfg.set_value("/network/airgapMode", json!(true)).unwrap();
        let player = TtsPlayer::new(Arc::clone(&cfg), None);

        let blocked = player.speak(&TtsRequest {
            text: "hello".to_string(),
            lang_hint: "en".to_string(),
            online: true,
            ..Default::default()
        });
        assert!(!blocked.success);
        assert_eq!(blocked.error_code, "E_AIRGAP_BLOCKED");

        // 关闭 airgap，使用本地 loopback WAV mock 测试在线拉取与 winmm.dll 调用及打断清理
        cfg.set_value("/network/airgapMode", json!(false)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let wav = minimal_silent_wav_bytes();
        let wav_len = wav.len();
        let srv = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {wav_len}\r\nConnection: close\r\n\r\n"
            );
            s.write_all(hdr.as_bytes()).unwrap();
            s.write_all(&wav).unwrap();
        });

        let out = player.speak(&TtsRequest {
            text: "hello".to_string(),
            lang_hint: "en".to_string(),
            online: true,
            endpoint_override: Some(format!("http://{addr}/tts")),
            ..Default::default()
        });
        // 在有声卡环境下 success=true；在无声卡 CI 虚拟机中优雅降级 degraded_no_audio=true 而不崩溃
        assert!(out.success || out.degraded_no_audio, "unexpected outcome: {out:?}");
        player.stop();
        assert!(!player.state().online_active);
        assert!(!player.state().speaking);

        srv.join().unwrap();
    }

    #[test]
    fn online_tts_mci_actor_handles_cross_thread_speak_and_stop_cleanly() {
        let cfg = Arc::new(ConfigStore::new());
        let player = Arc::new(TtsPlayer::new(cfg, None));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let wav = minimal_silent_wav_bytes();
        let wav_len = wav.len();
        let srv = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {wav_len}\r\nConnection: close\r\n\r\n"
            );
            s.write_all(hdr.as_bytes()).unwrap();
            s.write_all(&wav).unwrap();
            let _ = s.flush();
            let _ = s.shutdown(std::net::Shutdown::Write);
        });

        // 在短命子线程 A 中发起在线朗读后立即退出线程（模拟异步 RPC 工作线程退出）
        let p_a = Arc::clone(&player);
        let url = format!("http://{addr}/tts");
        let t_a = thread::spawn(move || {
            p_a.speak(&TtsRequest {
                text: "cross thread audio".to_string(),
                lang_hint: "en".to_string(),
                online: true,
                endpoint_override: Some(url),
                ..Default::default()
            })
        });
        let out = t_a.join().unwrap();
        assert!(out.success || out.degraded_no_audio, "unexpected outcome: {out:?}");

        // 在完全不同的子线程 B 中停止并清理
        let p_b = Arc::clone(&player);
        let t_b = thread::spawn(move || {
            p_b.stop();
        });
        t_b.join().unwrap();

        assert!(!player.state().online_active);
        assert!(!player.state().speaking);
        player.shutdown();
        srv.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn mci_mailboxes_allocate_unique_aliases_across_concurrent_instances() {
        let a = winmm_dyn::MciMailbox::new().expect("mailbox a");
        let b = winmm_dyn::MciMailbox::new().expect("mailbox b");
        assert_ne!(a.alias, b.alias);
        assert!(a.alias.starts_with(ONLINE_MCI_ALIAS_PREFIX));
        assert!(b.alias.starts_with(ONLINE_MCI_ALIAS_PREFIX));
    }

    #[test]
    fn online_tts_rejects_unsafe_or_remote_plaintext_endpoints() {
        let cfg = Arc::new(ConfigStore::new());
        let player = TtsPlayer::new(cfg, None);
        for bad_ep in [
            "http://169.254.169.254/latest/meta-data",
            "http://remote.example.com/tts",
            "https://metadata.google.internal/computeMetadata/v1/",
            "ftp://127.0.0.1/tts",
        ] {
            let out = player.speak(&TtsRequest {
                text: "hello".to_string(),
                lang_hint: "en".to_string(),
                online: true,
                endpoint_override: Some(bad_ep.to_string()),
                ..Default::default()
            });
            assert!(!out.success, "expected rejection for '{bad_ep}'");
            assert_eq!(out.error_code, "INVALID_ENDPOINT");
        }
    }
}
