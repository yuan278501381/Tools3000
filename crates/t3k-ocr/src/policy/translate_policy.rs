//! Issue `#552` 多引擎并行调度、双向自动互译与 11 类 BYOK 凭据严格物理隔离策略（SSOT）。
//!
//! 职责：
//! 1. 定义 11 类独立服务槽位 + 顶层 `auto_free` 枚举与常量单一事实源；
//! 2. 实现 `#552` 双向自动互译（源语 `auto` 且目标语 == 第一目标语时自动反向译为 `secondary_target_lang`）；
//! 3. 实现 `build_isolated_settings_for_profile` 物理级凭据隔离（清空所有无关厂商密钥，免 Key 公网端点强制零私钥）；
//! 4. 实现 `MultiEngineDispatcher` 并发对照调度（受限最多 4 家独立引擎、互不容灾、客观返回各家译文与耗时）；
//! 5. 实现 Windows DPAPI 密钥加密/解密与脱敏 UI 序列化、防纯掩码回写。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROVIDER_AUTO_FREE: &str = "auto_free";
pub const PROVIDER_INDEX_TRANSLATE: &str = "index_translate";
pub const PROVIDER_EDGE_FREE: &str = "edge_free";
pub const PROVIDER_GOOGLE_FREE: &str = "google_free";
pub const PROVIDER_OPENAI_COMPATIBLE: &str = "openai_compatible";
pub const PROVIDER_DEEPL: &str = "deepl";
pub const PROVIDER_CLAUDE: &str = "claude";
pub const PROVIDER_NIUTRANS: &str = "niutrans";
pub const PROVIDER_BAIDU: &str = "baidu";
pub const PROVIDER_TENCENT_TMT: &str = "tencent_tmt";
pub const PROVIDER_VOLC_TRANSLATE: &str = "volc_translate";
pub const PROVIDER_AZURE_TRANSLATOR: &str = "azure_translator";

/// 全部 11 类受支持的独立服务槽位 kind（单一事实源）。
pub const SUPPORTED_PROFILE_KINDS: [&str; 11] = [
    PROVIDER_INDEX_TRANSLATE,
    PROVIDER_EDGE_FREE,
    PROVIDER_GOOGLE_FREE,
    PROVIDER_OPENAI_COMPATIBLE,
    PROVIDER_DEEPL,
    PROVIDER_CLAUDE,
    PROVIDER_NIUTRANS,
    PROVIDER_BAIDU,
    PROVIDER_TENCENT_TMT,
    PROVIDER_VOLC_TRANSLATE,
    PROVIDER_AZURE_TRANSLATOR,
];

pub const PROFILE_ID_INDEX_TRANSLATE: &str = "builtin_index_translate";
pub const PROFILE_ID_EDGE_FREE: &str = "builtin_edge_free";
pub const PROFILE_ID_GOOGLE_FREE: &str = "builtin_google_free";
pub const PROFILE_ID_OPENAI_LEGACY: &str = "legacy_openai_compatible";
pub const PROFILE_ID_DEEPL_LEGACY: &str = "legacy_deepl";
pub const PROFILE_ID_CLAUDE_LEGACY: &str = "legacy_claude";

pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_CLAUDE_BASE_URL: &str = "https://api.anthropic.com/v1";
pub const DEFAULT_CLAUDE_MODEL: &str = "claude-3-5-haiku-latest";
pub const INDEX_TRANSLATE_HOST: &str = "index-translate.bilibili.com";
pub const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";
pub const INDEX_TRANSLATE_DEFAULT_MODEL: &str = "Index-Translate-9B";

pub const DEFAULT_NIUTRANS_BASE_URL: &str = "https://api.niutrans.com/NiuTransServer/translation";
pub const DEFAULT_BAIDU_BASE_URL: &str = "https://fanyi-api.baidu.com/api/trans/vip/translate";
pub const DEFAULT_TENCENT_TMT_BASE_URL: &str = "https://tmt.tencentcloudapi.com/";
pub const DEFAULT_TENCENT_TMT_REGION: &str = "ap-guangzhou";
pub const DEFAULT_VOLC_TRANSLATE_BASE_URL: &str = "https://translate.volcengineapi.com/";
pub const DEFAULT_VOLC_TRANSLATE_REGION: &str = "cn-north-1";
pub const DEFAULT_AZURE_TRANSLATOR_BASE_URL: &str =
    "https://api.cognitive.microsofttranslator.com/translate";

pub const DEFAULT_TIMEOUT_MS: i32 = 15_000;
pub const MIN_TIMEOUT_MS: i32 = 3_000;
pub const MAX_TIMEOUT_MS: i32 = 60_000;
pub const MAX_GLOSSARY_ENTRIES: usize = 120;
pub const MAX_COMPARE_ENGINES: usize = 4;
pub const MAX_TRANSLATION_PROFILES: usize = 32;
pub const AUTO_CJK_THRESHOLD_RATIO: f32 = 0.28;

