// ─────────────────────────────────────────────────────────────────────────────
// quicklook/audio_player.rs — 零 WebView2 / 零外部依赖 Win32 MCI 原生音频播放控制器
//
// 通过 Windows 系统内置 winmm.dll `mciSendStringW` 实现 MP3/WAV/M4A/WMA/AAC
// 真播放、暂停、时间轴 Seek、音量与静音控制，确保 QuickLook 100% 脱离 WebView2。
// ─────────────────────────────────────────────────────────────────────────────

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicU64, Ordering};

#[link(name = "winmm")]
unsafe extern "system" {
    fn mciSendStringW(
        lpsz_command: *const u16,
        lpsz_return_string: *mut u16,
        cch_return: u32,
        hwnd_callback: *mut core::ffi::c_void,
    ) -> u32;
}

static NEXT_ALIAS_ID: AtomicU64 = AtomicU64::new(1);

fn mci_exec(cmd: &str) -> Result<String, u32> {
    let wide: Vec<u16> = OsStr::new(cmd).encode_wide().chain(Some(0)).collect();
    let mut out = [0u16; 256];
    let err = unsafe {
        mciSendStringW(
            wide.as_ptr(),
            out.as_mut_ptr(),
            out.len() as u32,
            std::ptr::null_mut(),
        )
    };
    if err != 0 {
        return Err(err);
    }
    let len = out.iter().position(|&c| c == 0).unwrap_or(out.len());
    Ok(String::from_utf16_lossy(&out[..len]).trim().to_string())
}

pub struct NativeAudioPlayer {
    alias: String,
    opened_path: String,
    opened: bool,
    playing: bool,
    muted: bool,
    volume_pct: u32,
    duration_ms: u64,
    last_error: Option<String>,
}

impl NativeAudioPlayer {
    pub fn new() -> Self {
        let id = NEXT_ALIAS_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            alias: format!("t3k_ql_aud_{id}"),
            opened_path: String::new(),
            opened: false,
            playing: false,
            muted: false,
            volume_pct: 85,
            duration_ms: 0,
            last_error: None,
        }
    }

    pub fn open(&mut self, path: &str) -> bool {
        self.close();
        if path.trim().is_empty() {
            return false;
        }
        // MCI 不接受含双引号的未转义路径
        let safe_path = path.replace('"', "");
        let cmd = format!("open \"{safe_path}\" type mpegvideo alias {}", self.alias);
        let ok = mci_exec(&cmd).is_ok()
            || mci_exec(&format!("open \"{safe_path}\" alias {}", self.alias)).is_ok();
        if !ok {
            self.last_error = Some(crate::i18n::tr_zh_str(
                "系统原生音频编码器暂不支持直接播放该格式，请点击「打开」使用外部播放器",
            ));
            return false;
        }
        let _ = mci_exec(&format!("set {} time format milliseconds", self.alias));
        if let Ok(len_str) = mci_exec(&format!("status {} length", self.alias)) {
            self.duration_ms = len_str.parse::<u64>().unwrap_or(0);
        }
        self.opened = true;
        self.opened_path = path.to_string();
        self.playing = false;
        self.last_error = None;
        self.apply_volume();
        true
    }

    pub fn play(&mut self) -> bool {
        if !self.opened {
            return false;
        }
        // 播到末尾再点播放时自动从头重播
        let pos = self.position_ms();
        if self.duration_ms > 500 && pos + 200 >= self.duration_ms {
            let _ = mci_exec(&format!("seek {} to start", self.alias));
        }
        if mci_exec(&format!("play {}", self.alias)).is_ok() {
            self.playing = true;
            self.apply_volume();
            return true;
        }
        false
    }

    pub fn pause(&mut self) {
        if !self.opened {
            return;
        }
        let _ = mci_exec(&format!("pause {}", self.alias));
        self.playing = false;
    }

    pub fn toggle(&mut self) -> bool {
        if self.is_playing() {
            self.pause();
            false
        } else {
            self.play()
        }
    }

    pub fn seek_ms(&mut self, target_ms: u64) {
        if !self.opened {
            return;
        }
        let clamped = target_ms.min(self.duration_ms.max(1));
        if self.playing {
            let _ = mci_exec(&format!("play {} from {clamped}", self.alias));
        } else {
            let _ = mci_exec(&format!("seek {} to {clamped}", self.alias));
        }
    }

    pub fn set_volume_pct(&mut self, pct: u32) {
        self.volume_pct = pct.min(100);
        if self.volume_pct > 0 {
            self.muted = false;
        }
        self.apply_volume();
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.apply_volume();
    }

    fn apply_volume(&self) {
        if !self.opened {
            return;
        }
        let vol = if self.muted { 0 } else { self.volume_pct * 10 }; // MCI 0..=1000
        let _ = mci_exec(&format!("setaudio {} volume to {vol}", self.alias));
    }

    pub fn position_ms(&mut self) -> u64 {
        if !self.opened {
            return 0;
        }
        if let Ok(mode) = mci_exec(&format!("status {} mode", self.alias)) {
            self.playing = mode.eq_ignore_ascii_case("playing");
        }
        mci_exec(&format!("status {} position", self.alias))
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub fn is_opened(&self) -> bool {
        self.opened
    }

    pub fn is_playing(&mut self) -> bool {
        if !self.opened {
            return false;
        }
        if let Ok(mode) = mci_exec(&format!("status {} mode", self.alias)) {
            self.playing = mode.eq_ignore_ascii_case("playing");
        }
        self.playing
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn volume_pct(&self) -> u32 {
        self.volume_pct
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn close(&mut self) {
        if self.opened {
            let _ = mci_exec(&format!("stop {}", self.alias));
            let _ = mci_exec(&format!("close {}", self.alias));
        }
        self.opened = false;
        self.playing = false;
        self.duration_ms = 0;
        self.opened_path.clear();
        self.last_error = None;
    }
}

impl Drop for NativeAudioPlayer {
    fn drop(&mut self) {
        self.close();
    }
}
