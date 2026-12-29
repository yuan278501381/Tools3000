//! 划词悬浮触发球 (`Tools3000_SelectionTranslateOrb`) 与轻量划词翻译浮窗 (`Tools3000_QuickTranslatePopup`)。
//!
//! 1:1 复刻原版 `QuickTranslatePopupWindow.cpp` 与 `SelectionTranslateTrigger.h` 并全量闭环 `QT-01~09`：
//! - **QT-01 划词悬浮球**：对齐类名 `Tools3000_SelectionTranslateOrb`，拦截 `WM_MOUSEACTIVATE => MA_NOACTIVATE`
//!   与 `WM_LBUTTONDOWN` `SetCapture` 捕获按下态，并向 P1 同步 `translate.orbRectChanged` 防点击自毁；
//! - **QT-02 翻译浮窗焦点与拖拽**：建窗不带 `WS_EX_NOACTIVATE` 并前置激活使 `Esc`/`Ctrl+C` 生效；
//!   补齐 `WM_ACTIVATE(WA_INACTIVE)` 失焦自动隐藏（`!pinned && !menu_open`）、标题栏平滑拖拽与按钮按下态；
//! - **QT-03 重试与替换原文**：`Error` 态渲染「重试」按钮；简繁/原位模式提供「替换原文」回填按钮；
//! - **QT-04 绝对线程安全与防诈尸**：全部后台 RPC 线程严禁操作主线程 HWND/D2D，统一写入事件队列 +
//!   `PostMessageW(WM_QT_ASYNC_RESULT)` 回 UI 线程校验 `seq == request_seq && state != Hidden` 单次渲染；
//!   `hide()` / `force_hide()` 立即递增 `request_seq` 并停 TTS；
//! - **QT-05 原生下拉菜单**：源语种 / 目标语种（智能自动 + 10 语种 + OpenCC 3 项预设 + 设置）与动态引擎均走
//!   `TrackPopupMenuEx`，弹出期间 `menu_open = true` 豁免失焦关闭；
//! - **QT-06~09**：预译零冗余 RPC (`show_pretranslated_at_cursor`)、简繁离线模式 (`show_zh_convert_at_cursor`)、
//!   角标 2800ms/1400ms 自动淡出、30fps 弧形 Loading 动画、1500ms 复制反馈复位、TTS 完结复位、生词本真值同步、
//!   拖拽位置保持、`open_full_window` 完整语种透传及 `WM_DPICHANGED`。

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_graphics::{RectF, RectI};
use t3k_overlays::quick_translate::{
    ZH_CONVERT_TARGET_AUTO, ZH_CONVERT_TARGET_SIMP, ZH_CONVERT_TARGET_TRAD,
};
use t3k_overlays::{LanguagePair, QuickTranslatePopup, QuickTranslatePopupState};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_CONTROL, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_HAND, IDC_SIZEALL, KillTimer,
    LoadCursorW, MNC_CLOSE, PostMessageW, SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, WA_INACTIVE, WM_ACTIVATE,
    WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};

#[allow(unused_imports)]
pub use super::quick_translate_ui::{
    QuickTranslateProviderOption, QuickTranslateRenderExtras, SelectionBadgeClickOutcome,
    SelectionTranslateBadge, default_quick_providers, render_quick_translate_scene_d2d,
    render_selection_badge_scene_d2d,
};
use super::quick_translate_ui::{
    ProviderMenuChoice, SourceMenuChoice, TargetMenuChoice, build_convert_chinese_script_payload,
    is_single_lookup_word, parse_dictionary_response,
    render_quick_translate_scene_with_scroll_and_extras_d2d, show_provider_popup_menu,
    show_source_lang_popup_menu, show_target_lang_popup_menu, write_text_to_clipboard_utf16,
};
use super::global_quick_translate_popup;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    clamp_popup_rect_to_work_area, overlay_effective_scale_for_point,
    query_monitor_work_area_at_point,
};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_QUICK_TRANSLATE: &str = "Tools3000_QuickTranslatePopup";
/// QT-01: 与 P1 `selection_translate.rs` (#29) `FindWindowW("Tools3000_SelectionTranslateOrb")` 100% 对齐。
pub const CLASS_SELECTION_TRANSLATE_BADGE: &str = "Tools3000_SelectionTranslateOrb";

const WM_QT_ASYNC_RESULT: u32 = WM_APP + 66;
const TIMER_ID_QT_SPINNER: usize = 0x30E1;
const TIMER_ID_QT_COPY_RESET: usize = 0x30E2;

const SUPPORTED_QUICK_LANGS: [&str; 10] = [
    "zh-CN", "zh-TW", "en", "ja", "ko", "fr", "de", "es", "ru", "pt-BR",
];

/// 后台 RPC 封送回 UI 线程的异步结果消息（QT-04：绝不跨线程操作 HWND/D2D）。
enum QuickTranslateAsyncMsg {
    TranslationOk {
        seq: u64,
        translated: String,
        detected_lang: Option<String>,
    },
    TranslationErr {
        seq: u64,
        error: String,
    },
    DictionaryReady {
        seq: u64,
        entry: QuickDictionaryEntry,
        in_vocab: Option<bool>,
    },
    VocabSynced {
        seq: u64,
        saved: bool,
    },
    ZhConvertReady {
        seq: u64,
        converted: String,
    },
    TtsFinished {
        seq: u64,
    },
    ProvidersSynced {
        providers: Vec<QuickTranslateProviderOption>,
        preferred_id: Option<String>,
    },
}

static PENDING_QT_EVENTS: OnceLock<Mutex<Vec<QuickTranslateAsyncMsg>>> = OnceLock::new();

fn pending_qt_events() -> &'static Mutex<Vec<QuickTranslateAsyncMsg>> {
    PENDING_QT_EVENTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn enqueue_qt_async_msg(hwnd_raw: usize, seq: u64, msg: QuickTranslateAsyncMsg) {
    if let Ok(mut q) = pending_qt_events().lock() {
        q.push(msg);
    }
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut c_void)),
                WM_QT_ASYNC_RESULT,
                WPARAM(seq as usize),
                LPARAM(0),
            );
        }
    }
}

/// 划词翻译词典卡片数据模型。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickDictionaryEntry {
    pub word: String,
    pub phonetic: String,
    pub part_of_speech: String,
    pub definitions: Vec<String>,
    pub examples: Vec<String>,
}

/// 翻译弹窗内可点击命中区标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickTranslateHitTarget {
    SourceLang,
    SwapLang,
    TargetLang,
    EngineSelector,
    Pin,
    OpenFullWindow,
    Close,
    SourceExpandToggle,
    SpeakTts,
    CopyTranslation,
    ToggleVocab,
    ZhConvert,
    ReplaceText,
    Retry,
}

#[derive(Debug, Clone, Copy)]
pub struct QuickTranslateHitBox {
    pub target: QuickTranslateHitTarget,
    pub rect: RectF,
}

/// 供 `QuickTranslatePopupWindow` 与 Phase 4 快照共用的纯只读渲染视图模型（保持字段签名不变）。
#[derive(Debug, Clone)]
pub struct QuickTranslateSceneModel {
    pub state: QuickTranslatePopupState,
    pub pinned: bool,
    pub source_lang: String,
    pub detected_source_lang: String,
    pub target_lang: String,
    pub engine_label: String,
    pub source_text: String,
    pub source_expanded: bool,
    pub translated_text: String,
    pub error_message: String,
    pub dictionary: Option<QuickDictionaryEntry>,
    pub tts_speaking: bool,
    pub copied_feedback: bool,
    pub in_vocab: bool,
    pub is_traditional_chinese: bool,
    pub hovered: Option<QuickTranslateHitTarget>,
    pub spinner_phase: f32,
    pub scale: f32,
}