/// 翻译提供方分类枚举（覆盖 `auto_free` + 11 类槽位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationProviderKind {
    AutoFree,
    OpenAiCompatible,
    DeepL,
    Claude,
    NiuTrans,
    Baidu,
    TencentTmt,
    VolcTranslate,
    AzureTranslator,
    IndexTranslate,
    EdgeFree,
    GoogleFree,
}

impl TranslationProviderKind {
    pub fn parse(raw: &str) -> Self {
        match normalize_profile_kind(raw).as_str() {
            PROVIDER_OPENAI_COMPATIBLE => Self::OpenAiCompatible,
            PROVIDER_DEEPL => Self::DeepL,
            PROVIDER_CLAUDE => Self::Claude,
            PROVIDER_NIUTRANS => Self::NiuTrans,
            PROVIDER_BAIDU => Self::Baidu,
            PROVIDER_TENCENT_TMT => Self::TencentTmt,
            PROVIDER_VOLC_TRANSLATE => Self::VolcTranslate,
            PROVIDER_AZURE_TRANSLATOR => Self::AzureTranslator,
            PROVIDER_INDEX_TRANSLATE => Self::IndexTranslate,
            PROVIDER_EDGE_FREE => Self::EdgeFree,
            PROVIDER_GOOGLE_FREE => Self::GoogleFree,
            _ => Self::AutoFree,
        }
    }
}

/// 独立翻译服务槽位（严格物理隔离各厂商凭据，杜绝 Key 串台）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProfile {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub app_id: String,
    pub region: String,
    pub enabled: bool,
    pub priority: i32,
}

impl Default for TranslationProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: String::new(),
            display_name: String::new(),
            base_url: String::new(),
            model: String::new(),
            api_key: String::new(),
            app_id: String::new(),
            region: String::new(),
            enabled: true,
            priority: 0,
        }
    }
}

/// 持久化翻译配置快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationSettings {
    pub provider: String,
    pub free_primary: String,
    pub target_lang: String,
    pub secondary_target_lang: String,
    pub openai_base_url: String,
    pub openai_api_key: String,
    pub openai_model: String,
    pub deepl_base_url: String,
    pub deepl_api_key: String,
    pub claude_base_url: String,
    pub claude_api_key: String,
    pub claude_model: String,
    pub prompt_preset: String,
    pub custom_system_prompt: String,
    pub glossary_text: String,
    pub compare_engines: Vec<String>,
    pub profiles: Vec<TranslationProfile>,
    pub active_profile_id: String,
    pub timeout_ms: i32,
}

impl Default for TranslationSettings {
    fn default() -> Self {
        Self {
            provider: PROVIDER_OPENAI_COMPATIBLE.to_string(),
            free_primary: "edge".to_string(),
            target_lang: "auto".to_string(),
            secondary_target_lang: "en".to_string(),
            openai_base_url: INDEX_TRANSLATE_BASE_URL.to_string(),
            openai_api_key: String::new(),
            openai_model: INDEX_TRANSLATE_DEFAULT_MODEL.to_string(),
            deepl_base_url: String::new(),
            deepl_api_key: String::new(),
            claude_base_url: DEFAULT_CLAUDE_BASE_URL.to_string(),
            claude_api_key: String::new(),
            claude_model: DEFAULT_CLAUDE_MODEL.to_string(),
            prompt_preset: "accurate".to_string(),
            custom_system_prompt: String::new(),
            glossary_text: String::new(),
            compare_engines: vec![
                PROVIDER_INDEX_TRANSLATE.to_string(),
                PROVIDER_EDGE_FREE.to_string(),
                PROVIDER_GOOGLE_FREE.to_string(),
            ],
            profiles: Vec::new(),
            active_profile_id: String::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }
}

/// 单引擎对照结果。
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

/// 可插拔单引擎翻译执行器契约（DIP 倒置，便于离线单测与真实 WinHTTP 引擎解耦）。
pub trait TranslationExecutor: Send + Sync {
    fn translate_single(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        isolated_settings: &TranslationSettings,
        cancel_flag: Option<&AtomicBool>,
    ) -> Result<(String, String), (String, String)>;
}

/// 规范化槽位 kind 别名。
pub fn normalize_profile_kind(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "openai" => PROVIDER_OPENAI_COMPATIBLE.to_string(),
        "free_auto" => PROVIDER_AUTO_FREE.to_string(),
        "edge" | "free_edge" | "microsoft_edge" => PROVIDER_EDGE_FREE.to_string(),
        "google" | "free_google" => PROVIDER_GOOGLE_FREE.to_string(),
        "bilibili" => PROVIDER_INDEX_TRANSLATE.to_string(),
        "tencent" => PROVIDER_TENCENT_TMT.to_string(),
        "volc" | "volcengine" => PROVIDER_VOLC_TRANSLATE.to_string(),
        "azure" => PROVIDER_AZURE_TRANSLATOR.to_string(),
        other => other.to_string(),
    }
}

