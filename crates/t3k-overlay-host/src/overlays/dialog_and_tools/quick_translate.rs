//! 划词悬浮触发球 (`Tools3000_SelectionTranslateBadge`) 与轻量划词翻译浮窗 (`Tools3000_QuickTranslatePopup`)。
//!
//! 1:1 复刻原版 `QuickTranslatePopupWindow.cpp` 与 `SelectionTranslateTrigger.h`：
//! - 窗口类名严格对齐 `Tools3000_QuickTranslatePopup` 与 `Tools3000_SelectionTranslateBadge`；
//! - 彻底消除 `"auto -> zh-CN"` + `"Translating: ..."` 存根；
//! - 顶栏：源/目标语种胶囊 + `ActionSwap` 互换按钮 + 翻译引擎胶囊 + `ActionPin` + `ActionExternalLink` + `ActionClose`；
//! - 主体：可折叠原文区 (`Click to expand source`) + 译文区（异步 `overlay.translateBatch`）+ 词典释义区 (`Dictionary`, `translate.lookupWord`)；
//! - 底栏：TTS 朗读/停止 (`ActionSpeaker` / `ActionSpeakerMuted` -> `translate.speakTts` / `translate.stopTts`)、
//!   复制译文 (`ActionCopy` + `Copied!`)、生词本收藏 (`ActionStar` / `ActionStarFilled` -> `translate.toggleVocab`)、
//!   简繁转换 (`translate.convertChineseScript`)；
//! - 集成 `KeyboardPipeline` 中和（拦截 `SC_KEYMENU` / `SC_CONTEXTHELP` / `WM_HELP`）与 16 语种 / RTL / WCAG AAA。

use std::mem::size_of;

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_overlays::{LanguagePair, QuickTranslatePopup, QuickTranslatePopupState};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_HAND, LoadCursorW, MNC_CLOSE,
    SC_CONTEXTHELP, SC_KEYMENU, SetCursor, WM_CLOSE, WM_HELP, WM_KEYDOWN, WM_LBUTTONUP,
    WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCOMMAND,
};

use super::{global_quick_translate_popup, global_selection_translate_badge};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, rect_f_to_d2d, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_ellipse, draw_glass_capsule_d2d,
    draw_icon_pill_button_d2d, draw_line, draw_rounded_rect, draw_themed_window_card_d2d,
    fill_rounded_rect, measure_text_size_dip, overlay_effective_scale_for_point,
    overlay_text_format, place_popup_near_cursor, query_monitor_work_area_at_point,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_QUICK_TRANSLATE: &str = "Tools3000_QuickTranslatePopup";
pub const CLASS_SELECTION_TRANSLATE_BADGE: &str = "Tools3000_SelectionTranslateBadge";

const SUPPORTED_QUICK_LANGS: [&str; 6] = ["zh-CN", "en", "ja", "ko", "fr", "zh-TW"];
const SUPPORTED_QUICK_ENGINES: [(&str, &str); 4] = [
    ("edge_free", "Edge Translate"),
    ("google_free", "Google Translate"),
    ("deepl", "DeepL"),
    ("openai_compatible", "OpenAI"),
];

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
    Retry,
}

#[derive(Debug, Clone, Copy)]
pub struct QuickTranslateHitBox {
    pub target: QuickTranslateHitTarget,
    pub rect: RectF,
}

/// 1. 划词悬浮球触发按钮 (`Tools3000_SelectionTranslateBadge`)。
#[derive(Debug, Clone)]
pub struct SelectionTranslateBadge {
    pub visible: bool,
    pub hovered: bool,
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
            rect: RectI::from_xywh(400, 300, 32, 32),
            anchor_pt: (400, 300),
            selected_text: String::new(),
            hwnd_raw: 0,
        }
    }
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
        self.rect = place_popup_near_cursor(anchor_pt, (size, size), (offset, offset), effective_work, 6);
        self.anchor_pt = anchor_pt;
        self.selected_text = QuickTranslatePopup::sanitize_and_trim_input(selected_text, 4000);
        self.hovered = false;
        self.visible = true;
        let _ = self.render_badge();
    }

    pub fn render_badge(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SELECTION_TRANSLATE_BADGE,
            "Tools3000 Selection Translate Badge",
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
        let hovered = self.hovered;
        let i18n = OverlayI18n::global();
        present_layered_glass_d2d_window(
            "selection_translate_badge",
            hwnd,
            rect,
            10,
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(0.0, 0.0, rect.width().max(1) as f32, rect.height().max(1) as f32);
                render_selection_badge_scene_d2d(gfx, rt, bounds, hovered, palette, style, bg_ctx, i18n);
            },
        )
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            self.hovered = false;
            hide_native_window("selection_translate_badge", self.hwnd_raw);
        }
    }

    pub fn build_selection_orb_clicked_payload(x: i32, y: i32) -> serde_json::Value {
        json!({ "x": x, "y": y })
    }

    /// 点击划词触发球：若已有非空选中文本则直接就地弹出译文；若来自现代应用（文本为空）
    /// 则向 P1 发送 `translate.selectionOrbClicked` 触发无损取词与弹窗闭环。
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionBadgeClickOutcome {
    OpenDirectPopup { pt: (i32, i32), text: String },
    NotifyOrbClicked { x: i32, y: i32 },
}

