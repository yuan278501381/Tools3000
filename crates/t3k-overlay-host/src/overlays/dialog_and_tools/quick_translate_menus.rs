//! 划词翻译原生 Win32 下拉菜单、划词悬浮球 (`Tools3000_SelectionTranslateOrb`) 与数据解析辅助。
//!
//! 从 `quick_translate_ui.rs` 拆分以严控单文件行数 `<= 2200` 行，职责单一清晰：
//! - 源语种 / 目标语种（智能自动 + 10 语种 + OpenCC 3 项简繁预设 + 打开设置）/ 动态引擎 `TrackPopupMenuEx` 菜单；
//! - `SelectionTranslateBadge` 划词悬浮球生命周期与 `selection_badge_wnd_proc`；
//! - 剪贴板 UTF-16 写入、简繁转换载荷构建、词典 JSON 解析与英文单词判定。

use std::ffi::c_void;
use std::mem::size_of;

use serde_json::json;
use t3k_graphics::{RectF, RectI};
use t3k_overlays::quick_translate::{
    SUPPORTED_TRANSLATE_LANGUAGES, ZH_CONVERT_TARGET_AUTO, ZH_CONVERT_TARGET_SIMP,
    ZH_CONVERT_TARGET_TRAD,
};
use t3k_overlays::{QuickTranslatePopup, SelectionTranslateTrigger};
use windows::Win32::Foundation::{
    GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, IDC_HAND, KillTimer, LoadCursorW,
    MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SC_CONTEXTHELP, SC_KEYMENU,
    SetCursor, SetForegroundWindow, SetTimer, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TPM_TOPALIGN, TrackPopupMenuEx, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_HELP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SETCURSOR, WM_SYSCOMMAND,
    WM_TIMER,
};
use windows::core::PCWSTR;

use super::super::quick_translate::{CLASS_SELECTION_TRANSLATE_BADGE, QuickDictionaryEntry};
use super::super::{global_quick_translate_popup, global_selection_translate_badge};
use super::{QuickTranslateProviderOption, is_zh_ui, render_selection_badge_scene_d2d};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    overlay_effective_scale_for_point, place_popup_near_cursor, query_monitor_work_area_at_point,
};
use crate::theme_sync::OverlayThemeHub;