pub fn is_supported_profile_kind(kind: &str) -> bool {
    SUPPORTED_PROFILE_KINDS.contains(&kind)
}

pub fn is_supported_provider_id(provider: &str) -> bool {
    provider == PROVIDER_AUTO_FREE || is_supported_profile_kind(provider)
}

pub fn is_regional_provider_kind(kind: &str) -> bool {
    matches!(
        kind,
        PROVIDER_NIUTRANS
            | PROVIDER_BAIDU
            | PROVIDER_TENCENT_TMT
            | PROVIDER_VOLC_TRANSLATE
            | PROVIDER_AZURE_TRANSLATOR
    )
}

pub fn default_region_for_kind(kind: &str) -> &'static str {
    match kind {
        PROVIDER_TENCENT_TMT => DEFAULT_TENCENT_TMT_REGION,
        PROVIDER_VOLC_TRANSLATE => DEFAULT_VOLC_TRANSLATE_REGION,
        _ => "",
    }
}

/// 判断 URL 是否指向本机环回地址（本地 Ollama 免 Key 放行）。
pub fn is_loopback_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    let rest = if let Some(r) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))
    {
        r
    } else if let Some(r) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
    {
        r
    } else {
        return false;
    };
    if rest.to_ascii_lowercase().starts_with("[::1]") {
        return true;
    }
    let host = rest
        .split(['/', '?', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

/// 判断 URL 是否指向内置免 Key 公网端点（如 `index-translate.bilibili.com`）。
pub fn is_keyless_public_openai_url(url: &str) -> bool {
    let trimmed = url.trim();
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
    else {
        return false;
    };
    let host = rest
        .split(['/', '?', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == INDEX_TRANSLATE_HOST
}

/// 规范化语言代码（与 Tools3000 16 语种及主流翻译引擎代码对齐）。
pub fn canonicalize_language_code(raw: &str) -> String {
    let low = raw.trim().replace('_', "-").to_ascii_lowercase();
    if low.is_empty() || low == "auto" {
        return "auto".to_string();
    }
    match low.as_str() {
        "zh" | "zh-cn" | "zh-hans" | "zh-sg" => "zh-CN".to_string(),
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" => "zh-TW".to_string(),
        "en" | "en-us" | "en-gb" => "en".to_string(),
        "ja" | "jp" | "ja-jp" => "ja".to_string(),
        "ko" | "kr" | "ko-kr" => "ko".to_string(),
        "ru" | "ru-ru" => "ru".to_string(),
        "ar" | "ar-sa" => "ar".to_string(),
        "fr" | "fr-fr" => "fr".to_string(),
        "de" | "de-de" => "de".to_string(),
        "es" | "es-es" => "es".to_string(),
        "pt" | "pt-br" | "pt-pt" => "pt".to_string(),
        "it" | "it-it" => "it".to_string(),
        "th" | "th-th" => "th".to_string(),
        "vi" | "vi-vn" => "vi".to_string(),
        "id" | "id-id" => "id".to_string(),
        "tr" | "tr-tr" => "tr".to_string(),
        "pl" | "pl-pl" => "pl".to_string(),
        _ => low,
    }
}

#[derive(Default)]
struct ScriptStats {
    han: usize,
    kana: usize,
    hangul: usize,
    cyrillic: usize,
    arabic: usize,
    latin: usize,
    total_letters: usize,
}

fn analyze_script_stats(texts: &[String]) -> ScriptStats {
    let mut s = ScriptStats::default();
    for text in texts {
        for ch in text.chars() {
            let cp = ch as u32;
            if (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp) {
                s.han += 1;
                s.total_letters += 1;
            } else if (0x3040..=0x30FF).contains(&cp) || (0x31F0..=0x31FF).contains(&cp) {
                s.kana += 1;
                s.total_letters += 1;
            } else if (0xAC00..=0xD7AF).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
                s.hangul += 1;
                s.total_letters += 1;
            } else if (0x0400..=0x04FF).contains(&cp) {
                s.cyrillic += 1;
                s.total_letters += 1;
            } else if (0x0600..=0x06FF).contains(&cp)
                || (0x0750..=0x077F).contains(&cp)
                || (0x08A0..=0x08FF).contains(&cp)
            {
                s.arabic += 1;
                s.total_letters += 1;
            } else if ch.is_ascii_alphabetic()
                || (0x00C0..=0x024F).contains(&cp)
                || (0x1E00..=0x1EFF).contains(&cp)
            {
                s.latin += 1;
                s.total_letters += 1;
            }
        }
    }
    s
}

/// 智能双向目标语种判定：当源文本已属于主目标语种时自动切换至副目标语种 `secondary_target_lang`。
pub fn resolve_effective_target_language(
    texts: &[String],
    configured_target_lang: &str,
    secondary_target_lang: &str,
    ui_language_code: &str,
) -> String {
    let cfg_target = canonicalize_language_code(configured_target_lang);
    let mut primary = if cfg_target.is_empty() || cfg_target == "auto" {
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
    let han_ratio = stats.han as f32 / total;
    let kana_ratio = stats.kana as f32 / total;
    let hangul_ratio = stats.hangul as f32 / total;
    let cyrillic_ratio = stats.cyrillic as f32 / total;
    let arabic_ratio = stats.arabic as f32 / total;
    let latin_ratio = stats.latin as f32 / total;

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
            if cyrillic_ratio >= 0.35 {
                secondary
            } else {
                primary
            }
        }
        "ar" => {
            if arabic_ratio >= 0.35 {
                secondary
            } else {
                primary
            }
        }
        "en" => {
            if latin_ratio >= 0.65 && han_ratio < 0.05 && kana_ratio < 0.05 && hangul_ratio < 0.05 {
                secondary
            } else {
                primary
            }
        }
        _ => primary,
    }
}

/// `#552` 多引擎独立翻译工作台目标语种解析（SSOT）：
/// - 源语为 `"auto"` 且目标语为空、`"auto"` 或规范化后等于有效第一目标语种时，
///   自动调用 `resolve_effective_target_language` 触发反向互译至 `secondary_target_lang`；
/// - 显式指定非自动源语或手动切换为不同于第一目标语种的第三语种时，严格锁定用户选语。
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
        canon_target_override
    } else {
        effective_primary
    }
}

