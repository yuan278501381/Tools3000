// ─────────────────────────────────────────────────────────────────────────────
// translator_view.rs — Tools3000 原生 GPUI 独立多引擎翻译工作台 (TranslatorAppView)
//
// 设计基准（对标 Bob / Pot / DeepL Desktop × Tools3000 Quiet Precision 微晶玻璃体系）：
//   - 无边框自定义玻璃标题栏：品牌徽标 + 翻译工作台 + 5 档场景预设紧凑芯片 +
//     剪贴板自动监听（650ms 轻轮询 + 防自触发去重）+ 窗口置顶 + 历史/生词本抽屉切换；
//   - 源/目标语种微晶选择器 + 一键智能互换 + 多引擎并行对照芯片条（1..=4 家持久化）；
//   - 多行原文输入卡（Ctrl+Enter 即刻翻译 + 450ms 自动防抖 + 字符计数 + TTS 朗读/粘贴/清空）；
//   - 单词词典增强卡（美/英音标 + 朗读 + 暖金星标生词本 + 词性分组释义 + 双语例句 + 词态）
//     与多引擎并行对照卡片流（耗时胶囊 / 复制 / 朗读 / 收藏 / 单引擎失败温和提示与直跳配置）；
//   - 右侧可展开「历史与生词本」抽屉（默认收起保持纤巧，支持点击回填、清空历史、导出 CSV / Anki）；
//   - 100% 接入深浅主题、动态主题色、5 档 DWM 材质、RTL 逻辑镜像与内存治理空闲回收。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, Disableable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;

use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    cached_mono_font_family, current_surface_material, hex_alpha, GpuiPalette, SurfaceMaterial,
};
use crate::typography::{
    TypographyExt, LH_CAPTION, TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY, TYPE_SUBHEAD,
};
use crate::ui_primitives::{
    compute_popover_list_height, elevated_card, flat_divider, floating_shadows,
    opaque_popover_shell, pill_shadows, segmented_item, segmented_track, t3k_btn_icon,
    titlebar_clickable, tools3000_brand_logo, BTN_H_COMPACT, BTN_H_STANDARD, R_CHIP,
    R_CONTROL, R_OVERLAY, TITLEBAR_H,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, set_own_window_topmost,
    sync_own_window_backdrop_by_title,
};

pub const TRANSLATOR_WINDOW_TITLE: &str = "Tools3000 翻译";
pub const TRANSLATOR_DEFAULT_WIDTH_DIP: f32 = 680.0;
pub const TRANSLATOR_DEFAULT_HEIGHT_DIP: f32 = 720.0;
pub const TRANSLATOR_MIN_WIDTH_DIP: f32 = 460.0;
pub const TRANSLATOR_MIN_HEIGHT_DIP: f32 = 480.0;

const DEBOUNCE_MS: u64 = 450;
const CLIPBOARD_POLL_MS: u64 = 650;
const MAX_CLIPBOARD_AUTO_CHARS: usize = 8000;
const MIN_COMPARE_ENGINES: usize = 1;
const MAX_COMPARE_ENGINES: usize = 4;

// ═════════════════════════════════════════════════════════════════════════════
// 领域常量与静态元数据（单一事实源）
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy)]
struct LangOptionSpec {
    code: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    tts_lang: &'static str,
}

const SOURCE_LANG_OPTIONS: &[LangOptionSpec] = &[
    LangOptionSpec { code: "auto", label_zh: "自动检测", label_en: "Auto Detect", tts_lang: "" },
    LangOptionSpec { code: "zh-Hans", label_zh: "简体中文", label_en: "Chinese (Simplified)", tts_lang: "zh-CN" },
    LangOptionSpec { code: "zh-Hant", label_zh: "繁體中文", label_en: "Chinese (Traditional)", tts_lang: "zh-TW" },
    LangOptionSpec { code: "en", label_zh: "英语", label_en: "English", tts_lang: "en-US" },
    LangOptionSpec { code: "ja", label_zh: "日语", label_en: "Japanese", tts_lang: "ja-JP" },
    LangOptionSpec { code: "ko", label_zh: "韩语", label_en: "Korean", tts_lang: "ko-KR" },
    LangOptionSpec { code: "fr", label_zh: "法语", label_en: "French", tts_lang: "fr-FR" },
    LangOptionSpec { code: "de", label_zh: "德语", label_en: "German", tts_lang: "de-DE" },
    LangOptionSpec { code: "es", label_zh: "西班牙语", label_en: "Spanish", tts_lang: "es-ES" },
    LangOptionSpec { code: "ru", label_zh: "俄语", label_en: "Russian", tts_lang: "ru-RU" },
    LangOptionSpec { code: "ar", label_zh: "阿拉伯语", label_en: "Arabic", tts_lang: "ar-SA" },
];

#[derive(Debug, Clone, Copy)]
struct CompareEngineSpec {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    needs_key: bool,
}

const COMPARE_ENGINES: &[CompareEngineSpec] = &[
    CompareEngineSpec { id: "index_translate", label_zh: "Index-Translate", label_en: "Index-Translate", needs_key: false },
    CompareEngineSpec { id: "edge_free", label_zh: "Edge", label_en: "Edge", needs_key: false },
    CompareEngineSpec { id: "google_free", label_zh: "Google", label_en: "Google", needs_key: false },
    CompareEngineSpec { id: "deepl", label_zh: "DeepL", label_en: "DeepL", needs_key: true },
    CompareEngineSpec { id: "openai_compatible", label_zh: "AI 大模型", label_en: "AI LLM", needs_key: true },
    CompareEngineSpec { id: "claude", label_zh: "Claude", label_en: "Claude", needs_key: true },
];

#[derive(Debug, Clone, Copy)]
struct PromptPresetSpec {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
}

const TITLEBAR_PROMPT_PRESETS: &[PromptPresetSpec] = &[
    PromptPresetSpec { id: "accurate", label_zh: "精准", label_en: "Accurate" },
    PromptPresetSpec { id: "academic", label_zh: "学术", label_en: "Academic" },
    PromptPresetSpec { id: "natural", label_zh: "口语", label_en: "Natural" },
    PromptPresetSpec { id: "code", label_zh: "代码", label_en: "Code" },
    PromptPresetSpec { id: "polish", label_zh: "润色", label_en: "Polish" },
];

fn default_compare_engines() -> Vec<String> {
    vec![
        "index_translate".to_string(),
        "edge_free".to_string(),
        "google_free".to_string(),
    ]
}

fn lang_display_name(code: &str) -> String {
    let norm = code.trim();
    for opt in SOURCE_LANG_OPTIONS {
        if opt.code.eq_ignore_ascii_case(norm) {
            return i18n::t_or_str("", opt.label_zh, opt.label_en);
        }
    }
    match norm.to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" => i18n::t_or_str("", "简体中文", "Chinese (Simplified)"),
        "zh-tw" | "zh_tw" | "zh-hk" => i18n::t_or_str("", "繁體中文", "Chinese (Traditional)"),
        "en-us" | "en-gb" => i18n::t_or_str("", "英语", "English"),
        "" => i18n::t_or_str("", "自动检测", "Auto Detect"),
        other => other.to_string(),
    }
}

fn tts_lang_for_code(code: &str) -> &'static str {
    let norm = code.trim();
    for opt in SOURCE_LANG_OPTIONS {
        if opt.code.eq_ignore_ascii_case(norm) {
            return opt.tts_lang;
        }
    }
    match norm.to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" => "zh-CN",
        "zh-tw" | "zh-hk" => "zh-TW",
        "en-us" => "en-US",
        "en-gb" => "en-GB",
        _ => "",
    }
}

fn engine_display_name(provider_id: &str, fallback_name: &str) -> String {
    for spec in COMPARE_ENGINES {
        if spec.id.eq_ignore_ascii_case(provider_id) {
            return i18n::t_or_str("", spec.label_zh, spec.label_en);
        }
    }
    if !fallback_name.trim().is_empty() {
        fallback_name.trim().to_string()
    } else {
        provider_id.to_string()
    }
}

fn engine_needs_key(provider_id: &str) -> bool {
    COMPARE_ENGINES
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(provider_id))
        .map(|s| s.needs_key)
        .unwrap_or(false)
}

// ═════════════════════════════════════════════════════════════════════════════
// 纯逻辑领域模型与可测试状态机
// ═════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineToggleGuard {
    MinOneRequired,
    MaxFourReached,
    UnknownEngine,
}

/// 按允许的引擎/槽位 ID 集合规范化并保序去重（上限 4 家；allowed_ids 为空时回退固定 COMPARE_ENGINES）
pub fn normalize_compare_engines_with_allowed(
    raw: &[String],
    allowed_ids: &[String],
) -> Vec<String> {
    if allowed_ids.is_empty() {
        return normalize_compare_engines(raw);
    }
    let mut out = Vec::new();
    for id in raw {
        let trimmed = id.trim();
        if let Some(matched) = allowed_ids.iter().find(|a| a.eq_ignore_ascii_case(trimmed)) {
            if !out.iter().any(|x: &String| x == matched) && out.len() < MAX_COMPARE_ENGINES {
                out.push(matched.clone());
            }
        }
    }
    if out.is_empty() {
        allowed_ids.iter().take(3.min(MAX_COMPARE_ENGINES)).cloned().collect()
    } else {
        out
    }
}

/// 切换单个对比引擎或已配置 profile.id 勾选态（严格 1..=4 家）
pub fn toggle_compare_engine_with_allowed(
    current: &[String],
    engine_id: &str,
    allowed_ids: &[String],
) -> Result<Vec<String>, EngineToggleGuard> {
    if allowed_ids.is_empty() {
        return toggle_compare_engine(current, engine_id);
    }
    let tid = engine_id.trim();
    let Some(matched) = allowed_ids.iter().find(|a| a.eq_ignore_ascii_case(tid)) else {
        return Err(EngineToggleGuard::UnknownEngine);
    };
    let mut next = normalize_compare_engines_with_allowed(current, allowed_ids);
    if let Some(pos) = next.iter().position(|id| id == matched) {
        if next.len() <= MIN_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MinOneRequired);
        }
        next.remove(pos);
        Ok(next)
    } else {
        if next.len() >= MAX_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MaxFourReached);
        }
        next.push(matched.clone());
        Ok(next)
    }
}

/// 规范化并保序去重多引擎列表（过滤未知引擎，保底 1..=4 家）
pub fn normalize_compare_engines(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in raw {
        let low = id.trim().to_ascii_lowercase();
        let mapped = match low.as_str() {
            "openai" => "openai_compatible",
            "edge" | "free_edge" | "microsoft_edge" => "edge_free",
            "google" | "free_google" => "google_free",
            "bilibili" => "index_translate",
            other => other,
        };
        if let Some(spec) = COMPARE_ENGINES.iter().find(|s| s.id == mapped) {
            if !out.iter().any(|x: &String| x == spec.id) && out.len() < MAX_COMPARE_ENGINES {
                out.push(spec.id.to_string());
            }
        }
    }
    if out.is_empty() {
        default_compare_engines()
    } else {
        out
    }
}

/// 切换单个对比引擎勾选态：严格保证 1..=4 家并去重保序
pub fn toggle_compare_engine(
    current: &[String],
    engine_id: &str,
) -> Result<Vec<String>, EngineToggleGuard> {
    let Some(spec) = COMPARE_ENGINES
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(engine_id.trim()))
    else {
        return Err(EngineToggleGuard::UnknownEngine);
    };
    let mut next = normalize_compare_engines(current);
    if let Some(pos) = next.iter().position(|id| id == spec.id) {
        if next.len() <= MIN_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MinOneRequired);
        }
        next.remove(pos);
        Ok(next)
    } else {
        if next.len() >= MAX_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MaxFourReached);
        }
        next.push(spec.id.to_string());
        Ok(next)
    }
}

