//! 多引擎并行对照（最多 4 家）、`#552` 反向互译裁决、专业术语表（<= 120 条）与场景 Prompt 构建策略。
//!
//! 严格按需联网铁律：本模块纯策略编排与显式调用触发，零后台轮询、零冷启外联流量。

use std::thread;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::constants::{
    AUTO_CJK_THRESHOLD_RATIO, INDEX_TRANSLATE_HOST, MAX_COMPARE_ENGINES, MAX_GLOSSARY_ENTRIES,
    MAX_TIMEOUT_MS, MIN_TIMEOUT_MS, PROMPT_PRESET_ACADEMIC, PROMPT_PRESET_ACCURATE,
    PROMPT_PRESET_CODE, PROMPT_PRESET_CUSTOM, PROMPT_PRESET_NATURAL, PROMPT_PRESET_POLISH,
    PROVIDER_EDGE_FREE, PROVIDER_GOOGLE_FREE, PROVIDER_INDEX_TRANSLATE,
};
use crate::profiles::{
    TranslationProfile, TranslationSettings, is_supported_profile_kind, normalize_profile_kind,
};

/// 文本脚本统计结果（用于离线智能判定源语种与触发双向互译）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptStats {
    pub han_count: usize,
    pub kana_count: usize,
    pub hangul_count: usize,
    pub cyrillic_count: usize,
    pub arabic_count: usize,
    pub latin_count: usize,
    pub total_letters: usize,
}

/// OpenAI 兼容通道模型自适应分批与安全并发策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiBatchPolicy {
    pub max_chars_per_batch: usize,
    pub max_items_per_batch: usize,
    pub effective_timeout_ms: i32,
    pub max_concurrency: usize,
}

/// 多引擎并行对照中单个引擎的独立执行结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleEngineTranslateResult {
    pub provider_id: String,
    pub display_name: String,
    pub success: bool,
    pub translated_text: String,
    pub detected_source_lang: String,
    pub elapsed_ms: u32,
    pub error_code: String,
    pub error_detail: String,
}

/// 多引擎同屏并行对照汇总结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiEngineTranslateResult {
    pub any_success: bool,
    pub detected_source_lang: String,
    pub effective_target_lang: String,
    pub results: Vec<SingleEngineTranslateResult>,
}

/// 单引擎翻译执行器抽象（DIP：支持真实 WinHTTP 适配器与 100% 离线并行单测）。
pub trait SingleEngineExecutor: Send + Sync {
    fn translate_single(
        &self,
        engine_id: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        settings: &TranslationSettings,
    ) -> SingleEngineTranslateResult;
}

/// 规范化语言代码为全仓统一标准（如 `zh-CN` / `zh-TW` / `en` / `ja` / `ko` / `auto`）。
pub fn canonicalize_language_code(raw: &str) -> String {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    if low.is_empty() || low == "auto" {
        return "auto".to_string();
    }
    match low.as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-sg" => "zh-CN".to_string(),
        "zh-tw" | "zh-hant" | "zh-hk" | "zh-mo" => "zh-TW".to_string(),
        "en" | "en-us" | "en-gb" => "en".to_string(),
        "ja" | "ja-jp" | "jp" => "ja".to_string(),
        "ko" | "ko-kr" => "ko".to_string(),
        "ru" | "ru-ru" => "ru".to_string(),
        "pt" | "pt-br" | "pt-pt" => "pt-BR".to_string(),
        "es" | "es-es" | "es-419" | "es-mx" => "es".to_string(),
        "fr" | "fr-fr" | "fr-ca" => "fr".to_string(),
        "de" | "de-de" | "de-at" | "de-ch" => "de".to_string(),
        "pl" | "pl-pl" => "pl".to_string(),
        "tr" | "tr-tr" => "tr".to_string(),
        "vi" | "vi-vn" => "vi".to_string(),
        "it" | "it-it" | "it-ch" => "it".to_string(),
        "id" | "id-id" | "in" | "in-id" => "id".to_string(),
        "ar" | "ar-sa" | "ar-eg" | "ar-ae" => "ar".to_string(),
        _ => trimmed.to_string(),
    }
}