/// 清洗并约束单个服务槽位（免 Key 公益端点强制清空私钥，杜绝私钥外泄）。
pub fn sanitize_profile_for_storage(raw: &TranslationProfile) -> TranslationProfile {
    let mut p = TranslationProfile {
        id: raw.id.trim().to_string(),
        kind: normalize_profile_kind(&raw.kind),
        display_name: raw.display_name.trim().chars().take(128).collect(),
        base_url: raw.base_url.trim().to_string(),
        model: raw.model.trim().to_string(),
        api_key: raw.api_key.trim().to_string(),
        app_id: raw.app_id.trim().to_string(),
        region: raw.region.trim().to_string(),
        enabled: raw.enabled,
        priority: raw.priority.clamp(-1000, 10_000),
    };
    if !is_supported_profile_kind(&p.kind) {
        p.kind.clear();
    }
    match p.kind.as_str() {
        PROVIDER_INDEX_TRANSLATE => {
            p.base_url = INDEX_TRANSLATE_BASE_URL.to_string();
            if p.model.is_empty() {
                p.model = INDEX_TRANSLATE_DEFAULT_MODEL.to_string();
            }
            p.api_key.clear();
            p.app_id.clear();
        }
        PROVIDER_EDGE_FREE | PROVIDER_GOOGLE_FREE => {
            p.base_url.clear();
            p.model.clear();
            p.api_key.clear();
            p.app_id.clear();
            p.region.clear();
        }
        PROVIDER_OPENAI_COMPATIBLE => {
            if is_keyless_public_openai_url(&p.base_url) {
                p.api_key.clear();
                p.app_id.clear();
            }
        }
        kind if is_regional_provider_kind(kind) && p.region.is_empty() => {
            p.region = default_region_for_kind(kind).to_string();
        }
        _ => {}
    }
    p
}

/// 物理级凭据隔离：构造仅含目标槽位自身凭据的配置副本，清空一切无关厂商密钥，杜绝 Key 串台。
pub fn build_isolated_settings_for_profile(
    base_settings: &TranslationSettings,
    profile: &TranslationProfile,
) -> TranslationSettings {
    let clean = sanitize_profile_for_storage(profile);
    let mut isolated = base_settings.clone();
    isolated.profiles = vec![clean.clone()];
    isolated.active_profile_id = clean.id.clone();
    isolated.openai_base_url.clear();
    isolated.openai_api_key.clear();
    isolated.openai_model.clear();
    isolated.deepl_base_url.clear();
    isolated.deepl_api_key.clear();
    isolated.claude_base_url.clear();
    isolated.claude_api_key.clear();
    isolated.claude_model.clear();

    match clean.kind.as_str() {
        PROVIDER_INDEX_TRANSLATE => {
            isolated.provider = PROVIDER_INDEX_TRANSLATE.to_string();
            isolated.openai_base_url = INDEX_TRANSLATE_BASE_URL.to_string();
            isolated.openai_model = if clean.model.is_empty() {
                INDEX_TRANSLATE_DEFAULT_MODEL.to_string()
            } else {
                clean.model
            };
        }
        PROVIDER_EDGE_FREE => {
            isolated.provider = PROVIDER_EDGE_FREE.to_string();
            isolated.free_primary = "edge".to_string();
        }
        PROVIDER_GOOGLE_FREE => {
            isolated.provider = PROVIDER_GOOGLE_FREE.to_string();
            isolated.free_primary = "google".to_string();
        }
        PROVIDER_OPENAI_COMPATIBLE => {
            isolated.provider = PROVIDER_OPENAI_COMPATIBLE.to_string();
            isolated.openai_base_url = if clean.base_url.is_empty() {
                DEFAULT_OPENAI_BASE_URL.to_string()
            } else {
                clean.base_url
            };
            isolated.openai_model = if clean.model.is_empty() {
                DEFAULT_OPENAI_MODEL.to_string()
            } else {
                clean.model
            };
            isolated.openai_api_key = if is_keyless_public_openai_url(&isolated.openai_base_url) {
                String::new()
            } else {
                clean.api_key
            };
        }
        PROVIDER_DEEPL => {
            isolated.provider = PROVIDER_DEEPL.to_string();
            isolated.deepl_base_url = clean.base_url;
            isolated.deepl_api_key = clean.api_key;
        }
        PROVIDER_CLAUDE => {
            isolated.provider = PROVIDER_CLAUDE.to_string();
            isolated.claude_base_url = if clean.base_url.is_empty() {
                DEFAULT_CLAUDE_BASE_URL.to_string()
            } else {
                clean.base_url
            };
            isolated.claude_model = if clean.model.is_empty() {
                DEFAULT_CLAUDE_MODEL.to_string()
            } else {
                clean.model
            };
            isolated.claude_api_key = clean.api_key;
        }
        other => {
            isolated.provider = other.to_string();
        }
    }
    isolated
}

