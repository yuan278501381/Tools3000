use super::*;

pub(super) struct LangOptionSpec {
    pub(super) code: &'static str,
    pub(super) label_zh: &'static str,
    pub(super) label_en: &'static str,
    pub(super) tts_lang: &'static str,
}

pub(super) const SOURCE_LANG_OPTIONS: &[LangOptionSpec] = &[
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
pub(super) struct PromptPresetSpec {
    pub(super) id: &'static str,
    pub(super) label_zh: &'static str,
    pub(super) label_en: &'static str,
}

pub(super) const TITLEBAR_PROMPT_PRESETS: &[PromptPresetSpec] = &[
    PromptPresetSpec { id: "accurate", label_zh: "精准", label_en: "Accurate" },
    PromptPresetSpec { id: "academic", label_zh: "学术", label_en: "Academic" },
    PromptPresetSpec { id: "natural", label_zh: "口语", label_en: "Natural" },
    PromptPresetSpec { id: "code", label_zh: "代码", label_en: "Code" },
    PromptPresetSpec { id: "polish", label_zh: "润色", label_en: "Polish" },
];

pub(super) fn canonical_lang_key(code: &str) -> String {
    let low = code.trim().to_ascii_lowercase().replace('_', "-");
    match low.as_str() {
        "" | "auto" => "auto".to_string(),
        "zh" | "zh-cn" | "zh-hans" | "zh-sg" => "zh-Hans".to_string(),
        "zh-tw" | "zh-hant" | "zh-hk" | "zh-mo" => "zh-Hant".to_string(),
        "en" | "en-us" | "en-gb" => "en".to_string(),
        "ja" | "ja-jp" | "jp" => "ja".to_string(),
        "ko" | "ko-kr" => "ko".to_string(),
        "fr" | "fr-fr" | "fr-ca" => "fr".to_string(),
        "de" | "de-de" | "de-at" | "de-ch" => "de".to_string(),
        "es" | "es-es" | "es-419" | "es-mx" => "es".to_string(),
        "ru" | "ru-ru" => "ru".to_string(),
        "ar" | "ar-sa" | "ar-eg" | "ar-ae" => "ar".to_string(),
        _ => code.trim().to_string(),
    }
}

/// 判定本次翻译是否触发了「自动反向互译为第二语言」（仅在源语自动检测且实际生效目标语异于顶部所选目标语时返回生效语种码）
pub fn resolve_reverse_target_badge_lang(
    source_lang: &str,
    target_lang: &str,
    effective_target_lang: &str,
) -> Option<String> {
    if canonical_lang_key(source_lang) != "auto" {
        return None;
    }
    let eff = canonical_lang_key(effective_target_lang);
    if eff.is_empty() || eff == "auto" || eff == canonical_lang_key(target_lang) {
        return None;
    }
    Some(eff)
}

/// 格式化目标语种选择器按钮标签：发生反向互译时清晰呈现「所选主目标语 -> 实际生效语种」，绝不篡改用户偏好
pub fn format_target_button_label(
    source_lang: &str,
    target_lang: &str,
    effective_target_lang: &str,
) -> String {
    if let Some(rev) = resolve_reverse_target_badge_lang(source_lang, target_lang, effective_target_lang) {
        return format!("{} -> {}", lang_display_name(target_lang), lang_display_name(&rev));
    }
    lang_display_name(target_lang)
}

/// 判定宿主事件是否涉及翻译设置变更（含直推事件、全局配置变更与 translate 脏域失效通知）
pub fn is_translate_settings_dirty_event(event: &str, payload: &Value) -> bool {
    if matches!(
        event,
        "translate:settingsChanged" | "translate.settingsChanged" | "config:changed" | "config.changed"
    ) {
        return true;
    }
    if matches!(event, "settings:domainsInvalidated" | "settings.domainsInvalidated") {
        let arr = payload.get("domains").and_then(Value::as_array).or_else(|| payload.as_array());
        if let Some(list) = arr {
            return list.iter().filter_map(Value::as_str).any(|d| {
                let low = d.trim().to_ascii_lowercase();
                low == "translate" || low == "*" || low == "all"
            });
        }
    }
    false
}

pub fn resolve_workbench_target_lang(raw: &str, ui_lang_tag: &str) -> String {
    let norm = canonical_lang_key(raw);
    if !norm.is_empty() && norm != "auto" {
        return norm;
    }
    let ui_norm = canonical_lang_key(ui_lang_tag);
    if !ui_norm.is_empty()
        && ui_norm != "auto"
        && SOURCE_LANG_OPTIONS
            .iter()
            .any(|opt| opt.code.eq_ignore_ascii_case(&ui_norm) && opt.code != "auto")
    {
        return ui_norm;
    }
    "zh-Hans".to_string()
}

pub(super) fn lang_display_name(code: &str) -> String {
    let norm = canonical_lang_key(code);
    for opt in SOURCE_LANG_OPTIONS {
        if opt.code.eq_ignore_ascii_case(&norm) {
            return i18n::t_or_str("", opt.label_zh, opt.label_en);
        }
    }
    if norm == "auto" { i18n::t_or_str("", "自动检测", "Auto Detect") } else { norm }
}

pub(super) fn tts_lang_for_code(code: &str) -> &'static str {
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

// ═════════════════════════════════════════════════════════════════════════════
// 纯逻辑领域模型与可测试状态机
// ═════════════════════════════════════════════════════════════════════════════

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
        if enabled
            && let Some(cur) = current_clipboard {
                self.last_seen = cur.trim().to_string();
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

pub fn parse_lookup_word_response(val: &Value) -> Option<DictLookupData> {
    if !val.get("success").and_then(Value::as_bool).unwrap_or(false)
        || !val.get("isWord").and_then(Value::as_bool).unwrap_or(false)
    {
        return None;
    }
    let trim_str = |obj: &Value, k: &str| obj.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let trim_vec = |obj: &Value, k: &str| -> Vec<String> {
        obj.get(k)
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect())
            .unwrap_or_default()
    };
    let word = trim_str(val, "word");
    if word.is_empty() {
        return None;
    }
    let phonetic_us = trim_str(val, "phoneticUs");
    let phonetic_uk = trim_str(val, "phoneticUk");
    let meanings: Vec<DictMeaning> = val
        .get("meanings")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let pos = {
                        let p = trim_str(m, "pos");
                        if p.is_empty() {
                            trim_str(m, "partOfSpeech")
                        } else {
                            p
                        }
                    };
                    let definitions = trim_vec(m, "definitions");
                    let examples = trim_vec(m, "examples");
                    (!definitions.is_empty() || !examples.is_empty()).then_some(DictMeaning { pos, definitions, examples })
                })
                .collect()
        })
        .unwrap_or_default();
    let forms = trim_vec(val, "forms");
    let source = trim_str(val, "source");
    if meanings.is_empty() && phonetic_us.is_empty() && phonetic_uk.is_empty() {
        return None;
    }
    Some(DictLookupData { is_word: true, word, phonetic_us, phonetic_uk, meanings, forms, source })
}

