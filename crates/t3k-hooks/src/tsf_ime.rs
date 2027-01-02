//! Windows 10/11 TSF (`ITfInputProcessorProfileMgr`) 与每窗独立输入法能力探测底座。
//!
//! 领域不变量（兼容 Win10/11 全版本 × 搜狗/微软拼音/微信/小狼毫/日韩/纯英文输入法 × 每窗独立/全局共享模式）：
//! 1. 通过 `SPI_GETTHREADLOCALINPUTSETTINGS (0x104E)` 准确识别系统当前是「每窗独立输入法」还是「全局共享输入法」；
//! 2. 在 Win10/11 下，搜狗拼音与微软拼音共享同一个 `0x08040804` 32 位 HKL，必须经由 TSF `ITfInputProcessorProfileMgr`
//!    精确读取并还原 `(profile_type, langid, clsid, guid_profile)`，严禁裸发 `WM_INPUTLANGCHANGEREQUEST(0x08040804)` 踢飞用户第三方输入法；
//! 3. 所有跨窗口 IME 探测严格限定 `SMTO_ABORTIFHUNG` + `25ms` 超时上限，绝不在任何低级钩子线程或持锁区间内阻塞。

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, GUID_TFCAT_TIP_KEYBOARD, ITfInputProcessorProfileMgr,
    TF_INPUTPROCESSORPROFILE, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
    TF_PROFILETYPE_INPUTPROCESSOR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, SMTO_ABORTIFHUNG, SPI_GETTHREADLOCALINPUTSETTINGS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SendMessageTimeoutW, SystemParametersInfoW,
};
use windows::core::GUID;

#[cfg(windows)]
#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetDefaultIMEWnd(hwnd: HWND) -> HWND;
}

const WM_IME_CONTROL_MSG: u32 = 0x0283;
const IMC_GETOPENSTATUS_CMD: usize = 0x0005;
const IME_STATUS_PROBE_TIMEOUT_MS: u32 = 25;

/// 平台无关的 Windows TSF 输入法配置文件快照（精准区分共享同一 `0x0804` HKL 的搜狗/微软/微信/小狼毫等 TIP）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TsfInputProfile {
    pub profile_type: u32,
    pub langid: u16,
    pub clsid: [u8; 16],
    pub guid_profile: [u8; 16],
    pub hkl: isize,
}

impl TsfInputProfile {
    /// 是否为有效可还原的 TSF 文本输入服务（如搜狗拼音、微软拼音、微信输入法、小狼毫、日韩 IME）。
    #[inline]
    pub fn is_tsf_tip(&self) -> bool {
        self.profile_type == TF_PROFILETYPE_INPUTPROCESSOR
            && self.langid != 0
            && self.clsid != [0u8; 16]
            && self.guid_profile != [0u8; 16]
    }

    /// 是否为纯英文键盘布局（主语言 ID 为 `LANG_ENGLISH = 0x09`）。
    #[inline]
    pub fn is_english(&self) -> bool {
        (self.langid & 0x03FF) == 0x09
    }

    /// 是否为有效非英文 TSF 输入法（需要防止被远控客户端意外漂移到英文或系统默认拼音）。
    #[inline]
    pub fn is_non_english_tip(&self) -> bool {
        self.is_tsf_tip() && !self.is_english()
    }
}

#[inline]
fn guid_to_bytes(g: GUID) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&g.data1.to_le_bytes());
    out[4..6].copy_from_slice(&g.data2.to_le_bytes());
    out[6..8].copy_from_slice(&g.data3.to_le_bytes());
    out[8..16].copy_from_slice(&g.data4);
    out
}