/// 统计输入文本集合的字符脚本分布。
pub fn analyze_script_stats(texts: &[String]) -> ScriptStats {
    let mut stats = ScriptStats::default();
    for text in texts {
        for ch in text.chars() {
            let cp = ch as u32;
            if (0x4E00..=0x9FFF).contains(&cp)
                || (0x3400..=0x4DBF).contains(&cp)
                || (0xF900..=0xFAFF).contains(&cp)
                || (0x20000..=0x2A6DF).contains(&cp)
            {
                stats.han_count += 1;
                stats.total_letters += 1;
            } else if (0x3040..=0x309F).contains(&cp) || (0x30A0..=0x30FF).contains(&cp) {
                stats.kana_count += 1;
                stats.total_letters += 1;
            } else if (0xAC00..=0xD7AF).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
                stats.hangul_count += 1;
                stats.total_letters += 1;
            } else if (0x0400..=0x04FF).contains(&cp) {
                stats.cyrillic_count += 1;
                stats.total_letters += 1;
            } else if (0x0600..=0x06FF).contains(&cp) {
                stats.arabic_count += 1;
                stats.total_letters += 1;
            } else if ch.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&cp) {
                stats.latin_count += 1;
                stats.total_letters += 1;
            }
        }
    }
    stats
}

/// 轻量本地源语种推测。
pub fn detect_dominant_source_lang(texts: &[String]) -> String {
    let stats = analyze_script_stats(texts);
    if stats.total_letters == 0 {
        return String::new();
    }
    let total = stats.total_letters as f32;
    if (stats.kana_count as f32) / total >= 0.08 {
        return "ja".to_string();
    }
    if (stats.hangul_count as f32) / total >= 0.25 {
        return "ko".to_string();
    }
    if (stats.han_count as f32) / total >= AUTO_CJK_THRESHOLD_RATIO {
        return "zh-CN".to_string();
    }
    if (stats.cyrillic_count as f32) / total >= 0.25 {
        return "ru".to_string();
    }
    if (stats.arabic_count as f32) / total >= 0.25 {
        return "ar".to_string();
    }
    if (stats.latin_count as f32) / total >= 0.50 {
        return "en".to_string();
    }
    String::new()
}

/// 智能双向目标语种判定：当源文本与第一目标语种同属一语系时自动切换至 `secondary_target_lang`。
pub fn resolve_effective_target_language(
    texts: &[String],
    configured_target_lang: &str,
    secondary_target_lang: &str,
    ui_language_code: &str,
) -> String {
    let cfg_target = canonicalize_language_code(configured_target_lang);
    let mut primary = if cfg_target == "auto" {
        canonicalize_language_code(ui_language_code)
    } else {
        cfg_target.clone()
    };
    if primary.is_empty() || primary == "auto" {
        primary = "zh-CN".to_string();
    }

    let mut secondary = canonicalize_language_code(secondary_target_lang);
    if secondary.is_empty() || secondary == "auto" {
        if cfg_target == "auto" {
            secondary = if primary == "en" {
                "zh-CN".to_string()
            } else {
                "en".to_string()
            };
        } else {
            return primary;
        }
    }
    if secondary == primary {
        return primary;
    }

    let stats = analyze_script_stats(texts);
    if stats.total_letters == 0 {
        return primary;
    }
    let total = stats.total_letters as f32;
    let han_ratio = (stats.han_count as f32) / total;
    let kana_ratio = (stats.kana_count as f32) / total;
    let hangul_ratio = (stats.hangul_count as f32) / total;
    let cyrillic_ratio = (stats.cyrillic_count as f32) / total;
    let arabic_ratio = (stats.arabic_count as f32) / total;
    let latin_ratio = (stats.latin_count as f32) / total;

    match primary.as_str() {
        "zh-CN" | "zh-TW" => {
            let is_japanese = kana_ratio >= 0.08;
            if !is_japanese && han_ratio >= AUTO_CJK_THRESHOLD_RATIO {
                secondary
            } else {
                primary
            }
        }
        "ja" => {
            if kana_ratio >= 0.12 {
                secondary
            } else {
                primary
            }
        }
        "ko" => {
            if hangul_ratio >= 0.25 {
                secondary
            } else {
                primary
            }
        }
        "ru" => {
            if cyrillic_ratio >= 0.25 {
                secondary
            } else {
                primary
            }
        }
        "ar" => {
            if arabic_ratio >= 0.25 {
                secondary
            } else {
                primary
            }
        }
        "en" => {
            if latin_ratio >= 0.70
                && han_ratio < 0.05
                && kana_ratio < 0.05
                && hangul_ratio < 0.05
                && arabic_ratio < 0.05
            {
                secondary
            } else {
                primary
            }
        }
        _ => primary,
    }
}