/// 2. 轻量划词翻译结果浮窗 (`Tools3000_QuickTranslatePopup`)。
#[derive(Debug, Clone)]
pub struct QuickTranslatePopupWindow {
    pub state: QuickTranslatePopupState,
    pub pinned: bool,
    pub source_text: String,
    pub translated_text: String,
    pub lang_pair: LanguagePair,
    pub rect: RectI,
    pub hwnd_raw: usize,
    pub detected_source_lang: String,
    pub engine_id: String,
    pub engine_label: String,
    pub engine_detail: String,
    pub providers: Vec<QuickTranslateProviderOption>,
    pub providers_synced: bool,
    pub source_expanded: bool,
    pub zh_convert_mode: bool,
    pub can_replace_in_place: bool,
    pub dictionary_entry: Option<QuickDictionaryEntry>,
    pub tts_speaking: bool,
    pub copied_feedback: bool,
    pub in_vocab: bool,
    pub is_traditional_chinese: bool,
    pub error_message: String,
    pub hovered_target: Option<QuickTranslateHitTarget>,
    pub pressed_target: Option<QuickTranslateHitTarget>,
    pub menu_open: bool,
    pub dragging: bool,
    pub user_dragged: bool,
    pub drag_start_cursor: (i32, i32),
    pub drag_start_rect: RectI,
    pub hit_boxes: Vec<QuickTranslateHitBox>,
    pub request_seq: u64,
    pub spinner_phase: f32,
    pub last_cursor_pt: (i32, i32),
    pub last_work_area: RectI,
    pub scroll_offset_dip: f32,
    pub max_scroll_dip: f32,
}

impl Default for QuickTranslatePopupWindow {
    fn default() -> Self {
        Self {
            state: QuickTranslatePopupState::Hidden,
            pinned: false,
            source_text: String::new(),
            translated_text: String::new(),
            lang_pair: LanguagePair {
                source_lang: "auto".to_string(),
                target_lang: "zh-CN".to_string(),
            },
            rect: RectI::new(200, 200, 648, 480),
            hwnd_raw: 0,
            detected_source_lang: String::new(),
            engine_id: "edge_free".to_string(),
            engine_label: "Edge / Bing".to_string(),
            engine_detail: "Microsoft Edge Translate (Free)".to_string(),
            providers: default_quick_providers(),
            providers_synced: false,
            source_expanded: false,
            zh_convert_mode: false,
            can_replace_in_place: false,
            dictionary_entry: None,
            tts_speaking: false,
            copied_feedback: false,
            in_vocab: false,
            is_traditional_chinese: false,
            error_message: String::new(),
            hovered_target: None,
            pressed_target: None,
            menu_open: false,
            dragging: false,
            user_dragged: false,
            drag_start_cursor: (0, 0),
            drag_start_rect: RectI::default(),
            hit_boxes: Vec::new(),
            request_seq: 0,
            spinner_phase: 0.35,
            last_cursor_pt: (480, 320),
            last_work_area: RectI::new(0, 0, 1920, 1040),
            scroll_offset_dip: 0.0,
            max_scroll_dip: 0.0,
        }
    }
}

impl QuickTranslatePopupWindow {
    fn compute_desired_size(&self, scale: f32) -> (i32, i32) {
        let w = (460.0 * scale).round() as i32;
        let mut h = 256.0;
        if self.source_expanded {
            h += 62.0;
        }
        if self.dictionary_entry.is_some() {
            h += 76.0;
        }
        if self.translated_text.chars().count() > 110 {
            h += 54.0;
        }
        (
            w.max(360),
            (h * scale).round().clamp(224.0, 520.0 * scale) as i32,
        )
    }

    fn update_rect_preserving_user_drag(&mut self) {
        let scale = overlay_effective_scale_for_point(if self.user_dragged {
            (self.rect.left, self.rect.top)
        } else {
            self.last_cursor_pt
        });
        let (pw, ph) = self.compute_desired_size(scale);
        if self.user_dragged {
            // QT-08: 用户拖拽过位置后仅调整高度并在当前工作区做最小防溢出钳制，绝不弹回原光标处
            let work = query_monitor_work_area_at_point((self.rect.left, self.rect.top));
            let desired = RectI::from_xywh(self.rect.left, self.rect.top, pw, ph);
            self.rect = clamp_popup_rect_to_work_area(desired, None, work, 8);
        } else {
            self.rect = QuickTranslatePopup::compute_popup_placement(
                self.last_cursor_pt,
                pw,
                ph,
                self.last_work_area,
            );
        }
    }