/// 前端密钥脱敏掩码（严禁在多字节 UTF-8 字符内部截断）。
pub fn mask_api_key_for_ui(plain_secret: &str) -> String {
    let chars: Vec<char> = plain_secret
        .trim()
        .chars()
        .filter(|&c| (c as u32) >= 0x20 && (c as u32) != 0x7F)
        .collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 8 {
        return "********".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

fn is_pure_mask_placeholder(raw: &str) -> bool {
    let mut mask_count = 0usize;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(
            ch,
            '*' | '\u{2022}' | '\u{25CF}' | '\u{00B7}' | '\u{2219}' | '\u{2217}' | '\u{FF0A}'
        ) {
            mask_count += 1;
        } else {
            return false;
        }
    }
    mask_count > 0
}

fn is_valid_profile_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// 将槽位列表脱敏序列化为 UI JSON（严禁泄露明文 `apiKey` / `appId` 或 DPAPI 密文）。
pub fn serialize_profiles_for_ui_json(profiles: &[TranslationProfile]) -> Value {
    let arr: Vec<Value> = profiles
        .iter()
        .map(sanitize_profile_for_storage)
        .filter(|p| is_valid_profile_id(&p.id) && !p.kind.is_empty())
        .map(|p| {
            json!({
                "id": p.id,
                "kind": p.kind,
                "displayName": p.display_name,
                "baseUrl": p.base_url,
                "model": p.model,
                "region": p.region,
                "enabled": p.enabled,
                "priority": p.priority,
                "hasApiKey": !p.api_key.is_empty(),
                "apiKeyMasked": mask_api_key_for_ui(&p.api_key),
                "hasAppId": !p.app_id.is_empty(),
                "appIdMasked": mask_api_key_for_ui(&p.app_id),
            })
        })
        .collect();
    Value::Array(arr)
}

/// 从 UI JSON 安全合并槽位列表（仅同 `id` 且同 `kind` 允许继承旧密钥；拒收纯掩码覆盖真密钥）。
pub fn merge_profiles_from_ui_json(
    profiles_json: &str,
    existing: &[TranslationProfile],
) -> Result<Vec<TranslationProfile>, String> {
    let doc: Value =
        serde_json::from_str(profiles_json).map_err(|_| "invalid profiles json".to_string())?;
    let arr = doc
        .as_array()
        .ok_or_else(|| "profiles must be an array".to_string())?;
    if arr.len() > MAX_TRANSLATION_PROFILES {
        return Err("too many translation profiles".to_string());
    }
    let prev_map: HashMap<&str, &TranslationProfile> =
        existing.iter().map(|p| (p.id.as_str(), p)).collect();

    let mut merged = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| "profile item must be an object".to_string())?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !is_valid_profile_id(&id) {
            return Err(format!("invalid profile id: {id}"));
        }
        if merged.iter().any(|p: &TranslationProfile| p.id == id) {
            return Err(format!("duplicate profile id: {id}"));
        }
        let raw_kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
        let kind = normalize_profile_kind(raw_kind);
        if !is_supported_profile_kind(&kind) {
            return Err(format!("unsupported profile kind: {kind}"));
        }
        let prev = prev_map.get(id.as_str()).copied();
        let can_inherit = prev.is_some_and(|p| p.kind == kind);

        let resolve_secret = |field: &str, clear_field: &str, prev_val: &str| -> String {
            if obj.get(clear_field).and_then(Value::as_bool).unwrap_or(false) {
                return String::new();
            }
            if let Some(sub) = obj.get(field).and_then(Value::as_str) {
                let s = sub.trim();
                let masked_prev = if can_inherit && !prev_val.is_empty() {
                    mask_api_key_for_ui(prev_val)
                } else {
                    String::new()
                };
                if s.is_empty()
                    || is_pure_mask_placeholder(s)
                    || (!masked_prev.is_empty() && s == masked_prev)
                {
                    if can_inherit {
                        return prev_val.to_string();
                    }
                    return String::new();
                }
                return s.to_string();
            }
            if can_inherit {
                prev_val.to_string()
            } else {
                String::new()
            }
        };

        let next = TranslationProfile {
            id,
            kind,
            display_name: obj
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map(|p| p.display_name.clone()).unwrap_or_default()),
            base_url: obj
                .get("baseUrl")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map(|p| p.base_url.clone()).unwrap_or_default()),
            model: obj
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map(|p| p.model.clone()).unwrap_or_default()),
            region: obj
                .get("region")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map(|p| p.region.clone()).unwrap_or_default()),
            enabled: obj
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| prev.map(|p| p.enabled).unwrap_or(true)),
            priority: obj
                .get("priority")
                .and_then(Value::as_i64)
                .map(|v| v as i32)
                .unwrap_or_else(|| prev.map(|p| p.priority).unwrap_or(i as i32)),
            api_key: resolve_secret(
                "apiKey",
                "clearApiKey",
                prev.map(|p| p.api_key.as_str()).unwrap_or(""),
            ),
            app_id: resolve_secret(
                "appId",
                "clearAppId",
                prev.map(|p| p.app_id.as_str()).unwrap_or(""),
            ),
        };
        merged.push(sanitize_profile_for_storage(&next));
    }
    Ok(merged)
}