/// 纯 D2D 渲染划词悬浮球 (`Tools3000_SelectionTranslateBadge`)。
#[allow(clippy::too_many_arguments)]
pub fn render_selection_badge_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    hovered: bool,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    _i18n: &OverlayI18n,
) {
    if !bounds.is_valid() {
        return;
    }
    let radius = (bounds.width().min(bounds.height()) * 0.34).max(7.0);
    draw_glass_capsule_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);
    if hovered {
        fill_rounded_rect(rt, bounds.inset(1.0, 1.0), (radius - 1.0).max(4.0), palette.accent_soft_bg);
        draw_rounded_rect(rt, bounds.inset(0.8, 0.8), (radius - 0.8).max(4.0), 1.25, palette.accent_border);
    }
    let icon_pad = (bounds.width().min(bounds.height()) * 0.22).max(4.0);
    let icon_rect = bounds.inset(icon_pad, icon_pad);
    let fg = if hovered {
        palette.accent_text
    } else {
        resolve_wcag_accessible_fg(palette.accent, palette.panel_bg, palette)
    };
    render_vector_icon_d2d(gfx, rt, VectorIconId::ActionTranslate, icon_rect, fg, None);
}

/// 供 `QuickTranslatePopupWindow` 与 Phase 4 快照共用的纯只读渲染视图模型。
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
    pub source_expanded: bool,
    pub dictionary_entry: Option<QuickDictionaryEntry>,
    pub tts_speaking: bool,
    pub copied_feedback: bool,
    pub in_vocab: bool,
    pub is_traditional_chinese: bool,
    pub error_message: String,
    pub hovered_target: Option<QuickTranslateHitTarget>,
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
            engine_label: "Edge Translate".to_string(),
            source_expanded: false,
            dictionary_entry: None,
            tts_speaking: false,
            copied_feedback: false,
            in_vocab: false,
            is_traditional_chinese: false,
            error_message: String::new(),
            hovered_target: None,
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

fn short_lang_label(code: &str, detected: &str, i18n: &OverlayI18n) -> String {
    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        let base = i18n.tr("自动识别", "Auto Detect");
        if !detected.trim().is_empty() && !detected.eq_ignore_ascii_case("auto") {
            return format!("{base} ({})", detected.to_ascii_uppercase());
        }
        return base;
    }
    match trimmed {
        "zh-CN" => "ZH-CN".to_string(),
        "zh-TW" => "ZH-TW".to_string(),
        other => other.split('-').next().unwrap_or(other).to_ascii_uppercase(),
    }
}

fn is_single_lookup_word(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && t.len() <= 40
        && !t.contains(char::is_whitespace)
        && t.chars().all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
}