    fn sync_spinner_timer(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            if self.state == QuickTranslatePopupState::Loading {
                let _ = SetTimer(Some(hwnd), TIMER_ID_QT_SPINNER, 33, None);
            } else {
                let _ = KillTimer(Some(hwnd), TIMER_ID_QT_SPINNER);
            }
        }
    }

    fn arm_copy_feedback_reset_timer(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        unsafe {
            let _ = SetTimer(
                Some(HWND(self.hwnd_raw as *mut c_void)),
                TIMER_ID_QT_COPY_RESET,
                1500,
                None,
            );
        }
    }

    fn stop_all_timers(&self) {
        if self.hwnd_raw == 0 || cfg!(test) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_QT_SPINNER);
            let _ = KillTimer(Some(hwnd), TIMER_ID_QT_COPY_RESET);
        }
    }

    pub fn to_scene_model(&self, scale: f32) -> QuickTranslateSceneModel {
        QuickTranslateSceneModel {
            state: self.state,
            pinned: self.pinned,
            source_lang: self.lang_pair.source_lang.clone(),
            detected_source_lang: self.detected_source_lang.clone(),
            target_lang: self.lang_pair.target_lang.clone(),
            engine_label: self.engine_label.clone(),
            source_text: self.source_text.clone(),
            source_expanded: self.source_expanded,
            translated_text: self.translated_text.clone(),
            error_message: self.error_message.clone(),
            dictionary: self.dictionary_entry.clone(),
            tts_speaking: self.tts_speaking,
            copied_feedback: self.copied_feedback,
            in_vocab: self.in_vocab,
            is_traditional_chinese: self.is_traditional_chinese,
            hovered: self.hovered_target,
            spinner_phase: self.spinner_phase,
            scale,
        }
    }

    fn render_extras(&self) -> QuickTranslateRenderExtras {
        QuickTranslateRenderExtras {
            zh_convert_mode: self.zh_convert_mode,
            can_replace_in_place: self.can_replace_in_place,
            pressed_target: self.pressed_target,
            provider_detail: self.engine_detail.clone(),
        }
    }

    fn reset_common_for_show(&mut self, cursor_pt: (i32, i32), work_area: RectI) {
        self.error_message.clear();
        self.dictionary_entry = None;
        self.copied_feedback = false;
        self.in_vocab = false;
        self.dragging = false;
        self.user_dragged = false;
        self.pressed_target = None;
        self.scroll_offset_dip = 0.0;
        self.max_scroll_dip = 0.0;
        self.stop_tts_if_speaking();
        self.request_seq = self.request_seq.wrapping_add(1);
        self.last_cursor_pt = cursor_pt;
        self.last_work_area = if work_area.is_valid() {
            work_area
        } else {
            query_monitor_work_area_at_point(cursor_pt)
        };
    }

    pub fn show_at_cursor(&mut self, raw_text: &str, cursor_pt: (i32, i32), work_area: RectI) {
        self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(raw_text, 4000);
        self.translated_text.clear();
        self.zh_convert_mode =
            QuickTranslatePopup::is_zh_convert_target_code(&self.lang_pair.target_lang);
        self.can_replace_in_place = self.zh_convert_mode;
        self.state = QuickTranslatePopupState::Loading;

        self.update_rect_preserving_user_drag();
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();

        if !self.providers_synced && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_sync_providers();
        }
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            if self.zh_convert_mode {
                self.spawn_async_zh_convert();
            } else {
                self.spawn_async_translation_and_lookup();
            }
        }
    }

    /// QT-06: 已有预译结果时直接以 `Ready` 态呈现，严禁先触发一次多余远程翻译 RPC！
    pub fn show_pretranslated_at_cursor(
        &mut self,
        source_text: &str,
        translated_text: &str,
        cursor_pt: (i32, i32),
        work_area: RectI,
    ) {
        self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(source_text, 4000);
        self.translated_text = QuickTranslatePopup::sanitize_and_trim_input(translated_text, 8000);
        self.zh_convert_mode = false;
        self.can_replace_in_place = false;
        self.state = QuickTranslatePopupState::Ready;

        self.update_rect_preserving_user_drag();
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();
    }

    /// QT-03 / QT-06: 离线 OpenCC 简繁转换模式弹窗入口（带「替换原文」按钮，绝不发起远程翻译 RPC）。
    pub fn show_zh_convert_at_cursor(
        &mut self,
        raw_text: &str,
        direction: &str,
        cursor_pt: (i32, i32),
        work_area: RectI,
    ) {
        self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(raw_text, 4000);
        self.translated_text.clear();
        self.zh_convert_mode = true;
        self.can_replace_in_place = true;
        self.lang_pair.source_lang = "auto".to_string();
        self.lang_pair.target_lang = match direction.trim().to_ascii_lowercase().as_str() {
            "trad" | "zh-tw" | ZH_CONVERT_TARGET_TRAD => ZH_CONVERT_TARGET_TRAD.to_string(),
            "simp" | "zh-cn" | ZH_CONVERT_TARGET_SIMP => ZH_CONVERT_TARGET_SIMP.to_string(),
            _ => ZH_CONVERT_TARGET_AUTO.to_string(),
        };
        self.is_traditional_chinese = self.lang_pair.target_lang == ZH_CONVERT_TARGET_TRAD;
        self.state = QuickTranslatePopupState::Loading;

        self.update_rect_preserving_user_drag();
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();

        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_async_zh_convert();
        }
    }

    /// QT-03 / QT-06: 请求 P1 隐藏浮窗归还焦点后执行受剪贴板守卫保护的原位替换 (`translate.replaceInPlace`)。
    pub fn request_in_place_replace(&mut self, override_text: Option<&str>) {
        let replacement = override_text
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if !self.translated_text.trim().is_empty() {
                    self.translated_text.clone()
                } else {
                    self.source_text.clone()
                }
            });
        if replacement.is_empty() {
            return;
        }
        self.force_hide();
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-replace".to_string())
                .spawn(move || {
                    let _ = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.replaceInPlace",
                        json!({ "text": replacement }),
                        2500,
                    );
                });
        }
    }

    fn focus_popup_window(&self) {
        if self.hwnd_raw != 0 && !cfg!(test) {
            unsafe {
                let _ = SetForegroundWindow(HWND(self.hwnd_raw as *mut c_void));
            }
        }
    }

    fn spawn_sync_providers(&self) {
        let hwnd_raw = self.hwnd_raw;
        let seq = self.request_seq;
        let _ = std::thread::Builder::new()
            .name("t3k-qt-cfg".to_string())
            .spawn(move || {
                let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
                    "translate",
                    "translate.getConfig",
                    json!({}),
                    2000,
                ) else {
                    return;
                };
                let preferred = resp
                    .get("primaryEngine")
                    .or_else(|| resp.get("engineId"))
                    .or_else(|| resp.get("provider"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let mut list = Vec::new();
                if let Some(arr) = resp.get("providers").and_then(|v| v.as_array()) {
                    for p in arr {
                        let enabled = p.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                        if !enabled {
                            continue;
                        }
                        let id = p
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if id.is_empty() {
                            continue;
                        }
                        let label = p
                            .get("name")
                            .or_else(|| p.get("label"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(id)
                            .to_string();
                        let detail = p
                            .get("detail")
                            .or_else(|| p.get("model"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(&label)
                            .to_string();
                        list.push(QuickTranslateProviderOption {
                            id: id.to_string(),
                            label,
                            detail,
                        });
                    }
                }
                if list.is_empty() {
                    list = default_quick_providers();
                }
                enqueue_qt_async_msg(
                    hwnd_raw,
                    seq,
                    QuickTranslateAsyncMsg::ProvidersSynced {
                        providers: list,
                        preferred_id: preferred,
                    },
                );
            });
    }

    fn spawn_async_zh_convert(&self) {
        let seq = self.request_seq;
        let text = self.source_text.clone();
        let to_trad = self.lang_pair.target_lang == ZH_CONVERT_TARGET_TRAD;
        let mode_code = self.lang_pair.target_lang.clone();
        let hwnd_raw = self.hwnd_raw;
        let _ = std::thread::Builder::new()
            .name(format!("t3k-qt-zh-{seq}"))
            .spawn(move || {
                let mut payload = build_convert_chinese_script_payload(&text, to_trad);
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("mode".to_string(), json!(mode_code));
                }
                match OverlayIpcClient::global().call_host_rpc_sync(
                    "translate",
                    "translate.convertChineseScript",
                    payload,
                    2500,
                ) {
                    Ok(resp) => {
                        if let Some(converted) = resp
                            .get("text")
                            .or_else(|| resp.get("converted"))
                            .and_then(|v| v.as_str())
                        {
                            enqueue_qt_async_msg(
                                hwnd_raw,
                                seq,
                                QuickTranslateAsyncMsg::ZhConvertReady {
                                    seq,
                                    converted: converted.to_string(),
                                },
                            );
                        } else {
                            enqueue_qt_async_msg(
                                hwnd_raw,
                                seq,
                                QuickTranslateAsyncMsg::TranslationErr {
                                    seq,
                                    error: "Chinese script conversion failed".to_string(),
                                },
                            );
                        }
                    }
                    Err(e) => {
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::TranslationErr { seq, error: e },
                        );
                    }
                }
            });
    }

    /// QT-04: 后台翻译与词典线程严禁锁住并渲染 UI，统一经 `enqueue_qt_async_msg` 封送主线程！
    fn spawn_async_translation_and_lookup(&self) {
        let seq = self.request_seq;
        let text = self.source_text.clone();
        let src = self.lang_pair.source_lang.clone();
        let dst = self.lang_pair.target_lang.clone();
        let eng = self.engine_id.clone();
        let hwnd_raw = self.hwnd_raw;
        let lookup_word = is_single_lookup_word(&text).then(|| text.clone());

        let _ = std::thread::Builder::new()
            .name(format!("t3k-qt-rpc-{seq}"))
            .spawn(move || {
                match OverlayIpcClient::global().call_host_rpc_sync(
                    "host",
                    "overlay.translateBatch",
                    json!({
                        "texts": [text],
                        "sourceLang": src,
                        "targetLang": dst,
                        "engineId": eng,
                    }),
                    8000,
                ) {
                    Ok(resp) => {
                        let ok = resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        let translated = resp
                            .get("translations")
                            .and_then(|v| v.as_array())
                            .and_then(|a| a.first())
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let detected = resp
                            .get("detectedSourceLangs")
                            .and_then(|v| v.as_array())
                            .and_then(|a| a.first())
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        if ok && !translated.is_empty() {
                            enqueue_qt_async_msg(
                                hwnd_raw,
                                seq,
                                QuickTranslateAsyncMsg::TranslationOk {
                                    seq,
                                    translated,
                                    detected_lang: detected,
                                },
                            );
                        } else {
                            let err = resp
                                .get("error")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Translation failed")
                                .to_string();
                            enqueue_qt_async_msg(
                                hwnd_raw,
                                seq,
                                QuickTranslateAsyncMsg::TranslationErr { seq, error: err },
                            );
                        }
                    }
                    Err(e) => {
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::TranslationErr { seq, error: e },
                        );
                    }
                }
            });

        if let Some(word) = lookup_word {
            let _ = std::thread::Builder::new()
                .name(format!("t3k-qt-dict-{seq}"))
                .spawn(move || {
                    if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.lookupWord",
                        json!({ "word": word }),
                        4000,
                    ) && let Some(entry) = parse_dictionary_response(&resp, &word)
                    {
                        let in_vocab = resp.get("inVocab").and_then(|v| v.as_bool());
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::DictionaryReady {
                                seq,
                                entry,
                                in_vocab,
                            },
                        );
                    }
                });
        }
    }

    fn drain_async_messages_on_ui_thread(&mut self) {
        let msgs: Vec<QuickTranslateAsyncMsg> = pending_qt_events()
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        if msgs.is_empty() {
            return;
        }
        let mut need_render = false;
        for msg in msgs {
            match msg {
                QuickTranslateAsyncMsg::ProvidersSynced {
                    providers,
                    preferred_id,
                } => {
                    self.providers_synced = true;
                    if !providers.is_empty() {
                        self.providers = providers;
                    }
                    if let Some(pref) = preferred_id
                        && let Some(found) = self
                            .providers
                            .iter()
                            .find(|p| p.id.eq_ignore_ascii_case(&pref))
                    {
                        self.engine_id = found.id.clone();
                        self.engine_label = found.label.clone();
                        self.engine_detail = found.detail.clone();
                        if self.state != QuickTranslatePopupState::Hidden {
                            need_render = true;
                        }
                    }
                }
                QuickTranslateAsyncMsg::TranslationOk {
                    seq,
                    translated,
                    detected_lang,
                } => {
                    // QT-04 防诈尸：过期 seq 或已关闭隐藏的窗口绝不复弹
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    if let Some(det) = detected_lang {
                        self.detected_source_lang = det;
                    }
                    self.translated_text = translated;
                    self.error_message.clear();
                    self.scroll_offset_dip = 0.0;
                    self.state = QuickTranslatePopupState::Ready;
                    self.update_rect_preserving_user_drag();
                    self.sync_spinner_timer();
                    need_render = true;
                }
                QuickTranslateAsyncMsg::TranslationErr { seq, error } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    self.error_message = error;
                    self.state = QuickTranslatePopupState::Error;
                    self.sync_spinner_timer();
                    need_render = true;
                }
                QuickTranslateAsyncMsg::DictionaryReady {
                    seq,
                    entry,
                    in_vocab,
                } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    self.dictionary_entry = Some(entry);
                    if let Some(saved) = in_vocab {
                        self.in_vocab = saved;
                    }
                    self.update_rect_preserving_user_drag();
                    need_render = true;
                }
                QuickTranslateAsyncMsg::VocabSynced { seq, saved } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    self.in_vocab = saved;
                    need_render = true;
                }
                QuickTranslateAsyncMsg::ZhConvertReady { seq, converted } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    self.translated_text = converted;
                    self.error_message.clear();
                    self.scroll_offset_dip = 0.0;
                    self.state = QuickTranslatePopupState::Ready;
                    self.update_rect_preserving_user_drag();
                    self.sync_spinner_timer();
                    need_render = true;
                }
                QuickTranslateAsyncMsg::TtsFinished { seq } => {
                    if seq == self.request_seq && self.tts_speaking {
                        self.tts_speaking = false;
                        if self.state != QuickTranslatePopupState::Hidden {
                            need_render = true;
                        }
                    }
                }
            }
        }
        if need_render && self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn apply_translation(&mut self, translated: impl Into<String>) {
        self.translated_text = translated.into();
        self.error_message.clear();
        self.scroll_offset_dip = 0.0;
        self.state = QuickTranslatePopupState::Ready;
        self.update_rect_preserving_user_drag();
        self.sync_spinner_timer();
        let _ = self.render_popup();
    }

    pub fn apply_error(&mut self, err: impl Into<String>) {
        self.error_message = err.into();
        self.state = QuickTranslatePopupState::Error;
        self.sync_spinner_timer();
        let _ = self.render_popup();
    }

    pub fn apply_dictionary_entry(&mut self, entry: QuickDictionaryEntry) {
        self.dictionary_entry = Some(entry);
        self.update_rect_preserving_user_drag();
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    fn restart_translation_for_current_settings(&mut self) {
        self.zh_convert_mode =
            QuickTranslatePopup::is_zh_convert_target_code(&self.lang_pair.target_lang);
        self.can_replace_in_place = self.zh_convert_mode;
        self.request_seq = self.request_seq.wrapping_add(1);
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.state = QuickTranslatePopupState::Loading;
            self.sync_spinner_timer();
            if self.zh_convert_mode {
                self.spawn_async_zh_convert();
            } else {
                self.spawn_async_translation_and_lookup();
            }
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn swap_languages(&mut self) {
        let cur_src = self.lang_pair.source_lang.trim().to_string();
        let cur_dst = self.lang_pair.target_lang.trim().to_string();
        if cur_src.eq_ignore_ascii_case("auto") || cur_src.is_empty() {
            self.lang_pair.source_lang = cur_dst.clone();
            self.lang_pair.target_lang = if cur_dst.eq_ignore_ascii_case("en") {
                "zh-CN".to_string()
            } else {
                "en".to_string()
            };
        } else {
            self.lang_pair.source_lang = cur_dst;
            self.lang_pair.target_lang = cur_src;
        }
        self.restart_translation_for_current_settings();
    }

    pub fn cycle_target_language(&mut self) {
        let cur = self.lang_pair.target_lang.as_str();
        let pos = SUPPORTED_QUICK_LANGS
            .iter()
            .position(|&c| c.eq_ignore_ascii_case(cur));
        let next = match pos {
            Some(i) => SUPPORTED_QUICK_LANGS[(i + 1) % SUPPORTED_QUICK_LANGS.len()],
            None => SUPPORTED_QUICK_LANGS[0],
        };
        self.lang_pair.target_lang = next.to_string();
        self.restart_translation_for_current_settings();
    }

    pub fn cycle_engine(&mut self) {
        if self.providers.is_empty() {
            self.providers = default_quick_providers();
        }
        let pos = self
            .providers
            .iter()
            .position(|p| p.id.eq_ignore_ascii_case(&self.engine_id));
        let next_idx = match pos {
            Some(i) => (i + 1) % self.providers.len(),
            None => 0,
        };
        let next = self.providers[next_idx].clone();
        self.engine_id = next.id;
        self.engine_label = next.label;
        self.engine_detail = next.detail;
        self.restart_translation_for_current_settings();
    }

    /// QT-08: 词典/英文单词查询优先朗读英文原文，其他场景朗读译文；TTS 结束后自动复位 `tts_speaking`。
    pub fn resolve_tts_target(&self) -> (String, String) {
        let prefer_source = self.dictionary_entry.is_some()
            || is_single_lookup_word(&self.source_text)
            || self.translated_text.trim().is_empty();
        if prefer_source {
            let lang = if !self.detected_source_lang.trim().is_empty()
                && !self.detected_source_lang.eq_ignore_ascii_case("auto")
            {
                self.detected_source_lang.clone()
            } else if is_single_lookup_word(&self.source_text) {
                "en".to_string()
            } else {
                self.lang_pair.source_lang.clone()
            };
            (self.source_text.clone(), lang)
        } else {
            (self.translated_text.clone(), self.lang_pair.target_lang.clone())
        }
    }

    fn stop_tts_if_speaking(&mut self) {
        if !self.tts_speaking {
            return;
        }
        self.tts_speaking = false;
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-tts-stop".to_string())
                .spawn(|| {
                    let _ = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.stopTts",
                        json!({}),
                        1500,
                    );
                });
        }
    }

    pub fn toggle_tts(&mut self) -> bool {
        self.tts_speaking = !self.tts_speaking;
        let speaking = self.tts_speaking;
        let (text, lang) = self.resolve_tts_target();
        let seq = self.request_seq;
        let hwnd_raw = self.hwnd_raw;
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-tts".to_string())
                .spawn(move || {
                    if speaking {
                        let _ = OverlayIpcClient::global().call_host_rpc_sync(
                            "translate",
                            "translate.speakTts",
                            json!({ "text": text, "lang": lang }),
                            12_000,
                        );
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::TtsFinished { seq },
                        );
                    } else {
                        let _ = OverlayIpcClient::global().call_host_rpc_sync(
                            "translate",
                            "translate.stopTts",
                            json!({}),
                            1500,
                        );
                    }
                });
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
        self.tts_speaking
    }

    pub fn copy_translation(&mut self) -> bool {
        let text = if !self.translated_text.is_empty() {
            self.translated_text.as_str()
        } else {
            self.source_text.as_str()
        };
        if text.is_empty() {
            return false;
        }
        let ok = write_text_to_clipboard_utf16(text);
        self.copied_feedback = true;
        self.arm_copy_feedback_reset_timer();
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
        ok
    }

    /// QT-08: 携带完整 `phonetic`/`note`/`sourceLang`/`targetLang` 并用后端返回 `saved` 真值同步星标态。
    pub fn toggle_vocab(&mut self) {
        self.in_vocab = !self.in_vocab;
        let word = self.source_text.clone();
        let translation = self.translated_text.clone();
        let phonetic = self
            .dictionary_entry
            .as_ref()
            .map(|d| d.phonetic.clone())
            .unwrap_or_default();
        let note = self
            .dictionary_entry
            .as_ref()
            .map(|d| d.definitions.join(" ; "))
            .unwrap_or_default();
        let src_lang = if !self.detected_source_lang.is_empty() {
            self.detected_source_lang.clone()
        } else {
            self.lang_pair.source_lang.clone()
        };
        let dst_lang = self.lang_pair.target_lang.clone();
        let want_saved = self.in_vocab;
        let seq = self.request_seq;
        let hwnd_raw = self.hwnd_raw;

        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-vocab".to_string())
                .spawn(move || {
                    if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.toggleVocab",
                        json!({
                            "word": word,
                            "translation": translation,
                            "phonetic": phonetic,
                            "note": note,
                            "sourceLang": src_lang,
                            "targetLang": dst_lang,
                            "saved": want_saved,
                        }),
                        2000,
                    ) {
                        let real_saved = resp
                            .get("saved")
                            .or_else(|| resp.get("inVocab"))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(want_saved);
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::VocabSynced {
                                seq,
                                saved: real_saved,
                            },
                        );
                    }
                });
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn toggle_chinese_script(&mut self) {
        self.is_traditional_chinese = !self.is_traditional_chinese;
        let to_trad = self.is_traditional_chinese;
        let text = if !self.translated_text.is_empty() {
            self.translated_text.clone()
        } else {
            self.source_text.clone()
        };
        let seq = self.request_seq;
        let hwnd_raw = self.hwnd_raw;
        if OverlayIpcClient::global().has_pipe_session() && !text.is_empty() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-zh".to_string())
                .spawn(move || {
                    if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.convertChineseScript",
                        build_convert_chinese_script_payload(&text, to_trad),
                        2000,
                    ) && let Some(converted) = resp
                        .get("text")
                        .or_else(|| resp.get("converted"))
                        .and_then(|v| v.as_str())
                    {
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::ZhConvertReady {
                                seq,
                                converted: converted.to_string(),
                            },
                        );
                    }
                });
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    /// QT-08: 补齐 `sourceLang`/`targetLang`/`translatedText` 透传，非钉选时立即隐藏浮窗。
    pub fn open_full_window(&mut self) {
        let src = self.source_text.clone();
        let dst = self.translated_text.clone();
        let src_lang = self.lang_pair.source_lang.clone();
        let dst_lang = self.lang_pair.target_lang.clone();
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-open".to_string())
                .spawn(move || {
                    let _ = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.openWindow",
                        json!({
                            "sourceText": src,
                            "translatedText": dst,
                            "sourceLang": src_lang,
                            "targetLang": dst_lang,
                        }),
                        2000,
                    );
                });
        }
        if !self.pinned {
            self.hide();
        }
    }

    fn open_translate_settings(&mut self) {
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host("translate.openSettings", json!({}));
        }
        if !self.pinned {
            self.hide();
        }
    }

    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<QuickTranslateHitTarget> {
        self.hit_test_with_slop(x_dip, y_dip, 2.0)
    }

    pub fn hit_test_with_slop(
        &self,
        x_dip: f32,
        y_dip: f32,
        slop: f32,
    ) -> Option<QuickTranslateHitTarget> {
        self.hit_boxes
            .iter()
            .find(|hb| {
                x_dip >= hb.rect.left - slop
                    && x_dip <= hb.rect.right + slop
                    && y_dip >= hb.rect.top - slop
                    && y_dip <= hb.rect.bottom + slop
            })
            .map(|hb| hb.target)
    }

    fn hit_box_rect(&self, target: QuickTranslateHitTarget) -> RectF {
        self.hit_boxes
            .iter()
            .find(|hb| hb.target == target)
            .map(|hb| hb.rect)
            .unwrap_or_else(|| RectF::from_xywh(16.0, 36.0, 80.0, 26.0))
    }

    pub fn is_in_header_drag_zone(&self, x_dip: f32, y_dip: f32) -> bool {
        let scale = overlay_effective_scale_for_point((self.rect.left, self.rect.top));
        let header_h = 40.0 * scale.clamp(0.85, 3.0);
        y_dip >= 0.0 && y_dip <= header_h && self.hit_test(x_dip, y_dip).is_none()
    }

    pub fn execute_hit_action(&mut self, hit: QuickTranslateHitTarget) {
        let i18n = OverlayI18n::global();
        match hit {
            QuickTranslateHitTarget::SourceLang => {
                if cfg!(test) || self.hwnd_raw == 0 {
                    self.lang_pair.source_lang = if self.lang_pair.source_lang == "auto" {
                        "en".to_string()
                    } else {
                        "auto".to_string()
                    };
                    self.restart_translation_for_current_settings();
                } else {
                    let anchor = self.hit_box_rect(QuickTranslateHitTarget::SourceLang);
                    self.menu_open = true;
                    let choice = show_source_lang_popup_menu(
                        self.hwnd_raw,
                        anchor,
                        &self.lang_pair.source_lang,
                        i18n,
                    );
                    self.menu_open = false;
                    match choice {
                        Some(SourceMenuChoice::Auto) => {
                            self.lang_pair.source_lang = "auto".to_string();
                            self.restart_translation_for_current_settings();
                        }
                        Some(SourceMenuChoice::Lang(code)) => {
                            self.lang_pair.source_lang = code.to_string();
                            if self.lang_pair.target_lang.eq_ignore_ascii_case(code) {
                                self.lang_pair.target_lang = if code == "en" {
                                    "zh-CN".to_string()
                                } else {
                                    "en".to_string()
                                };
                            }
                            self.restart_translation_for_current_settings();
                        }
                        None => {}
                    }
                }
            }
            QuickTranslateHitTarget::SwapLang => self.swap_languages(),
            QuickTranslateHitTarget::TargetLang => {
                if cfg!(test) || self.hwnd_raw == 0 {
                    self.cycle_target_language();
                } else {
                    let anchor = self.hit_box_rect(QuickTranslateHitTarget::TargetLang);
                    self.menu_open = true;
                    let choice = show_target_lang_popup_menu(
                        self.hwnd_raw,
                        anchor,
                        &self.lang_pair.target_lang,
                        i18n,
                    );
                    self.menu_open = false;
                    match choice {
                        Some(TargetMenuChoice::Auto) => {
                            self.lang_pair.target_lang = "auto".to_string();
                            self.restart_translation_for_current_settings();
                        }
                        Some(TargetMenuChoice::Lang(code)) => {
                            if self.lang_pair.source_lang.eq_ignore_ascii_case(code) {
                                self.lang_pair.source_lang = "auto".to_string();
                            }
                            self.lang_pair.target_lang = code.to_string();
                            self.restart_translation_for_current_settings();
                        }
                        Some(TargetMenuChoice::ZhConvert(zh_code)) => {
                            self.lang_pair.source_lang = "auto".to_string();
                            self.lang_pair.target_lang = zh_code.to_string();
                            self.is_traditional_chinese = zh_code == ZH_CONVERT_TARGET_TRAD;
                            self.restart_translation_for_current_settings();
                        }
                        Some(TargetMenuChoice::OpenSettings) => self.open_translate_settings(),
                        None => {}
                    }
                }
            }
            QuickTranslateHitTarget::EngineSelector => {
                if cfg!(test) || self.hwnd_raw == 0 {
                    self.cycle_engine();
                } else {
                    let anchor = self.hit_box_rect(QuickTranslateHitTarget::EngineSelector);
                    let providers = self.providers.clone();
                    self.menu_open = true;
                    let choice = show_provider_popup_menu(
                        self.hwnd_raw,
                        anchor,
                        &self.engine_id,
                        &providers,
                        i18n,
                    );
                    self.menu_open = false;
                    match choice {
                        Some(ProviderMenuChoice::Select(id, label, detail)) => {
                            self.engine_id = id;
                            self.engine_label = label;
                            self.engine_detail = detail;
                            self.restart_translation_for_current_settings();
                        }
                        Some(ProviderMenuChoice::OpenSettings) => self.open_translate_settings(),
                        None => {}
                    }
                }
            }
            QuickTranslateHitTarget::Pin => self.toggle_pin(),
            QuickTranslateHitTarget::OpenFullWindow => self.open_full_window(),
            QuickTranslateHitTarget::Close => self.force_hide(),
            QuickTranslateHitTarget::SourceExpandToggle => {
                self.source_expanded = !self.source_expanded;
                self.update_rect_preserving_user_drag();
                let _ = self.render_popup();
            }
            QuickTranslateHitTarget::SpeakTts => {
                let _ = self.toggle_tts();
            }
            QuickTranslateHitTarget::CopyTranslation => {
                let _ = self.copy_translation();
            }
            QuickTranslateHitTarget::ToggleVocab => self.toggle_vocab(),
            QuickTranslateHitTarget::ZhConvert => self.toggle_chinese_script(),
            QuickTranslateHitTarget::ReplaceText => self.request_in_place_replace(None),
            QuickTranslateHitTarget::Retry => {
                self.error_message.clear();
                self.restart_translation_for_current_settings();
            }
        }
    }

    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32) -> Option<QuickTranslateHitTarget> {
        let hit = self.hit_test(x_dip, y_dip)?;
        self.execute_hit_action(hit);
        Some(hit)
    }

    pub fn scroll_by(&mut self, delta_dip: f32) -> bool {
        let cap = if self.max_scroll_dip > 0.0 {
            self.max_scroll_dip
        } else {
            let line_est = (self.translated_text.chars().count() as f32 / 32.0).ceil() * 20.0;
            (line_est - 120.0).max(0.0)
        };
        let next = (self.scroll_offset_dip + delta_dip).clamp(0.0, cap);
        if (next - self.scroll_offset_dip).abs() > 0.1 {
            self.scroll_offset_dip = next;
            if self.state != QuickTranslatePopupState::Hidden {
                let _ = self.render_popup();
            }
            true
        } else {
            false
        }
    }

    fn render_popup(&mut self) -> Result<(), String> {
        let rect = self.rect;
        // QT-02: 建窗必须 no_activate = false，使 Esc / Ctrl+C 键盘焦点与 WM_ACTIVATE 失焦收起真正生效
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_QUICK_TRANSLATE,
            "Tools3000 Quick Translate",
            Some(quick_translate_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let model = self.to_scene_model(scale);
        let extras = self.render_extras();
        let scroll_off = self.scroll_offset_dip;
        let i18n = OverlayI18n::global();
        let mut boxes = Vec::new();
        let mut max_scroll = 0.0f32;
        let res = present_layered_glass_d2d_window(
            "quick_translate_popup",
            hwnd,
            rect,
            12,
            250,
            false,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                let (b, ms) = render_quick_translate_scene_with_scroll_and_extras_d2d(
                    gfx,
                    rt,
                    bounds,
                    &model,
                    &extras,
                    palette,
                    style,
                    bg_ctx,
                    i18n,
                    scroll_off,
                );
                boxes = b;
                max_scroll = ms;
            },
        );
        self.hit_boxes = boxes;
        self.max_scroll_dip = max_scroll;
        self.scroll_offset_dip = self.scroll_offset_dip.clamp(0.0, max_scroll.max(0.0));
        res
    }

    pub fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    /// QT-04: 隐藏即递增 `request_seq` 作废在途 RPC、停定时器并停止正在朗读的 TTS，100% 杜绝诈尸复弹。
    pub fn hide(&mut self) {
        if self.pinned {
            return;
        }
        self.request_seq = self.request_seq.wrapping_add(1);
        self.dragging = false;
        self.pressed_target = None;
        self.stop_all_timers();
        self.stop_tts_if_speaking();
        if self.state != QuickTranslatePopupState::Hidden {
            self.state = QuickTranslatePopupState::Hidden;
            hide_native_window("quick_translate_popup", self.hwnd_raw);
        }
    }

    pub fn force_hide(&mut self) {
        self.pinned = false;
        self.hide();
    }
}