/// 过滤并归一化参与多引擎同屏并行对照的引擎集合（受限上限 4 家、严禁复活禁用槽位）。
pub fn sanitize_compare_engines(
    requested: &[String],
    profiles: &[TranslationProfile],
) -> Vec<String> {
    let has_enabled = profiles.iter().any(|p| p.enabled && !p.id.is_empty());
    let mut out = Vec::with_capacity(MAX_COMPARE_ENGINES);

    for raw in requested {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resolved = if let Some(p) = profiles.iter().find(|p| p.id == trimmed) {
            if !has_enabled || p.enabled {
                Some(p.id.clone())
            } else {
                None
            }
        } else {
            let norm_kind = normalize_profile_kind(trimmed);
            if has_enabled {
                profiles
                    .iter()
                    .filter(|p| p.enabled && p.kind == norm_kind)
                    .min_by_key(|p| p.priority)
                    .map(|p| p.id.clone())
            } else if is_supported_profile_kind(&norm_kind) {
                Some(norm_kind)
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

/// 解析专业术语表文本（支持 `A = B` / `A -> B` / `A: B`，上限 120 条）。
pub fn parse_glossary_entries(glossary_text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in glossary_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let split = line
            .split_once("->")
            .or_else(|| line.split_once('='))
            .or_else(|| line.split_once(':'));
        if let Some((src, dst)) = split {
            let s = src.trim();
            let d = dst.trim();
            if !s.is_empty() && !d.is_empty() {
                out.push((s.to_string(), d.to_string()));
                if out.len() >= MAX_GLOSSARY_ENTRIES {
                    break;
                }
            }
        }
    }
    out
}

/// 多引擎同屏并行对照调度器（最多 4 家并发，每家物理隔离凭据、互不容灾）。
pub struct MultiEngineDispatcher;

impl MultiEngineDispatcher {
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch<E: TranslationExecutor>(
        executor: &E,
        text: &str,
        engine_ids: &[String],
        source_lang_override: &str,
        target_lang_override: &str,
        ui_language_code: &str,
        base_settings: &TranslationSettings,
        cancel_flag: Option<&AtomicBool>,
    ) -> MultiEngineTranslateResult {
        let cleaned = text.trim();
        let effective_source = canonicalize_language_code(source_lang_override);
        let single_vec = vec![cleaned.to_string()];
        let effective_target = resolve_multi_engine_effective_target_language(
            &single_vec,
            source_lang_override,
            target_lang_override,
            &base_settings.target_lang,
            &base_settings.secondary_target_lang,
            ui_language_code,
        );

        let mut engines = sanitize_compare_engines(engine_ids, &base_settings.profiles);
        if engines.is_empty() {
            engines = sanitize_compare_engines(&base_settings.compare_engines, &base_settings.profiles);
        }
        if engines.is_empty() {
            engines = vec![
                PROVIDER_INDEX_TRANSLATE.to_string(),
                PROVIDER_EDGE_FREE.to_string(),
                PROVIDER_GOOGLE_FREE.to_string(),
            ];
        }

        let results: Vec<SingleEngineTranslateResult> = std::thread::scope(|s| {
            let handles: Vec<_> = engines
                .iter()
                .map(|engine_id| {
                    let target_ref = effective_target.as_str();
                    let source_ref = effective_source.as_str();
                    s.spawn(move || {
                        let t0 = Instant::now();
                        if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
                            return SingleEngineTranslateResult {
                                provider_id: engine_id.clone(),
                                display_name: engine_id.clone(),
                                success: false,
                                error_code: "cancelled".to_string(),
                                ..Default::default()
                            };
                        }
                        let (display_name, isolated) =
                            if let Some(prof) = base_settings.profiles.iter().find(|p| p.id == *engine_id)
                            {
                                let name = if prof.display_name.is_empty() {
                                    prof.kind.clone()
                                } else {
                                    prof.display_name.clone()
                                };
                                (name, build_isolated_settings_for_profile(base_settings, prof))
                            } else {
                                let synthetic = TranslationProfile {
                                    id: engine_id.clone(),
                                    kind: normalize_profile_kind(engine_id),
                                    display_name: engine_id.clone(),
                                    ..Default::default()
                                };
                                (
                                    engine_id.clone(),
                                    build_isolated_settings_for_profile(base_settings, &synthetic),
                                )
                            };

                        match executor.translate_single(
                            cleaned,
                            source_ref,
                            target_ref,
                            &isolated,
                            cancel_flag,
                        ) {
                            Ok((translated_text, detected)) => SingleEngineTranslateResult {
                                provider_id: engine_id.clone(),
                                display_name,
                                success: true,
                                translated_text,
                                detected_source_lang: detected,
                                elapsed_ms: t0.elapsed().as_millis().min(u32::MAX as u128) as u32,
                                error_code: String::new(),
                                error_detail: String::new(),
                            },
                            Err((code, detail)) => SingleEngineTranslateResult {
                                provider_id: engine_id.clone(),
                                display_name,
                                success: false,
                                translated_text: String::new(),
                                detected_source_lang: String::new(),
                                elapsed_ms: t0.elapsed().as_millis().min(u32::MAX as u128) as u32,
                                error_code: code,
                                error_detail: detail,
                            },
                        }
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });

        let any_success = results.iter().any(|r| r.success);
        let detected_source_lang = results
            .iter()
            .find(|r| r.success && !r.detected_source_lang.is_empty())
            .map(|r| r.detected_source_lang.clone())
            .unwrap_or_default();

        MultiEngineTranslateResult {
            any_success,
            detected_source_lang,
            effective_target_lang: effective_target,
            results,
        }
    }
}

/// Windows DPAPI 凭据加密（返回 `"dpapi:<hex>"`；非空明文绝不直接回传给持久层）。
pub fn protect_secret_dpapi(plain_secret: &str) -> Result<String, String> {
    if plain_secret.is_empty() {
        return Ok(String::new());
    }
    if plain_secret.starts_with("dpapi:") {
        return Ok(plain_secret.to_string());
    }
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    let bytes = plain_secret.as_bytes();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            windows::core::w!("Tools3000.TranslateKey"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    ok.map_err(|e| format!("CryptProtectData failed: {e}"))?;
    let cipher = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let mut hex = String::with_capacity(6 + cipher.len() * 2);
    hex.push_str("dpapi:");
    for b in cipher {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02X}");
    }
    unsafe {
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out_blob.pbData.cast(),
        )));
    }
    Ok(hex)
}

/// Windows DPAPI 凭据解密（仅支持 `"dpapi:<hex>"`，其余按明文原样返回）。
pub fn unprotect_secret_dpapi(stored_secret: &str) -> Result<String, String> {
    if stored_secret.is_empty() {
        return Ok(String::new());
    }
    let Some(hex_body) = stored_secret.strip_prefix("dpapi:") else {
        return Ok(stored_secret.to_string());
    };
    if !hex_body.len().is_multiple_of(2) || hex_body.is_empty() {
        return Err("invalid dpapi hex payload".to_string());
    }
    let mut cipher = Vec::with_capacity(hex_body.len() / 2);
    for pair in hex_body.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).map_err(|_| "invalid utf8 hex".to_string())?;
        let b = u8::from_str_radix(s, 16).map_err(|_| "invalid hex byte".to_string())?;
        cipher.push(b);
    }

    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    ok.map_err(|e| format!("CryptUnprotectData failed: {e}"))?;
    let plain_slice =
        unsafe { std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize) };
    let plain = String::from_utf8_lossy(plain_slice).into_owned();
    // 释放前归零明文堆缓冲防残留
    plain_slice.fill(0);
    unsafe {
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out_blob.pbData.cast(),
        )));
    }
    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_552_bidirectional_reverse_translation_and_explicit_lock() {
        // 源语 auto + 目标语 == 第一目标语 (zh-CN) + 输入中文 -> 自动反向译为副目标语 (en)
        let zh = vec!["你好世界，欢迎使用效率工具".to_string()];
        assert_eq!(
            resolve_multi_engine_effective_target_language(&zh, "auto", "zh-CN", "auto", "en", "zh-CN"),
            "en"
        );
        // 输入英文 -> 保持第一目标语 (zh-CN)
        let en = vec!["Hello world from Tools3000".to_string()];
        assert_eq!(
            resolve_multi_engine_effective_target_language(&en, "auto", "zh-CN", "auto", "en", "zh-CN"),
            "zh-CN"
        );
        // 用户手动切换到第三语种 (ja) -> 严格锁定 ja，不反向互译
        assert_eq!(
            resolve_multi_engine_effective_target_language(&zh, "auto", "ja", "auto", "en", "zh-CN"),
            "ja"
        );
        // 用户显式指定源语 (en -> zh-CN) -> 严格锁定 zh-CN
        assert_eq!(
            resolve_multi_engine_effective_target_language(&zh, "en", "zh-CN", "auto", "en", "zh-CN"),
            "zh-CN"
        );
    }

    #[test]
    fn eleven_byok_profiles_strict_credential_isolation_and_masked_merge() {
        assert_eq!(SUPPORTED_PROFILE_KINDS.len(), 11);
        let base = TranslationSettings {
            openai_api_key: "sk-openai-secret-12345".into(),
            deepl_api_key: "deepl-secret-key:fx".into(),
            claude_api_key: "sk-ant-secret-99999".into(),
            ..Default::default()
        };

        // 切到免 Key Index-Translate 槽位时，一切私有密钥必须物理清零
        let idx_prof = TranslationProfile {
            id: PROFILE_ID_INDEX_TRANSLATE.into(),
            kind: PROVIDER_INDEX_TRANSLATE.into(),
            api_key: "leaked-key".into(),
            ..Default::default()
        };
        let iso_idx = build_isolated_settings_for_profile(&base, &idx_prof);
        assert!(iso_idx.openai_api_key.is_empty());
        assert!(iso_idx.deepl_api_key.is_empty());
        assert!(iso_idx.claude_api_key.is_empty());
        assert!(iso_idx.profiles[0].api_key.is_empty());

        // 切到 DeepL 槽位时，不得携带 OpenAI / Claude 密钥
        let deepl_prof = TranslationProfile {
            id: "my_deepl".into(),
            kind: PROVIDER_DEEPL.into(),
            api_key: "my-private-deepl-key".into(),
            ..Default::default()
        };
        let iso_deepl = build_isolated_settings_for_profile(&base, &deepl_prof);
        assert_eq!(iso_deepl.deepl_api_key, "my-private-deepl-key");
        assert!(iso_deepl.openai_api_key.is_empty());
        assert!(iso_deepl.claude_api_key.is_empty());

        // UI 脱敏序列化与回写保护：纯掩码不能覆写真密钥，跨 kind 切换不能继承旧密钥
        let ui_json = serialize_profiles_for_ui_json(std::slice::from_ref(&deepl_prof));
        assert!(!ui_json.to_string().contains("my-private-deepl-key"));
        let keep_req = r#"[{"id":"my_deepl","kind":"deepl","apiKey":"********"}]"#;
        let merged =
            merge_profiles_from_ui_json(keep_req, std::slice::from_ref(&deepl_prof)).unwrap();
        assert_eq!(merged[0].api_key, "my-private-deepl-key");

        let cross_kind = r#"[{"id":"my_deepl","kind":"baidu","apiKey":""}]"#;
        let merged_cross = merge_profiles_from_ui_json(cross_kind, &[deepl_prof]).unwrap();
        assert!(merged_cross[0].api_key.is_empty());
    }

    #[test]
    fn multi_engine_parallel_dispatch_isolates_failures_and_credentials() {
        struct MockExec;
        impl TranslationExecutor for MockExec {
            fn translate_single(
                &self,
                text: &str,
                _src: &str,
                target: &str,
                isolated: &TranslationSettings,
                _cancel: Option<&AtomicBool>,
            ) -> Result<(String, String), (String, String)> {
                if isolated.provider == PROVIDER_GOOGLE_FREE {
                    return Err(("rate_limited".into(), "429".into()));
                }
                Ok((format!("[{}:{}] {text}", isolated.provider, target), "zh-CN".into()))
            }
        }

        let base = TranslationSettings::default();
        let res = MultiEngineDispatcher::dispatch(
            &MockExec,
            "你好世界",
            &[
                PROVIDER_INDEX_TRANSLATE.into(),
                PROVIDER_EDGE_FREE.into(),
                PROVIDER_GOOGLE_FREE.into(),
            ],
            "auto",
            "zh-CN",
            "zh-CN",
            &base,
            None,
        );
        assert!(res.any_success);
        assert_eq!(res.effective_target_lang, "en");
        assert_eq!(res.results.len(), 3);
        assert!(res.results[0].success);
        assert!(res.results[1].success);
        assert!(!res.results[2].success);
        assert_eq!(res.results[2].error_code, "rate_limited");
    }

    #[test]
    fn dpapi_roundtrip_protects_and_unprotects_secret() {
        let secret = concat!("sk-", "live-t3k-ocr-2026-test");
        let enc = protect_secret_dpapi(secret).expect("dpapi protect");
        assert!(enc.starts_with("dpapi:"));
        assert!(!enc.contains(secret));
        let dec = unprotect_secret_dpapi(&enc).expect("dpapi unprotect");
        assert_eq!(dec, secret);
    }
}