pub enum SourceMenuChoice {
    Auto,
    Lang(&'static str),
}

pub enum TargetMenuChoice {
    Auto,
    Lang(&'static str),
    ZhConvert(&'static str),
    OpenSettings,
}

pub enum ProviderMenuChoice {
    Select(String, String, String),
    OpenSettings,
}

/// QT-05: 源语种原生 `TrackPopupMenuEx` 下拉菜单。
pub fn show_source_lang_popup_menu(
    hwnd_raw: usize,
    anchor: RectF,
    current_source: &str,
    i18n: &OverlayI18n,
) -> Option<SourceMenuChoice> {
    if hwnd_raw == 0 || cfg!(test) {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let zh = is_zh_ui(i18n);
    const CMD_AUTO: usize = 4001;
    const CMD_LANG_BASE: usize = 4100;

    let auto_lbl = to_wide_null(if zh {
        "自动检测语言"
    } else {
        "Auto-detect language"
    });
    let auto_chk = if current_source.eq_ignore_ascii_case("auto") || current_source.is_empty() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    unsafe {
        let _ = AppendMenuW(
            menu,
            MF_STRING | auto_chk,
            CMD_AUTO,
            PCWSTR(auto_lbl.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (idx, entry) in SUPPORTED_TRANSLATE_LANGUAGES.iter().enumerate() {
        let lbl = to_wide_null(if zh { entry.zh_menu } else { entry.en_menu });
        let chk = if current_source.eq_ignore_ascii_case(entry.code) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | chk,
                CMD_LANG_BASE + idx,
                PCWSTR(lbl.as_ptr()),
            );
        }
    }

    let mut pt = POINT {
        x: anchor.left.round() as i32,
        y: (anchor.bottom + 3.0).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    let res = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = res.0 as usize;
    if cmd == CMD_AUTO {
        return Some(SourceMenuChoice::Auto);
    }
    if cmd >= CMD_LANG_BASE && (cmd - CMD_LANG_BASE) < SUPPORTED_TRANSLATE_LANGUAGES.len() {
        return Some(SourceMenuChoice::Lang(
            SUPPORTED_TRANSLATE_LANGUAGES[cmd - CMD_LANG_BASE].code,
        ));
    }
    None
}

/// QT-05: 目标语种原生 `TrackPopupMenuEx` 下拉菜单（智能自动 + 10 语种 + OpenCC 3 项简繁预设 + 打开设置）。
pub fn show_target_lang_popup_menu(
    hwnd_raw: usize,
    anchor: RectF,
    current_target: &str,
    i18n: &OverlayI18n,
) -> Option<TargetMenuChoice> {
    if hwnd_raw == 0 || cfg!(test) {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let zh = is_zh_ui(i18n);
    const CMD_AUTO: usize = 5001;
    const CMD_LANG_BASE: usize = 5100;
    const CMD_ZH_AUTO: usize = 5201;
    const CMD_ZH_TRAD: usize = 5202;
    const CMD_ZH_SIMP: usize = 5203;
    const CMD_SETTINGS: usize = 5300;

    let auto_lbl = to_wide_null(if zh {
        "智能自动（按设置双向互译）"
    } else {
        "Smart Auto (Bidirectional)"
    });
    let auto_chk = if current_target.eq_ignore_ascii_case("auto") || current_target.is_empty() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    unsafe {
        let _ = AppendMenuW(
            menu,
            MF_STRING | auto_chk,
            CMD_AUTO,
            PCWSTR(auto_lbl.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (idx, entry) in SUPPORTED_TRANSLATE_LANGUAGES.iter().enumerate() {
        let lbl = to_wide_null(if zh { entry.zh_menu } else { entry.en_menu });
        let chk = if current_target.eq_ignore_ascii_case(entry.code) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | chk,
                CMD_LANG_BASE + idx,
                PCWSTR(lbl.as_ptr()),
            );
        }
    }

    // OpenCC 3 项离线简繁转换预设
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (cmd_id, code, zh_txt, en_txt) in [
        (
            CMD_ZH_AUTO,
            ZH_CONVERT_TARGET_AUTO,
            "离线简繁互转 · 自动方向 (OpenCC)",
            "Offline Simp/Trad · Auto (OpenCC)",
        ),
        (
            CMD_ZH_TRAD,
            ZH_CONVERT_TARGET_TRAD,
            "离线简体 -> 繁体中文 (OpenCC)",
            "Offline Simplified -> Traditional (OpenCC)",
        ),
        (
            CMD_ZH_SIMP,
            ZH_CONVERT_TARGET_SIMP,
            "离线繁体 -> 简体中文 (OpenCC)",
            "Offline Traditional -> Simplified (OpenCC)",
        ),
    ] {
        let lbl = to_wide_null(if zh { zh_txt } else { en_txt });
        let chk = if current_target == code {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING | chk, cmd_id, PCWSTR(lbl.as_ptr()));
        }
    }

    let set_lbl = to_wide_null(if zh {
        "打开翻译引擎与互译设置..."
    } else {
        "Open Translation Settings..."
    });
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, PCWSTR(set_lbl.as_ptr()));
    }

    let mut pt = POINT {
        x: anchor.left.round() as i32,
        y: (anchor.bottom + 3.0).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    let res = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = res.0 as usize;
    match cmd {
        CMD_AUTO => Some(TargetMenuChoice::Auto),
        CMD_ZH_AUTO => Some(TargetMenuChoice::ZhConvert(ZH_CONVERT_TARGET_AUTO)),
        CMD_ZH_TRAD => Some(TargetMenuChoice::ZhConvert(ZH_CONVERT_TARGET_TRAD)),
        CMD_ZH_SIMP => Some(TargetMenuChoice::ZhConvert(ZH_CONVERT_TARGET_SIMP)),
        CMD_SETTINGS => Some(TargetMenuChoice::OpenSettings),
        _ if cmd >= CMD_LANG_BASE && (cmd - CMD_LANG_BASE) < SUPPORTED_TRANSLATE_LANGUAGES.len() => {
            Some(TargetMenuChoice::Lang(
                SUPPORTED_TRANSLATE_LANGUAGES[cmd - CMD_LANG_BASE].code,
            ))
        }
        _ => None,
    }
}

/// QT-05: 动态翻译引擎原生 `TrackPopupMenuEx` 下拉菜单。
pub fn show_provider_popup_menu(
    hwnd_raw: usize,
    anchor: RectF,
    current_engine_id: &str,
    providers: &[QuickTranslateProviderOption],
    i18n: &OverlayI18n,
) -> Option<ProviderMenuChoice> {
    if hwnd_raw == 0 || cfg!(test) {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return None;
    };
    let zh = is_zh_ui(i18n);
    const CMD_PROV_BASE: usize = 6100;
    const CMD_SETTINGS: usize = 6300;

    for (idx, p) in providers.iter().enumerate() {
        let lbl = to_wide_null(&p.label);
        let chk = if p.id.eq_ignore_ascii_case(current_engine_id) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        unsafe {
            let _ = AppendMenuW(
                menu,
                MF_STRING | chk,
                CMD_PROV_BASE + idx,
                PCWSTR(lbl.as_ptr()),
            );
        }
    }
    let set_lbl = to_wide_null(if zh {
        "配置翻译引擎..."
    } else {
        "Configure Translation Providers..."
    });
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, PCWSTR(set_lbl.as_ptr()));
    }

    let mut pt = POINT {
        x: anchor.left.round() as i32,
        y: (anchor.bottom + 3.0).round() as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let _ = SetForegroundWindow(hwnd);
    }
    let flags = (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
    let res = unsafe { TrackPopupMenuEx(menu, flags, pt.x, pt.y, hwnd, None) };
    unsafe {
        let _ = DestroyMenu(menu);
        let _ = SetForegroundWindow(hwnd);
    }
    let cmd = res.0 as usize;
    if cmd == CMD_SETTINGS {
        return Some(ProviderMenuChoice::OpenSettings);
    }
    if cmd >= CMD_PROV_BASE && (cmd - CMD_PROV_BASE) < providers.len() {
        let p = &providers[cmd - CMD_PROV_BASE];
        return Some(ProviderMenuChoice::Select(
            p.id.clone(),
            p.label.clone(),
            p.detail.clone(),
        ));
    }
    None
}

const TIMER_ID_ORB_AUTOHIDE: usize = 0x30D1;
const TIMER_ID_ORB_FADE: usize = 0x30D2;

/// 划词悬浮球触发按钮 (`Tools3000_SelectionTranslateOrb`)。
#[derive(Debug, Clone)]
pub struct SelectionTranslateBadge {
    pub visible: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub fade_alpha: u8,
    pub rect: RectI,
    pub anchor_pt: (i32, i32),
    pub selected_text: String,
    pub hwnd_raw: usize,
}

impl Default for SelectionTranslateBadge {
    fn default() -> Self {
        Self {
            visible: false,
            hovered: false,
            pressed: false,
            fade_alpha: 248,
            rect: RectI::from_xywh(400, 300, 32, 32),
            anchor_pt: (400, 300),
            selected_text: String::new(),
            hwnd_raw: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionBadgeClickOutcome {
    OpenDirectPopup { pt: (i32, i32), text: String },
    NotifyOrbClicked { x: i32, y: i32 },
}

impl SelectionTranslateBadge {
    pub fn show_near_selection(
        &mut self,
        anchor_pt: (i32, i32),
        work_area: RectI,
        selected_text: &str,
    ) {
        let scale = overlay_effective_scale_for_point(anchor_pt);
        let size = (32.0 * scale).round().clamp(28.0, 56.0) as i32;
        let offset = (12.0 * scale).round() as i32;
        let effective_work = if work_area.is_valid() {
            work_area
        } else {
            query_monitor_work_area_at_point(anchor_pt)
        };
        self.rect =
            place_popup_near_cursor(anchor_pt, (size, size), (offset, offset), effective_work, 6);
        self.anchor_pt = anchor_pt;
        self.selected_text = QuickTranslatePopup::sanitize_and_trim_input(selected_text, 4000);
        self.hovered = false;
        self.pressed = false;
        self.fade_alpha = 248;
        self.visible = true;
        let _ = self.render_badge();
        self.arm_auto_hide_timer(SelectionTranslateTrigger::AUTO_HIDE_DELAY_MS);
        self.notify_orb_rect(true);
    }

    pub(crate) fn arm_auto_hide_timer(&self, delay_ms: u32) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_FADE);
            let _ = SetTimer(Some(hwnd), TIMER_ID_ORB_AUTOHIDE, delay_ms.max(200), None);
        }
    }

    pub(crate) fn pause_auto_hide_timer(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_AUTOHIDE);
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_FADE);
        }
    }

    pub(crate) fn start_fade_out_timer(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_ORB_AUTOHIDE);
            let _ = SetTimer(Some(hwnd), TIMER_ID_ORB_FADE, 16, None);
        }
    }

