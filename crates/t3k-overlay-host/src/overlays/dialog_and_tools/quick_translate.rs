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
use t3k_graphics::{RectF, RectI, rect_from_win32};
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
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_ARROW, KillTimer, MNC_CLOSE, PostMessageW,
    SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
    SetTimer, SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CLOSE, WM_DPICHANGED, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};

#[allow(unused_imports)]
pub use super::quick_translate_ui::{
    QuickTranslateProviderOption, QuickTranslateRenderExtras, SelectionBadgeClickOutcome,
    SelectionTranslateBadge, default_quick_providers, render_quick_translate_scene_d2d,
    render_selection_badge_scene_d2d,
};
use super::quick_translate_ui::{
    ProviderMenuChoice, SourceMenuChoice, TargetMenuChoice, build_convert_chinese_script_payload,
    build_convert_chinese_script_payload_for_mode, is_single_lookup_word,
    measure_quick_translate_desired_size_px, parse_dictionary_response,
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
use crate::ui_native::chrome::{NativeCursorKind, apply_native_cursor};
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
        effective_target: Option<String>,
        provider_label: Option<String>,
        provider_detail: Option<String>,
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
        to_traditional: Option<bool>,
        source_script: Option<String>,
        used_opencc: Option<bool>,
    },
    TtsFinished {
        seq: u64,
    },
    ProvidersSynced {
        providers: Vec<QuickTranslateProviderOption>,
        preferred_id: Option<String>,
    },
}

enum PendingQuickTranslateMenu {
    SourceLang {
        hwnd_raw: usize,
        anchor: RectF,
        current: String,
    },
    TargetLang {
        hwnd_raw: usize,
        anchor: RectF,
        current: String,
    },
    EngineSelector {
        hwnd_raw: usize,
        anchor: RectF,
        current: String,
        providers: Vec<QuickTranslateProviderOption>,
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
    pub from_clipboard: bool,
    pub loading_stage_text: String,
    pub effective_target_lang: String,
    pub last_distinct_target: String,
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
            from_clipboard: false,
            loading_stage_text: String::new(),
            effective_target_lang: "zh-CN".to_string(),
            last_distinct_target: String::new(),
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
        let model = self.to_scene_model(scale);
        let extras = self.render_extras();
        measure_quick_translate_desired_size_px(&model, &extras, scale, OverlayI18n::global())
    }

    fn update_rect_for_layout(&mut self, reposition_at_anchor: bool) {
        let scale = overlay_effective_scale_for_point(if !reposition_at_anchor || self.user_dragged {
            (self.rect.left, self.rect.top)
        } else {
            self.last_cursor_pt
        });
        let (pw, ph) = self.compute_desired_size(scale);
        if !reposition_at_anchor || self.user_dragged {
            // 窗口已可见或用户拖拽过位置后仅同步高度并在当前工作区做最小防溢出钳制，绝不跳位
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

    fn update_rect_preserving_user_drag(&mut self) {
        let was_visible = self.state != QuickTranslatePopupState::Hidden;
        self.update_rect_for_layout(!was_visible);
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
            from_clipboard: self.from_clipboard,
            pressed_target: self.pressed_target,
            provider_detail: self.engine_detail.clone(),
            loading_stage_text: self.loading_stage_text.clone(),
            effective_target_lang: self.effective_target_lang.clone(),
        }
    }

    fn reset_common_for_show(&mut self, cursor_pt: (i32, i32), work_area: RectI) -> bool {
        let was_visible = self.state != QuickTranslatePopupState::Hidden;
        self.error_message.clear();
        self.loading_stage_text.clear();
        self.dictionary_entry = None;
        self.copied_feedback = false;
        self.in_vocab = false;
        self.dragging = false;
        if !was_visible {
            self.user_dragged = false;
        }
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
        was_visible
    }

    pub fn show_at_cursor(&mut self, raw_text: &str, cursor_pt: (i32, i32), work_area: RectI) {
        let was_visible = self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(raw_text, 4000);
        self.translated_text.clear();
        self.zh_convert_mode =
            QuickTranslatePopup::is_zh_convert_target_code(&self.lang_pair.target_lang);
        self.can_replace_in_place = self.zh_convert_mode;
        self.state = QuickTranslatePopupState::Loading;

        self.update_rect_for_layout(!was_visible);
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();

        if !self.providers_synced && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_sync_providers();
        }
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_async_vocab_status_check();
            if self.zh_convert_mode {
                self.spawn_async_zh_convert();
            } else {
                self.spawn_async_translation_and_lookup(false);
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
        let was_visible = self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(source_text, 4000);
        self.translated_text = QuickTranslatePopup::sanitize_and_trim_input(translated_text, 8000);
        self.zh_convert_mode = false;
        self.can_replace_in_place = false;
        self.state = QuickTranslatePopupState::Ready;

        self.update_rect_for_layout(!was_visible);
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_async_vocab_status_check();
        }
    }