#[inline]
fn bytes_to_guid(b: [u8; 16]) -> GUID {
    GUID {
        data1: u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        data2: u16::from_le_bytes([b[4], b[5]]),
        data3: u16::from_le_bytes([b[6], b[7]]),
        data4: [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    }
}

struct ScopedComSta {
    should_uninit: bool,
}

impl ScopedComSta {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // S_OK (0) 或 S_FALSE (1) 表示本次调用递增了 COM 引用计数，离开时必须成对 CoUninitialize；
        // RPC_E_CHANGED_MODE 表示线程已初始化为 MTA，绝不得调用 CoUninitialize。
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ScopedComSta {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// 查询 Windows 系统是否启用了「允许我为每个应用窗口使用不同的输入法」(`SPI_GETTHREADLOCALINPUTSETTINGS`)。
///
/// 兼容 Win10/11 全版本；若系统 API 失败则返回 `false`（走全局保守路径，绝不崩溃）。
pub fn query_per_window_input_method_win32() -> bool {
    let mut enabled: i32 = 0;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETTHREADLOCALINPUTSETTINGS,
            0,
            Some((&mut enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && enabled != 0
}

/// 非阻塞有界探测指定窗口当前 IME 组字态是否打开（`IMC_GETOPENSTATUS`，25ms `SMTO_ABORTIFHUNG` 护栏）。
///
/// 返回：
/// - `Some(true)`：目标窗口当前处于中文/CJK 组字输入态；
/// - `Some(false)`：目标窗口当前处于英文半角/关闭态；
/// - `None`：窗口无效、无默认 IME 窗或目标线程繁忙超时（调用方按未知态保守处理）。
pub fn query_ime_open_status_win32(hwnd: usize) -> Option<bool> {
    if hwnd == 0 {
        return None;
    }
    let h = HWND(hwnd as *mut core::ffi::c_void);
    if !unsafe { IsWindow(Some(h)).as_bool() } {
        return None;
    }
    #[cfg(windows)]
    {
        let ime_wnd = unsafe { ImmGetDefaultIMEWnd(h) };
        if ime_wnd.0.is_null() || !unsafe { IsWindow(Some(ime_wnd)).as_bool() } {
            return None;
        }
        let mut status: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                ime_wnd,
                WM_IME_CONTROL_MSG,
                WPARAM(IMC_GETOPENSTATUS_CMD),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                IME_STATUS_PROBE_TIMEOUT_MS,
                Some(&mut status),
            )
        };
        if ok.0 == 0 {
            return None;
        }
        Some(status != 0)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 读取当前线程/会话活跃的 Windows TSF 键盘输入法 Profile（精确识别搜狗、微软拼音、微信输入法、小狼毫等）。
pub fn capture_active_tsf_profile_win32() -> Option<TsfInputProfile> {
    let _com = ScopedComSta::enter();
    let mgr: ITfInputProcessorProfileMgr =
        unsafe { CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) }
            .ok()?;
    let mut raw = TF_INPUTPROCESSORPROFILE::default();
    unsafe { mgr.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut raw) }.ok()?;
    if raw.dwProfileType == 0 && raw.langid == 0 {
        return None;
    }
    Some(TsfInputProfile {
        profile_type: raw.dwProfileType,
        langid: raw.langid,
        clsid: guid_to_bytes(raw.clsid),
        guid_profile: guid_to_bytes(raw.guidProfile),
        hkl: raw.hkl.0 as isize,
    })
}

/// 通过 TSF `ITfInputProcessorProfileMgr::ActivateProfile` 精准激活指定输入法 Profile（避免 `0x0804` HKL 碰撞踢飞搜狗）。
pub fn activate_tsf_profile_win32(profile: &TsfInputProfile) -> bool {
    if !profile.is_tsf_tip() {
        return false;
    }
    let _com = ScopedComSta::enter();
    let Ok(mgr) = (unsafe {
        CoCreateInstance::<_, ITfInputProcessorProfileMgr>(
            &CLSID_TF_InputProcessorProfiles,
            None,
            CLSCTX_INPROC_SERVER,
        )
    }) else {
        return false;
    };
    let clsid = bytes_to_guid(profile.clsid);
    let guid_profile = bytes_to_guid(profile.guid_profile);
    let hkl = HKL(profile.hkl as *mut core::ffi::c_void);
    unsafe {
        mgr.ActivateProfile(
            profile.profile_type,
            profile.langid,
            &clsid,
            &guid_profile,
            hkl,
            TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsf_profile_classification_and_guid_roundtrip_preserve_identity() {
        let sogou_clsid = GUID::from_u128(0xE7EA138E_69F8_11D7_A6EA_00065B844310);
        let sogou_guid = GUID::from_u128(0xE7EA138F_69F8_11D7_A6EA_00065B844310);
        let clsid_bytes = guid_to_bytes(sogou_clsid);
        let guid_bytes = guid_to_bytes(sogou_guid);
        assert_eq!(bytes_to_guid(clsid_bytes), sogou_clsid);
        assert_eq!(bytes_to_guid(guid_bytes), sogou_guid);

        let sogou = TsfInputProfile {
            profile_type: TF_PROFILETYPE_INPUTPROCESSOR,
            langid: 0x0804,
            clsid: clsid_bytes,
            guid_profile: guid_bytes,
            hkl: 0x0804_0804,
        };
        assert!(sogou.is_tsf_tip());
        assert!(!sogou.is_english());
        assert!(sogou.is_non_english_tip());

        let en_us = TsfInputProfile {
            profile_type: 2, // TF_PROFILETYPE_KEYBOARDLAYOUT
            langid: 0x0409,
            clsid: [0u8; 16],
            guid_profile: [0u8; 16],
            hkl: 0x0409_0409,
        };
        assert!(!en_us.is_tsf_tip());
        assert!(en_us.is_english());
        assert!(!en_us.is_non_english_tip());
    }
}