pub fn parse_history_response(val: &Value) -> Vec<TranslateHistoryEntry> {
    let field = |it: &Value, k: &str, dft: &str| it.get(k).and_then(Value::as_str).unwrap_or(dft).to_string();
    val.get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|it| TranslateHistoryEntry {
                    id: it.get("id").and_then(Value::as_u64).unwrap_or(0),
                    source_text: field(it, "sourceText", ""),
                    translated_text: field(it, "translatedText", ""),
                    source_lang: field(it, "sourceLang", "auto"),
                    target_lang: field(it, "targetLang", "zh-Hans"),
                    provider_id: field(it, "providerId", ""),
                    timestamp: field(it, "timestamp", ""),
                })
                .filter(|e| !e.source_text.trim().is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_vocab_response(val: &Value) -> Vec<VocabEntry> {
    let trimmed = |it: &Value, k: &str| it.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    val.get("items")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|it| VocabEntry {
                    id: it.get("id").and_then(Value::as_u64).unwrap_or(0),
                    word: trimmed(it, "word"),
                    phonetic: trimmed(it, "phonetic"),
                    translation: trimmed(it, "translation"),
                    note: trimmed(it, "note"),
                    timestamp: it.get("timestamp").and_then(Value::as_str).unwrap_or("").to_string(),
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
pub(super) fn offline_demo_translation(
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

pub(super) enum TranslatorAsyncMsg {
    SettingsLoaded(Value),
    SingleEngineTranslateDone {
        req_seq: u64,
        engine_id: String,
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
pub(super) enum LangDropdownTarget {
    Source,
    Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawerTab {
    History,
    Vocab,
}

// ═════════════════════════════════════════════════════════════════════════════
// TranslatorAppView — 独立 GPUI 原生翻译工作台视图
// ═════════════════════════════════════════════════════════════════════════════