/// `#552` 多引擎工作台目标语种反向互译单一事实源：
/// - 当 `source_lang_override` 为 `"auto"`（或空）且 `target_lang_override` 为空 / `"auto"` /
///   规范化后等于有效第一目标语种时，自动走 `resolve_effective_target_language` 反向互译为 `secondary_target_lang`；
/// - 当显式指定了非自动源语或第三目标语种时，严格锁定用户选语不翻转。
pub fn resolve_multi_engine_effective_target_language(
    texts: &[String],
    source_lang_override: &str,
    target_lang_override: &str,
    configured_target_lang: &str,
    secondary_target_lang: &str,
    ui_language_code: &str,
) -> String {
    let effective_source = canonicalize_language_code(source_lang_override);
    let canon_target_override = canonicalize_language_code(target_lang_override);
    let canon_configured_target = canonicalize_language_code(configured_target_lang);

    let mut effective_primary =
        if canon_configured_target.is_empty() || canon_configured_target == "auto" {
            canonicalize_language_code(ui_language_code)
        } else {
            canon_configured_target
        };
    if effective_primary.is_empty() || effective_primary == "auto" {
        effective_primary = "zh-CN".to_string();
    }

    let target_missing_or_auto =
        canon_target_override.is_empty() || canon_target_override == "auto";
    let allow_smart_reverse = effective_source == "auto"
        && (target_missing_or_auto || canon_target_override == effective_primary);

    if allow_smart_reverse {
        return resolve_effective_target_language(
            texts,
            configured_target_lang,
            secondary_target_lang,
            ui_language_code,
        );
    }
    if !target_missing_or_auto {
        return canon_target_override;
    }
    effective_primary
}

/// 归一化 Prompt 场景预设名。
pub fn normalize_prompt_preset(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        PROMPT_PRESET_ACADEMIC => PROMPT_PRESET_ACADEMIC.to_string(),
        PROMPT_PRESET_NATURAL => PROMPT_PRESET_NATURAL.to_string(),
        PROMPT_PRESET_CODE => PROMPT_PRESET_CODE.to_string(),
        PROMPT_PRESET_POLISH => PROMPT_PRESET_POLISH.to_string(),
        PROMPT_PRESET_CUSTOM => PROMPT_PRESET_CUSTOM.to_string(),
        _ => PROMPT_PRESET_ACCURATE.to_string(),
    }
}

/// 解析专业术语表文本（支持 `->`, `=>`, `=`, `：`, `:`, `\t`，忽略空行与 `#`/`//` 注释，严格封顶 120 条）。
pub fn parse_glossary_entries(glossary_text: &str) -> Vec<(String, String)> {
    const SEPARATORS: &[&str] = &["->", "=>", "=", "\u{FF1A}", ":", "\t"];
    let mut entries = Vec::new();
    for raw_line in glossary_text.lines() {
        if entries.len() >= MAX_GLOSSARY_ENTRIES {
            break;
        }
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        for sep in SEPARATORS {
            if let Some((left, right)) = line.split_once(sep) {
                let src = left.trim();
                let dst = right.trim();
                if !src.is_empty() && !dst.is_empty() {
                    entries.push((src.to_string(), dst.to_string()));
                }
                break;
            }
        }
    }
    entries
}