pub(super) unsafe extern "system" fn quick_translate_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        // QT-04: 唯一合法的异步 RPC UI 线程消费入口
        WM_QT_ASYNC_RESULT => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.drain_async_messages_on_ui_thread();
            }
            LRESULT(0)
        }
        // QT-02: 失焦自动隐藏（豁免 pinned 与下拉菜单弹出态 menu_open）
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE
                && let Ok(mut g) = global_quick_translate_popup().lock()
                && !g.pinned
                && !g.menu_open
                && g.state != QuickTranslatePopupState::Hidden
            {
                g.hide();
            }
            LRESULT(0)
        }
        // QT-09: 多屏跨 DPI 拖拽时同步布局与渲染
        WM_DPICHANGED => {
            if lparam.0 != 0 {
                let suggested = unsafe { *(lparam.0 as *const RECT) };
                if suggested.right > suggested.left
                    && suggested.bottom > suggested.top
                    && let Ok(mut g) = global_quick_translate_popup().lock()
                {
                    g.rect = RectI::from(suggested);
                    if g.state != QuickTranslatePopupState::Hidden {
                        let _ = g.render_popup();
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_QT_SPINNER => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                if g.state == QuickTranslatePopupState::Loading {
                    g.spinner_phase = (g.spinner_phase + 0.24) % std::f32::consts::TAU;
                    let _ = g.render_popup();
                } else {
                    g.sync_spinner_timer();
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_QT_COPY_RESET => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_QT_COPY_RESET);
            }
            if let Ok(mut g) = global_quick_translate_popup().lock()
                && g.copied_feedback
            {
                g.copied_feedback = false;
                if g.state != QuickTranslatePopupState::Hidden {
                    let _ = g.render_popup();
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let mut cid = IDC_ARROW;
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let x = (pt.x - rc.left) as f32;
                    let y = (pt.y - rc.top) as f32;
                    if let Ok(g) = global_quick_translate_popup().lock() {
                        if g.dragging {
                            cid = IDC_SIZEALL;
                        } else if g.hit_test(x, y).is_some() {
                            cid = IDC_HAND;
                        } else if g.is_in_header_drag_zone(x, y) {
                            cid = IDC_SIZEALL;
                        }
                    }
                }
            }
            if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut want_capture = false;
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                if let Some(hit) = g.hit_test(x, y) {
                    g.pressed_target = Some(hit);
                    g.hovered_target = Some(hit);
                    want_capture = true;
                    let _ = g.render_popup();
                } else if g.is_in_header_drag_zone(x, y) {
                    g.dragging = true;
                    g.pressed_target = None;
                    g.drag_start_cursor = (cursor.x, cursor.y);
                    g.drag_start_rect = g.rect;
                    want_capture = true;
                }
            }
            if want_capture {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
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
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut moved_rect: Option<RectI> = None;
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                if g.dragging {
                    let dx = cursor.x - g.drag_start_cursor.0;
                    let dy = cursor.y - g.drag_start_cursor.1;
                    let work = query_monitor_work_area_at_point((cursor.x, cursor.y));
                    let raw = RectI::from_xywh(
                        g.drag_start_rect.left + dx,
                        g.drag_start_rect.top + dy,
                        g.drag_start_rect.width(),
                        g.drag_start_rect.height(),
                    );
                    let clamped = clamp_popup_rect_to_work_area(raw, None, work, 6);
                    g.rect = clamped;
                    g.user_dragged = true;
                    moved_rect = Some(clamped);
                } else {
                    let hit = if let Some(pressed) = g.pressed_target {
                        let slop = g.hit_test_with_slop(x, y, 5.0);
                        (slop == Some(pressed)).then_some(pressed)
                    } else {
                        g.hit_test(x, y)
                    };
                    if hit != g.hovered_target {
                        g.hovered_target = hit;
                        let _ = g.render_popup();
                    }
                }
            }
            if let Some(r) = moved_rect {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_quick_translate_popup().lock()
                && !g.dragging
                && g.pressed_target.is_none()
                && g.hovered_target.take().is_some()
                && g.state != QuickTranslatePopupState::Hidden
            {
                let _ = g.render_popup();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut need_release = false;
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                if g.dragging {
                    g.dragging = false;
                    need_release = true;
                } else if let Some(pressed) = g.pressed_target.take() {
                    need_release = true;
                    let verified = g.hit_test_with_slop(x, y, 5.0);
                    if verified == Some(pressed) {
                        g.execute_hit_action(pressed);
                    } else if g.state != QuickTranslatePopupState::Hidden {
                        let _ = g.render_popup();
                    }
                } else {
                    let _ = g.handle_click_at(x, y);
                }
            }
            if need_release && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                let changed = g.dragging || g.pressed_target.is_some();
                g.dragging = false;
                g.pressed_target = None;
                if changed && g.state != QuickTranslatePopupState::Hidden {
                    let _ = g.render_popup();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            if delta.abs() > f32::EPSILON
                && let Ok(mut g) = global_quick_translate_popup().lock()
            {
                let _ = g.scroll_by(-delta * 28.0);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                if let Ok(mut g) = global_quick_translate_popup().lock() {
                    g.force_hide();
                }
                return LRESULT(0);
            }
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            if ctrl && vk == b'C' as u16 {
                if let Ok(mut g) = global_quick_translate_popup().lock() {
                    let _ = g.copy_translation();
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.force_hide();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::super::global_selection_translate_badge;
    use super::super::quick_translate_ui::selection_badge_wnd_proc;
    use super::*;
    use std::path::PathBuf;
    use t3k_graphics::{FloatingOverlayStyle, SurfaceMaterial, ThemePalette};
    use t3k_i18n::UiLanguage;
    use windows::Win32::UI::WindowsAndMessaging::{MA_NOACTIVATE, WM_MOUSEACTIVATE};
    use crate::render::d2d::SharedGraphics;

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn quick_translate_state_swap_tts_vocab_and_offscreen_d2d_work() {
        let _ui = crate::native_win::lock_test_ui();
        let mut qt = QuickTranslatePopupWindow::default();
        qt.show_at_cursor("  render\r\n  ", (1880, 1020), RectI::new(0, 0, 1920, 1040));
        assert_eq!(qt.source_text, "render");
        assert_eq!(qt.state, QuickTranslatePopupState::Loading);
        assert!(qt.rect.right <= 1920 - QuickTranslatePopup::WORK_AREA_MARGIN_PX);

        qt.apply_translation("渲染；呈现");
        assert_eq!(qt.state, QuickTranslatePopupState::Ready);

        qt.apply_dictionary_entry(QuickDictionaryEntry {
            word: "render".to_string(),
            phonetic: "/ˈrɛndər/".to_string(),
            part_of_speech: "v.".to_string(),
            definitions: vec!["提供；呈现；渲染".to_string()],
            examples: vec!["Render a rounded glass panel.".to_string()],
        });

        // QT-08: 词典单词模式 TTS 必须优先朗读英文原文而非中文译文
        let (tts_txt, tts_lang) = qt.resolve_tts_target();
        assert_eq!(tts_txt, "render");
        assert_eq!(tts_lang, "en");

        assert!(qt.toggle_tts());
        assert!(qt.tts_speaking);
        assert!(!qt.toggle_tts());

        qt.toggle_vocab();
        assert!(qt.in_vocab);
        qt.toggle_chinese_script();
        assert!(qt.is_traditional_chinese);

        qt.swap_languages();
        assert_eq!(qt.lang_pair.source_lang, "zh-CN");
        assert_eq!(qt.lang_pair.target_lang, "en");

        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let pal = ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Acrylic, "blue");
        let model = qt.to_scene_model(1.0);
        let mut boxes = Vec::new();
        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 460, 360, |rt| {
            boxes = render_quick_translate_scene_d2d(
                &gfx,
                rt,
                RectF::from_xywh(0.0, 0.0, 460.0, 360.0),
                &model,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n,
            );
        })
        .expect("offscreen quick translate");
        assert_eq!((img.width(), img.height()), (460, 360));
        assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::SpeakTts));
        assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::SwapLang));

        // QT-03: Error 态必须绘制并注册 Retry 命中框
        let mut err_model = model.clone();
        err_model.state = QuickTranslatePopupState::Error;
        err_model.error_message = "Timeout".to_string();
        let mut err_boxes = Vec::new();
        let _ = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 460, 320, |rt| {
            err_boxes = render_quick_translate_scene_d2d(
                &gfx,
                rt,
                RectF::from_xywh(0.0, 0.0, 460.0, 320.0),
                &err_model,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n,
            );
        })
        .expect("offscreen error quick translate");
        assert!(
            err_boxes
                .iter()
                .any(|b| b.target == QuickTranslateHitTarget::Retry),
            "Error state must register Retry hit target"
        );

        let mut badge = SelectionTranslateBadge::default();
        badge.show_near_selection((1915, 1035), RectI::new(0, 0, 1920, 1040), "hello");
        assert!(badge.visible);
        assert!(badge.rect.right <= 1920 - 6);
        let ma = unsafe {
            selection_badge_wnd_proc(HWND::default(), WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0))
        };
        assert_eq!(ma.0, MA_NOACTIVATE as isize);

        badge.hide();
        qt.force_hide();
        crate::native_win::destroy_native_window("selection_translate_badge", &mut badge.hwnd_raw);
        crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
    }

    #[test]
    fn quick_translate_hide_invalidates_inflight_seq_and_pretranslated_skips_loading() {
        let _ui = crate::native_win::lock_test_ui();
        let mut qt = QuickTranslatePopupWindow::default();
        qt.show_at_cursor("hello", (400, 300), RectI::new(0, 0, 1920, 1040));
        let seq_loading = qt.request_seq;
        qt.hide();
        assert_eq!(qt.state, QuickTranslatePopupState::Hidden);
        assert!(qt.request_seq > seq_loading, "hide() must bump request_seq to prevent zombie re-popup");

        // 模拟迟到 RPC 消息到达：必须被静默丢弃，窗口仍保持 Hidden
        enqueue_qt_async_msg(
            0,
            seq_loading,
            QuickTranslateAsyncMsg::TranslationOk {
                seq: seq_loading,
                translated: "迟到译文".to_string(),
                detected_lang: Some("en".to_string()),
            },
        );
        qt.drain_async_messages_on_ui_thread();
        assert_eq!(qt.state, QuickTranslatePopupState::Hidden);

        // QT-06: 预译结果直接进入 Ready，不退回 Loading
        qt.show_pretranslated_at_cursor("hello", "你好", (400, 300), RectI::new(0, 0, 1920, 1040));
        assert_eq!(qt.state, QuickTranslatePopupState::Ready);
        assert_eq!(qt.translated_text, "你好");

        // QT-08: 拖拽位置在高度变化后必须保持
        qt.user_dragged = true;
        qt.rect = RectI::from_xywh(120, 140, 460, 260);
        qt.apply_translation("一段很长的译文".repeat(25));
        assert_eq!(qt.rect.left, 120);
        assert_eq!(qt.rect.top, 140);

        qt.force_hide();
        crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
    }

    #[test]
    fn parse_dictionary_response_handles_word_lookup_result_and_flat_fallback() {
        let real_schema = json!({
            "success": true,
            "isWord": true,
            "word": "resilient",
            "phoneticUs": "/rɪˈzɪliənt/",
            "phoneticUk": "/rɪˈzɪliənt/",
            "meanings": [{
                "partOfSpeech": "adj.",
                "definitions": ["able to recover quickly"],
                "examples": ["A resilient pipeline recovers fast."]
            }]
        });
        let entry = parse_dictionary_response(&real_schema, "resilient").expect("real schema");
        assert_eq!(entry.phonetic, "/rɪˈzɪliənt/");
        assert_eq!(entry.part_of_speech, "adj.");
        assert_eq!(entry.definitions, vec!["able to recover quickly"]);
        assert_eq!(entry.examples, vec!["A resilient pipeline recovers fast."]);

        let flat_schema = json!({
            "ok": true,
            "word": "test",
            "phonetic": "/tɛst/",
            "pos": "n.",
            "definitions": ["trial"],
            "examples": ["Run a test."]
        });
        let flat = parse_dictionary_response(&flat_schema, "test").expect("flat fallback");
        assert_eq!(flat.phonetic, "/tɛst/");
        assert_eq!(flat.part_of_speech, "n.");
        assert_eq!(flat.definitions, vec!["trial"]);
    }

    #[test]
    fn convert_chinese_script_payload_and_cycle_requests_work() {
        let to_simp = build_convert_chinese_script_payload("繁體中文", false);
        assert_eq!(to_simp["toTraditional"], json!(false));
        assert_eq!(to_simp["target"], json!("zh-CN"));

        let to_trad = build_convert_chinese_script_payload("简体中文", true);
        assert_eq!(to_trad["toTraditional"], json!(true));
        assert_eq!(to_trad["target"], json!("zh-TW"));

        let mut qt = QuickTranslatePopupWindow {
            source_text: "hello".to_string(),
            ..Default::default()
        };
        let seq0 = qt.request_seq;
        qt.cycle_target_language();
        assert!(qt.request_seq > seq0);
        let seq1 = qt.request_seq;
        qt.cycle_engine();
        assert!(qt.request_seq > seq1);
    }

    #[test]
    fn selection_badge_click_with_empty_text_triggers_orb_clicked_fallback() {
        let mut badge = SelectionTranslateBadge {
            visible: true,
            anchor_pt: (640, 420),
            selected_text: "   ".to_string(),
            ..Default::default()
        };
        let outcome = badge.handle_click();
        assert!(!badge.visible);
        assert_eq!(
            outcome,
            SelectionBadgeClickOutcome::NotifyOrbClicked { x: 640, y: 420 }
        );
        let payload = SelectionTranslateBadge::build_selection_orb_clicked_payload(640, 420);
        assert_eq!(payload, json!({ "x": 640, "y": 420 }));

        let mut badge_text = SelectionTranslateBadge {
            visible: true,
            anchor_pt: (300, 200),
            selected_text: "  pipeline  ".to_string(),
            ..Default::default()
        };
        assert_eq!(
            badge_text.handle_click(),
            SelectionBadgeClickOutcome::OpenDirectPopup {
                pt: (300, 200),
                text: "pipeline".to_string(),
            }
        );
    }

    #[test]
    fn quick_translate_wheel_scroll_and_badge_hover_leave_work() {
        let _ui = crate::native_win::lock_test_ui();
        {
            {
                let mut b = global_selection_translate_badge().lock().unwrap();
                b.hovered = false;
                b.visible = false;
            }
            unsafe {
                let _ =
                    selection_badge_wnd_proc(HWND::default(), WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
            }
            assert!(global_selection_translate_badge().lock().unwrap().hovered);
            unsafe {
                let _ =
                    selection_badge_wnd_proc(HWND::default(), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
            }
            assert!(!global_selection_translate_badge().lock().unwrap().hovered);
            let mut b = global_selection_translate_badge().lock().unwrap();
            b.hide();
            crate::native_win::destroy_native_window("selection_translate_badge", &mut b.hwnd_raw);
        }

        {
            let mut qt = global_quick_translate_popup().lock().unwrap();
            qt.show_at_cursor("long", (400, 300), RectI::new(0, 0, 1920, 1040));
            let long_tr = "Line\n".repeat(48);
            qt.apply_translation(long_tr);
            assert_eq!(qt.scroll_offset_dip, 0.0);
            drop(qt);

            let wheel_down = (-120i16 as u16 as usize) << 16;
            unsafe {
                let _ = quick_translate_wnd_proc(
                    HWND::default(),
                    WM_MOUSEWHEEL,
                    WPARAM(wheel_down),
                    LPARAM(0),
                );
            }
            let scrolled = global_quick_translate_popup()
                .lock()
                .unwrap()
                .scroll_offset_dip;
            assert!(
                scrolled > 0.0,
                "expected scroll_offset_dip > 0 after wheel down"
            );

            let wheel_up = (240i16 as u16 as usize) << 16;
            unsafe {
                let _ = quick_translate_wnd_proc(
                    HWND::default(),
                    WM_MOUSEWHEEL,
                    WPARAM(wheel_up),
                    LPARAM(0),
                );
            }
            let mut qt = global_quick_translate_popup().lock().unwrap();
            assert_eq!(qt.scroll_offset_dip, 0.0);
            qt.force_hide();
            crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
        }
    }
}