/// 判定输入文本是否为可触发词典增强查询的「单个英文词」
pub fn extract_single_english_word(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | ',' | '.' | ';' | ':' | '!' | '?'));
    let len = trimmed.len();
    if !(2..=45).contains(&len) {
        return None;
    }
    if trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() || !bytes.last()?.is_ascii_alphabetic() {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// 剪贴板自动监听防自触发去重状态机
#[derive(Debug, Clone, Default)]
pub struct ClipboardWatchState {
    pub enabled: bool,
    last_seen: String,
    self_written: HashSet<String>,
}

impl ClipboardWatchState {
    /// 开启监听时以当前剪贴板为基线，避免把历史旧内容瞬间填进输入框
    pub fn set_enabled_with_seed(&mut self, enabled: bool, current_clipboard: Option<&str>) {
        self.enabled = enabled;
        if enabled {
            if let Some(cur) = current_clipboard {
                self.last_seen = cur.trim().to_string();
            }
        }
    }

    /// 记录由本翻译窗主动写入系统剪贴板的文本（防自触发死循环）
    pub fn mark_self_copied(&mut self, text: &str) {
        let norm = text.trim().to_string();
        if norm.is_empty() {
            return;
        }
        if self.self_written.len() >= 32 {
            self.self_written.clear();
        }
        self.last_seen = norm.clone();
        self.self_written.insert(norm);
    }

    /// 检查新采样的剪贴板纯文本是否应当自动填入并翻译
    pub fn accept_polled_text(&mut self, clipboard_raw: &str, current_input: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let norm = clipboard_raw.trim();
        if norm.is_empty() || norm.chars().count() > MAX_CLIPBOARD_AUTO_CHARS {
            return None;
        }
        if norm == self.last_seen {
            return None;
        }
        self.last_seen = norm.to_string();
        if self.self_written.contains(norm) {
            return None;
        }
        if norm == current_input.trim() {
            return None;
        }
        Some(norm.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineTranslationItem {
    pub provider_id: String,
    pub display_name: String,
    pub success: bool,
    pub text: String,
    pub elapsed_ms: u64,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictMeaning {
    pub pos: String,
    pub definitions: Vec<String>,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictLookupData {
    pub is_word: bool,
    pub word: String,
    pub phonetic_us: String,
    pub phonetic_uk: String,
    pub meanings: Vec<DictMeaning>,
    pub forms: Vec<String>,
    pub source: String,
}

impl DictLookupData {
    pub fn primary_phonetic(&self) -> String {
        if !self.phonetic_us.trim().is_empty() {
            self.phonetic_us.trim().to_string()
        } else {
            self.phonetic_uk.trim().to_string()
        }
    }

    pub fn summary_translation(&self) -> String {
        let mut parts = Vec::new();
        for m in self.meanings.iter().take(2) {
            if let Some(first_def) = m.definitions.first() {
                if m.pos.trim().is_empty() {
                    parts.push(first_def.trim().to_string());
                } else {
                    parts.push(format!("{} {}", m.pos.trim(), first_def.trim()));
                }
            }
        }
        parts.join("; ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateHistoryEntry {
    pub id: u64,
    pub source_text: String,
    pub translated_text: String,
    pub source_lang: String,
    pub target_lang: String,
    pub provider_id: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VocabEntry {
    pub id: u64,
    pub word: String,
    pub phonetic: String,
    pub translation: String,
    pub note: String,
    pub timestamp: String,
}

pub fn parse_multi_translate_response(
    val: &Value,
) -> (bool, String, String, Vec<EngineTranslationItem>) {
    let success = val.get("success").and_then(Value::as_bool).unwrap_or(false);
    let detected = val
        .get("detectedSourceLang")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let effective = val
        .get("effectiveTargetLang")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let results = val
        .get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|r| {
                    let provider_id = r
                        .get("providerId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let display_name = r
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let ok = r.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let text = r
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let elapsed_ms = r.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
                    let error = r
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    EngineTranslationItem {
                        provider_id,
                        display_name,
                        success: ok,
                        text,
                        elapsed_ms,
                        error,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    (success, detected, effective, results)
}

pub fn parse_lookup_word_response(val: &Value) -> Option<DictLookupData> {
    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
    let is_word = val.get("isWord").and_then(Value::as_bool).unwrap_or(false);
    if !ok || !is_word {
        return None;
    }
    let word = val
        .get("word")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if word.is_empty() {
        return None;
    }
    let phonetic_us = val
        .get("phoneticUs")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let phonetic_uk = val
        .get("phoneticUk")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let meanings: Vec<DictMeaning> = val
        .get("meanings")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let pos = m
                        .get("pos")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let definitions: Vec<String> = m
                        .get("definitions")
                        .and_then(Value::as_array)
                        .map(|defs| {
                            defs.iter()
                                .filter_map(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default();
                    let examples: Vec<String> = m
                        .get("examples")
                        .and_then(Value::as_array)
                        .map(|exs| {
                            exs.iter()
                                .filter_map(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default();
                    if definitions.is_empty() && examples.is_empty() {
                        None
                    } else {
                        Some(DictMeaning {
                            pos,
                            definitions,
                            examples,
                        })
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let forms: Vec<String> = val
        .get("forms")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let source = val
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if meanings.is_empty() && phonetic_us.is_empty() && phonetic_uk.is_empty() {
        return None;
    }
    Some(DictLookupData {
        is_word,
        word,
        phonetic_us,
        phonetic_uk,
        meanings,
        forms,
        source,
    })
}

pub fn parse_history_response(val: &Value) -> Vec<TranslateHistoryEntry> {
    val.get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|it| TranslateHistoryEntry {
                    id: it.get("id").and_then(Value::as_u64).unwrap_or(0),
                    source_text: it
                        .get("sourceText")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    translated_text: it
                        .get("translatedText")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    source_lang: it
                        .get("sourceLang")
                        .and_then(Value::as_str)
                        .unwrap_or("auto")
                        .to_string(),
                    target_lang: it
                        .get("targetLang")
                        .and_then(Value::as_str)
                        .unwrap_or("zh-Hans")
                        .to_string(),
                    provider_id: it
                        .get("providerId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    timestamp: it
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .filter(|e| !e.source_text.trim().is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_vocab_response(val: &Value) -> Vec<VocabEntry> {
    val.get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|it| VocabEntry {
                    id: it.get("id").and_then(Value::as_u64).unwrap_or(0),
                    word: it
                        .get("word")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    phonetic: it
                        .get("phonetic")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    translation: it
                        .get("translation")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    note: it
                        .get("note")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                    timestamp: it
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .filter(|e| !e.word.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_word_saved_in_vocab(vocab: &[VocabEntry], word: &str) -> bool {
    let target = word.trim();
    if target.is_empty() {
        return false;
    }
    vocab
        .iter()
        .any(|v| v.word.trim().eq_ignore_ascii_case(target))
}

pub fn filter_history_entries<'a>(
    items: &'a [TranslateHistoryEntry],
    query: &str,
) -> Vec<&'a TranslateHistoryEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return items.iter().collect();
    }
    items
        .iter()
        .filter(|e| {
            e.source_text.to_ascii_lowercase().contains(&q)
                || e.translated_text.to_ascii_lowercase().contains(&q)
                || e.provider_id.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

pub fn filter_vocab_entries<'a>(items: &'a [VocabEntry], query: &str) -> Vec<&'a VocabEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return items.iter().collect();
    }
    items
        .iter()
        .filter(|e| {
            e.word.to_ascii_lowercase().contains(&q)
                || e.translation.to_ascii_lowercase().contains(&q)
                || e.note.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

/// 离线独立预览演示样本（仅在 `--standalone=translator` 无后端连接时启用）
fn offline_demo_translation(
    text: &str,
    engines: &[String],
) -> (String, String, Vec<EngineTranslationItem>, Option<DictLookupData>) {
    let trimmed = text.trim();
    let is_cjk = trimmed
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    let detected = if is_cjk { "zh-Hans" } else { "en" }.to_string();
    let effective = if is_cjk { "en" } else { "zh-Hans" }.to_string();
    let dict = extract_single_english_word(trimmed).map(|w| DictLookupData {
        is_word: true,
        word: w.clone(),
        phonetic_us: "/ˌser.ənˈdɪp.ə.ti/".to_string(),
        phonetic_uk: "/ˌser.ənˈdɪp.ə.ti/".to_string(),
        meanings: vec![DictMeaning {
            pos: "n.".to_string(),
            definitions: vec![
                i18n::t_or_str(
                    "",
                    "意外发现珍奇事物的运气；机缘巧合；不期而遇的美好",
                    "The occurrence of finding valuable or agreeable things not sought for",
                ),
            ],
            examples: vec![
                format!("Finding this native desktop translator was pure {w}."),
                i18n::t_or_str(
                    "",
                    "发现这款原生桌面翻译工作台真是一场美妙的机缘巧合。",
                    "A fortunate chance discovery in everyday workflow.",
                ),
            ],
        }],
        forms: vec!["plural: serendipities".to_string()],
        source: "Offline Preview".to_string(),
    });
    let results = engines
        .iter()
        .enumerate()
        .map(|(i, eng)| {
            let disp = engine_display_name(eng, eng);
            if engine_needs_key(eng) {
                EngineTranslationItem {
                    provider_id: eng.clone(),
                    display_name: disp,
                    success: false,
                    text: String::new(),
                    elapsed_ms: 0,
                    error: i18n::t_or_str(
                        "",
                        "尚未配置该引擎 API Key，点击右侧按钮前往设置",
                        "API key not configured yet. Click Configure Key to set it up.",
                    ),
                }
            } else {
                let sample = if is_cjk {
                    format!("[{disp}] {trimmed} (English preview translation)")
                } else if trimmed.eq_ignore_ascii_case("serendipity") {
                    match eng.as_str() {
                        "index_translate" => "机缘巧合；意外发现美好事物的运气".to_string(),
                        "edge_free" => "意外发现珍宝的运气；机缘巧合".to_string(),
                        _ => "机缘凑巧；不期而遇的惊喜".to_string(),
                    }
                } else {
                    format!("[{disp}] {trimmed}")
                };
                EngineTranslationItem {
                    provider_id: eng.clone(),
                    display_name: disp,
                    success: true,
                    text: sample,
                    elapsed_ms: 95 + (i as u64) * 38,
                    error: String::new(),
                }
            }
        })
        .collect();
    (detected, effective, results, dict)
}

// ═════════════════════════════════════════════════════════════════════════════
// 异步回包通道消息
// ═════════════════════════════════════════════════════════════════════════════

enum TranslatorAsyncMsg {
    SettingsLoaded(Value),
    MultiTranslateDone {
        req_seq: u64,
        resp: Value,
    },
    LookupWordDone {
        req_seq: u64,
        resp: Value,
    },
    HistoryLoaded(Vec<TranslateHistoryEntry>),
    VocabLoaded(Vec<VocabEntry>),
    VocabToggled {
        word: String,
        saved: bool,
        count: u64,
    },
    VocabExported {
        success: bool,
        cancelled: bool,
        path: String,
        count: u64,
        error: String,
    },
    HistoryCleared(bool),
    ZhConvertDone(Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LangDropdownTarget {
    Source,
    Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrawerTab {
    History,
    Vocab,
}

// ═════════════════════════════════════════════════════════════════════════════
// TranslatorAppView — 独立 GPUI 原生翻译工作台视图
// ═════════════════════════════════════════════════════════════════════════════

pub struct TranslatorAppView {
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    focus_handle: FocusHandle,

    // 语言对、引擎与风格配置
    source_lang: String,
    target_lang: String,
    secondary_target_lang: String,
    detected_source_lang: String,
    effective_target_lang: String,
    prompt_preset: String,
    selected_engines: Vec<String>,
    /// 已配置且启用的多服务槽位 `(profile.id, display_name)`（为空时自动回退 COMPARE_ENGINES）
    configured_profiles: Vec<(String, String)>,
    lang_dropdown: Option<LangDropdownTarget>,

    // 输入与翻译请求状态
    source_input: Entity<TextareaState>,
    drawer_filter_input: Entity<InputState>,
    source_text_cache: String,
    debounce_seq: u64,
    translate_seq: u64,
    translating: bool,
    dict_loading: bool,
    engine_results: Vec<EngineTranslationItem>,
    dict_result: Option<DictLookupData>,

    // 标题栏功能态
    always_on_top: bool,
    clipboard_watch: ClipboardWatchState,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    drawer_filter_query: String,

    // 历史与生词本
    history_items: Vec<TranslateHistoryEntry>,
    vocab_items: Vec<VocabEntry>,

    // 交互反馈状态（复制勾选 / TTS 朗读 / Toast）
    copied_tag: Option<(String, Instant)>,
    speaking_tag: Option<String>,
    toast: Option<(String, bool, Instant)>,
    toast_seq: u64,
    last_locale_code: String,

    // 零轮询事件驱动异步队列
    async_tx: Sender<TranslatorAsyncMsg>,
    async_rx: Receiver<TranslatorAsyncMsg>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TranslatorAppView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TranslatorAppView {
    pub fn new(
        initial_text: Option<String>,
        auto_translate: bool,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let source_placeholder = i18n::t_or(
            "",
            "输入或粘贴任意文本，Ctrl+Enter 立即翻译；输入单个英文词自动查词典...",
            "Type or paste text (Ctrl+Enter to translate; single English word opens dictionary)...",
        );
        let source_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(source_placeholder)
                .soft_wrap(true)
                .auto_grow(3, 7)
        });
        let drawer_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or(
                "",
                "筛选历史或生词...",
                "Filter history or vocab...",
            ))
        });

        let (async_tx, async_rx) = mpsc::channel::<TranslatorAsyncMsg>();
        let mut subs = Vec::new();

        // 1. 监听原文多行输入变更 -> 450ms 自动防抖翻译
        subs.push(cx.subscribe_in(
            &source_input,
            window,
            |this, state, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let next = state.read(cx).value().to_string();
                    if next != this.source_text_cache {
                        this.source_text_cache = next.clone();
                        this.schedule_debounced_translate(cx);
                        cx.notify();
                    }
                }
            },
        ));

        // 2. 监听抽屉筛选框变化
        subs.push(cx.subscribe_in(
            &drawer_filter_input,
            window,
            |this, state, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.drawer_filter_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        // 3. 拦截窗口级按键（Ctrl+Enter 立即翻译 / Esc 逐级关闭下拉、抽屉或隐藏）
        let win_handle = window.window_handle();
        let weak_keys = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            if key.eq_ignore_ascii_case("enter") && mods.control && !mods.alt {
                let _ = weak_keys.update(cx, |this, cx| {
                    this.trigger_translate_now(cx);
                });
                cx.stop_propagation();
                return;
            }
            if key.eq_ignore_ascii_case("escape") && !mods.control && !mods.alt && !mods.platform {
                let mut consumed = false;
                let _ = weak_keys.update(cx, |this, cx| {
                    if this.lang_dropdown.is_some() {
                        this.lang_dropdown = None;
                        consumed = true;
                        cx.notify();
                    } else if this.drawer_open {
                        this.drawer_open = false;
                        consumed = true;
                        cx.notify();
                    } else if is_ipc_connected() {
                        this.hide_self(cx);
                        consumed = true;
                    }
                });
                if consumed {
                    cx.stop_propagation();
                }
            }
        }));

        // 4. 拦截关闭按钮：托管模式温和隐藏并停掉朗读（0ms 秒开复用 + 纳入内存空闲回收）；独立预览模式正常关闭退出
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            if !is_ipc_connected() {
                return true;
            }
            if let Some(ent) = weak_close.upgrade() {
                ent.update(cx, |this, cx| {
                    this.hide_self(cx);
                });
                return false;
            }
            true
        });

        let mut view = Self {
            dark,
            accent,
            surface_material: current_surface_material(),
            focus_handle,
            source_lang: "auto".to_string(),
            target_lang: "zh-Hans".to_string(),
            secondary_target_lang: "en".to_string(),
            detected_source_lang: String::new(),
            effective_target_lang: String::new(),
            prompt_preset: "accurate".to_string(),
            selected_engines: default_compare_engines(),
            configured_profiles: Vec::new(),
            lang_dropdown: None,
            source_input,
            drawer_filter_input,
            source_text_cache: String::new(),
            debounce_seq: 0,
            translate_seq: 0,
            translating: false,
            dict_loading: false,
            engine_results: Vec::new(),
            dict_result: None,
            always_on_top: false,
            clipboard_watch: ClipboardWatchState::default(),
            drawer_open: false,
            drawer_tab: DrawerTab::History,
            drawer_filter_query: String::new(),
            history_items: Vec::new(),
            vocab_items: Vec::new(),
            copied_tag: None,
            speaking_tag: None,
            toast: None,
            toast_seq: 0,
            last_locale_code: i18n::locale_code(),
            async_tx,
            async_rx,
            _subscriptions: subs,
        };

        // 拉取后端设置、历史与生词本（独立预览模式填充演示数据）
        view.refresh_initial_state(cx);

        // 注入初始文本（如划词/快捷键传参或独立预览默认展示）
        let init_seed = initial_text
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(text) = init_seed {
            view.apply_external_text(text, auto_translate, window, cx);
        } else if !is_ipc_connected() {
            // 独立直开预览：预载演示单词与示例历史/生词，一屏呈现完整高定效果
            view.seed_standalone_preview(window, cx);
        } else {
            view.focus_source_input(window, cx);
        }

        // 启动轻量后台协程：每 120ms 消化异步回包 + 剪贴板监听开启时 650ms 轻轮询
        view.start_background_pump(window, cx);
        view
    }

    fn seed_standalone_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_items = vec![
            TranslateHistoryEntry {
                id: 1,
                source_text: "serendipity".to_string(),
                translated_text: "机缘巧合；意外发现美好事物的运气".to_string(),
                source_lang: "en".to_string(),
                target_lang: "zh-Hans".to_string(),
                provider_id: "index_translate".to_string(),
                timestamp: "12:30".to_string(),
            },
            TranslateHistoryEntry {
                id: 2,
                source_text: "Zero-latency native desktop workflow".to_string(),
                translated_text: "零延迟原生桌面工作流".to_string(),
                source_lang: "en".to_string(),
                target_lang: "zh-Hans".to_string(),
                provider_id: "edge_free".to_string(),
                timestamp: "12:18".to_string(),
            },
        ];
        self.vocab_items = vec![VocabEntry {
            id: 1,
            word: "ephemeral".to_string(),
            phonetic: "/ɪˈfem.ər.əl/".to_string(),
            translation: "adj. 短暂的；瞬息的".to_string(),
            note: String::new(),
            timestamp: "12:10".to_string(),
        }];
        self.apply_external_text("serendipity".to_string(), true, window, cx);
    }

    fn start_background_pump(&self, window: &mut Window, cx: &mut Context<Self>) {
        let win_handle = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let mut last_clip_poll = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let Some(entity) = weak.upgrade() else {
                    break;
                };
                let do_clip = last_clip_poll.elapsed() >= Duration::from_millis(CLIPBOARD_POLL_MS);
                if do_clip {
                    last_clip_poll = Instant::now();
                }
                let ok = cx.update(|app| {
                    win_handle
                        .update(app, |_, window, app| {
                            entity.update(app, |view, cx| {
                                let mut dirty = view.drain_async_messages(cx);
                                if do_clip
                                    && view.clipboard_watch.enabled
                                    && is_own_window_visible(TRANSLATOR_WINDOW_TITLE)
                                {
                                    if let Some(text) =
                                        cx.read_from_clipboard().and_then(|item| item.text())
                                    {
                                        if let Some(accepted) = view
                                            .clipboard_watch
                                            .accept_polled_text(&text, &view.source_text_cache)
                                        {
                                            view.apply_external_text(accepted, true, window, cx);
                                            dirty = true;
                                        }
                                    }
                                }
                                if let Some((_, at)) = &view.copied_tag {
                                    if at.elapsed() >= Duration::from_millis(1600) {
                                        view.copied_tag = None;
                                        dirty = true;
                                    }
                                }
                                if dirty {
                                    cx.notify();
                                }
                            });
                        })
                        .is_ok()
                });
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        let _ = sync_own_window_backdrop_by_title(TRANSLATOR_WINDOW_TITLE, dark, material);
        cx.notify();
    }

    pub fn handle_host_event(&mut self, event: &str, _payload: &Value, cx: &mut Context<Self>) {
        if matches!(
            event,
            "translate:settingsChanged" | "translate:historyChanged" | "translate:vocabChanged"
        ) {
            self.refresh_initial_state(cx);
        }
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        self.lang_dropdown = None;
        self.copied_tag = None;
        self.toast = None;
        cx.notify();
    }

    pub fn hide_self(&mut self, cx: &mut Context<Self>) {
        self.lang_dropdown = None;
        if self.speaking_tag.is_some() {
            self.stop_tts(cx);
        }
        let _ = hide_own_window_by_title(TRANSLATOR_WINDOW_TITLE);
        cx.notify();
    }

    pub fn focus_source_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.source_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });
    }

    pub fn apply_external_text(
        &mut self,
        text: String,
        auto_translate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            self.source_text_cache = trimmed.clone();
            self.source_input.update(cx, |st, cx| {
                st.set_value(trimmed, window, cx);
            });
            if auto_translate {
                self.trigger_translate_now(cx);
            }
        }
        self.focus_source_input(window, cx);
        cx.notify();
    }

    pub fn on_reshown(
        &mut self,
        initial_text: Option<String>,
        auto_translate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_initial_state(cx);
        if let Some(txt) = initial_text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            self.apply_external_text(txt, auto_translate, window, cx);
        } else {
            self.focus_source_input(window, cx);
        }
        cx.notify();
    }

    fn refresh_initial_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let tx1 = self.async_tx.clone();
        call_rpc("translator", "translate.getSettings", json!({}), move |val| {
            let _ = tx1.send(TranslatorAsyncMsg::SettingsLoaded(val));
        });
        let tx2 = self.async_tx.clone();
        call_rpc(
            "translator",
            "translate.getHistory",
            json!({ "limit": 80 }),
            move |val| {
                let _ = tx2.send(TranslatorAsyncMsg::HistoryLoaded(parse_history_response(&val)));
            },
        );
        let tx3 = self.async_tx.clone();
        call_rpc("translator", "translate.getVocab", json!({}), move |val| {
            let _ = tx3.send(TranslatorAsyncMsg::VocabLoaded(parse_vocab_response(&val)));
        });
        cx.notify();
    }

    fn refresh_history_and_vocab(&self) {
        if !is_ipc_connected() {
            return;
        }
        let tx_h = self.async_tx.clone();
        call_rpc(
            "translator",
            "translate.getHistory",
            json!({ "limit": 80 }),
            move |val| {
                let _ = tx_h.send(TranslatorAsyncMsg::HistoryLoaded(parse_history_response(&val)));
            },
        );
        let tx_v = self.async_tx.clone();
        call_rpc("translator", "translate.getVocab", json!({}), move |val| {
            let _ = tx_v.send(TranslatorAsyncMsg::VocabLoaded(parse_vocab_response(&val)));
        });
    }

    fn show_toast(&mut self, message: String, is_error: bool, cx: &mut Context<Self>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self.toast = Some((message, is_error, Instant::now()));
        let dur = Duration::from_millis(if is_error { 4500 } else { 3000 });
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(dur).await;
            let _ = weak.update(cx, |this, cx| {
                if this.toast_seq == seq {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn schedule_debounced_translate(&mut self, cx: &mut Context<Self>) {
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        let seq = self.debounce_seq;
        if self.source_text_cache.trim().is_empty() {
            self.translate_seq = self.translate_seq.wrapping_add(1);
            self.translating = false;
            self.dict_loading = false;
            self.engine_results.clear();
            self.dict_result = None;
            self.detected_source_lang.clear();
            return;
        }
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(DEBOUNCE_MS))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.debounce_seq == seq {
                    this.trigger_translate_now(cx);
                }
            });
        })
        .detach();
    }

    fn trigger_translate_now(&mut self, cx: &mut Context<Self>) {
        let text = self.source_text_cache.trim().to_string();
        if text.is_empty() {
            self.translating = false;
            self.dict_loading = false;
            self.engine_results.clear();
            self.dict_result = None;
            cx.notify();
            return;
        }
        self.debounce_seq = self.debounce_seq.wrapping_add(1);
        self.translate_seq = self.translate_seq.wrapping_add(1);
        let req_seq = self.translate_seq;
        let engines = normalize_compare_engines(&self.selected_engines);
        self.selected_engines = engines.clone();

        if !is_ipc_connected() {
            let (det, eff, res, dict) = offline_demo_translation(&text, &engines);
            self.detected_source_lang = det;
            self.effective_target_lang = eff;
            self.engine_results = res;
            self.dict_result = dict;
            self.translating = false;
            self.dict_loading = false;
            cx.notify();
            return;
        }

        self.translating = true;
        // 保留已选引擎占位，确保加载骨架与引擎顺序 1:1 稳定不跳动
        self.engine_results.clear();

        let tx = self.async_tx.clone();
        let payload = json!({
            "text": text,
            "sourceLang": self.source_lang,
            "targetLang": self.target_lang,
            "engines": engines,
            "promptPreset": self.prompt_preset,
        });
        call_rpc("translator", "translate.multiTranslate", payload, move |resp| {
            let _ = tx.send(TranslatorAsyncMsg::MultiTranslateDone { req_seq, resp });
        });

        if let Some(word) = extract_single_english_word(&text) {
            self.dict_loading = true;
            let tx_d = self.async_tx.clone();
            call_rpc(
                "translator",
                "translate.lookupWord",
                json!({ "word": word }),
                move |resp| {
                    let _ = tx_d.send(TranslatorAsyncMsg::LookupWordDone { req_seq, resp });
                },
            );
        } else {
            self.dict_loading = false;
            self.dict_result = None;
        }
        cx.notify();
    }

    fn drain_async_messages(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.async_rx.try_recv() {
            changed = true;
            match msg {
                TranslatorAsyncMsg::SettingsLoaded(val) => {
                    if let Some(t) = val
                        .get("targetLang")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        self.target_lang = t.to_string();
                    }
                    if let Some(s) = val
                        .get("secondaryTargetLang")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        self.secondary_target_lang = s.to_string();
                    }
                    if let Some(p) = val
                        .get("promptPreset")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        self.prompt_preset = p.to_string();
                    }
                    if let Some(profs) = val.get("profiles").and_then(Value::as_array) {
                        self.configured_profiles = profs
                            .iter()
                            .filter_map(|p| {
                                let obj = p.as_object()?;
                                if !obj.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                                    return None;
                                }
                                let id = obj.get("id").and_then(Value::as_str)?.trim().to_string();
                                if id.is_empty() {
                                    return None;
                                }
                                let disp = obj
                                    .get("displayName")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(String::from)
                                    .unwrap_or_else(|| id.clone());
                                Some((id, disp))
                            })
                            .collect();
                    }
                    if let Some(arr) = val.get("compareEngines").and_then(Value::as_array) {
                        let list: Vec<String> = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect();
                        if !list.is_empty() {
                            let allowed: Vec<String> = self
                                .configured_profiles
                                .iter()
                                .map(|(id, _)| id.clone())
                                .collect();
                            self.selected_engines =
                                normalize_compare_engines_with_allowed(&list, &allowed);
                        }
                    }
                }
                TranslatorAsyncMsg::MultiTranslateDone { req_seq, resp } => {
                    if req_seq != self.translate_seq {
                        continue;
                    }
                    self.translating = false;
                    let (_ok, detected, effective, results) =
                        parse_multi_translate_response(&resp);
                    self.detected_source_lang = detected;
                    if !effective.is_empty() {
                        self.effective_target_lang = effective;
                    }
                    self.engine_results = results;
                    self.refresh_history_and_vocab();
                }
                TranslatorAsyncMsg::LookupWordDone { req_seq, resp } => {
                    if req_seq != self.translate_seq {
                        continue;
                    }
                    self.dict_loading = false;
                    self.dict_result = parse_lookup_word_response(&resp);
                }
                TranslatorAsyncMsg::HistoryLoaded(items) => {
                    self.history_items = items;
                }
                TranslatorAsyncMsg::VocabLoaded(items) => {
                    self.vocab_items = items;
                }
                TranslatorAsyncMsg::VocabToggled { word, saved, count } => {
                    let msg = if saved {
                        let base = i18n::t_or_str(
                            "",
                            "已加入生词本（共",
                            "Added to vocab book (total",
                        );
                        let tail = i18n::t_or_str("", "词）", "words)");
                        format!("{base} {count} {tail}: {word}")
                    } else {
                        let base = i18n::t_or_str("", "已移出生词本", "Removed from vocab book");
                        format!("{base}: {word}")
                    };
                    self.show_toast(msg, false, cx);
                    self.refresh_history_and_vocab();
                }
                TranslatorAsyncMsg::VocabExported {
                    success,
                    cancelled,
                    path,
                    count,
                    error,
                } => {
                    if cancelled {
                        continue;
                    }
                    if success {
                        let msg = i18n::tr_zh_fmt_str(
                            "已导出 {{count}} 条生词至：{{path}}",
                            &[("count", &count.to_string()), ("path", path.as_str())],
                        );
                        self.show_toast(msg, false, cx);
                    } else {
                        let err = if error.trim().is_empty() {
                            i18n::t_or_str("", "导出生词本失败", "Failed to export vocab book")
                        } else {
                            friendly_backend_error(&error)
                        };
                        self.show_toast(err, true, cx);
                    }
                }
                TranslatorAsyncMsg::HistoryCleared(ok) => {
                    if ok {
                        self.history_items.clear();
                        self.show_toast(
                            i18n::t_or_str("", "已清空翻译历史", "Translation history cleared"),
                            false,
                            cx,
                        );
                    }
                }
                TranslatorAsyncMsg::ZhConvertDone(resp) => {
                    let outcome = super::translator_zh_convert::parse_zh_convert_response(&resp);
                    let (toast, is_err) = super::translator_zh_convert::format_zh_convert_toast(&outcome);
                    if outcome.success && outcome.changed && !outcome.text.is_empty() {
                        self.engine_results.retain(|r| r.provider_id != "opencc");
                        self.engine_results.insert(0, EngineTranslationItem {
                            provider_id: "opencc".to_string(),
                            display_name: super::translator_zh_convert::format_zh_convert_card_title(&outcome),
                            success: true, text: outcome.text, elapsed_ms: 0, error: String::new(),
                        });
                    }
                    self.show_toast(toast, is_err, cx);
                }
            }
        }
        changed
    }

    fn swap_languages(&mut self, cx: &mut Context<Self>) {
        if self.source_lang == "auto" {
            let detected = self.detected_source_lang.trim().to_string();
            let next_target = if !detected.is_empty()
                && !detected.eq_ignore_ascii_case(&self.target_lang)
                && SOURCE_LANG_OPTIONS
                    .iter()
                    .any(|l| l.code.eq_ignore_ascii_case(&detected) && l.code != "auto")
            {
                detected
            } else if self.target_lang.eq_ignore_ascii_case("zh-Hans") {
                self.secondary_target_lang.clone()
            } else {
                "zh-Hans".to_string()
            };
            self.source_lang = self.target_lang.clone();
            self.target_lang = next_target;
        } else {
            std::mem::swap(&mut self.source_lang, &mut self.target_lang);
        }
        self.lang_dropdown = None;
        if !self.source_text_cache.trim().is_empty() {
            self.trigger_translate_now(cx);
        } else {
            cx.notify();
        }
    }

    fn toggle_engine_chip(&mut self, engine_id: &str, cx: &mut Context<Self>) {
        let allowed: Vec<String> = self
            .configured_profiles
            .iter()
            .map(|(id, _)| id.clone())
            .collect();
        match toggle_compare_engine_with_allowed(&self.selected_engines, engine_id, &allowed) {
            Ok(next) => {
                self.selected_engines = next.clone();
                if is_ipc_connected() {
                    call_rpc(
                        "translator",
                        "translate.updateSettings",
                        json!({ "compareEngines": next }),
                        |_| {},
                    );
                }
                if !self.source_text_cache.trim().is_empty() {
                    self.trigger_translate_now(cx);
                } else {
                    cx.notify();
                }
            }
            Err(EngineToggleGuard::MinOneRequired) => {
                self.show_toast(
                    i18n::t_or_str(
                        "",
                        "至少保留 1 个翻译引擎处于启用状态",
                        "Keep at least 1 translation engine enabled",
                    ),
                    true,
                    cx,
                );
            }
            Err(EngineToggleGuard::MaxFourReached) => {
                self.show_toast(
                    i18n::t_or_str(
                        "",
                        "最多同时并行对照 4 家翻译引擎",
                        "Select at most 4 engines for parallel comparison",
                    ),
                    true,
                    cx,
                );
            }
            Err(EngineToggleGuard::UnknownEngine) => {}
        }
    }

    fn toggle_topmost(&mut self, cx: &mut Context<Self>) {
        self.always_on_top = !self.always_on_top;
        let _ = set_own_window_topmost(TRANSLATOR_WINDOW_TITLE, self.always_on_top);
        cx.notify();
    }

    fn toggle_clipboard_watch(&mut self, cx: &mut Context<Self>) {
        let next = !self.clipboard_watch.enabled;
        let current_clip = cx.read_from_clipboard().and_then(|item| item.text());
        self.clipboard_watch
            .set_enabled_with_seed(next, current_clip.as_deref());
        self.show_toast(
            if next {
                i18n::t_or_str(
                    "",
                    "已开启剪贴板自动监听，复制文本即刻自动翻译",
                    "Clipboard watch enabled — copied text translates automatically",
                )
            } else {
                i18n::t_or_str("", "已关闭剪贴板自动监听", "Clipboard watch disabled")
            },
            false,
            cx,
        );
    }

    fn copy_text_with_feedback(&mut self, tag: &str, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.clipboard_watch.mark_self_copied(&text);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_tag = Some((tag.to_string(), Instant::now()));
        self.show_toast(
            i18n::t_or_str("", "已复制到剪贴板", "Copied to clipboard"),
            false,
            cx,
        );
    }

    fn toggle_speak_tts(&mut self, tag: &str, text: &str, lang: &str, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        if self.speaking_tag.as_deref() == Some(tag) {
            self.stop_tts(cx);
            return;
        }
        self.speaking_tag = Some(tag.to_string());
        if is_ipc_connected() {
            let mut payload = serde_json::Map::new();
            payload.insert("text".into(), json!(text));
            if !lang.trim().is_empty() {
                payload.insert("lang".into(), json!(lang));
            }
            call_rpc("translator", "translate.speakTts", Value::Object(payload), |_| {});
        } else {
            self.show_toast(
                i18n::t_or_str(
                    "",
                    "预览模式：已模拟朗读触发",
                    "Preview mode: TTS playback simulated",
                ),
                false,
                cx,
            );
        }
        let active_tag = tag.to_string();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(12))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.speaking_tag.as_deref() == Some(active_tag.as_str()) {
                    this.speaking_tag = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn stop_tts(&mut self, cx: &mut Context<Self>) {
        self.speaking_tag = None;
        if is_ipc_connected() {
            call_rpc("translator", "translate.stopTts", json!({}), |_| {});
        }
        cx.notify();
    }

    fn toggle_vocab_entry(
        &mut self,
        word: String,
        phonetic: String,
        translation: String,
        note: String,
        cx: &mut Context<Self>,
    ) {
        let w = word.trim().to_string();
        if w.is_empty() {
            return;
        }
        if !is_ipc_connected() {
            if let Some(pos) = self
                .vocab_items
                .iter()
                .position(|v| v.word.eq_ignore_ascii_case(&w))
            {
                self.vocab_items.remove(pos);
                self.show_toast(
                    format!("{}: {w}", i18n::t_or_str("", "已移出生词本", "Removed from vocab")),
                    false,
                    cx,
                );
            } else {
                let next_id = self.vocab_items.len() as u64 + 1;
                self.vocab_items.insert(
                    0,
                    VocabEntry {
                        id: next_id,
                        word: w.clone(),
                        phonetic,
                        translation,
                        note,
                        timestamp: "Now".to_string(),
                    },
                );
                self.show_toast(
                    format!("{}: {w}", i18n::t_or_str("", "已加入生词本", "Saved to vocab")),
                    false,
                    cx,
                );
            }
            return;
        }
        let tx = self.async_tx.clone();
        let word_clone = w.clone();
        call_rpc(
            "translator",
            "translate.toggleVocab",
            json!({
                "word": w,
                "phonetic": phonetic,
                "translation": translation,
                "note": note,
            }),
            move |resp| {
                let saved = resp.get("saved").and_then(Value::as_bool).unwrap_or(false);
                let count = resp.get("count").and_then(Value::as_u64).unwrap_or(0);
                let _ = tx.send(TranslatorAsyncMsg::VocabToggled {
                    word: word_clone,
                    saved,
                    count,
                });
            },
        );
    }

    fn export_vocab(&mut self, format: &'static str, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.show_toast(
                i18n::t_or_str(
                    "",
                    "预览模式请通过 Tools3000 主程序导出生词本",
                    "Launch via Tools3000 to export vocab files",
                ),
                true,
                cx,
            );
            return;
        }
        let tx = self.async_tx.clone();
        call_rpc(
            "translator",
            "translate.exportVocab",
            json!({ "format": format }),
            move |resp| {
                let success = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
                let cancelled = resp
                    .get("cancelled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let path = resp
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let count = resp.get("count").and_then(Value::as_u64).unwrap_or(0);
                let error = resp
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let _ = tx.send(TranslatorAsyncMsg::VocabExported {
                    success,
                    cancelled,
                    path,
                    count,
                    error,
                });
            },
        );
    }

    fn clear_history(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.history_items.clear();
            self.show_toast(
                i18n::t_or_str("", "已清空翻译历史", "Translation history cleared"),
                false,
                cx,
            );
            return;
        }
        let tx = self.async_tx.clone();
        call_rpc("translator", "translate.clearHistory", json!({}), move |resp| {
            let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(true);
            let _ = tx.send(TranslatorAsyncMsg::HistoryCleared(ok));
        });
    }

    fn open_translate_settings(&mut self) {
        push_host_command(HostUiCommand::ShowSettings {
            page: Some("ocr".to_string()),
            sub_tab: Some("translate".to_string()),
        });
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 区块渲染方法
    // ─────────────────────────────────────────────────────────────────────────

    fn render_titlebar(
        &self,
        pal: GpuiPalette,
        compact_titlebar: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let watch_on = self.clipboard_watch.enabled;
        let pin_on = self.always_on_top;
        let drawer_on = self.drawer_open;
        let vocab_count = self.vocab_items.len();

        let watch_tip = if watch_on {
            i18n::t_or(
                "",
                "剪贴板自动监听已开启（点击关闭）",
                "Clipboard auto-watch ON (click to pause)",
            )
        } else {
            i18n::t_or(
                "",
                "开启剪贴板自动监听：复制文本自动填入并翻译",
                "Watch clipboard: auto-translate newly copied text",
            )
        };
        let pin_tip = if pin_on {
            i18n::t_or("", "取消窗口置顶", "Unpin window from top")
        } else {
            i18n::t_or("", "窗口置顶（始终保持在最前）", "Pin window always on top")
        };
        let drawer_tip = if drawer_on {
            i18n::t_or("", "收起历史与生词本抽屉", "Hide history & vocab drawer")
        } else {
            i18n::t_or("", "展开历史与生词本抽屉", "Show history & vocab drawer")
        };

        TitleBar::new()
            .h(px(TITLEBAR_H))
            .bg(pal.titlebar_bg)
            .border_0()
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .when(!rtl, |d| d.pr(px(6.0)))
                    .when(rtl, |d| d.pl(px(6.0)))
                    // 左侧：品牌标识 + 翻译工作台 + 场景预设紧凑芯片条
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .items_center()
                            .gap(px(8.0))
                            .child(tools3000_brand_logo(17.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or("", "翻译工作台", "Translator")),
                            )
                            .when(!compact_titlebar, |row| {
                                row.child(
                                    titlebar_clickable(
                                        h_dir()
                                            .p(px(2.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(2.0))
                                            .items_center()
                                            .children(TITLEBAR_PROMPT_PRESETS.iter().map(|pre| {
                                                let active = self
                                                    .prompt_preset
                                                    .eq_ignore_ascii_case(pre.id);
                                                let pid = pre.id;
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "tr-win-preset-{pid}"
                                                    )))
                                                    .h(px(20.0))
                                                    .px(px(7.0))
                                                    .rounded(px(R_CHIP))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        pal.surface_bg
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .when(active, |el| {
                                                        el.border_1()
                                                            .border_color(pal.border_subtle)
                                                            .shadow(pill_shadows(pal.dark))
                                                    })
                                                    .when(!active, |el| {
                                                        el.hover(|s| s.bg(pal.wash))
                                                    })
                                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.prompt_preset = pid.to_string();
                                                        if !this.source_text_cache.trim().is_empty() {
                                                            this.trigger_translate_now(cx);
                                                        } else {
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(i18n::t_or(
                                                        "",
                                                        pre.label_zh,
                                                        pre.label_en,
                                                    ))
                                            })),
                                    ),
                                )
                            }),
                    )
                    // 右侧：剪贴板自动监听 + 窗口置顶 + 历史/生词抽屉切换
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(5.0))
                            .child(titlebar_clickable(
                                h_dir()
                                    .id("tr-win-clip-watch")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(99.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if watch_on {
                                        pal.accent_soft
                                    } else {
                                        pal.control_track
                                    })
                                    .border_1()
                                    .border_color(if watch_on {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| Tooltip::new(watch_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_clipboard_watch(cx);
                                    }))
                                    .when(watch_on, |el| {
                                        el.child(
                                            div()
                                                .size(px(6.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(lucide_svg("clipboard-list", 12.5).text_color(
                                        if watch_on {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(if watch_on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if watch_on {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(i18n::t_or("", "监听", "Watch")),
                                    ),
                            ))
                            .child(titlebar_clickable(
                                div()
                                    .id("tr-win-topmost")
                                    .size(px(24.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if pin_on {
                                        pal.accent_soft
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if pin_on {
                                        pal.accent
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| Tooltip::new(pin_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_topmost(cx);
                                    }))
                                    .child(lucide_svg("pin", 13.0).text_color(if pin_on {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })),
                            ))
                            .child(titlebar_clickable(
                                h_dir()
                                    .id("tr-win-drawer-toggle")
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(4.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if drawer_on {
                                        pal.accent_soft
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if drawer_on {
                                        pal.accent
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(drawer_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.drawer_open = !this.drawer_open;
                                        if this.drawer_open {
                                            this.refresh_history_and_vocab();
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(
                                            if drawer_on {
                                                "panel-left-close"
                                            } else {
                                                "history"
                                            },
                                            13.0,
                                        )
                                        .text_color(if drawer_on {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        }),
                                    )
                                    .when(vocab_count > 0, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.5))
                                                .rounded(px(99.0))
                                                .bg(if drawer_on {
                                                    pal.accent
                                                } else {
                                                    pal.control_track
                                                })
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(if drawer_on {
                                                    Hsla::from(rgb(0xFFFFFF))
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .child(vocab_count.to_string()),
                                        )
                                    }),
                            )),
                    ),
            )
    }

    fn render_lang_and_engine_bar(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let src_label = if self.source_lang == "auto" && !self.detected_source_lang.is_empty() {
            format!(
                "{} · {}",
                i18n::t_or_str("", "自动检测", "Auto"),
                lang_display_name(&self.detected_source_lang)
            )
        } else {
            lang_display_name(&self.source_lang)
        };
        let tgt_label = lang_display_name(&self.target_lang);
        let swap_tip = i18n::t_or("", "互换源语种与目标语种", "Swap source and target languages");
        let src_open = self.lang_dropdown == Some(LangDropdownTarget::Source);
        let tgt_open = self.lang_dropdown == Some(LangDropdownTarget::Target);

        v_flex()
            .w_full()
            .gap(px(8.0))
            // 1. 语言对选择器行
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .gap(px(8.0))
                    // 源语种按钮
                    .child(
                        h_dir()
                            .id("tr-lang-src-btn")
                            .flex_1()
                            .min_w_0()
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if src_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lang_dropdown =
                                    if this.lang_dropdown == Some(LangDropdownTarget::Source) {
                                        None
                                    } else {
                                        Some(LangDropdownTarget::Source)
                                    };
                                cx.notify();
                            }))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .flex_1()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(lucide_svg("globe", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(src_label),
                                    ),
                            )
                            .child(
                                lucide_svg(
                                    if src_open { "chevron-up" } else { "chevron-down" },
                                    13.0,
                                )
                                .text_color(pal.text_muted),
                            ),
                    )
                    // 互换按钮
                    .child(
                        div()
                            .id("tr-lang-swap-btn")
                            .size(px(32.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover(|s| s.bg(pal.accent_soft).border_color(pal.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(swap_tip.clone()).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.swap_languages(cx);
                            }))
                            .child(lucide_svg("repeat", 14.0).text_color(pal.text_secondary)),
                    )
                    // 目标语种按钮
                    .child(
                        h_dir()
                            .id("tr-lang-tgt-btn")
                            .flex_1()
                            .min_w_0()
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if tgt_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lang_dropdown =
                                    if this.lang_dropdown == Some(LangDropdownTarget::Target) {
                                        None
                                    } else {
                                        Some(LangDropdownTarget::Target)
                                    };
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(tgt_label),
                            )
                            .child(
                                lucide_svg(
                                    if tgt_open { "chevron-up" } else { "chevron-down" },
                                    13.0,
                                )
                                .text_color(pal.text_muted),
                            ),
                    ),
            )
            // 2. 多引擎并行勾选芯片条（1..=4 家）
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or("", "并行引擎：", "Engines:")),
                    )
                    .children({
                        let chips: Vec<(String, String)> = if !self.configured_profiles.is_empty() {
                            self.configured_profiles.clone()
                        } else {
                            COMPARE_ENGINES
                                .iter()
                                .map(|eng| {
                                    (
                                        eng.id.to_string(),
                                        i18n::t_or_str("", eng.label_zh, eng.label_en),
                                    )
                                })
                                .collect()
                        };
                        chips.into_iter().map(|(eid, label)| {
                            let checked = self.selected_engines.iter().any(|s| s == &eid);
                            let eid_click = eid.clone();
                            h_dir()
                                .id(SharedString::from(format!("tr-eng-chip-{eid}")))
                                .h(px(24.0))
                                .px(px(8.0))
                                .rounded(px(99.0))
                                .gap(px(4.0))
                                .items_center()
                                .cursor_pointer()
                                .bg(if checked {
                                    pal.accent_soft
                                } else {
                                    pal.surface_bg
                                })
                                .border_1()
                                .border_color(if checked {
                                    pal.accent
                                } else {
                                    pal.border_hairline
                                })
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_engine_chip(&eid_click, cx);
                                }))
                                .when(checked, |chip| {
                                    chip.child(lucide_svg("check", 11.5).text_color(pal.accent_text))
                                })
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(TYPE_CAPTION))
                                        .font_weight(if checked {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if checked {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(label),
                                )
                        })
                    })
                    .child(
                        div()
                            .px(px(5.0))
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .text_color(pal.text_muted)
                            .child(ltr_isolate(&format!(
                                "{}/{MAX_COMPARE_ENGINES}",
                                self.selected_engines.len()
                            ))),
                    ),
            )
    }

    fn render_lang_dropdown_popover(
        &self,
        target: LangDropdownTarget,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_src = target == LangDropdownTarget::Source;
        let current = if is_src {
            self.source_lang.as_str()
        } else {
            self.target_lang.as_str()
        };
        let options: Vec<&LangOptionSpec> = SOURCE_LANG_OPTIONS
            .iter()
            .filter(|opt| is_src || opt.code != "auto")
            .collect();
        let rtl = is_rtl();
        let align_right = compute_lang_dropdown_align_right(target, rtl);
        let (panel_h, body_h) = compute_lang_dropdown_heights(options.len());

        div()
            .id("tr-lang-dropdown-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lang_dropdown = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.lang_dropdown = None;
                    cx.notify();
                }),
            )
            .child(
                // 外层绝对定位实底壳与内层定高 overflow_y_scrollbar 严格物理分层：
                // 杜绝 gpui-component 滚动包装吞掉 .right() 坐标飞至窗口左侧及半透透字重影
                opaque_popover_shell("tr-lang-dropdown-panel", pal)
                    .top(px(46.0))
                    .when(!align_right, |el| el.left(px(14.0)))
                    .when(align_right, |el| el.right(px(14.0)))
                    .w(px(236.0))
                    .h(px(panel_h))
                    .child(
                        div()
                            .w_full()
                            .h(px(body_h))
                            .overflow_y_scrollbar()
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(5.0))
                                    .pr(px(12.0))
                                    .gap(px(2.0))
                                    .children(options.into_iter().map(|opt| {
                                        let selected = current.eq_ignore_ascii_case(opt.code);
                                        let code = opt.code;
                                        h_dir()
                                            .id(SharedString::from(format!("tr-lang-opt-{code}")))
                                            .w_full()
                                            .h(px(29.0))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .items_center()
                                            .justify_between()
                                            .cursor_pointer()
                                            .bg(if selected {
                                                pal.accent_soft
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if is_src {
                                                    this.source_lang = code.to_string();
                                                } else {
                                                    this.target_lang = code.to_string();
                                                }
                                                this.lang_dropdown = None;
                                                if !this.source_text_cache.trim().is_empty() {
                                                    this.trigger_translate_now(cx);
                                                } else {
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                                    .font_weight(if selected {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if selected {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(i18n::t_or(
                                                        "",
                                                        opt.label_zh,
                                                        opt.label_en,
                                                    )),
                                            )
                                            .when(selected, |row| {
                                                row.child(
                                                    lucide_svg("check", 13.0)
                                                        .text_color(pal.accent_text),
                                                )
                                            })
                                    })),
                            ),
                    ),
            )
    }

    fn render_source_input_card(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let char_count = self.source_text_cache.chars().count();
        let has_text = !self.source_text_cache.trim().is_empty();
        let speaking_src = self.speaking_tag.as_deref() == Some("source");
        let speak_tip = if speaking_src {
            i18n::t_or("", "停止朗读", "Stop reading")
        } else {
            i18n::t_or("", "朗读原文", "Read source text")
        };
        let paste_tip = i18n::t_or("", "从剪贴板粘贴并翻译", "Paste from clipboard & translate");
        let clear_tip = i18n::t_or("", "清空原文与译文", "Clear input & results");

        elevated_card(pal)
            .w_full()
            .p(px(12.0))
            .gap(px(8.0))
            .child(div().w_full().min_w_0().child(Textarea::new(&self.source_input)))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .flex_wrap()
                    // 左侧：字符计数 + 原文轻操作钮
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .px(px(6.5))
                                    .py(px(2.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track)
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str(
                                        "{{count}} 字",
                                        &[("count", &char_count.to_string())],
                                    )),
                            )
                            .when(has_text, |row| {
                                row.child(
                                    div()
                                        .id("tr-src-speak")
                                        .size(px(26.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if speaking_src {
                                            pal.accent_soft
                                        } else {
                                            gpui_kit::transparent_black()
                                        })
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(speak_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let txt = this.source_text_cache.clone();
                                            let lang_code = if this.source_lang == "auto" {
                                                this.detected_source_lang.as_str()
                                            } else {
                                                this.source_lang.as_str()
                                            };
                                            let tts = tts_lang_for_code(lang_code);
                                            this.toggle_speak_tts("source", &txt, tts, cx);
                                        }))
                                        .child(
                                            lucide_svg(
                                                if speaking_src { "volume-x" } else { "volume-2" },
                                                13.5,
                                            )
                                            .text_color(if speaking_src {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                )
                            })
                            .when(has_text, |row| {
                                row.child(super::translator_zh_convert::render_zh_convert_button(
                                    pal,
                                    cx.listener(|this, _, _, _cx| {
                                        let text = this.source_text_cache.trim().to_string();
                                        if text.is_empty() || !is_ipc_connected() { return; }
                                        let tx = this.async_tx.clone();
                                        call_rpc("translator", "translate.convertChineseScript",
                                            serde_json::json!({ "text": text, "direction": "auto" }),
                                            move |resp| { let _ = tx.send(TranslatorAsyncMsg::ZhConvertDone(resp)); });
                                    }),
                                ))
                            })
                            .child(
                                div()
                                    .id("tr-src-paste")
                                    .h(px(26.0))
                                    .px(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| Tooltip::new(paste_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(txt) =
                                            cx.read_from_clipboard().and_then(|c| c.text())
                                        {
                                            if !txt.trim().is_empty() {
                                                this.apply_external_text(txt, true, window, cx);
                                                return;
                                            }
                                        }
                                        this.show_toast(
                                            i18n::t_or_str(
                                                "",
                                                "剪贴板中没有可粘贴的纯文本",
                                                "No plain text found in clipboard",
                                            ),
                                            true,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        lucide_svg("clipboard-list", 13.0)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "粘贴", "Paste")),
                                    ),
                            )
                            .when(has_text, |row| {
                                row.child(
                                    div()
                                        .id("tr-src-clear")
                                        .size(px(26.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(clear_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.source_text_cache.clear();
                                            this.source_input.update(cx, |st, cx| {
                                                st.set_value("", window, cx);
                                            });
                                            this.translate_seq = this.translate_seq.wrapping_add(1);
                                            this.translating = false;
                                            this.dict_loading = false;
                                            this.engine_results.clear();
                                            this.dict_result = None;
                                            this.detected_source_lang.clear();
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("trash-2", 13.0)
                                                .text_color(pal.text_secondary),
                                        ),
                                )
                            }),
                    )
                    // 右侧：快捷键微标 + 主题色「翻译」主按钮
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate("Ctrl+Enter")),
                            )
                            .child(
                                Button::new("tr-run-now")
                                    .primary()
                                    .h(crate::typography::spx(BTN_H_COMPACT + 2.0))
                                    .px(crate::typography::spx(12.0))
                                    .rounded(px(R_CONTROL))
                                    .icon(t3k_btn_icon("sparkles"))
                                    .label(if self.translating {
                                        i18n::t_or("", "翻译中...", "Translating...")
                                    } else {
                                        i18n::t_or("", "翻译", "Translate")
                                    })
                                    .disabled(!has_text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_translate_now(cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_dictionary_card(
        &self,
        dict: &DictLookupData,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let saved = is_word_saved_in_vocab(&self.vocab_items, &dict.word);
        let gold = Hsla::from(rgb(0xF59E0B));
        let gold_soft = hex_alpha(0xF59E0B, if pal.dark { 0x28 } else { 0x18 });
        let gold_border = hex_alpha(0xF59E0B, if pal.dark { 0x62 } else { 0x4A });
        let mono = cached_mono_font_family();

        let word_for_vocab = dict.word.clone();
        let phonetic_for_vocab = dict.primary_phonetic();
        let trans_for_vocab = dict.summary_translation();
        let word_for_us = dict.word.clone();
        let word_for_uk = dict.word.clone();
        let speaking_us = self.speaking_tag.as_deref() == Some("dict:us");
        let speaking_uk = self.speaking_tag.as_deref() == Some("dict:uk");

        elevated_card(pal)
            .w_full()
            .p(px(14.0))
            .gap(px(10.0))
            .border_color(hex_alpha(pal.accent_hex, if pal.dark { 0x44 } else { 0x2E }))
            // 词头 + 来源微标 + 生词本暖金星标钮
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .flex_wrap()
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(8.0))
                            .flex_wrap()
                            .child(lucide_svg("book-open", 16.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(crate::typography::fpx(TYPE_DISPLAY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(pal.text_primary)
                                    .child(ltr_isolate(&dict.word)),
                            )
                            .when(!dict.source.is_empty(), |r| {
                                r.child(
                                    div()
                                        .px(px(6.5))
                                        .py(px(1.5))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(dict.source.clone()),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .id("tr-dict-vocab-toggle")
                            .h(px(26.0))
                            .px(px(9.0))
                            .rounded(px(99.0))
                            .gap(px(5.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if saved { gold_soft } else { pal.control_track })
                            .border_1()
                            .border_color(if saved {
                                gold_border
                            } else {
                                pal.border_hairline
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_vocab_entry(
                                    word_for_vocab.clone(),
                                    phonetic_for_vocab.clone(),
                                    trans_for_vocab.clone(),
                                    String::new(),
                                    cx,
                                );
                            }))
                            .child(lucide_svg("star", 13.0).text_color(if saved {
                                gold
                            } else {
                                pal.text_secondary
                            }))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if saved { gold } else { pal.text_secondary })
                                    .child(if saved {
                                        i18n::t_or("", "已收藏", "Saved")
                                    } else {
                                        i18n::t_or("", "加入生词本", "Save Word")
                                    }),
                            ),
                    ),
            )
            // 美式 / 英式音标胶囊 + 朗读按钮
            .when(!dict.phonetic_us.is_empty() || !dict.phonetic_uk.is_empty(), |card| {
                card.child(
                    h_dir()
                        .w_full()
                        .flex_wrap()
                        .gap(px(8.0))
                        .items_center()
                        .when(!dict.phonetic_us.is_empty(), |row| {
                            row.child(
                                h_dir()
                                    .id("tr-dict-speak-us")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(99.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if speaking_us {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if speaking_us {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_speak_tts("dict:us", &word_for_us, "en-US", cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(i18n::t_or("", "美", "US")),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&dict.phonetic_us)),
                                    )
                                    .child(
                                        lucide_svg(
                                            if speaking_us { "volume-x" } else { "volume-2" },
                                            12.0,
                                        )
                                        .text_color(pal.accent_text),
                                    ),
                            )
                        })
                        .when(!dict.phonetic_uk.is_empty(), |row| {
                            row.child(
                                h_dir()
                                    .id("tr-dict-speak-uk")
                                    .h(px(24.0))
                                    .px(px(8.0))
                                    .rounded(px(99.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if speaking_uk {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if speaking_uk {
                                        pal.accent
                                    } else {
                                        pal.border_hairline
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_speak_tts("dict:uk", &word_for_uk, "en-GB", cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child(i18n::t_or("", "英", "UK")),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono.clone())
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&dict.phonetic_uk)),
                                    )
                                    .child(
                                        lucide_svg(
                                            if speaking_uk { "volume-x" } else { "volume-2" },
                                            12.0,
                                        )
                                        .text_color(pal.accent_text),
                                    ),
                            )
                        }),
                )
            })
            .child(flat_divider(pal))
            // 词性分组释义与例句
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .children(dict.meanings.iter().map(|m| {
                        v_flex()
                            .w_full()
                            .gap(px(4.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_start()
                                    .gap(px(8.0))
                                    .when(!m.pos.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.0))
                                                .py(px(1.5))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.accent_soft)
                                                .font_family(mono.clone())
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(ltr_isolate(&m.pos)),
                                        )
                                    })
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(3.0))
                                            .children(m.definitions.iter().map(|def| {
                                                div()
                                                    .w_full()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                                    .line_height(crate::typography::spx(20.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(def.clone())
                                            })),
                                    ),
                            )
                            .when(!m.examples.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .pl(px(10.0))
                                        .py(px(4.0))
                                        .border_start_1()
                                        .border_color(pal.border_subtle)
                                        .gap(px(2.5))
                                        .children(m.examples.iter().take(3).map(|ex| {
                                            div()
                                                .w_full()
                                                .whitespace_normal()
                                                .italic()
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .line_height(crate::typography::spx(LH_CAPTION + 1.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(ex.clone())
                                        })),
                                )
                            })
                    })),
            )
            // 词态变化芯片
            .when(!dict.forms.is_empty(), |card| {
                card.child(
                    h_dir()
                        .w_full()
                        .flex_wrap()
                        .gap(px(5.0))
                        .pt(px(2.0))
                        .children(dict.forms.iter().map(|f| {
                            div()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(R_CHIP))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(f.clone())
                        })),
                )
            })
    }

    fn render_engine_result_card(
        &self,
        idx: usize,
        item: &EngineTranslationItem,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let disp_name = engine_display_name(&item.provider_id, &item.display_name);
        let copy_tag = format!("eng-copy:{}", item.provider_id);
        let speak_tag = format!("eng-speak:{}", item.provider_id);
        let just_copied = self
            .copied_tag
            .as_ref()
            .is_some_and(|(t, _)| t == &copy_tag);
        let speaking = self.speaking_tag.as_deref() == Some(speak_tag.as_str());
        let saved_vocab = is_word_saved_in_vocab(&self.vocab_items, &self.source_text_cache);
        let gold = Hsla::from(rgb(0xF59E0B));

        let text_for_copy = item.text.clone();
        let text_for_speak = item.text.clone();
        let text_for_vocab = item.text.clone();
        let copy_tag_click = copy_tag.clone();
        let speak_tag_click = speak_tag.clone();
        let eff_lang = if !self.effective_target_lang.is_empty() {
            self.effective_target_lang.clone()
        } else {
            self.target_lang.clone()
        };
        let needs_key = engine_needs_key(&item.provider_id);

        let copy_tip = i18n::t_or("", "复制译文", "Copy translation");
        let speak_tip = if speaking {
            i18n::t_or("", "停止朗读", "Stop reading")
        } else {
            i18n::t_or("", "朗读译文", "Read translation")
        };
        let vocab_tip = if saved_vocab {
            i18n::t_or("", "移出生词本", "Remove from vocab book")
        } else {
            i18n::t_or("", "收藏到生词本", "Save to vocab book")
        };

        elevated_card(pal)
            .w_full()
            .p(px(13.0))
            .gap(px(8.0))
            .when(!item.success, |c| {
                c.border_color(hex_alpha(0xE11D48, if pal.dark { 0x45 } else { 0x30 }))
            })
            // 卡片顶栏：引擎徽标 + 耗时胶囊 + 操作钮
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .size(px(22.0))
                                    .rounded(px(R_CHIP))
                                    .bg(if item.success {
                                        pal.accent_soft
                                    } else {
                                        hex_alpha(0xE11D48, if pal.dark { 0x24 } else { 0x14 })
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg(
                                            if item.success { "sparkles" } else { "circle-alert" },
                                            12.5,
                                        )
                                        .text_color(if item.success {
                                            pal.accent_text
                                        } else {
                                            pal.danger
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(disp_name),
                            )
                            .when(item.elapsed_ms > 0, |r| {
                                r.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&format!("{} ms", item.elapsed_ms))),
                                )
                            }),
                    )
                    .when(item.success, |row| {
                        row.child(
                            h_dir()
                                .items_center()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tr-res-copy-{idx}")))
                                        .size(px(25.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(copy_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_text_with_feedback(
                                                &copy_tag_click,
                                                text_for_copy.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(
                                            lucide_svg(
                                                if just_copied { "check" } else { "copy" },
                                                13.0,
                                            )
                                            .text_color(if just_copied {
                                                pal.success
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tr-res-speak-{idx}")))
                                        .size(px(25.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(if speaking {
                                            pal.accent_soft
                                        } else {
                                            gpui_kit::transparent_black()
                                        })
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(speak_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let tts = tts_lang_for_code(&eff_lang);
                                            this.toggle_speak_tts(
                                                &speak_tag_click,
                                                &text_for_speak,
                                                tts,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            lucide_svg(
                                                if speaking { "volume-x" } else { "volume-2" },
                                                13.0,
                                            )
                                            .text_color(if speaking {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tr-res-vocab-{idx}")))
                                        .size(px(25.0))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(vocab_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let word = this.source_text_cache.trim().to_string();
                                            let ph = this
                                                .dict_result
                                                .as_ref()
                                                .map(DictLookupData::primary_phonetic)
                                                .unwrap_or_default();
                                            this.toggle_vocab_entry(
                                                word,
                                                ph,
                                                text_for_vocab.clone(),
                                                String::new(),
                                                cx,
                                            );
                                        }))
                                        .child(lucide_svg("star", 13.0).text_color(
                                            if saved_vocab {
                                                gold
                                            } else {
                                                pal.text_secondary
                                            },
                                        )),
                                ),
                        )
                    }),
            )
            // 正文或单引擎柔显错误态
            .child(if item.success {
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(TYPE_SUBHEAD))
                    .line_height(crate::typography::spx(22.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .child(item.text.clone())
                    .into_any_element()
            } else {
                let err_msg = if item.error.trim().is_empty() {
                    i18n::t_or_str("", "该翻译通道暂时不可用", "This engine is temporarily unavailable")
                } else {
                    friendly_backend_error(&item.error)
                };
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                            .line_height(crate::typography::spx(LH_CAPTION + 1.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.danger)
                            .child(err_msg),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .when(needs_key, |r| {
                                r.child(
                                    Button::new(SharedString::from(format!("tr-cfg-key-{idx}")))
                                        .outline()
                                        .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .px(crate::typography::spx(9.0))
                                        .rounded(px(R_CONTROL))
                                        .icon(t3k_btn_icon("settings"))
                                        .label(i18n::t_or("", "去配置 Key", "Configure Key"))
                                        .on_click(cx.listener(|this, _, _, _| {
                                            this.open_translate_settings();
                                        })),
                                )
                            })
                            .child(
                                Button::new(SharedString::from(format!("tr-retry-{idx}")))
                                    .ghost()
                                    .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(8.0))
                                    .rounded(px(R_CONTROL))
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .label(i18n::t_or("", "重试", "Retry"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_translate_now(cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            })
    }

    fn render_loading_skeleton_cards(&self, pal: GpuiPalette) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(px(9.0))
            .children(self.selected_engines.iter().map(|eid| {
                let disp = engine_display_name(eid, eid);
                elevated_card(pal)
                    .w_full()
                    .p(px(13.0))
                    .gap(px(9.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(px(7.0))
                                    .child(Spinner::new().color(pal.accent))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(disp),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "请求中...", "Translating...")),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(12.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track),
                            )
                            .child(
                                div()
                                    .w(px(220.0))
                                    .h(px(12.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track),
                            ),
                    )
            }))
    }

    fn render_results_area(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let has_any = self.dict_result.is_some() || !self.engine_results.is_empty();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .gap(px(10.0))
            .pb(px(12.0))
            .when_some(self.dict_result.as_ref(), |col, dict| {
                col.child(self.render_dictionary_card(dict, pal, cx))
            })
            .when(self.translating && self.engine_results.is_empty(), |col| {
                col.child(self.render_loading_skeleton_cards(pal))
            })
            .children(self.engine_results.iter().enumerate().map(|(i, item)| {
                self.render_engine_result_card(i, item, pal, cx)
            }))
            .when(!self.translating && !self.dict_loading && !has_any, |col| {
                col.child(
                    elevated_card(pal)
                        .w_full()
                        .py(px(34.0))
                        .px(px(20.0))
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(40.0))
                                .rounded(px(12.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_svg("globe", 20.0).text_color(pal.accent_text)),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or(
                                    "",
                                    "多引擎并行对照翻译工作台",
                                    "Parallel Multi-Engine Translator",
                                )),
                        )
                        .child(
                            div()
                                .max_w(px(360.0))
                                .whitespace_normal()
                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                .line_height(crate::typography::spx(LH_CAPTION + 2.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "在上方输入或粘贴文本即可多引擎并发对照；输入单个英文词自动展示音标、词性释义与例句；开启右上角「监听」可随复制自动翻译。",
                                    "Type or paste text above to compare engines side by side. Single English words show phonetics & dictionary entries; toggle Watch to auto-translate clipboard.",
                                )),
                        ),
                )
            })
    }

    fn render_drawer_panel(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_history = self.drawer_tab == DrawerTab::History;
        let vocab_cnt = self.vocab_items.len();
        let vocab_label = i18n::tr_zh_fmt_str(
            "生词本 ({{count}})",
            &[("count", &vocab_cnt.to_string())],
        );
        let filtered_history =
            filter_history_entries(&self.history_items, &self.drawer_filter_query);
        let filtered_vocab = filter_vocab_entries(&self.vocab_items, &self.drawer_filter_query);
        let mono = cached_mono_font_family();

        v_flex()
            .w(px(264.0))
            .flex_shrink_0()
            .h_full()
            .bg(pal.surface_elevated)
            .border_start_1()
            .border_color(pal.divider)
            .p(px(10.0))
            .gap(px(9.0))
            // 顶部两段切换：翻译历史 / 生词本 (N)
            .child(
                segmented_track(pal)
                    .w_full()
                    .child(
                        segmented_item(
                            "tr-drawer-tab-history",
                            i18n::t_or_str("", "翻译历史", "History"),
                            is_history,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_tab = DrawerTab::History;
                            cx.notify();
                        })),
                    )
                    .child(
                        segmented_item(
                            "tr-drawer-tab-vocab",
                            vocab_label,
                            !is_history,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer_tab = DrawerTab::Vocab;
                            cx.notify();
                        })),
                    ),
            )
            // 轻量筛选输入
            .child(
                div()
                    .w_full()
                    .child(Input::new(&self.drawer_filter_input).cleanable(true)),
            )
            // 列表主体
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .gap(px(6.0))
                    .when(is_history, |list| {
                        if filtered_history.is_empty() {
                            list.child(
                                div()
                                    .py(px(24.0))
                                    .px(px(10.0))
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "暂无翻译历史记录",
                                        "No translation history yet",
                                    )),
                            )
                        } else {
                            list.children(filtered_history.into_iter().enumerate().map(|(i, h)| {
                                let src = h.source_text.clone();
                                let tr = h.translated_text.clone();
                                let src_lang = h.source_lang.clone();
                                let tgt_lang = h.target_lang.clone();
                                let prov = h.provider_id.clone();
                                let ts = h.timestamp.clone();
                                v_flex()
                                    .id(SharedString::from(format!("tr-hist-item-{i}")))
                                    .w_full()
                                    .p(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash).border_color(pal.accent_border))
                                    .cursor_pointer()
                                    .gap(px(3.5))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if !src_lang.is_empty() {
                                            this.source_lang = src_lang.clone();
                                        }
                                        if !tgt_lang.is_empty() && tgt_lang != "auto" {
                                            this.target_lang = tgt_lang.clone();
                                        }
                                        this.apply_external_text(src.clone(), false, window, cx);
                                        if !tr.trim().is_empty() {
                                            this.engine_results = vec![EngineTranslationItem {
                                                provider_id: prov.clone(),
                                                display_name: engine_display_name(&prov, &prov),
                                                success: true,
                                                text: tr.clone(),
                                                elapsed_ms: 0,
                                                error: String::new(),
                                            }];
                                            cx.notify();
                                        } else {
                                            this.trigger_translate_now(cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(crate::typography::fpx(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(h.source_text.clone()),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(h.translated_text.clone()),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(engine_display_name(
                                                        &h.provider_id,
                                                        &h.provider_id,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .tabular_nums()
                                                    .text_color(pal.text_muted)
                                                    .child(ts),
                                            ),
                                    )
                            }))
                        }
                    })
                    .when(!is_history, |list| {
                        if filtered_vocab.is_empty() {
                            list.child(
                                div()
                                    .py(px(24.0))
                                    .px(px(10.0))
                                    .text_size(crate::typography::fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "生词本暂无收藏，在词典卡或译文卡点击星标即可收藏",
                                        "No saved words yet. Click the star on any dictionary or result card.",
                                    )),
                            )
                        } else {
                            list.children(filtered_vocab.into_iter().enumerate().map(|(i, v)| {
                                let word_click = v.word.clone();
                                let word_del = v.word.clone();
                                let trans_del = v.translation.clone();
                                let del_tip = i18n::t_or("", "移出生词本", "Remove word");
                                v_flex()
                                    .id(SharedString::from(format!("tr-vocab-item-{i}")))
                                    .w_full()
                                    .p(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .hover(|s| s.bg(pal.wash).border_color(pal.accent_border))
                                    .cursor_pointer()
                                    .gap(px(3.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_external_text(
                                            word_click.clone(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(v.word.clone()),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "tr-vocab-del-{i}"
                                                    )))
                                                    .size(px(22.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(R_CHIP))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(del_tip.clone()).build(w, cx)
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_vocab_entry(
                                                            word_del.clone(),
                                                            String::new(),
                                                            trans_del.clone(),
                                                            String::new(),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        lucide_svg("trash-2", 12.0)
                                                            .text_color(pal.text_muted),
                                                    ),
                                            ),
                                    )
                                    .when(!v.phonetic.is_empty(), |card| {
                                        card.child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.accent_text)
                                                .child(ltr_isolate(&v.phonetic)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(TYPE_CAPTION))
                                            .line_height(crate::typography::spx(LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(v.translation.clone()),
                                    )
                            }))
                        }
                    }),
            )
            // 底部操作条（清空历史 / 导出 CSV & Anki）
            .child(flat_divider(pal))
            .child(if is_history {
                Button::new("tr-drawer-clear-hist")
                    .outline()
                    .w_full()
                    .h(crate::typography::spx(BTN_H_STANDARD)).text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                    .rounded(px(R_CONTROL))
                    .icon(t3k_btn_icon("trash-2"))
                    .label(i18n::t_or("", "清空历史", "Clear History"))
                    .disabled(self.history_items.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_history(cx);
                    }))
                    .into_any_element()
            } else {
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .child(
                        Button::new("tr-vocab-exp-csv")
                            .outline()
                            .flex_1()
                            .h(crate::typography::spx(BTN_H_STANDARD))
                            .rounded(px(R_CONTROL))
                            .icon(t3k_btn_icon("download"))
                            .label(i18n::t_or("", "导出 CSV", "CSV"))
                            .disabled(self.vocab_items.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_vocab("csv", cx);
                            })),
                    )
                    .child(
                        Button::new("tr-vocab-exp-anki")
                            .primary()
                            .flex_1()
                            .h(crate::typography::spx(BTN_H_STANDARD))
                            .rounded(px(R_CONTROL))
                            .icon(t3k_btn_icon("download"))
                            .label(i18n::t_or("", "导出 Anki", "Anki"))
                            .disabled(self.vocab_items.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_vocab("anki", cx);
                            })),
                    )
                    .into_any_element()
            })
    }

    fn render_toast_overlay(&self, pal: GpuiPalette) -> Option<Div> {
        let (msg, is_err, _) = self.toast.as_ref()?;
        Some(
            div()
                .absolute()
                .bottom(px(14.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_dir()
                        .max_w(px(460.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(R_OVERLAY))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(if *is_err {
                            pal.danger
                        } else {
                            pal.overlay_border
                        })
                        .shadow(floating_shadows(pal.dark))
                        .occlude()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            lucide_svg(if *is_err { "circle-alert" } else { "check" }, 13.5)
                                .text_color(if *is_err { pal.danger } else { pal.success }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(crate::typography::fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(msg.clone()),
                        ),
                ),
        )
    }
}

impl Render for TranslatorAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let _ = self.drain_async_messages(cx);
        let cur_locale = i18n::locale_code();
        if cur_locale != self.last_locale_code {
            self.last_locale_code = cur_locale;
            let ph = i18n::t_or(
                "",
                "输入或粘贴任意文本，Ctrl+Enter 立即翻译；输入单个英文词自动查词典...",
                "Type or paste text (Ctrl+Enter to translate; single English word opens dictionary)...",
            );
            self.source_input.update(cx, |st, cx| {
                st.set_placeholder(ph, window, cx);
            });
            let fph = i18n::t_or("", "筛选历史或生词...", "Filter history or vocab...");
            self.drawer_filter_input.update(cx, |st, cx| {
                st.set_placeholder(fph, window, cx);
            });
        }

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let vp_w = window.viewport_size().width;
        let compact_titlebar = vp_w < px(580.0);

        v_flex()
            .id("translator-window-root")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 自定义无边框玻璃标题栏
            .child(self.render_titlebar(pal, compact_titlebar, cx))
            // 2. 主体容器（左侧翻译工作区 + 右侧可展开历史/生词抽屉；RTL 自动镜像）
            .child(
                h_dir()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .px(px(14.0))
                            .pt(px(10.0))
                            .pb(px(10.0))
                            .gap(px(10.0))
                            .overflow_hidden()
                            .child(self.render_lang_and_engine_bar(pal, cx))
                            .child(self.render_source_input_card(pal, cx))
                            .child(self.render_results_area(pal, cx))
                            .when_some(self.lang_dropdown, |host, target| {
                                host.child(self.render_lang_dropdown_popover(target, pal, cx))
                            }),
                    )
                    .when(self.drawer_open, |row| {
                        row.child(self.render_drawer_panel(pal, cx))
                    }),
            )
            // 3. 轻量底部 Toast 浮条
            .when_some(self.render_toast_overlay(pal), |root, toast| {
                root.child(toast)
            })
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// 单元测试：覆盖单英文词判定、引擎勾选上下限去重、剪贴板防自触发、历史/生词过滤与解析
// ═════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_english_word_detector_distinguishes_words_phrases_and_cjk() {
        assert_eq!(
            extract_single_english_word("  serendipity  "),
            Some("serendipity".to_string())
        );
        assert_eq!(
            extract_single_english_word("\"well-known.\""),
            Some("well-known".to_string())
        );
        assert_eq!(
            extract_single_english_word("don't"),
            Some("don't".to_string())
        );
        // 多词短语、单字母、数字、中文均不得触发英文单词词典卡
        assert_eq!(extract_single_english_word("hello world"), None);
        assert_eq!(extract_single_english_word("a"), None);
        assert_eq!(extract_single_english_word("v1.8.0"), None);
        assert_eq!(extract_single_english_word("翻译工作台"), None);
        assert_eq!(extract_single_english_word("hello_world"), None);
    }

    #[test]
    fn compare_engine_toggle_enforces_min_1_max_4_and_deduplication() {
        let base = vec![
            "index_translate".to_string(),
            "edge_free".to_string(),
            "google_free".to_string(),
        ];
        // 添加第 4 家成功
        let four = toggle_compare_engine(&base, "claude").expect("4th engine allowed");
        assert_eq!(four.len(), 4);
        assert!(four.contains(&"claude".to_string()));

        // 再加第 5 家触发上限拦截
        assert_eq!(
            toggle_compare_engine(&four, "deepl"),
            Err(EngineToggleGuard::MaxFourReached)
        );

        // 依次取消到仅剩 1 家
        let three = toggle_compare_engine(&four, "claude").unwrap();
        let two = toggle_compare_engine(&three, "google_free").unwrap();
        let one = toggle_compare_engine(&two, "edge_free").unwrap();
        assert_eq!(one, vec!["index_translate".to_string()]);

        // 仅剩 1 家时禁止取消
        assert_eq!(
            toggle_compare_engine(&one, "index_translate"),
            Err(EngineToggleGuard::MinOneRequired)
        );

        // 去重与别名规范化
        let norm = normalize_compare_engines(&[
            "openai".to_string(),
            "openai_compatible".to_string(),
            "edge".to_string(),
            "unknown_x".to_string(),
        ]);
        assert_eq!(
            norm,
            vec!["openai_compatible".to_string(), "edge_free".to_string()]
        );

        // 自定义已配置 profile.id 多引擎对照（1..=4 上下限）
        let allowed = vec![
            "siliconflow".to_string(),
            "baidu".to_string(),
            "tencent_tmt".to_string(),
            "volc_translate".to_string(),
            "azure_translator".to_string(),
        ];
        let p_norm = normalize_compare_engines_with_allowed(
            &["siliconflow".to_string(), "baidu".to_string(), "ghost".to_string()],
            &allowed,
        );
        assert_eq!(p_norm, vec!["siliconflow".to_string(), "baidu".to_string()]);
        let p3 = toggle_compare_engine_with_allowed(&p_norm, "tencent_tmt", &allowed).unwrap();
        let p4 = toggle_compare_engine_with_allowed(&p3, "volc_translate", &allowed).unwrap();
        assert_eq!(
            toggle_compare_engine_with_allowed(&p4, "azure_translator", &allowed),
            Err(EngineToggleGuard::MaxFourReached)
        );
    }

    #[test]
    fn clipboard_watch_state_prevents_self_copy_feedback_loop_and_duplicates() {
        let mut watch = ClipboardWatchState::default();
        // 关闭状态下不接受任何内容
        assert_eq!(watch.accept_polled_text("hello", ""), None);

        // 开启并以当前剪贴板为基线，首次轮询旧剪贴板不重复触发
        watch.set_enabled_with_seed(true, Some("old text"));
        assert_eq!(watch.accept_polled_text("old text", ""), None);

        // 新复制的外部文本放行一次，重复轮询自动去重
        assert_eq!(
            watch.accept_polled_text("  new external sentence  ", ""),
            Some("new external sentence".to_string())
        );
        assert_eq!(
            watch.accept_polled_text("new external sentence", "new external sentence"),
            None
        );

        // 本窗口自己复制的译文绝不回流触发二次翻译
        watch.mark_self_copied("译文结果");
        assert_eq!(watch.accept_polled_text("译文结果", "new external sentence"), None);
    }

    #[test]
    fn history_vocab_filtering_and_response_parsers_handle_contract_payloads() {
        let dict_json = json!({
            "success": true,
            "isWord": true,
            "word": "ephemeral",
            "phoneticUs": "/ɪˈfem.ər.əl/",
            "phoneticUk": "/ɪˈfem.ər.əl/",
            "meanings": [{
                "pos": "adj.",
                "definitions": ["短暂的；转瞬即逝的"],
                "examples": ["Fame is ephemeral."]
            }],
            "forms": ["ephemerally"],
            "source": "ECDICT"
        });
        let dict = parse_lookup_word_response(&dict_json).expect("dict parsed");
        assert_eq!(dict.word, "ephemeral");
        assert_eq!(dict.primary_phonetic(), "/ɪˈfem.ər.əl/");
        assert!(dict.summary_translation().contains("adj."));

        let multi_json = json!({
            "success": true,
            "detectedSourceLang": "en",
            "effectiveTargetLang": "zh-Hans",
            "results": [
                {
                    "providerId": "index_translate",
                    "displayName": "Index-Translate",
                    "success": true,
                    "text": "短暂的",
                    "elapsedMs": 118,
                    "error": ""
                },
                {
                    "providerId": "claude",
                    "displayName": "Claude",
                    "success": false,
                    "text": "",
                    "elapsedMs": 0,
                    "error": "missing_api_key"
                }
            ]
        });
        let (ok, det, eff, results) = parse_multi_translate_response(&multi_json);
        assert!(ok);
        assert_eq!(det, "en");
        assert_eq!(eff, "zh-Hans");
        assert_eq!(results.len(), 2);
        assert!(results[0].success && results[0].elapsed_ms == 118);
        assert!(!results[1].success);

        let history = parse_history_response(&json!({
            "success": true,
            "items": [
                {
                    "id": 1,
                    "sourceText": "ephemeral",
                    "translatedText": "短暂的",
                    "sourceLang": "en",
                    "targetLang": "zh-Hans",
                    "providerId": "edge_free",
                    "timestamp": "12:01"
                },
                {
                    "id": 2,
                    "sourceText": "resilient",
                    "translatedText": "有韧性的",
                    "sourceLang": "en",
                    "targetLang": "zh-Hans",
                    "providerId": "google_free",
                    "timestamp": "12:05"
                }
            ]
        }));
        assert_eq!(filter_history_entries(&history, "ephem").len(), 1);
        assert_eq!(filter_history_entries(&history, "韧性").len(), 1);

        let vocab = parse_vocab_response(&json!({
            "success": true,
            "items": [{
                "id": 1,
                "word": "Ephemeral",
                "phonetic": "/ɪˈfem.ər.əl/",
                "translation": "短暂的",
                "note": "GRE",
                "timestamp": "12:02"
            }]
        }));
        assert!(is_word_saved_in_vocab(&vocab, "ephemeral"));
        assert!(!is_word_saved_in_vocab(&vocab, "resilient"));
        assert_eq!(filter_vocab_entries(&vocab, "gre").len(), 1);
    }

    #[test]
    fn lang_dropdown_geometry_alignment_and_opaque_surface_contract() {
        // LTR：源语种靠左、目标语种靠右；RTL：逻辑镜像
        assert!(!compute_lang_dropdown_align_right(LangDropdownTarget::Source, false));
        assert!(compute_lang_dropdown_align_right(LangDropdownTarget::Target, false));
        assert!(compute_lang_dropdown_align_right(LangDropdownTarget::Source, true));
        assert!(!compute_lang_dropdown_align_right(LangDropdownTarget::Target, true));

        // 选项较少时高度紧凑贴合内容，选项多时封顶 300px 且内层滚动画布留出 2px 边框余量
        let (small_panel_h, small_body_h) = compute_lang_dropdown_heights(3);
        assert!((small_panel_h - (3.0 * 29.0 + 2.0 * 2.0 + 10.0 + 2.0)).abs() < 0.01);
        assert!((small_body_h - (small_panel_h - 2.0)).abs() < 0.01);

        let (full_panel_h, full_body_h) = compute_lang_dropdown_heights(SOURCE_LANG_OPTIONS.len());
        assert!((full_panel_h - 300.0).abs() < 0.01);
        assert!((full_body_h - 298.0).abs() < 0.01);

        // 全深浅主题下 popover_bg 强制 100% 不透明，杜绝半透浮层背后透字重影
        for dark in [false, true] {
            let pal = GpuiPalette::from_tokens(dark, "cobalt");
            assert!(
                (pal.popover_bg.a - 1.0).abs() < 0.001,
                "dark={dark} 下 popover_bg 必须 100% 不透明，当前 alpha={}",
                pal.popover_bg.a
            );
        }
    }
}

fn compute_lang_dropdown_align_right(target: LangDropdownTarget, rtl: bool) -> bool {
    let is_src = target == LangDropdownTarget::Source;
    (is_src && rtl) || (!is_src && !rtl)
}

fn compute_lang_dropdown_heights(option_count: usize) -> (f32, f32) {
    let panel_h = compute_popover_list_height(option_count, 29.0, 2.0, 10.0, 300.0);
    let body_h = (panel_h - 2.0).max(60.0);
    (panel_h, body_h)
}