fn write_text_to_clipboard_utf16(text: &str) -> bool {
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

impl QuickTranslatePopupWindow {
    fn compute_desired_size(&self, scale: f32) -> (i32, i32) {
        let w = (448.0 * scale).round() as i32;
        let mut h = 250.0;
        if self.source_expanded {
            h += 62.0;
        }
        if self.dictionary_entry.is_some() {
            h += 74.0;
        }
        if self.translated_text.chars().count() > 110 {
            h += 54.0;
        }
        (w.max(340), (h * scale).round().clamp(220.0, 520.0 * scale) as i32)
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

    pub fn show_at_cursor(&mut self, raw_text: &str, cursor_pt: (i32, i32), work_area: RectI) {
        self.source_text = QuickTranslatePopup::sanitize_and_trim_input(raw_text, 4000);
        self.translated_text.clear();
        self.error_message.clear();
        self.dictionary_entry = None;
        self.copied_feedback = false;
        self.tts_speaking = false;
        self.scroll_offset_dip = 0.0;
        self.max_scroll_dip = 0.0;
        self.state = QuickTranslatePopupState::Loading;
        self.request_seq = self.request_seq.wrapping_add(1);
        self.last_cursor_pt = cursor_pt;
        self.last_work_area = if work_area.is_valid() {
            work_area
        } else {
            query_monitor_work_area_at_point(cursor_pt)
        };

        let scale = overlay_effective_scale_for_point(cursor_pt);
        let (pw, ph) = self.compute_desired_size(scale);
        self.rect = QuickTranslatePopup::compute_popup_placement(cursor_pt, pw, ph, self.last_work_area);
        let _ = self.render_popup();

        // 若当前连接到 P1 管道，立即在后台线程发起异步翻译与词典查询（绝不阻塞消息泵）
        if !self.source_text.is_empty() && OverlayIpcClient::global().has_pipe_session() {
            self.spawn_async_translation_and_lookup();
        }
    }

    fn spawn_async_translation_and_lookup(&self) {
        let seq = self.request_seq;
        let text = self.source_text.clone();
        let src = self.lang_pair.source_lang.clone();
        let dst = self.lang_pair.target_lang.clone();
        let eng = self.engine_id.clone();
        let lookup_word = is_single_lookup_word(&text).then(|| text.clone());

        let _ = std::thread::Builder::new()
            .name(format!("t3k-qt-rpc-{seq}"))
            .spawn(move || {
                if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
                    "host",
                    "overlay.translateBatch",
                    json!({
                        "texts": [text],
                        "sourceLang": src,
                        "targetLang": dst,
                        "engineId": eng,
                    }),
                    8000,
                ) && let Ok(mut g) = global_quick_translate_popup().lock()
                    && g.request_seq == seq
                {
                    let ok = resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                    let translated = resp
                        .get("translations")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some(det) = resp
                        .get("detectedSourceLangs")
                        .and_then(|v| v.as_array())
                        .and_then(|a| a.first())
                        .and_then(|v| v.as_str())
                    {
                        g.detected_source_lang = det.to_string();
                    }
                    if ok && !translated.is_empty() {
                        g.apply_translation(translated);
                    } else {
                        let err = resp
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Translation failed")
                            .to_string();
                        g.apply_error(err);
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
                    ) && let Ok(mut g) = global_quick_translate_popup().lock()
                        && g.request_seq == seq
                        && let Some(entry) = parse_dictionary_response(&resp, &word)
                    {
                        g.apply_dictionary_entry(entry);
                    }
                });
        }
    }

    pub fn apply_translation(&mut self, translated: impl Into<String>) {
        self.translated_text = translated.into();
        self.error_message.clear();
        self.scroll_offset_dip = 0.0;
        self.state = QuickTranslatePopupState::Ready;
        let scale = overlay_effective_scale_for_point(self.last_cursor_pt);
        let (pw, ph) = self.compute_desired_size(scale);
        self.rect = QuickTranslatePopup::compute_popup_placement(
            self.last_cursor_pt,
            pw,
            ph,
            self.last_work_area,
        );
        let _ = self.render_popup();
    }

    pub fn apply_error(&mut self, err: impl Into<String>) {
        self.error_message = err.into();
        self.state = QuickTranslatePopupState::Error;
        let _ = self.render_popup();
    }

    pub fn apply_dictionary_entry(&mut self, entry: QuickDictionaryEntry) {
        self.dictionary_entry = Some(entry);
        let scale = overlay_effective_scale_for_point(self.last_cursor_pt);
        let (pw, ph) = self.compute_desired_size(scale);
        self.rect = QuickTranslatePopup::compute_popup_placement(
            self.last_cursor_pt,
            pw,
            ph,
            self.last_work_area,
        );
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
        if !self.source_text.is_empty() {
            self.request_seq = self.request_seq.wrapping_add(1);
            if OverlayIpcClient::global().has_pipe_session() {
                self.state = QuickTranslatePopupState::Loading;
                self.spawn_async_translation_and_lookup();
            }
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn cycle_target_language(&mut self) {
        let cur = self.lang_pair.target_lang.as_str();
        let pos = SUPPORTED_QUICK_LANGS.iter().position(|&c| c.eq_ignore_ascii_case(cur));
        let next = match pos {
            Some(i) => SUPPORTED_QUICK_LANGS[(i + 1) % SUPPORTED_QUICK_LANGS.len()],
            None => SUPPORTED_QUICK_LANGS[0],
        };
        self.lang_pair.target_lang = next.to_string();
        if !self.source_text.is_empty() {
            self.request_seq = self.request_seq.wrapping_add(1);
            if OverlayIpcClient::global().has_pipe_session() {
                self.state = QuickTranslatePopupState::Loading;
                self.spawn_async_translation_and_lookup();
            }
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn cycle_engine(&mut self) {
        let pos = SUPPORTED_QUICK_ENGINES
            .iter()
            .position(|(id, _)| *id == self.engine_id);
        let next_idx = match pos {
            Some(i) => (i + 1) % SUPPORTED_QUICK_ENGINES.len(),
            None => 0,
        };
        self.engine_id = SUPPORTED_QUICK_ENGINES[next_idx].0.to_string();
        self.engine_label = SUPPORTED_QUICK_ENGINES[next_idx].1.to_string();
        if !self.source_text.is_empty() {
            self.request_seq = self.request_seq.wrapping_add(1);
            if OverlayIpcClient::global().has_pipe_session() {
                self.state = QuickTranslatePopupState::Loading;
                self.spawn_async_translation_and_lookup();
            }
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn toggle_tts(&mut self) -> bool {
        self.tts_speaking = !self.tts_speaking;
        let speaking = self.tts_speaking;
        let text = if self.translated_text.is_empty() {
            self.source_text.clone()
        } else {
            self.translated_text.clone()
        };
        let lang = if self.translated_text.is_empty() {
            self.lang_pair.source_lang.clone()
        } else {
            self.lang_pair.target_lang.clone()
        };
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-tts".to_string())
                .spawn(move || {
                    if speaking {
                        let _ = OverlayIpcClient::global().call_host_rpc_sync(
                            "translate",
                            "translate.speakTts",
                            json!({ "text": text, "lang": lang }),
                            3000,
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
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
        ok
    }

    pub fn toggle_vocab(&mut self) {
        self.in_vocab = !self.in_vocab;
        let word = self.source_text.clone();
        let translation = self.translated_text.clone();
        let saved = self.in_vocab;
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = std::thread::Builder::new()
                .name("t3k-qt-vocab".to_string())
                .spawn(move || {
                    let _ = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.toggleVocab",
                        json!({ "word": word, "translation": translation, "saved": saved }),
                        2000,
                    );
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
                        && let Ok(mut g) = global_quick_translate_popup().lock()
                        && g.request_seq == seq
                    {
                        g.apply_translation(converted.to_string());
                    }
                });
        }
        if self.state != QuickTranslatePopupState::Hidden {
            let _ = self.render_popup();
        }
    }

    pub fn open_full_window(&self) {
        if OverlayIpcClient::global().has_pipe_session() {
            let src = self.source_text.clone();
            let dst = self.translated_text.clone();
            let _ = std::thread::Builder::new()
                .name("t3k-qt-open".to_string())
                .spawn(move || {
                    let _ = OverlayIpcClient::global().call_host_rpc_sync(
                        "translate",
                        "translate.openWindow",
                        json!({ "sourceText": src, "translatedText": dst }),
                        2000,
                    );
                });
        }
    }

    pub fn hit_test(&self, x_dip: f32, y_dip: f32) -> Option<QuickTranslateHitTarget> {
        self.hit_boxes
            .iter()
            .find(|hb| {
                x_dip >= hb.rect.left - 2.0
                    && x_dip <= hb.rect.right + 2.0
                    && y_dip >= hb.rect.top - 2.0
                    && y_dip <= hb.rect.bottom + 2.0
            })
            .map(|hb| hb.target)
    }

    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32) -> Option<QuickTranslateHitTarget> {
        let hit = self.hit_test(x_dip, y_dip)?;
        match hit {
            QuickTranslateHitTarget::SourceLang => {
                self.lang_pair.source_lang = if self.lang_pair.source_lang == "auto" {
                    "en".to_string()
                } else if self.lang_pair.source_lang.eq_ignore_ascii_case("en") {
                    "zh-CN".to_string()
                } else {
                    "auto".to_string()
                };
                if !self.source_text.is_empty() {
                    self.request_seq = self.request_seq.wrapping_add(1);
                    if OverlayIpcClient::global().has_pipe_session() {
                        self.state = QuickTranslatePopupState::Loading;
                        self.spawn_async_translation_and_lookup();
                    }
                }
                let _ = self.render_popup();
            }
            QuickTranslateHitTarget::SwapLang => self.swap_languages(),
            QuickTranslateHitTarget::TargetLang => self.cycle_target_language(),
            QuickTranslateHitTarget::EngineSelector => self.cycle_engine(),
            QuickTranslateHitTarget::Pin => self.toggle_pin(),
            QuickTranslateHitTarget::OpenFullWindow => self.open_full_window(),
            QuickTranslateHitTarget::Close => self.force_hide(),
            QuickTranslateHitTarget::SourceExpandToggle => {
                self.source_expanded = !self.source_expanded;
                let scale = overlay_effective_scale_for_point(self.last_cursor_pt);
                let (pw, ph) = self.compute_desired_size(scale);
                self.rect = QuickTranslatePopup::compute_popup_placement(
                    self.last_cursor_pt,
                    pw,
                    ph,
                    self.last_work_area,
                );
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
            QuickTranslateHitTarget::Retry => {
                self.state = QuickTranslatePopupState::Loading;
                self.error_message.clear();
                self.request_seq = self.request_seq.wrapping_add(1);
                let _ = self.render_popup();
                if OverlayIpcClient::global().has_pipe_session() {
                    self.spawn_async_translation_and_lookup();
                }
            }
        }
        Some(hit)
    }

    pub fn scroll_by(&mut self, delta_dip: f32) -> bool {
        let cap = if self.max_scroll_dip > 0.0 {
            self.max_scroll_dip
        } else {
            // 未发生 D2D 光栅前（如纯逻辑单元测试），对长文本提供合理保底上限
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
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_QUICK_TRANSLATE,
            "Tools3000 Quick Translate",
            Some(quick_translate_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let model = self.to_scene_model(scale);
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
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(0.0, 0.0, rect.width().max(1) as f32, rect.height().max(1) as f32);
                let (b, ms) = render_quick_translate_scene_with_scroll_d2d(
                    gfx,
                    rt,
                    bounds,
                    &model,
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

    pub fn hide(&mut self) {
        if self.pinned {
            return;
        }
        if self.state != QuickTranslatePopupState::Hidden {
            self.state = QuickTranslatePopupState::Hidden;
            self.tts_speaking = false;
            hide_native_window("quick_translate_popup", self.hwnd_raw);
        }
    }

    pub fn force_hide(&mut self) {
        self.pinned = false;
        if self.state != QuickTranslatePopupState::Hidden {
            self.state = QuickTranslatePopupState::Hidden;
            self.tts_speaking = false;
            hide_native_window("quick_translate_popup", self.hwnd_raw);
        }
    }
}

fn build_convert_chinese_script_payload(text: &str, to_trad: bool) -> serde_json::Value {
    json!({
        "text": text,
        "toTraditional": to_trad,
        "target": if to_trad { "zh-TW" } else { "zh-CN" },
    })
}

fn parse_dictionary_response(resp: &serde_json::Value, fallback_word: &str) -> Option<QuickDictionaryEntry> {
    let ok = resp.get("success").or_else(|| resp.get("ok")).and_then(|v| v.as_bool()).unwrap_or(true);
    if !ok {
        return None;
    }
    let word = resp.get("word").and_then(|v| v.as_str()).unwrap_or(fallback_word).to_string();

    // 兼容 t3k-translate::WordLookupResult (`phoneticUs` / `phoneticUk` / `meanings[]`) 与扁平字段兜底
    let phonetic_flat = resp.get("phonetic").and_then(|v| v.as_str()).unwrap_or("").trim();
    let phonetic_us = resp.get("phoneticUs").and_then(|v| v.as_str()).unwrap_or("").trim();
    let phonetic_uk = resp.get("phoneticUk").and_then(|v| v.as_str()).unwrap_or("").trim();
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
    let mut definitions: Vec<String> = resp
        .get("definitions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut examples: Vec<String> = resp
        .get("examples")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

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

/// 纯 D2D 场景渲染：完整 1:1 呈现 `Tools3000_QuickTranslatePopup` 并返回所有交互命中区。
#[allow(clippy::too_many_arguments)]
pub fn render_quick_translate_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    model: &QuickTranslateSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<QuickTranslateHitBox> {
    render_quick_translate_scene_with_scroll_d2d(
        gfx,
        rt,
        bounds,
        model,
        palette,
        floating_style,
        backdrop,
        i18n,
        0.0,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_quick_translate_scene_with_scroll_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    model: &QuickTranslateSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
    scroll_offset_dip: f32,
) -> (Vec<QuickTranslateHitBox>, f32) {
    let mut hits = Vec::new();
    let mut max_scroll_dip = 0.0f32;
    if !bounds.is_valid() {
        return (hits, max_scroll_dip);
    }
    let s = model.scale.clamp(0.85, 3.0);
    let pad = 14.0 * s;
    let header_h = 40.0 * s;
    let footer_h = 42.0 * s;
    let is_rtl = i18n.is_rtl();
    let radius = (12.0 * s).min(bounds.height() * 0.25);

    draw_themed_window_card_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);

    // 1. 顶栏：[源语种] [互换] [目标语种] [引擎]   ...   [钉选] [展开全窗] [关闭]
    let header_top = bounds.top + 8.0 * s;
    let pill_h = 26.0 * s;
    let icon_sz = 26.0 * s;
    let gap = 5.0 * s;

    let src_lbl = short_lang_label(&model.source_lang, &model.detected_source_lang, i18n);
    let dst_lbl = short_lang_label(&model.target_lang, "", i18n);
    let src_w = ((src_lbl.chars().count() as f32) * 8.0 * s + 22.0 * s).clamp(72.0 * s, 118.0 * s);
    let dst_w = ((dst_lbl.chars().count() as f32) * 8.0 * s + 18.0 * s).clamp(58.0 * s, 86.0 * s);

    let mut x = bounds.left + pad;
    let src_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, src_w, pill_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: src_rc,
            radius: 7.0 * s,
            label: Some(&src_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SourceLang),
            active: !model.source_lang.eq_ignore_ascii_case("auto"),
            font_size_dip: 12.0,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SourceLang,
        rect: src_rc,
    });
    x += src_w + gap;

    let swap_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, icon_sz, pill_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: swap_rc,
            radius: 7.0 * s,
            icon: Some(VectorIconId::ActionSwap),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SwapLang),
            icon_size_dip: 14.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SwapLang,
        rect: swap_rc,
    });
    x += icon_sz + gap;

    let dst_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, dst_w, pill_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: dst_rc,
            radius: 7.0 * s,
            label: Some(&dst_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::TargetLang),
            active: true,
            font_size_dip: 12.0,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::TargetLang,
        rect: dst_rc,
    });
    x += dst_w + gap;

    // 右侧图标按钮：Close, OpenFullWindow, Pin
    let close_x = bounds.right - pad - icon_sz;
    let open_x = close_x - gap - icon_sz;
    let pin_x = open_x - gap - icon_sz;

    let eng_avail = (pin_x - gap - x).max(0.0);
    if eng_avail >= 48.0 * s {
        let eng_w = eng_avail.min(112.0 * s);
        let eng_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, eng_w, pill_h), is_rtl);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: eng_rc,
                radius: 7.0 * s,
                label: Some(&model.engine_label),
                hovered: model.hovered == Some(QuickTranslateHitTarget::EngineSelector),
                font_size_dip: 11.8,
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox {
            target: QuickTranslateHitTarget::EngineSelector,
            rect: eng_rc,
        });
    }

    for (tx, target, icon, active) in [
        (pin_x, QuickTranslateHitTarget::Pin, VectorIconId::ActionPin, model.pinned),
        (open_x, QuickTranslateHitTarget::OpenFullWindow, VectorIconId::ActionExternalLink, false),
        (close_x, QuickTranslateHitTarget::Close, VectorIconId::ActionClose, false),
    ] {
        let brc = rtl_rect(bounds, RectF::from_xywh(tx, header_top, icon_sz, pill_h), is_rtl);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: brc,
                radius: 7.0 * s,
                icon: Some(icon),
                hovered: model.hovered == Some(target),
                active,
                icon_size_dip: 14.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox { target, rect: brc });
    }

    let div_y = bounds.top + header_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, div_y),
        PointF::new(bounds.right - pad, div_y),
        1.0,
        palette.divider,
    );

    // 2. 主体区：原文折叠卡片 + 译文区 + 词典释放区
    let footer_top = bounds.bottom - footer_h;
    let body_left = bounds.left + pad;
    let body_w = (bounds.width() - pad * 2.0).max(80.0);
    let mut cur_y = div_y + 8.0 * s;

    // 2a. 可折叠原文区
    let src_card_h = if model.source_expanded {
        66.0 * s
    } else {
        32.0 * s
    };
    let src_card = RectF::from_xywh(body_left, cur_y, body_w, src_card_h);
    fill_rounded_rect(rt, src_card, 8.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, src_card, 8.0 * s, 1.0, palette.chip_border);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SourceExpandToggle,
        rect: src_card,
    });

    if let Ok(src_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.0,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        model.source_expanded,
        i18n,
    ) {
        let src_col = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        let hint_lbl = if model.source_expanded {
            model.source_text.clone()
        } else if model.source_text.chars().count() > 36 {
            let short: String = model.source_text.chars().take(34).collect();
            format!("{short}... · {}", i18n.tr("点击展开原文", "Click to expand source"))
        } else if model.source_text.is_empty() {
            i18n.tr("点击展开原文", "Click to expand source")
        } else {
            model.source_text.clone()
        };
        draw_dwrite_text(rt, &hint_lbl, &src_fmt, src_card.inset(9.0 * s, 4.0 * s), src_col);
    }
    cur_y += src_card_h + 8.0 * s;

    // 2b. 译文区：按实测文本高度紧贴自适应，避免词典卡片前留出大段空白
    let min_dict_h = if model.dictionary.is_some() { 64.0 * s } else { 0.0 };
    let max_trans_bottom = (footer_top - 8.0 * s - if min_dict_h > 0.0 { min_dict_h + 10.0 * s } else { 0.0 })
        .max(cur_y + 38.0 * s);
    let max_trans_h = (max_trans_bottom - cur_y).max(38.0 * s);

    let trans_bottom = match model.state {
        QuickTranslatePopupState::Loading => {
            let trans_rect = RectF::new(body_left, cur_y, body_left + body_w, (cur_y + 40.0 * s).min(max_trans_bottom));
            let cx = if is_rtl { trans_rect.right - 14.0 * s } else { trans_rect.left + 12.0 * s };
            let cy = trans_rect.top + 14.0 * s;
            draw_ellipse(rt, PointF::new(cx, cy), 6.5 * s, 6.5 * s, 2.0, palette.accent_soft_bg);
            let a0 = model.spinner_phase;
            let p0 = PointF::new(cx + a0.cos() * 6.5 * s, cy + a0.sin() * 6.5 * s);
            let p1 = PointF::new(cx + (a0 + 1.1).cos() * 6.5 * s, cy + (a0 + 1.1).sin() * 6.5 * s);
            draw_line(rt, p0, p1, 2.2, palette.accent);

            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                13.5,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let text_rc = if is_rtl {
                    RectF::new(trans_rect.left, trans_rect.top + 3.0 * s, trans_rect.right - 26.0 * s, trans_rect.bottom)
                } else {
                    RectF::new(trans_rect.left + 26.0 * s, trans_rect.top + 3.0 * s, trans_rect.right, trans_rect.bottom)
                };
                let fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, &i18n.tr("正在翻译...", "Translating..."), &fmt, text_rc, fg);
            }
            trans_rect.bottom
        }
        QuickTranslatePopupState::Error => {
            let err_txt = if model.error_message.is_empty() {
                i18n.tr("翻译失败", "Translation failed")
            } else {
                model.error_message.clone()
            };
            let used_h = if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                12.8,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let (_, th) = measure_text_size_dip(&gfx.dwrite_factory, &err_txt, &fmt, body_w);
                let h = (th + 10.0 * s).clamp(36.0 * s, max_trans_h);
                let trans_rect = RectF::new(body_left, cur_y, body_left + body_w, cur_y + h);
                draw_dwrite_text(rt, &err_txt, &fmt, trans_rect, palette.danger_text);
                h
            } else {
                40.0 * s
            };
            cur_y + used_h
        }
        QuickTranslatePopupState::Ready | QuickTranslatePopupState::Hidden => {
            let out_txt = if model.translated_text.is_empty() {
                model.source_text.as_str()
            } else {
                model.translated_text.as_str()
            };
            let used_h = if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                14.0,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let (_, th) = measure_text_size_dip(&gfx.dwrite_factory, out_txt, &fmt, body_w);
                let full_h = th + 12.0 * s;
                let h = full_h.clamp(38.0 * s, max_trans_h);
                let overflow = (full_h - h).max(0.0);
                max_scroll_dip = overflow;
                let clamped_scroll = scroll_offset_dip.clamp(0.0, overflow);
                let trans_rect = RectF::new(body_left, cur_y, body_left + body_w, cur_y + h);
                let draw_rect = RectF::new(
                    body_left,
                    cur_y - clamped_scroll,
                    body_left + body_w,
                    cur_y - clamped_scroll + full_h.max(h),
                );
                let body_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
                unsafe {
                    rt.PushAxisAlignedClip(&rect_f_to_d2d(trans_rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                draw_dwrite_text(rt, out_txt, &fmt, draw_rect, body_fg);
                unsafe {
                    rt.PopAxisAlignedClip();
                }
                h
            } else {
                42.0 * s
            };
            cur_y + used_h
        }
    };

    // 2c. 词典卡片（紧接译文下方，消除大面积空白并自适应扩展展示例句）
    if let Some(ref dict) = model.dictionary {
        let dict_top = trans_bottom + 8.0 * s;
        let dict_h = (footer_top - 10.0 * s - dict_top).clamp(64.0 * s, 112.0 * s);
        let dict_rc = RectF::from_xywh(body_left, dict_top, body_w, dict_h);
        fill_rounded_rect(rt, dict_rc, 8.0 * s, palette.chip_bg);
        draw_rounded_rect(rt, dict_rc, 8.0 * s, 1.0, palette.chip_border);

        let dict_title = i18n.tr("词典释义", "Dictionary");
        let badge_rc = rtl_rect(
            dict_rc,
            RectF::from_xywh(dict_rc.left + 8.0 * s, dict_rc.top + 6.0 * s, 72.0 * s, 20.0 * s),
            is_rtl,
        );
        draw_badge_pill_d2d(
            gfx,
            rt,
            badge_rc,
            5.0 * s,
            &dict_title,
            palette.accent_soft_bg,
            Some(palette.accent_border),
            palette.accent_text,
            11.8,
            i18n,
        );
        if let Ok(dfmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            12.0,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
            let head_line = format!(
                "{} {}  {}",
                dict.word, dict.phonetic, dict.part_of_speech
            );
            let head_rc = rtl_rect(
                dict_rc,
                RectF::from_xywh(dict_rc.left + 86.0 * s, dict_rc.top + 6.0 * s, (dict_rc.width() - 94.0 * s).max(40.0), 20.0 * s),
                is_rtl,
            );
            draw_dwrite_text(rt, head_line.trim(), &dfmt, head_rc, fg);
        }
        if let Ok(def_fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            12.0,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        ) {
            let mut def_txt = dict.definitions.join(" ; ");
            if dict_h >= 82.0 * s && !dict.examples.is_empty() {
                def_txt.push('\n');
                def_txt.push_str(&dict.examples[0]);
            }
            let def_rc = RectF::new(
                dict_rc.left + 8.0 * s,
                dict_rc.top + 28.0 * s,
                dict_rc.right - 8.0 * s,
                dict_rc.bottom - 4.0 * s,
            );
            let sec_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
            draw_dwrite_text(rt, &def_txt, &def_fmt, def_rc, sec_fg);
        }
    }

    // 3. 底栏分割线 + 操作按钮
    draw_line(
        rt,
        PointF::new(bounds.left + pad, footer_top),
        PointF::new(bounds.right - pad, footer_top),
        1.0,
        palette.divider,
    );
    let btn_y = footer_top + (footer_h - 28.0 * s) * 0.5;
    let btn_h = 28.0 * s;

    // 左侧：朗读 / 停止、收藏生词本、简繁转换
    let mut fx = bounds.left + pad;
    let speak_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: speak_rc,
            radius: 7.0 * s,
            icon: Some(if model.tts_speaking {
                VectorIconId::ActionSpeakerMuted
            } else {
                VectorIconId::ActionSpeaker
            }),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SpeakTts),
            active: model.tts_speaking,
            icon_size_dip: 15.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SpeakTts,
        rect: speak_rc,
    });
    fx += 28.0 * s + gap;

    let vocab_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: vocab_rc,
            radius: 7.0 * s,
            icon: Some(if model.in_vocab {
                VectorIconId::ActionStarFilled
            } else {
                VectorIconId::ActionStar
            }),
            hovered: model.hovered == Some(QuickTranslateHitTarget::ToggleVocab),
            active: model.in_vocab,
            accent_override: model.in_vocab.then_some(ColorF::from_hex(0xF59E0B, 1.0)),
            icon_size_dip: 15.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::ToggleVocab,
        rect: vocab_rc,
    });
    fx += 28.0 * s + gap;

    let zh_lbl = i18n.tr("简繁转换", "Simplified / Traditional");
    let zh_w = ((zh_lbl.chars().count() as f32) * 8.0 * s + 16.0 * s).clamp(72.0 * s, 138.0 * s);
    let zh_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, zh_w, btn_h), is_rtl);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: zh_rc,
            radius: 7.0 * s,
            label: Some(&zh_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::ZhConvert),
            active: model.is_traditional_chinese,
            font_size_dip: 11.8,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::ZhConvert,
        rect: zh_rc,
    });

    // 右侧：复制译文按钮
    let copy_lbl = if model.copied_feedback {
        i18n.tr("已复制", "Copied!")
    } else {
        i18n.tr("复制译文", "Copy Translation")
    };
    let copy_w = if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.0,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let (tw, _) = measure_text_size_dip(&gfx.dwrite_factory, &copy_lbl, &fmt, 160.0 * s);
        (tw + 38.0 * s).clamp(84.0 * s, 160.0 * s)
    } else {
        104.0 * s
    };
    let copy_rc = rtl_rect(
        bounds,
        RectF::from_xywh(bounds.right - pad - copy_w, btn_y, copy_w, btn_h),
        is_rtl,
    );
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: copy_rc,
            radius: 7.0 * s,
            icon: Some(if model.copied_feedback {
                VectorIconId::ActionCheck
            } else {
                VectorIconId::ActionCopy
            }),
            label: Some(&copy_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::CopyTranslation),
            active: true,
            font_size_dip: 12.0,
            icon_size_dip: 14.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::CopyTranslation,
        rect: copy_rc,
    });

    (hits, max_scroll_dip)
}