/// 构建 AI 场景翻译系统提示词（支持 6 档预设、术语表注入与批量 JSON / 单条模式）。
pub fn build_ai_system_prompt(
    settings: &TranslationSettings,
    target_lang_human_name: &str,
    source_lang_human_name: &str,
    batch_json_mode: bool,
) -> String {
    let target_human = if target_lang_human_name.trim().is_empty() {
        "Simplified Chinese"
    } else {
        target_lang_human_name.trim()
    };
    let src_trim = source_lang_human_name.trim();
    let source_clause = if src_trim.is_empty() {
        String::new()
    } else {
        format!("from {src_trim} ")
    };
    let preset = normalize_prompt_preset(&settings.prompt_preset);

    let mut prompt = String::new();
    if preset == PROMPT_PRESET_CUSTOM {
        let custom = settings.custom_system_prompt.trim();
        if !custom.is_empty() {
            let truncated: String = custom.chars().take(4_000).collect();
            prompt.push_str(&truncated);
            prompt.push_str(&format!("\nTarget language: {target_human}."));
            if !src_trim.is_empty() {
                prompt.push_str(&format!(" Source language: {src_trim}."));
            }
        }
    }

    if prompt.is_empty() {
        prompt = match preset.as_str() {
            PROMPT_PRESET_ACADEMIC => {
                if batch_json_mode {
                    format!(
                        "You are an expert academic translator. Translate each item in the input JSON array {source_clause}into formal, rigorous academic {target_human}, using standard scholarly terminology, objective tone, and precise citations/symbols."
                    )
                } else {
                    format!(
                        "You are an expert academic translator. Translate the user's text {source_clause}into formal, rigorous academic {target_human}, using standard scholarly terminology, objective tone, and preserving citations, equations, and line breaks."
                    )
                }
            }
            PROMPT_PRESET_NATURAL => {
                if batch_json_mode {
                    format!(
                        "You are a native-level localization translator. Translate each item in the input JSON array {source_clause}into natural, idiomatic, fluent {target_human} that reads effortlessly without translationese."
                    )
                } else {
                    format!(
                        "You are a native-level localization translator. Translate the user's text {source_clause}into natural, idiomatic, fluent {target_human} that reads effortlessly without translationese, preserving original line breaks."
                    )
                }
            }
            PROMPT_PRESET_CODE => {
                if batch_json_mode {
                    format!(
                        "You are a senior software engineering documentation translator. Translate each item in the input JSON array {source_clause}into precise technical {target_human}. Strictly keep code identifiers, APIs, CLI flags, file paths, types, numbers, and URLs untouched."
                    )
                } else {
                    format!(
                        "You are a senior software engineering documentation translator. Translate the user's text {source_clause}into precise technical {target_human}. Strictly preserve code identifiers, APIs, CLI flags, inline code, comments structure, file paths, numbers, and URLs."
                    )
                }
            }
            PROMPT_PRESET_POLISH => {
                if batch_json_mode {
                    format!(
                        "You are a bilingual editor and translator. Translate and polish each item in the input JSON array {source_clause}into clear, refined, error-free {target_human}, fixing grammar/phrasing while keeping exact original intent."
                    )
                } else {
                    format!(
                        "You are a bilingual editor and translator. Translate and polish the user's text {source_clause}into clear, refined, error-free {target_human}, fixing grammar and awkward phrasing while preserving original meaning and line breaks."
                    )
                }
            }
            _ => {
                if batch_json_mode {
                    format!(
                        "You are a precise UI and screenshot text translator. Translate each item in the input JSON array {source_clause}into {target_human}. Preserve code identifiers, numbers, URLs, and concise UI phrasing."
                    )
                } else {
                    format!(
                        "You are a precise translator. Translate the user's text directly {source_clause}into {target_human}. Preserve code identifiers, numbers, URLs, quotes, and line breaks."
                    )
                }
            }
        };
    }

    let glossary = parse_glossary_entries(&settings.glossary_text);
    if !glossary.is_empty() {
        prompt.push_str("\nTerminology Glossary (MUST follow strictly):");
        for (src, dst) in glossary {
            prompt.push_str(&format!("\n- {src} => {dst}"));
        }
    }

    if batch_json_mode {
        prompt.push_str(
            "\nReturn ONLY valid JSON in the exact schema: {\"translations\":[{\"id\":0,\"text\":\"...\"}]}. Do not add explanations or markdown fences.",
        );
    } else {
        prompt.push_str(
            "\nOutput ONLY the translated text without explanations, JSON wrappers, or markdown fences.",
        );
    }
    prompt
}

/// 校验并筛选多引擎并行对照集合（最多 4 家，严格受已启用槽位约束）。
pub fn sanitize_compare_engines(
    raw_list: &[String],
    profiles: &[TranslationProfile],
) -> Vec<String> {
    let has_enabled = profiles.iter().any(|p| p.enabled && !p.id.is_empty());
    let mut out = Vec::with_capacity(MAX_COMPARE_ENGINES);

    for raw in raw_list {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resolved = if let Some(exact) = profiles.iter().find(|p| p.id == trimmed) {
            if !has_enabled || exact.enabled {
                Some(exact.id.clone())
            } else {
                None
            }
        } else {
            let kind = normalize_profile_kind(trimmed);
            if has_enabled {
                profiles
                    .iter()
                    .filter(|p| p.enabled && p.kind == kind)
                    .min_by_key(|p| p.priority)
                    .map(|p| p.id.clone())
            } else if is_supported_profile_kind(&kind) {
                Some(kind)
            } else {
                None
            }
        };

        if let Some(id) = resolved
            && !out.contains(&id)
        {
            out.push(id);
            if out.len() >= MAX_COMPARE_ENGINES {
                break;
            }
        }
    }
    out
}