    fn notify_orb_rect(&self, visible: bool) {
        if !OverlayIpcClient::global().has_pipe_session() {
            return;
        }
        let _ = OverlayIpcClient::global().notify_host(
            "translate.orbRectChanged",
            json!({
                "visible": visible,
                "hwnd": self.hwnd_raw,
                "rect": {
                    "left": self.rect.left,
                    "top": self.rect.top,
                    "right": self.rect.right,
                    "bottom": self.rect.bottom
                }
            }),
        );
    }

    pub fn render_badge(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SELECTION_TRANSLATE_BADGE,
            "Tools3000 Selection Translate Orb",
            Some(selection_badge_wnd_proc),
            IDC_HAND,
            rect,
            false,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let hovered = self.hovered || self.pressed;
        let alpha = self.fade_alpha.max(1);
        let i18n = OverlayI18n::global();
        present_layered_glass_d2d_window(
            "selection_translate_badge",
            hwnd,
            rect,
            10,
            alpha,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                render_selection_badge_scene_d2d(
                    gfx, rt, bounds, hovered, palette, style, bg_ctx, i18n,
                );
            },
        )
    }

    pub fn hide(&mut self) {
        self.pause_auto_hide_timer();
        self.pressed = false;
        self.hovered = false;
        if self.visible {
            self.visible = false;
            hide_native_window("selection_translate_badge", self.hwnd_raw);
            self.notify_orb_rect(false);
        }
    }

    pub fn build_selection_orb_clicked_payload(x: i32, y: i32) -> serde_json::Value {
        json!({ "x": x, "y": y })
    }

    pub fn handle_click(&mut self) -> SelectionBadgeClickOutcome {
        let pt = self.anchor_pt;
        let trimmed = self.selected_text.trim().to_string();
        self.hide();
        if trimmed.is_empty() {
            SelectionBadgeClickOutcome::NotifyOrbClicked { x: pt.0, y: pt.1 }
        } else {
            SelectionBadgeClickOutcome::OpenDirectPopup { pt, text: trimmed }
        }
    }
}