pub(super) unsafe extern "system" fn selection_badge_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_HAND) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = global_selection_translate_badge().lock()
                && !g.hovered
            {
                g.hovered = true;
                let _ = g.render_badge();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_selection_translate_badge().lock()
                && g.hovered
            {
                g.hovered = false;
                if g.visible {
                    let _ = g.render_badge();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let outcome = global_selection_translate_badge()
                .lock()
                .ok()
                .map(|mut g| g.handle_click());
            match outcome {
                Some(SelectionBadgeClickOutcome::OpenDirectPopup { pt, text }) => {
                    if let Ok(mut qt) = global_quick_translate_popup().lock() {
                        let work = query_monitor_work_area_at_point(pt);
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
        WM_CLOSE => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.hide();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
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
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let mut over_hit = false;
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let x = (pt.x - rc.left) as f32;
                    let y = (pt.y - rc.top) as f32;
                    if let Ok(g) = global_quick_translate_popup().lock() {
                        over_hit = g.hit_test(x, y).is_some();
                    }
                }
            }
            let cid = if over_hit { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                let hit = g.hit_test(x, y);
                if hit != g.hovered_target {
                    g.hovered_target = hit;
                    let _ = g.render_popup();
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_quick_translate_popup().lock()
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
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                let _ = g.handle_click_at(x, y);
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
    use super::*;
    use std::path::PathBuf;
    use t3k_graphics::SurfaceMaterial;
    use t3k_i18n::UiLanguage;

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
        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 448, 360, |rt| {
            boxes = render_quick_translate_scene_d2d(
                &gfx,
                rt,
                RectF::from_xywh(0.0, 0.0, 448.0, 360.0),
                &model,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n,
            );
        })
        .expect("offscreen quick translate");
        assert_eq!((img.width(), img.height()), (448, 360));
        assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::SpeakTts));
        assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::SwapLang));

        // SelectionTranslateBadge 离屏光栅化与工作区安全定位
        let mut badge = SelectionTranslateBadge::default();
        badge.show_near_selection((1915, 1035), RectI::new(0, 0, 1920, 1040), "hello");
        assert!(badge.visible);
        assert!(badge.rect.right <= 1920 - 6);
        let b_img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 32, 32, |rt| {
            render_selection_badge_scene_d2d(
                &gfx,
                rt,
                RectF::from_xywh(0.0, 0.0, 32.0, 32.0),
                true,
                &pal,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n,
            );
        })
        .expect("offscreen selection badge");
        assert_eq!((b_img.width(), b_img.height()), (32, 32));

        badge.hide();
        qt.force_hide();
        crate::native_win::destroy_native_window("selection_translate_badge", &mut badge.hwnd_raw);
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
                let _ = selection_badge_wnd_proc(HWND::default(), WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
            }
            assert!(global_selection_translate_badge().lock().unwrap().hovered);
            unsafe {
                let _ = selection_badge_wnd_proc(HWND::default(), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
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

            // 向下滚轮 (wparam delta = -120) -> scroll_offset_dip 增加
            let wheel_down = (-120i16 as u16 as usize) << 16;
            unsafe {
                let _ = quick_translate_wnd_proc(
                    HWND::default(),
                    WM_MOUSEWHEEL,
                    WPARAM(wheel_down),
                    LPARAM(0),
                );
            }
            let scrolled = global_quick_translate_popup().lock().unwrap().scroll_offset_dip;
            assert!(scrolled > 0.0, "expected scroll_offset_dip > 0 after wheel down");

            // 向上滚轮回到 0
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