/// 严格按需并发执行多引擎同屏对照（最多 4 家并发，互不容灾、客观返回各家译文与耗时）。
pub fn execute_multi_engine_parallel<E: SingleEngineExecutor + ?Sized>(
    text: &str,
    engine_ids: &[String],
    source_lang_override: &str,
    target_lang_override: &str,
    ui_language_code: &str,
    settings: &TranslationSettings,
    executor: &E,
) -> MultiEngineTranslateResult {
    let cleaned = text.trim().to_string();
    if cleaned.is_empty() {
        return MultiEngineTranslateResult::default();
    }

    let texts = vec![cleaned.clone()];
    let effective_target = resolve_multi_engine_effective_target_language(
        &texts,
        source_lang_override,
        target_lang_override,
        &settings.target_lang,
        &settings.secondary_target_lang,
        ui_language_code,
    );

    let mut engines = sanitize_compare_engines(engine_ids, &settings.profiles);
    if engines.is_empty() {
        engines = sanitize_compare_engines(&settings.compare_engines, &settings.profiles);
    }
    if engines.is_empty() {
        engines = vec![
            PROVIDER_INDEX_TRANSLATE.to_string(),
            PROVIDER_EDGE_FREE.to_string(),
            PROVIDER_GOOGLE_FREE.to_string(),
        ];
    }
    engines.truncate(MAX_COMPARE_ENGINES);

    let results: Vec<SingleEngineTranslateResult> = thread::scope(|s| {
        let handles: Vec<_> = engines
            .iter()
            .map(|engine_id| {
                let text_ref = cleaned.as_str();
                let target_ref = effective_target.as_str();
                s.spawn(move || {
                    let started = Instant::now();
                    let mut res = executor.translate_single(
                        engine_id,
                        text_ref,
                        source_lang_override,
                        target_ref,
                        settings,
                    );
                    if res.elapsed_ms == 0 {
                        res.elapsed_ms = started.elapsed().as_millis() as u32;
                    }
                    res
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| match h.join() {
                Ok(r) => r,
                Err(_) => SingleEngineTranslateResult {
                    error_code: "worker_panicked".to_string(),
                    ..Default::default()
                },
            })
            .collect()
    });

    let any_success = results.iter().any(|r| r.success);
    let detected = results
        .iter()
        .find(|r| r.success && !r.detected_source_lang.is_empty())
        .map(|r| r.detected_source_lang.clone())
        .unwrap_or_else(|| detect_dominant_source_lang(&texts));

    MultiEngineTranslateResult {
        any_success,
        detected_source_lang: detected,
        effective_target_lang: effective_target,
        results,
    }
}

/// 判断端口字符串是否为合法 TCP 端口 (`1..=65535`)。
fn is_valid_loopback_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

/// 判断 URL 是否指向本机环回地址（本地 Ollama / 测试桩免 Key 放行）。
///
/// 严格校验 scheme 后的 authority（按 `/`、`?`、`#`、`\` 截断），拒绝 `@` userinfo 混淆、
/// 后缀域名拼接（如 `[::1].evil.example.com`）与非法端口。
pub fn is_loopback_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || authority.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return false;
    }
    if authority.starts_with('[') {
        return authority == "[::1]"
            || authority
                .strip_prefix("[::1]:")
                .is_some_and(is_valid_loopback_port);
    }
    match authority.split_once(':') {
        Some((host, port)) => matches!(host, "localhost" | "127.0.0.1") && is_valid_loopback_port(port),
        None => matches!(authority, "localhost" | "127.0.0.1"),
    }
}

/// 判断 URL 是否指向官方内置免 Key 公网端点（`index-translate.bilibili.com`）。
pub fn is_keyless_public_openai_url(url: &str) -> bool {
    let trimmed = url.trim().to_ascii_lowercase();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', ':']).next().unwrap_or_default();
    host == INDEX_TRANSLATE_HOST
}

/// 规范化 OpenAI 兼容 `/chat/completions` 接口地址。
pub fn normalize_openai_chat_url(base_url: &str) -> Option<String> {
    let mut url = base_url.trim().trim_end_matches('/').to_string();
    let low = url.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    let rest = low
        .strip_prefix("https://")
        .or_else(|| low.strip_prefix("http://"))?;
    if rest.split(['/', '?']).next().unwrap_or_default().is_empty() {
        return None;
    }
    if low.ends_with("/chat/completions") {
        Some(url)
    } else if low.ends_with("/v1") {
        url.push_str("/chat/completions");
        Some(url)
    } else {
        url.push_str("/v1/chat/completions");
        Some(url)
    }
}

/// 规范化 Anthropic Claude `/v1/messages` 接口地址。
pub fn normalize_claude_messages_url(base_url: &str) -> Option<String> {
    let mut url = base_url.trim().trim_end_matches('/').to_string();
    let low = url.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    let rest = low
        .strip_prefix("https://")
        .or_else(|| low.strip_prefix("http://"))?;
    if rest.split(['/', '?']).next().unwrap_or_default().is_empty() {
        return None;
    }
    if low.ends_with("/messages") {
        Some(url)
    } else if low.ends_with("/v1") {
        url.push_str("/messages");
        Some(url)
    } else {
        url.push_str("/v1/messages");
        Some(url)
    }
}

/// 规范化 DeepL 端点地址（空值时自动按 `:fx` 后缀区分 Free / Pro）。
pub fn normalize_deepl_url(custom_base_url: &str, api_key: &str) -> Option<String> {
    let trimmed = custom_base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        let is_free = api_key.trim().to_ascii_lowercase().ends_with(":fx");
        return Some(
            if is_free {
                "https://api-free.deepl.com/v2/translate"
            } else {
                "https://api.deepl.com/v2/translate"
            }
            .to_string(),
        );
    }
    let low = trimmed.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return None;
    }
    if low.ends_with("/translate") {
        Some(trimmed.to_string())
    } else if low.ends_with("/v2") {
        Some(format!("{trimmed}/translate"))
    } else {
        Some(format!("{trimmed}/v2/translate"))
    }
}