pub(crate) fn is_single_lookup_word(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && t.len() <= 40
        && !t.contains(char::is_whitespace)
        && t.chars()
            .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
}

pub(crate) fn write_text_to_clipboard_utf16(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * size_of::<u16>();
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

pub(crate) fn build_convert_chinese_script_payload(text: &str, to_trad: bool) -> serde_json::Value {
    json!({
        "text": text,
        "direction": if to_trad { "s2t" } else { "t2s" },
        "toTraditional": to_trad,
        "target": if to_trad { "zh-TW" } else { "zh-CN" },
    })
}

/// 按简繁模式代码构造 `translate.convertChineseScript` 请求载荷：
/// `ZH_CONVERT_TARGET_AUTO` 严格发送 `"direction": "auto"` 且绝不携带 `"toTraditional"`，避免 P1 强制误判为转简体。
pub(crate) fn build_convert_chinese_script_payload_for_mode(
    text: &str,
    mode_code: &str,
) -> serde_json::Value {
    match mode_code.trim() {
        ZH_CONVERT_TARGET_TRAD => json!({
            "text": text,
            "direction": "s2t",
            "toTraditional": true,
            "target": "zh-TW",
            "mode": ZH_CONVERT_TARGET_TRAD,
        }),
        ZH_CONVERT_TARGET_SIMP => json!({
            "text": text,
            "direction": "t2s",
            "toTraditional": false,
            "target": "zh-CN",
            "mode": ZH_CONVERT_TARGET_SIMP,
        }),
        _ => json!({
            "text": text,
            "direction": "auto",
            "mode": ZH_CONVERT_TARGET_AUTO,
        }),
    }
}

pub(crate) fn parse_dictionary_response(
    resp: &serde_json::Value,
    fallback_word: &str,
) -> Option<QuickDictionaryEntry> {
    let ok = resp
        .get("success")
        .or_else(|| resp.get("ok"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if !ok {
        return None;
    }
    let word = resp
        .get("word")
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_word)
        .to_string();

    let phonetic_flat = resp
        .get("phonetic")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let phonetic_us = resp
        .get("phoneticUs")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let phonetic_uk = resp
        .get("phoneticUk")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let phonetic = if !phonetic_flat.is_empty() {
        phonetic_flat.to_string()
    } else if !phonetic_us.is_empty() && !phonetic_uk.is_empty() && phonetic_us != phonetic_uk {
        format!("US {phonetic_us}  UK {phonetic_uk}")
    } else if !phonetic_us.is_empty() {
        phonetic_us.to_string()
    } else {
        phonetic_uk.to_string()
    };

    let mut part_of_speech = resp
        .get("partOfSpeech")
        .or_else(|| resp.get("pos"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let collect_strs = |key: &str| -> Vec<String> {
        resp.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        v.as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut definitions = collect_strs("definitions");
    let mut examples = collect_strs("examples");

    if let Some(meanings) = resp.get("meanings").and_then(|v| v.as_array()) {
        let multi_meaning = meanings.len() > 1;
        for m in meanings {
            let m_pos = m
                .get("partOfSpeech")
                .or_else(|| m.get("pos"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if part_of_speech.is_empty() && !m_pos.is_empty() {
                part_of_speech = m_pos.to_string();
            }
            if let Some(defs) = m.get("definitions").and_then(|v| v.as_array()) {
                for d in defs {
                    if let Some(ds) = d.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        if multi_meaning && !m_pos.is_empty() {
                            definitions.push(format!("[{m_pos}] {ds}"));
                        } else {
                            definitions.push(ds.to_string());
                        }
                    }
                }
            }
            if let Some(exs) = m.get("examples").and_then(|v| v.as_array()) {
                for ex in exs {
                    if let Some(es) = ex.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        examples.push(es.to_string());
                    }
                }
            }
        }
    }

    if phonetic.is_empty() && definitions.is_empty() {
        return None;
    }
    Some(QuickDictionaryEntry {
        word,
        phonetic,
        part_of_speech,
        definitions,
        examples,
    })
}

pub(crate) unsafe extern "system" fn selection_badge_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_SETCURSOR => {
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_HAND) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.pause_auto_hide_timer();
                if !g.hovered || g.fade_alpha < 248 {
                    g.hovered = true;
                    g.fade_alpha = 248;
                    let _ = g.render_badge();
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                if g.hovered {
                    g.hovered = false;
                    if g.visible {
                        let _ = g.render_badge();
                    }
                }
                if g.visible && !g.pressed {
                    g.arm_auto_hide_timer(SelectionTranslateTrigger::AUTO_HIDE_AFTER_LEAVE_MS);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.pause_auto_hide_timer();
                g.pressed = true;
                let _ = g.render_badge();
            }
            unsafe {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Ok(mut g) = global_selection_translate_badge().try_lock()
                && g.pressed
            {
                g.pressed = false;
                if g.visible {
                    let _ = g.render_badge();
                }
            }
            if msg == WM_CANCELMODE && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let outcome = global_selection_translate_badge()
                .lock()
                .ok()
                .and_then(|mut g| {
                    g.pressed = false;
                    let w = g.rect.width().max(1);
                    let h = g.rect.height().max(1);
                    let inside = x >= -4 && x <= w + 4 && y >= -4 && y <= h + 4;
                    if inside {
                        Some(g.handle_click())
                    } else {
                        if g.visible {
                            let _ = g.render_badge();
                            g.arm_auto_hide_timer(
                                SelectionTranslateTrigger::AUTO_HIDE_AFTER_LEAVE_MS,
                            );
                        }
                        None
                    }
                });
            match outcome {
                Some(SelectionBadgeClickOutcome::OpenDirectPopup { pt, text }) => {
                    if let Ok(mut qt) = global_quick_translate_popup().lock() {
                        let work = query_monitor_work_area_at_point(pt);
                        qt.from_clipboard = false;
                        qt.show_at_cursor(&text, pt, work);
                    }
                }
                Some(SelectionBadgeClickOutcome::NotifyOrbClicked { x, y })
                    if OverlayIpcClient::global().has_pipe_session() =>
                {
                    let _ = OverlayIpcClient::global().notify_host(
                        "translate.selectionOrbClicked",
                        SelectionTranslateBadge::build_selection_orb_clicked_payload(x, y),
                    );
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_ORB_AUTOHIDE => {
            if let Ok(g) = global_selection_translate_badge().lock()
                && g.visible
                && !g.hovered
                && !g.pressed
            {
                g.start_fade_out_timer();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_ORB_FADE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                if !g.visible || g.hovered || g.pressed {
                    g.pause_auto_hide_timer();
                } else if g.fade_alpha <= 24 {
                    g.hide();
                } else {
                    g.fade_alpha = g.fade_alpha.saturating_sub(24);
                    let _ = g.render_badge();
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.hide();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