    /// P0-QT-2: 接收 P1 简繁热键 (`mode == "zh_convert"` + `convertedText`) 直走离线简繁 Ready 展示（零多余 RPC）。
    pub fn show_preconverted_zh_at_cursor(
        &mut self,
        source_text: &str,
        converted_text: &str,
        direction: &str,
        to_traditional: Option<bool>,
        cursor_pt: (i32, i32),
        work_area: RectI,
    ) {
        let was_visible = self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(source_text, 4000);
        self.translated_text = QuickTranslatePopup::sanitize_and_trim_input(converted_text, 8000);
        self.zh_convert_mode = true;
        self.can_replace_in_place = true;
        self.lang_pair.source_lang = "auto".to_string();
        self.lang_pair.target_lang = match direction.trim().to_ascii_lowercase().as_str() {
            "trad" | "s2t" | "zh-tw" | ZH_CONVERT_TARGET_TRAD => ZH_CONVERT_TARGET_TRAD.to_string(),
            "simp" | "t2s" | "zh-cn" | ZH_CONVERT_TARGET_SIMP => ZH_CONVERT_TARGET_SIMP.to_string(),
            _ => ZH_CONVERT_TARGET_AUTO.to_string(),
        };
        self.effective_target_lang = match to_traditional {
            Some(true) => ZH_CONVERT_TARGET_TRAD.to_string(),
            Some(false) => ZH_CONVERT_TARGET_SIMP.to_string(),
            None => self.lang_pair.target_lang.clone(),
        };
        self.is_traditional_chinese = self.effective_target_lang == ZH_CONVERT_TARGET_TRAD;
        self.detected_source_lang = if self.is_traditional_chinese {
            "zh-CN".to_string()
        } else {
            "zh-TW".to_string()
        };
        let i18n = OverlayI18n::global();
        self.engine_label = i18n.tr("OpenCC · 离线", "OpenCC · Offline");
        self.engine_detail = i18n.tr("OpenCC 离线繁简转换词库", "OpenCC Offline Converter");
        self.state = QuickTranslatePopupState::Ready;

        self.update_rect_for_layout(!was_visible);
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_async_vocab_status_check();
        }
    }

    /// QT-03 / QT-06: 离线 OpenCC 简繁转换模式弹窗入口（带「替换原文」按钮，绝不发起远程翻译 RPC）。
    pub fn show_zh_convert_at_cursor(
        &mut self,
        raw_text: &str,
        direction: &str,
        cursor_pt: (i32, i32),
        work_area: RectI,
    ) {
        let was_visible = self.reset_common_for_show(cursor_pt, work_area);
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(raw_text, 4000);
        self.translated_text.clear();
        self.zh_convert_mode = true;
        self.can_replace_in_place = true;
        self.lang_pair.source_lang = "auto".to_string();
        self.lang_pair.target_lang = match direction.trim().to_ascii_lowercase().as_str() {
            "trad" | "s2t" | "zh-tw" | ZH_CONVERT_TARGET_TRAD => ZH_CONVERT_TARGET_TRAD.to_string(),
            "simp" | "t2s" | "zh-cn" | ZH_CONVERT_TARGET_SIMP => ZH_CONVERT_TARGET_SIMP.to_string(),
            _ => ZH_CONVERT_TARGET_AUTO.to_string(),
        };
        self.effective_target_lang = self.lang_pair.target_lang.clone();
        self.is_traditional_chinese = self.lang_pair.target_lang == ZH_CONVERT_TARGET_TRAD;
        self.state = QuickTranslatePopupState::Loading;

        self.update_rect_for_layout(!was_visible);
        let _ = self.render_popup();
        self.focus_popup_window();
        self.sync_spinner_timer();

        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_async_vocab_status_check();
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

    /// P1-QT-3: 对任意语种/短语异步核查生词本初始星标状态（不仅限于英文单词）。
    fn spawn_async_vocab_status_check(&self) {
        let seq = self.request_seq;
        let query = self.source_text.trim().to_string();
        let hwnd_raw = self.hwnd_raw;
        if query.is_empty() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name(format!("t3k-qt-vocab-init-{seq}"))
            .spawn(move || {
                if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
                    "translate",
                    "translate.getVocab",
                    json!({}),
                    2000,
                ) && let Some(items) = resp.get("items").and_then(|v| v.as_array())
                {
                    let saved = items.iter().any(|item| {
                        item.get("word")
                            .and_then(|v| v.as_str())
                            .is_some_and(|w| w.trim().eq_ignore_ascii_case(&query))
                    });
                    if saved {
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::VocabSynced { seq, saved: true },
                        );
                    }
                }
            });
    }

    fn spawn_async_zh_convert(&self) {
        let seq = self.request_seq;
        let text = self.source_text.clone();
        let mode_code = self.lang_pair.target_lang.clone();
        let hwnd_raw = self.hwnd_raw;
        let _ = std::thread::Builder::new()
            .name(format!("t3k-qt-zh-{seq}"))
            .spawn(move || {
                let payload = build_convert_chinese_script_payload_for_mode(&text, &mode_code);
                match OverlayIpcClient::global().call_host_rpc_sync(
                    "translate",
                    "translate.convertChineseScript",
                    payload,
                    2500,
                ) {
                    Ok(resp) => {
                        if let Some(converted) = resp
                            .get("convertedText")
                            .or_else(|| resp.get("text"))
                            .or_else(|| resp.get("converted"))
                            .and_then(|v| v.as_str())
                        {
                            let to_traditional =
                                resp.get("toTraditional").and_then(|v| v.as_bool());
                            let source_script = resp
                                .get("sourceScript")
                                .and_then(|v| v.as_str())
                                .map(str::to_string);
                            let used_opencc = resp
                                .get("usedOpenCcDictionary")
                                .and_then(|v| v.as_bool());
                            enqueue_qt_async_msg(
                                hwnd_raw,
                                seq,
                                QuickTranslateAsyncMsg::ZhConvertReady {
                                    seq,
                                    converted: converted.to_string(),
                                    to_traditional,
                                    source_script,
                                    used_opencc,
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
    fn spawn_async_translation_and_lookup(&self, bypass_cache: bool) {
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
                        "bypassCache": bypass_cache,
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
                        let effective_target = resp
                            .get("effectiveTargetLang")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        let provider_label = resp
                            .get("providerLabel")
                            .or_else(|| resp.get("providerUsed"))
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_string);
                        let provider_detail = resp
                            .get("providerDetail")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_string);
                        if ok && !translated.is_empty() {
                            enqueue_qt_async_msg(
                                hwnd_raw,
                                seq,
                                QuickTranslateAsyncMsg::TranslationOk {
                                    seq,
                                    translated,
                                    detected_lang: detected,
                                    effective_target,
                                    provider_label,
                                    provider_detail,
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
                    effective_target,
                    provider_label,
                    provider_detail,
                } => {
                    // QT-04 防诈尸：过期 seq 或已关闭隐藏的窗口绝不复弹
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    if let Some(det) = detected_lang {
                        self.detected_source_lang = det;
                    }
                    if let Some(eff) = effective_target
                        && !eff.trim().is_empty()
                    {
                        if !self.effective_target_lang.is_empty()
                            && !self.effective_target_lang.eq_ignore_ascii_case(&eff)
                            && !QuickTranslatePopup::is_zh_convert_target_code(
                                &self.effective_target_lang,
                            )
                        {
                            self.last_distinct_target = self.effective_target_lang.clone();
                        }
                        self.effective_target_lang = eff;
                    }
                    if let Some(pl) = provider_label {
                        self.engine_label = pl;
                    }
                    if let Some(pd) = provider_detail {
                        self.engine_detail = pd;
                    }
                    self.translated_text = translated;
                    self.error_message.clear();
                    self.loading_stage_text.clear();
                    self.scroll_offset_dip = 0.0;
                    self.state = QuickTranslatePopupState::Ready;
                    self.update_rect_for_layout(false);
                    self.sync_spinner_timer();
                    need_render = true;
                }
                QuickTranslateAsyncMsg::TranslationErr { seq, error } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    self.error_message = error;
                    self.loading_stage_text.clear();
                    self.state = QuickTranslatePopupState::Error;
                    self.update_rect_for_layout(false);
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
                    self.update_rect_for_layout(false);
                    need_render = true;
                }
                QuickTranslateAsyncMsg::VocabSynced { seq, saved } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    self.in_vocab = saved;
                    need_render = true;
                }
                QuickTranslateAsyncMsg::ZhConvertReady {
                    seq,
                    converted,
                    to_traditional,
                    source_script,
                    used_opencc,
                } => {
                    if seq != self.request_seq || self.state == QuickTranslatePopupState::Hidden {
                        continue;
                    }
                    if let Some(to_trad) = to_traditional {
                        self.is_traditional_chinese = to_trad;
                        self.effective_target_lang = if to_trad {
                            ZH_CONVERT_TARGET_TRAD.to_string()
                        } else {
                            ZH_CONVERT_TARGET_SIMP.to_string()
                        };
                    }
                    if let Some(src_s) = source_script {
                        if src_s.eq_ignore_ascii_case("traditional") {
                            self.detected_source_lang = "zh-TW".to_string();
                        } else if src_s.eq_ignore_ascii_case("simplified") {
                            self.detected_source_lang = "zh-CN".to_string();
                        }
                    }
                    if let Some(opencc) = used_opencc {
                        let i18n = OverlayI18n::global();
                        self.engine_label = if opencc {
                            i18n.tr("OpenCC · 离线", "OpenCC · Offline")
                        } else {
                            i18n.tr("系统词库 · 离线", "OS Map · Offline")
                        };
                    }
                    self.translated_text = converted;
                    self.error_message.clear();
                    self.loading_stage_text.clear();
                    self.scroll_offset_dip = 0.0;
                    self.state = QuickTranslatePopupState::Ready;
                    self.update_rect_for_layout(false);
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

    fn restart_translation_for_current_settings(&mut self, bypass_cache: bool) {
        self.zh_convert_mode =
            QuickTranslatePopup::is_zh_convert_target_code(&self.lang_pair.target_lang);
        self.can_replace_in_place = self.zh_convert_mode;
        self.loading_stage_text.clear();
        self.request_seq = self.request_seq.wrapping_add(1);
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.state = QuickTranslatePopupState::Loading;
            self.sync_spinner_timer();
            if self.zh_convert_mode {
                self.spawn_async_zh_convert();
            } else {
                self.spawn_async_translation_and_lookup(bypass_cache);
            }
        }
        if self.state != QuickTranslatePopupState::Hidden {
            self.update_rect_for_layout(false);
            let _ = self.render_popup();
        }
    }

    pub fn swap_languages(&mut self) {
        // 简繁模式：只在 trad <-> simp 之间翻转，严禁将 zh-convert:* 写入 source_lang，且回填当前转换结果
        if QuickTranslatePopup::is_zh_convert_target_code(&self.lang_pair.target_lang) {
            let cur_eff = if QuickTranslatePopup::is_zh_convert_target_code(&self.effective_target_lang)
            {
                self.effective_target_lang.as_str()
            } else {
                self.lang_pair.target_lang.as_str()
            };
            let next_target = if self.lang_pair.target_lang == ZH_CONVERT_TARGET_TRAD
                || cur_eff == ZH_CONVERT_TARGET_TRAD
            {
                ZH_CONVERT_TARGET_SIMP
            } else {
                ZH_CONVERT_TARGET_TRAD
            };
            self.lang_pair.source_lang = "auto".to_string();
            self.lang_pair.target_lang = next_target.to_string();
            self.effective_target_lang = next_target.to_string();
            self.is_traditional_chinese = next_target == ZH_CONVERT_TARGET_TRAD;
            if self.state == QuickTranslatePopupState::Ready
                && !self.translated_text.is_empty()
                && self.translated_text != self.source_text
            {
                self.source_text = self.translated_text.clone();
            }
            self.restart_translation_for_current_settings(false);
            return;
        }

        let cur_src = self.lang_pair.source_lang.trim().to_string();
        let cur_eff_dst = if !self.effective_target_lang.trim().is_empty()
            && !self.effective_target_lang.eq_ignore_ascii_case("auto")
            && !QuickTranslatePopup::is_zh_convert_target_code(&self.effective_target_lang)
        {
            self.effective_target_lang.trim().to_string()
        } else if !self.lang_pair.target_lang.trim().is_empty()
            && !self.lang_pair.target_lang.eq_ignore_ascii_case("auto")
        {
            self.lang_pair.target_lang.trim().to_string()
        } else {
            "zh-CN".to_string()
        };

        if cur_src.eq_ignore_ascii_case("auto") || cur_src.is_empty() {
            // 自动检测源语种模式：保持 source_lang = "auto" 不锁死，仅在最近对偶目标或中英间切换
            let next_dst = if !self.last_distinct_target.trim().is_empty()
                && !self.last_distinct_target.eq_ignore_ascii_case("auto")
                && !self.last_distinct_target.eq_ignore_ascii_case(&cur_eff_dst)
                && !QuickTranslatePopup::is_zh_convert_target_code(&self.last_distinct_target)
            {
                self.last_distinct_target.clone()
            } else if cur_eff_dst.eq_ignore_ascii_case("en") {
                "zh-CN".to_string()
            } else {
                "en".to_string()
            };
            self.last_distinct_target = cur_eff_dst;
            self.lang_pair.source_lang = "auto".to_string();
            self.lang_pair.target_lang = next_dst.clone();
            self.effective_target_lang = next_dst;
        } else if cur_src.eq_ignore_ascii_case(&cur_eff_dst) {
            let fallback = if cur_eff_dst.eq_ignore_ascii_case("en") {
                "zh-CN".to_string()
            } else {
                "en".to_string()
            };
            self.last_distinct_target = cur_eff_dst;
            self.lang_pair.source_lang = "auto".to_string();
            self.lang_pair.target_lang = fallback.clone();
            self.effective_target_lang = fallback;
        } else {
            // 显式源语种模式：互换源/目标并把已有译文回填为新原文
            self.last_distinct_target = cur_eff_dst.clone();
            self.lang_pair.source_lang = cur_eff_dst;
            self.lang_pair.target_lang = cur_src.clone();
            self.effective_target_lang = cur_src;
            if self.state == QuickTranslatePopupState::Ready
                && !self.translated_text.is_empty()
                && self.translated_text != self.source_text
            {
                self.source_text = self.translated_text.clone();
            }
        }
        self.restart_translation_for_current_settings(false);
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
        if !self.effective_target_lang.eq_ignore_ascii_case(next)
            && !QuickTranslatePopup::is_zh_convert_target_code(&self.effective_target_lang)
        {
            self.last_distinct_target = self.effective_target_lang.clone();
        }
        self.lang_pair.target_lang = next.to_string();
        self.effective_target_lang = next.to_string();
        self.restart_translation_for_current_settings(false);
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
        self.restart_translation_for_current_settings(false);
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
                        .get("convertedText")
                        .or_else(|| resp.get("text"))
                        .or_else(|| resp.get("converted"))
                        .and_then(|v| v.as_str())
                    {
                        enqueue_qt_async_msg(
                            hwnd_raw,
                            seq,
                            QuickTranslateAsyncMsg::ZhConvertReady {
                                seq,
                                converted: converted.to_string(),
                                to_traditional: Some(to_trad),
                                source_script: None,
                                used_opencc: resp
                                    .get("usedOpenCcDictionary")
                                    .and_then(|v| v.as_bool()),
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
        let header_h = 44.0 * scale.clamp(0.85, 3.0);
        y_dip >= 0.0 && y_dip <= header_h && self.hit_test(x_dip, y_dip).is_none()
    }

    fn prepare_popup_menu_unlocked(
        &mut self,
        hit: QuickTranslateHitTarget,
    ) -> Option<PendingQuickTranslateMenu> {
        if cfg!(test) || self.hwnd_raw == 0 {
            return None;
        }
        match hit {
            QuickTranslateHitTarget::SourceLang => {
                let anchor = self.hit_box_rect(QuickTranslateHitTarget::SourceLang);
                self.menu_open = true;
                Some(PendingQuickTranslateMenu::SourceLang {
                    hwnd_raw: self.hwnd_raw,
                    anchor,
                    current: self.lang_pair.source_lang.clone(),
                })
            }
            QuickTranslateHitTarget::TargetLang => {
                let anchor = self.hit_box_rect(QuickTranslateHitTarget::TargetLang);
                self.menu_open = true;
                Some(PendingQuickTranslateMenu::TargetLang {
                    hwnd_raw: self.hwnd_raw,
                    anchor,
                    current: self.lang_pair.target_lang.clone(),
                })
            }
            QuickTranslateHitTarget::EngineSelector => {
                let anchor = self.hit_box_rect(QuickTranslateHitTarget::EngineSelector);
                self.menu_open = true;
                Some(PendingQuickTranslateMenu::EngineSelector {
                    hwnd_raw: self.hwnd_raw,
                    anchor,
                    current: self.engine_id.clone(),
                    providers: self.providers.clone(),
                })
            }
            _ => None,
        }
    }

    fn apply_source_menu_choice(&mut self, choice: Option<SourceMenuChoice>) {
        self.menu_open = false;
        match choice {
            Some(SourceMenuChoice::Auto) => {
                self.lang_pair.source_lang = "auto".to_string();
                self.restart_translation_for_current_settings(false);
            }
            Some(SourceMenuChoice::Lang(code)) => {
                self.lang_pair.source_lang = code.to_string();
                if self.lang_pair.target_lang.eq_ignore_ascii_case(code) {
                    let next_dst = if code == "en" { "zh-CN" } else { "en" };
                    self.lang_pair.target_lang = next_dst.to_string();
                    self.effective_target_lang = next_dst.to_string();
                }
                self.restart_translation_for_current_settings(false);
            }
            None => {
                if self.state != QuickTranslatePopupState::Hidden {
                    let _ = self.render_popup();
                }
            }
        }
    }

    fn apply_target_menu_choice(&mut self, choice: Option<TargetMenuChoice>) {
        self.menu_open = false;
        match choice {
            Some(TargetMenuChoice::Auto) => {
                self.lang_pair.target_lang = "auto".to_string();
                self.restart_translation_for_current_settings(false);
            }
            Some(TargetMenuChoice::Lang(code)) => {
                if self.lang_pair.source_lang.eq_ignore_ascii_case(code) {
                    self.lang_pair.source_lang = "auto".to_string();
                }
                if !self.effective_target_lang.eq_ignore_ascii_case(code)
                    && !QuickTranslatePopup::is_zh_convert_target_code(&self.effective_target_lang)
                {
                    self.last_distinct_target = self.effective_target_lang.clone();
                }
                self.lang_pair.target_lang = code.to_string();
                self.effective_target_lang = code.to_string();
                self.restart_translation_for_current_settings(false);
            }
            Some(TargetMenuChoice::ZhConvert(zh_code)) => {
                self.lang_pair.source_lang = "auto".to_string();
                self.lang_pair.target_lang = zh_code.to_string();
                self.effective_target_lang = zh_code.to_string();
                self.is_traditional_chinese = zh_code == ZH_CONVERT_TARGET_TRAD;
                self.restart_translation_for_current_settings(false);
            }
            Some(TargetMenuChoice::OpenSettings) => self.open_translate_settings(),
            None => {
                if self.state != QuickTranslatePopupState::Hidden {
                    let _ = self.render_popup();
                }
            }
        }
    }

    fn apply_provider_menu_choice(&mut self, choice: Option<ProviderMenuChoice>) {
        self.menu_open = false;
        match choice {
            Some(ProviderMenuChoice::Select(id, label, detail)) => {
                self.engine_id = id;
                self.engine_label = label;
                self.engine_detail = detail;
                self.restart_translation_for_current_settings(false);
            }
            Some(ProviderMenuChoice::OpenSettings) => self.open_translate_settings(),
            None => {
                if self.state != QuickTranslatePopupState::Hidden {
                    let _ = self.render_popup();
                }
            }
        }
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
                    self.restart_translation_for_current_settings(false);
                } else {
                    let anchor = self.hit_box_rect(QuickTranslateHitTarget::SourceLang);
                    self.menu_open = true;
                    let choice = show_source_lang_popup_menu(
                        self.hwnd_raw,
                        anchor,
                        &self.lang_pair.source_lang,
                        i18n,
                    );
                    self.apply_source_menu_choice(choice);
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
                    self.apply_target_menu_choice(choice);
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
                    self.apply_provider_menu_choice(choice);
                }
            }
            QuickTranslateHitTarget::Pin => self.toggle_pin(),
            QuickTranslateHitTarget::OpenFullWindow => self.open_full_window(),
            QuickTranslateHitTarget::Close => self.force_hide(),
            QuickTranslateHitTarget::SourceExpandToggle => {
                self.source_expanded = !self.source_expanded;
                self.update_rect_for_layout(false);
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
                self.restart_translation_for_current_settings(true);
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
            (12.0 * scale).round() as i32,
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
        self.hovered_target = None;
        self.from_clipboard = false;
        self.loading_stage_text.clear();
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
        // QT-02: 失焦自动隐藏（豁免 pinned 与下拉菜单弹出态 menu_open；ShowWindow 同步触发，必须 try_lock 防自死锁）
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE
                && let Ok(mut g) = global_quick_translate_popup().try_lock()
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
                    && let Ok(mut g) = global_quick_translate_popup().try_lock()
                {
                    g.rect = rect_from_win32(suggested);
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
            let mut kind = NativeCursorKind::Arrow;
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let x = (pt.x - rc.left) as f32;
                    let y = (pt.y - rc.top) as f32;
                    if let Ok(g) = global_quick_translate_popup().try_lock() {
                        if g.dragging {
                            kind = NativeCursorKind::Grabbing;
                        } else if g.hit_test(x, y).is_some() {
                            kind = NativeCursorKind::Hand;
                        } else if g.is_in_header_drag_zone(x, y) {
                            kind = NativeCursorKind::Grab;
                        }
                    }
                }
            }
            apply_native_cursor(hwnd, kind);
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut want_capture = false;
            let mut started_drag = false;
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
                    started_drag = true;
                }
            }
            if started_drag {
                apply_native_cursor(hwnd, NativeCursorKind::Grabbing);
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
            let mut pending_menu: Option<PendingQuickTranslateMenu> = None;
            let mut non_menu_hit: Option<QuickTranslateHitTarget> = None;
            {
                if let Ok(mut g) = global_quick_translate_popup().lock() {
                    if g.dragging {
                        g.dragging = false;
                        need_release = true;
                    } else if let Some(pressed) = g.pressed_target.take() {
                        need_release = true;
                        let verified = g.hit_test_with_slop(x, y, 5.0);
                        g.hovered_target = g.hit_test(x, y);
                        if verified == Some(pressed) {
                            if let Some(menu_req) = g.prepare_popup_menu_unlocked(pressed) {
                                pending_menu = Some(menu_req);
                            } else {
                                non_menu_hit = Some(pressed);
                            }
                        } else if g.state != QuickTranslatePopupState::Hidden {
                            let _ = g.render_popup();
                        }
                    } else if let Some(hit) = g.hit_test(x, y) {
                        if let Some(menu_req) = g.prepare_popup_menu_unlocked(hit) {
                            pending_menu = Some(menu_req);
                        } else {
                            non_menu_hit = Some(hit);
                        }
                    }
                }
            }
            // P0-QT-1 关键死锁防线：彻底释放 MutexGuard 后再执行 ReleaseCapture 与 TrackPopupMenuEx，
            // 防止菜单模态循环同步重入 WM_ACTIVATE / WM_SETCURSOR / WM_MOUSEMOVE 造成 100% 自死锁！
            if need_release && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            if let Some(menu_req) = pending_menu {
                let i18n = OverlayI18n::global();
                match menu_req {
                    PendingQuickTranslateMenu::SourceLang {
                        hwnd_raw,
                        anchor,
                        current,
                    } => {
                        let choice = show_source_lang_popup_menu(hwnd_raw, anchor, &current, i18n);
                        if let Ok(mut g) = global_quick_translate_popup().lock() {
                            g.apply_source_menu_choice(choice);
                        }
                    }
                    PendingQuickTranslateMenu::TargetLang {
                        hwnd_raw,
                        anchor,
                        current,
                    } => {
                        let choice = show_target_lang_popup_menu(hwnd_raw, anchor, &current, i18n);
                        if let Ok(mut g) = global_quick_translate_popup().lock() {
                            g.apply_target_menu_choice(choice);
                        }
                    }
                    PendingQuickTranslateMenu::EngineSelector {
                        hwnd_raw,
                        anchor,
                        current,
                        providers,
                    } => {
                        let choice =
                            show_provider_popup_menu(hwnd_raw, anchor, &current, &providers, i18n);
                        if let Ok(mut g) = global_quick_translate_popup().lock() {
                            g.apply_provider_menu_choice(choice);
                        }
                    }
                }
            } else if let Some(hit) = non_menu_hit
                && let Ok(mut g) = global_quick_translate_popup().lock()
            {
                g.execute_hit_action(hit);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Ok(mut g) = global_quick_translate_popup().try_lock() {
                let changed = g.dragging || g.pressed_target.is_some();
                g.dragging = false;
                g.pressed_target = None;
                if changed && g.state != QuickTranslatePopupState::Hidden {
                    let _ = g.render_popup();
                }
            }
            if msg == WM_CANCELMODE && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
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
#[path = "quick_translate_tests.rs"]
mod tests;