/// 计算 OpenAI 兼容通道模型自适应分批与安全并发策略。
pub fn resolve_openai_batch_policy(
    full_url: &str,
    model: &str,
    configured_timeout_ms: i32,
) -> OpenAiBatchPolicy {
    let clamped = configured_timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
    if is_keyless_public_openai_url(full_url) {
        let low = model.trim().to_ascii_lowercase();
        let (max_chars, max_items, min_to) = if low.contains("35b") {
            (1_600, 8, 25_000)
        } else if low.contains("2b") {
            (3_200, 18, 15_000)
        } else {
            (2_400, 12, 20_000)
        };
        return OpenAiBatchPolicy {
            max_chars_per_batch: max_chars,
            max_items_per_batch: max_items,
            effective_timeout_ms: clamped.max(min_to).clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            max_concurrency: 2,
        };
    }
    if is_loopback_http_url(full_url) {
        return OpenAiBatchPolicy {
            max_chars_per_batch: 2_800,
            max_items_per_batch: 12,
            effective_timeout_ms: clamped.max(25_000).clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            max_concurrency: 1,
        };
    }
    OpenAiBatchPolicy {
        max_chars_per_batch: 4_500,
        max_items_per_batch: 20,
        effective_timeout_ms: clamped,
        max_concurrency: 2,
    }
}

#[cfg(test)]
mod tests {
    use super::is_loopback_http_url;

    #[test]
    fn loopback_http_url_allows_valid_hosts_and_blocks_userinfo_or_suffix_bypass() {
        assert!(is_loopback_http_url("http://127.0.0.1"));
        assert!(is_loopback_http_url("http://127.0.0.1:11434/v1/chat/completions"));
        assert!(is_loopback_http_url("https://LOCALHOST:8080/batch?a=1#frag"));
        assert!(is_loopback_http_url("http://[::1]"));
        assert!(is_loopback_http_url("http://[::1]:8080/api"));

        assert!(!is_loopback_http_url("http://[::1].evil.example.com/steal"));
        assert!(!is_loopback_http_url("http://127.0.0.1:80@evil.example.com/steal"));
        assert!(!is_loopback_http_url("http://localhost:pass@evil.example.com/steal"));
        assert!(!is_loopback_http_url("http://localhost.evil.example.com/steal"));
        assert!(!is_loopback_http_url("http://127.0.0.1.evil.example.com/steal"));
        assert!(!is_loopback_http_url("http://127.0.0.1:99999/steal"));
        assert!(!is_loopback_http_url("http://127.0.0.1:/steal"));
        assert!(!is_loopback_http_url("http://[::1]evil/steal"));
        assert!(!is_loopback_http_url("ftp://127.0.0.1/steal"));
    }
}
