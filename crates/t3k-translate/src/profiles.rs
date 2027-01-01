//! 免 Key（Edge 主 / Google 备 + Index-Translate）+ BYOK 11 类独立配置槽位、
//! `build_isolated_settings_for_profile` 凭据隔离、Windows DPAPI 密文存盘与 UI 脱敏遮罩。

use std::collections::HashMap;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use zeroize::Zeroize;

use crate::constants::{
    ALL_SUPPORTED_PROFILE_KINDS, DEFAULT_ALI_TRANSLATE_REGION, DEFAULT_CLAUDE_BASE_URL,
    DEFAULT_CLAUDE_MODEL, DEFAULT_GEMINI_BASE_URL, DEFAULT_GEMINI_MODEL,
    DEFAULT_GOOGLE_API_BASE_URL, DEFAULT_OLLAMA_BASE_URL, DEFAULT_OLLAMA_MODEL,
    DEFAULT_OPENAI_BASE_URL, DEFAULT_OPENAI_MODEL, DEFAULT_PROVIDER,
    DEFAULT_SECONDARY_TARGET_LANG, DEFAULT_SELECTION_ICON_BLACKLIST, DEFAULT_TENCENT_TMT_REGION,
    DEFAULT_TIMEOUT_MS, DEFAULT_VOLC_TRANSLATE_REGION, DPAPI_SECRET_PREFIX, FREE_PRIMARY_EDGE,
    FREE_PRIMARY_GOOGLE, INDEX_TRANSLATE_BASE_URL, INDEX_TRANSLATE_DEFAULT_MODEL,
    MAX_TIMEOUT_MS, MAX_TRANSLATION_PROFILES, MIN_TIMEOUT_MS, PROFILE_ID_CLAUDE_LEGACY,
    PROFILE_ID_DEEPL_LEGACY, PROFILE_ID_EDGE_FREE, PROFILE_ID_GOOGLE_FREE,
    PROFILE_ID_INDEX_TRANSLATE, PROFILE_ID_OPENAI_LEGACY, PROMPT_PRESET_ACCURATE,
    PROVIDER_ALI_TRANSLATE, PROVIDER_AUTO_FREE, PROVIDER_AZURE_TRANSLATOR, PROVIDER_BAIDU,
    PROVIDER_CLAUDE, PROVIDER_DEEPL, PROVIDER_EDGE_FREE, PROVIDER_GEMINI, PROVIDER_GOOGLE_API,
    PROVIDER_GOOGLE_FREE, PROVIDER_INDEX_TRANSLATE, PROVIDER_NIUTRANS, PROVIDER_OLLAMA,
    PROVIDER_OPENAI_COMPATIBLE, PROVIDER_TENCENT_TMT, PROVIDER_VOLC_TRANSLATE, PROVIDER_YOUDAO,
    TARGET_LANG_AUTO,
};
use crate::policy::{
    canonicalize_language_code, is_keyless_public_openai_url, is_loopback_http_url,
    normalize_prompt_preset, sanitize_compare_engines,
};

/// 翻译提供方类型枚举（含 `AutoFree` 与全部 16 类独立槽位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationProviderKind {
    AutoFree = 0,
    OpenAiCompatible = 1,
    DeepL = 2,
    Claude = 3,
    NiuTrans = 4,
    Baidu = 5,
    TencentTmt = 6,
    VolcTranslate = 7,
    AzureTranslator = 8,
    IndexTranslate = 9,
    EdgeFree = 10,
    GoogleFree = 11,
    GoogleApi = 12,
    AliTranslate = 13,
    Youdao = 14,
    Gemini = 15,
    Ollama = 16,
}

impl TranslationProviderKind {
    pub fn parse(raw: &str) -> Self {
        match normalize_profile_kind(raw).as_str() {
            PROVIDER_OPENAI_COMPATIBLE => Self::OpenAiCompatible,
            PROVIDER_DEEPL => Self::DeepL,
            PROVIDER_CLAUDE => Self::Claude,
            PROVIDER_GEMINI => Self::Gemini,
            PROVIDER_OLLAMA => Self::Ollama,
            PROVIDER_NIUTRANS => Self::NiuTrans,
            PROVIDER_BAIDU => Self::Baidu,
            PROVIDER_YOUDAO => Self::Youdao,
            PROVIDER_TENCENT_TMT => Self::TencentTmt,
            PROVIDER_VOLC_TRANSLATE => Self::VolcTranslate,
            PROVIDER_ALI_TRANSLATE => Self::AliTranslate,
            PROVIDER_AZURE_TRANSLATOR => Self::AzureTranslator,
            PROVIDER_INDEX_TRANSLATE => Self::IndexTranslate,
            PROVIDER_EDGE_FREE => Self::EdgeFree,
            PROVIDER_GOOGLE_FREE => Self::GoogleFree,
            PROVIDER_GOOGLE_API => Self::GoogleApi,
            _ => Self::AutoFree,
        }
    }
}

/// 独立翻译服务槽位（彻底隔离各厂商凭据，杜绝切换预设覆写与 Key 串台）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProfile {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub base_url: String,
    pub model: String,
    /// 内存态明文；持久化经 Windows DPAPI 存 `apiKeyEnc`，UI 仅返回脱敏掩码。
    pub api_key: String,
    /// 内存态明文（百度 AppID / 腾讯 SecretId / 火山 AK）；持久化存 `appIdEnc`。
    pub app_id: String,
    pub region: String,
    pub enabled: bool,
    pub priority: i32,
}

impl std::fmt::Debug for TranslationProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationProfile")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("display_name", &self.display_name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field(
                "api_key",
                &if self.api_key.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field(
                "app_id",
                &if self.app_id.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("region", &self.region)
            .field("enabled", &self.enabled)
            .field("priority", &self.priority)
            .finish()
    }
}

impl Drop for TranslationProfile {
    fn drop(&mut self) {
        self.api_key.zeroize();
        self.app_id.zeroize();
    }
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
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub selection_icon_enabled: bool,
    pub selection_icon_blacklist: String,
    pub triple_space_translate_enabled: bool,
    pub vlm_ocr_enabled: bool,
    pub vlm_ocr_model: String,
    pub profiles: Vec<TranslationProfile>,
    pub active_profile_id: String,
    pub timeout_ms: i32,
}

impl std::fmt::Debug for TranslationSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationSettings")
            .field("provider", &self.provider)
            .field("free_primary", &self.free_primary)
            .field("target_lang", &self.target_lang)
            .field("secondary_target_lang", &self.secondary_target_lang)
            .field("openai_base_url", &self.openai_base_url)
            .field(
                "openai_api_key",
                &if self.openai_api_key.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("openai_model", &self.openai_model)
            .field("deepl_base_url", &self.deepl_base_url)
            .field(
                "deepl_api_key",
                &if self.deepl_api_key.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("claude_base_url", &self.claude_base_url)
            .field(
                "claude_api_key",
                &if self.claude_api_key.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("claude_model", &self.claude_model)
            .field("prompt_preset", &self.prompt_preset)
            .field("custom_system_prompt", &self.custom_system_prompt)
            .field("glossary_text", &self.glossary_text)
            .field("compare_engines", &self.compare_engines)
            .field("selection_icon_enabled", &self.selection_icon_enabled)
            .field("selection_icon_blacklist", &self.selection_icon_blacklist)
            .field(
                "triple_space_translate_enabled",
                &self.triple_space_translate_enabled,
            )
            .field("vlm_ocr_enabled", &self.vlm_ocr_enabled)
            .field("vlm_ocr_model", &self.vlm_ocr_model)
            .field("profiles", &self.profiles)
            .field("active_profile_id", &self.active_profile_id)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

impl Drop for TranslationSettings {
    fn drop(&mut self) {
        self.openai_api_key.zeroize();
        self.deepl_api_key.zeroize();
        self.claude_api_key.zeroize();
    }
}

impl Default for TranslationSettings {
    fn default() -> Self {
        Self {
            provider: DEFAULT_PROVIDER.to_string(),
            free_primary: FREE_PRIMARY_EDGE.to_string(),
            target_lang: TARGET_LANG_AUTO.to_string(),
            secondary_target_lang: DEFAULT_SECONDARY_TARGET_LANG.to_string(),
            openai_base_url: INDEX_TRANSLATE_BASE_URL.to_string(),
            openai_api_key: String::new(),
            openai_model: INDEX_TRANSLATE_DEFAULT_MODEL.to_string(),
            deepl_base_url: String::new(),
            deepl_api_key: String::new(),
            claude_base_url: DEFAULT_CLAUDE_BASE_URL.to_string(),
            claude_api_key: String::new(),
            claude_model: DEFAULT_CLAUDE_MODEL.to_string(),
            prompt_preset: PROMPT_PRESET_ACCURATE.to_string(),
            custom_system_prompt: String::new(),
            glossary_text: String::new(),
            compare_engines: vec![
                PROVIDER_INDEX_TRANSLATE.to_string(),
                PROVIDER_EDGE_FREE.to_string(),
                PROVIDER_GOOGLE_FREE.to_string(),
            ],
            selection_icon_enabled: false,
            selection_icon_blacklist: DEFAULT_SELECTION_ICON_BLACKLIST.to_string(),
            triple_space_translate_enabled: false,
            vlm_ocr_enabled: false,
            vlm_ocr_model: String::new(),
            profiles: Vec::new(),
            active_profile_id: String::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }
}

/// 归一化提供方 kind 别名。
pub fn normalize_profile_kind(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "openai" => PROVIDER_OPENAI_COMPATIBLE.to_string(),
        "free_auto" => PROVIDER_AUTO_FREE.to_string(),
        "edge" | "free_edge" | "microsoft_edge" => PROVIDER_EDGE_FREE.to_string(),
        "google" | "free_google" => PROVIDER_GOOGLE_FREE.to_string(),
        "google_cloud" | "google_translate_api" => PROVIDER_GOOGLE_API.to_string(),
        "bilibili" => PROVIDER_INDEX_TRANSLATE.to_string(),
        "tencent" => PROVIDER_TENCENT_TMT.to_string(),
        "volc" | "volcengine" => PROVIDER_VOLC_TRANSLATE.to_string(),
        "ali" | "aliyun" | "alimt" => PROVIDER_ALI_TRANSLATE.to_string(),
        "youdao_v3" => PROVIDER_YOUDAO.to_string(),
        "google_gemini" => PROVIDER_GEMINI.to_string(),
        "local_ollama" => PROVIDER_OLLAMA.to_string(),
        "azure" => PROVIDER_AZURE_TRANSLATOR.to_string(),
        other => other.to_string(),
    }
}

/// 判断 kind 是否属于 16 类受支持的独立服务槽位。
pub fn is_supported_profile_kind(kind: &str) -> bool {
    ALL_SUPPORTED_PROFILE_KINDS.contains(&kind)
}

/// 判断 provider 是否合法（含 `auto_free` / `free_auto` 与全部 16 类独立槽位）。
pub fn is_supported_provider_id(provider: &str) -> bool {
    let trimmed = provider.trim();
    trimmed == PROVIDER_AUTO_FREE
        || trimmed.eq_ignore_ascii_case("free_auto")
        || is_supported_profile_kind(trimmed)
}

/// 判断 kind 是否为区域/传统专业机翻引擎。
pub fn is_regional_provider_kind(kind: &str) -> bool {
    matches!(
        kind,
        PROVIDER_NIUTRANS
            | PROVIDER_BAIDU
            | PROVIDER_YOUDAO
            | PROVIDER_TENCENT_TMT
            | PROVIDER_VOLC_TRANSLATE
            | PROVIDER_ALI_TRANSLATE
            | PROVIDER_AZURE_TRANSLATOR
    )
}

/// 获取区域引擎默认 Region。
pub fn default_region_for_kind(kind: &str) -> &'static str {
    match kind {
        PROVIDER_TENCENT_TMT => DEFAULT_TENCENT_TMT_REGION,
        PROVIDER_VOLC_TRANSLATE => DEFAULT_VOLC_TRANSLATE_REGION,
        PROVIDER_ALI_TRANSLATE => DEFAULT_ALI_TRANSLATE_REGION,
        _ => "",
    }
}

/// 校验槽位 ID 合法字符集（长度 1..=64，仅 ASCII 字母/数字/`_`/`-`/`.`）。
pub fn is_valid_profile_id_token(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn is_mask_placeholder_char(ch: char) -> bool {
    matches!(
        ch,
        '*' | '\u{2022}' | '\u{25CF}' | '\u{00B7}' | '\u{2219}' | '\u{2217}' | '\u{FF0A}'
    )
}

/// 判断提交的密钥是否为纯掩码占位串（如 `"********"` / `"••••••••"`）。
pub fn is_pure_mask_placeholder_secret(raw: &str) -> bool {
    let mut mask_count = 0usize;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if is_mask_placeholder_char(ch) {
            mask_count += 1;
        } else {
            return false;
        }
    }
    mask_count > 0
}

/// UTF-8 码点边界安全脱敏遮罩（`<= 8` 字符返回 `"********"`，否则保留首 4 + `"****"` + 尾 4）。
pub fn mask_api_key_for_ui(plain_secret: &str) -> String {
    let trimmed = plain_secret.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let visible: Vec<char> = trimmed
        .chars()
        .filter(|&c| (c as u32) >= 0x20 && (c as u32) != 0x7F)
        .collect();
    if visible.len() <= 8 {
        return "********".to_string();
    }
    let head: String = visible[..4].iter().collect();
    let tail: String = visible[visible.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

fn is_unchanged_or_masked_secret_submission(
    submitted_trimmed: &str,
    prev_plain: &str,
    can_inherit_prev: bool,
) -> bool {
    if submitted_trimmed.is_empty() || is_pure_mask_placeholder_secret(submitted_trimmed) {
        return true;
    }
    if can_inherit_prev && !prev_plain.is_empty() {
        let prev_masked = mask_api_key_for_ui(prev_plain);
        if !prev_masked.is_empty() && submitted_trimmed == prev_masked {
            return true;
        }
    }
    false
}

/// 清洗并标准化单个槽位（免 Key 内置槽位强制清空私有密钥，防误发公网）。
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
        priority: raw.priority.clamp(-1000, 10000),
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
        PROVIDER_GOOGLE_API => {
            if p.base_url.is_empty() {
                p.base_url = DEFAULT_GOOGLE_API_BASE_URL.to_string();
            }
        }
        PROVIDER_GEMINI => {
            if p.base_url.is_empty() {
                p.base_url = DEFAULT_GEMINI_BASE_URL.to_string();
            }
            if p.model.is_empty() {
                p.model = DEFAULT_GEMINI_MODEL.to_string();
            }
        }
        PROVIDER_OLLAMA => {
            if p.base_url.is_empty() {
                p.base_url = DEFAULT_OLLAMA_BASE_URL.to_string();
            }
            if p.model.is_empty() {
                p.model = DEFAULT_OLLAMA_MODEL.to_string();
            }
        }
        kind if is_regional_provider_kind(kind) && p.region.is_empty() => {
            p.region = default_region_for_kind(kind).to_string();
        }
        _ => {}
    }
    p
}

/// 在配置槽位中按 ID 精确查找。
pub fn find_profile_by_id<'a>(
    settings: &'a TranslationSettings,
    profile_id: &str,
) -> Option<&'a TranslationProfile> {
    if profile_id.is_empty() {
        return None;
    }
    settings.profiles.iter().find(|p| p.id == profile_id)
}

/// 解析当前激活的服务槽位。
pub fn resolve_active_profile(settings: &TranslationSettings) -> Option<&TranslationProfile> {
    find_profile_by_id(settings, &settings.active_profile_id)
}

/// 从旧顶层配置无损迁移为独立服务槽位集合（绝不将私有 Key 迁入免 Key 槽位）。
pub fn migrate_legacy_to_profiles(settings: &TranslationSettings) -> Vec<TranslationProfile> {
    let mut out = Vec::with_capacity(6);

    out.push(TranslationProfile {
        id: PROFILE_ID_INDEX_TRANSLATE.to_string(),
        kind: PROVIDER_INDEX_TRANSLATE.to_string(),
        display_name: "Index-Translate".to_string(),
        base_url: INDEX_TRANSLATE_BASE_URL.to_string(),
        model: if is_keyless_public_openai_url(&settings.openai_base_url)
            && !settings.openai_model.trim().is_empty()
        {
            settings.openai_model.trim().to_string()
        } else {
            INDEX_TRANSLATE_DEFAULT_MODEL.to_string()
        },
        api_key: String::new(),
        app_id: String::new(),
        region: String::new(),
        enabled: true,
        priority: 0,
    });

    out.push(TranslationProfile {
        id: PROFILE_ID_EDGE_FREE.to_string(),
        kind: PROVIDER_EDGE_FREE.to_string(),
        display_name: "Edge Translate".to_string(),
        base_url: String::new(),
        model: String::new(),
        api_key: String::new(),
        app_id: String::new(),
        region: String::new(),
        enabled: true,
        priority: 1,
    });

    out.push(TranslationProfile {
        id: PROFILE_ID_GOOGLE_FREE.to_string(),
        kind: PROVIDER_GOOGLE_FREE.to_string(),
        display_name: "Google Translate".to_string(),
        base_url: String::new(),
        model: String::new(),
        api_key: String::new(),
        app_id: String::new(),
        region: String::new(),
        enabled: true,
        priority: 2,
    });

    let trimmed_oai_url = settings.openai_base_url.trim();
    let trimmed_oai_key = settings.openai_api_key.trim();
    if (!trimmed_oai_url.is_empty() && !is_keyless_public_openai_url(trimmed_oai_url))
        || !trimmed_oai_key.is_empty()
    {
        let base_url = if trimmed_oai_url.is_empty() {
            DEFAULT_OPENAI_BASE_URL.to_string()
        } else {
            trimmed_oai_url.to_string()
        };
        let api_key = if is_keyless_public_openai_url(&base_url) {
            String::new()
        } else {
            trimmed_oai_key.to_string()
        };
        out.push(TranslationProfile {
            id: PROFILE_ID_OPENAI_LEGACY.to_string(),
            kind: PROVIDER_OPENAI_COMPATIBLE.to_string(),
            display_name: if is_loopback_http_url(&base_url) {
                "Ollama / Local".to_string()
            } else {
                "OpenAI-Compatible".to_string()
            },
            base_url,
            model: if settings.openai_model.trim().is_empty() {
                DEFAULT_OPENAI_MODEL.to_string()
            } else {
                settings.openai_model.trim().to_string()
            },
            api_key,
            app_id: String::new(),
            region: String::new(),
            enabled: true,
            priority: 10,
        });
    }

    if !settings.deepl_api_key.trim().is_empty()
        || !settings.deepl_base_url.trim().is_empty()
        || settings.provider == PROVIDER_DEEPL
    {
        out.push(TranslationProfile {
            id: PROFILE_ID_DEEPL_LEGACY.to_string(),
            kind: PROVIDER_DEEPL.to_string(),
            display_name: "DeepL".to_string(),
            base_url: settings.deepl_base_url.trim().to_string(),
            model: String::new(),
            api_key: settings.deepl_api_key.trim().to_string(),
            app_id: String::new(),
            region: String::new(),
            enabled: true,
            priority: 11,
        });
    }

    let trimmed_claude_url = settings.claude_base_url.trim();
    if !settings.claude_api_key.trim().is_empty()
        || (!trimmed_claude_url.is_empty() && trimmed_claude_url != DEFAULT_CLAUDE_BASE_URL)
        || settings.provider == PROVIDER_CLAUDE
    {
        out.push(TranslationProfile {
            id: PROFILE_ID_CLAUDE_LEGACY.to_string(),
            kind: PROVIDER_CLAUDE.to_string(),
            display_name: "Claude".to_string(),
            base_url: if trimmed_claude_url.is_empty() {
                DEFAULT_CLAUDE_BASE_URL.to_string()
            } else {
                trimmed_claude_url.to_string()
            },
            model: if settings.claude_model.trim().is_empty() {
                DEFAULT_CLAUDE_MODEL.to_string()
            } else {
                settings.claude_model.trim().to_string()
            },
            api_key: settings.claude_api_key.trim().to_string(),
            app_id: String::new(),
            region: String::new(),
            enabled: true,
            priority: 12,
        });
    }

    out
}

/// 物理级凭据隔离：构造仅含目标槽位自身凭据的隔离执行配置副本，彻底杜绝跨槽位 Key 串台。
pub fn build_isolated_settings_for_profile(
    base_settings: &TranslationSettings,
    profile: &TranslationProfile,
) -> TranslationSettings {
    let mut clean = sanitize_profile_for_storage(profile);
    let mut isolated = base_settings.clone();

    // 先物理清空全部跨槽位凭据字段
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
                std::mem::take(&mut clean.model)
            };
        }
        PROVIDER_EDGE_FREE => {
            isolated.provider = PROVIDER_EDGE_FREE.to_string();
            isolated.free_primary = FREE_PRIMARY_EDGE.to_string();
        }
        PROVIDER_GOOGLE_FREE => {
            isolated.provider = PROVIDER_GOOGLE_FREE.to_string();
            isolated.free_primary = FREE_PRIMARY_GOOGLE.to_string();
        }
        PROVIDER_OPENAI_COMPATIBLE => {
            isolated.provider = PROVIDER_OPENAI_COMPATIBLE.to_string();
            isolated.openai_base_url = if clean.base_url.is_empty() {
                DEFAULT_OPENAI_BASE_URL.to_string()
            } else {
                std::mem::take(&mut clean.base_url)
            };
            isolated.openai_model = if clean.model.is_empty() {
                DEFAULT_OPENAI_MODEL.to_string()
            } else {
                std::mem::take(&mut clean.model)
            };
            isolated.openai_api_key = if is_keyless_public_openai_url(&isolated.openai_base_url) {
                String::new()
            } else {
                std::mem::take(&mut clean.api_key)
            };
        }
        PROVIDER_DEEPL => {
            isolated.provider = PROVIDER_DEEPL.to_string();
            isolated.deepl_base_url = std::mem::take(&mut clean.base_url);
            isolated.deepl_api_key = std::mem::take(&mut clean.api_key);
        }
        PROVIDER_CLAUDE => {
            isolated.provider = PROVIDER_CLAUDE.to_string();
            isolated.claude_base_url = if clean.base_url.is_empty() {
                DEFAULT_CLAUDE_BASE_URL.to_string()
            } else {
                std::mem::take(&mut clean.base_url)
            };
            isolated.claude_model = if clean.model.is_empty() {
                DEFAULT_CLAUDE_MODEL.to_string()
            } else {
                std::mem::take(&mut clean.model)
            };
            isolated.claude_api_key = std::mem::take(&mut clean.api_key);
        }
        other => {
            isolated.provider = other.to_string();
        }
    }

    isolated
}

/// 将槽位列表序列化为脱敏 UI JSON（绝不输出明文 `apiKey`/`appId` 或 DPAPI 密文）。
pub fn serialize_profiles_for_ui_json(profiles: &[TranslationProfile]) -> Value {
    let mut arr = Vec::with_capacity(profiles.len());
    for raw in profiles {
        let p = sanitize_profile_for_storage(raw);
        if !is_valid_profile_id_token(&p.id) || p.kind.is_empty() {
            continue;
        }
        arr.push(json!({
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
        }));
    }
    Value::Array(arr)
}

/// 从 UI 提交的 JSON 数组安全合并槽位列表：
/// - 同 `id` 且同 `kind` 时，空密钥或掩码占位保留旧值；
/// - 切换 `kind` 时严禁继承旧厂商密钥防串台；
/// - `clearApiKey` / `clearAppId` 显式清空。
pub fn merge_profiles_from_ui_json(
    profiles_val: &Value,
    existing: &[TranslationProfile],
) -> Result<Vec<TranslationProfile>, String> {
    let Some(arr) = profiles_val.as_array() else {
        return Err("profiles must be an array".to_string());
    };
    if arr.len() > MAX_TRANSLATION_PROFILES {
        return Err("too many translation profiles".to_string());
    }

    let prev_map: HashMap<&str, &TranslationProfile> =
        existing.iter().map(|p| (p.id.as_str(), p)).collect();

    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err("profile item must be an object".to_string());
        };
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !is_valid_profile_id_token(&id) {
            return Err(format!("invalid profile id: {id}"));
        }
        if out.iter().any(|seen: &TranslationProfile| seen.id == id) {
            return Err(format!("duplicate profile id: {id}"));
        }
        let norm_kind = normalize_profile_kind(
            obj.get("kind").and_then(Value::as_str).unwrap_or_default(),
        );
        if !is_supported_profile_kind(&norm_kind) {
            return Err(format!("unsupported profile kind: {norm_kind}"));
        }

        let prev = prev_map.get(id.as_str()).copied();
        let can_inherit = prev.is_some_and(|p| p.kind == norm_kind);

        let mut next = TranslationProfile {
            id,
            kind: norm_kind,
            display_name: obj
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map_or_else(String::new, |p| p.display_name.clone())),
            base_url: obj
                .get("baseUrl")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map_or_else(String::new, |p| p.base_url.clone())),
            model: obj
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map_or_else(String::new, |p| p.model.clone())),
            region: obj
                .get("region")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| prev.map_or_else(String::new, |p| p.region.clone())),
            enabled: obj
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| prev.is_none_or(|p| p.enabled)),
            priority: obj
                .get("priority")
                .and_then(Value::as_i64)
                .map(|v| v as i32)
                .unwrap_or_else(|| prev.map_or(idx as i32, |p| p.priority)),
            api_key: String::new(),
            app_id: String::new(),
        };

        // API Key 合并规则
        if obj
            .get("clearApiKey")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            next.api_key.clear();
        } else if let Some(submitted) = obj.get("apiKey").and_then(Value::as_str) {
            let trimmed = submitted.trim();
            let prev_key = prev.filter(|_| can_inherit).map_or("", |p| p.api_key.as_str());
            if is_unchanged_or_masked_secret_submission(trimmed, prev_key, can_inherit) {
                if can_inherit {
                    next.api_key = prev_key.to_string();
                }
            } else {
                next.api_key = trimmed.to_string();
            }
        } else if can_inherit && let Some(p) = prev {
            next.api_key = p.api_key.clone();
        }

        // AppID 合并规则
        if obj
            .get("clearAppId")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            next.app_id.clear();
        } else if let Some(submitted) = obj.get("appId").and_then(Value::as_str) {
            let trimmed = submitted.trim();
            let prev_app = prev.filter(|_| can_inherit).map_or("", |p| p.app_id.as_str());
            if is_unchanged_or_masked_secret_submission(trimmed, prev_app, can_inherit) {
                if can_inherit {
                    next.app_id = prev_app.to_string();
                }
            } else {
                next.app_id = trimmed.to_string();
            }
        } else if can_inherit && let Some(p) = prev {
            next.app_id = p.app_id.clone();
        }

        out.push(sanitize_profile_for_storage(&next));
    }

    Ok(out)
}

/// Windows DPAPI 加密翻译凭据用于安全存盘（格式：`"dpapi:<base64>"`）。
#[cfg(windows)]
pub fn protect_secret_for_storage(plain_secret: &str) -> String {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };
    use windows::core::PCWSTR;

    if plain_secret.is_empty() {
        return String::new();
    }
    if plain_secret.starts_with(DPAPI_SECRET_PREFIX) {
        return plain_secret.to_string();
    }

    let mut plain_bytes = plain_secret.as_bytes().to_vec();
    let desc_wide: Vec<u16> = "Tools3000.TranslateKey"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain_bytes.len() as u32,
        pbData: plain_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    let res = unsafe {
        CryptProtectData(
            &in_blob,
            PCWSTR(desc_wide.as_ptr()),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    plain_bytes.zeroize();

    if res.is_err() || out_blob.pbData.is_null() || out_blob.cbData == 0 {
        return String::new();
    }

    unsafe {
        let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&*slice);
        slice.zeroize();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        format!("{DPAPI_SECRET_PREFIX}{b64}")
    }
}

/// Windows DPAPI 解密已存盘的翻译凭据。
#[cfg(windows)]
pub fn unprotect_secret_from_storage(stored_secret: &str) -> String {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    if stored_secret.is_empty() {
        return String::new();
    }
    let Some(b64) = stored_secret.strip_prefix(DPAPI_SECRET_PREFIX) else {
        return stored_secret.to_string();
    };
    let Ok(mut cipher_bytes) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else {
        return String::new();
    };
    if cipher_bytes.is_empty() {
        return String::new();
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher_bytes.len() as u32,
        pbData: cipher_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let res = unsafe {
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
    if res.is_err() || out_blob.pbData.is_null() {
        return String::new();
    }

    unsafe {
        let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
        let plain = String::from_utf8_lossy(slice).into_owned();
        slice.zeroize();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData.cast())));
        plain
    }
}

/// 从 `ConfigStore` 读取完整翻译设置（自动 DPAPI 解密并在首次升级时无损迁移槽位）。
pub fn load_settings_from_store(store: &ConfigStore) -> TranslationSettings {
    let mut s = TranslationSettings::default();
    let raw_provider: String = store.get_or("/translate/provider", DEFAULT_PROVIDER.to_string());
    s.provider = if is_supported_provider_id(&raw_provider) {
        if raw_provider.trim().eq_ignore_ascii_case("free_auto") {
            "free_auto".to_string()
        } else {
            raw_provider.trim().to_string()
        }
    } else {
        DEFAULT_PROVIDER.to_string()
    };
    let fp: String = store.get_or("/translate/freePrimary", FREE_PRIMARY_EDGE.to_string());
    s.free_primary = if fp == FREE_PRIMARY_GOOGLE {
        FREE_PRIMARY_GOOGLE.to_string()
    } else {
        FREE_PRIMARY_EDGE.to_string()
    };
    s.target_lang = store.get_or("/translate/targetLang", TARGET_LANG_AUTO.to_string());
    s.secondary_target_lang = store.get_or(
        "/translate/secondaryTargetLang",
        DEFAULT_SECONDARY_TARGET_LANG.to_string(),
    );
    s.openai_base_url = store.get_or(
        "/translate/openaiBaseUrl",
        INDEX_TRANSLATE_BASE_URL.to_string(),
    );
    s.openai_api_key =
        unprotect_secret_from_storage(&store.get_or("/translate/openaiApiKey", String::new()));
    s.openai_model = store.get_or(
        "/translate/openaiModel",
        INDEX_TRANSLATE_DEFAULT_MODEL.to_string(),
    );
    s.deepl_base_url = store.get_or("/translate/deeplBaseUrl", String::new());
    s.deepl_api_key =
        unprotect_secret_from_storage(&store.get_or("/translate/deeplApiKey", String::new()));
    s.claude_base_url = store.get_or(
        "/translate/claudeBaseUrl",
        DEFAULT_CLAUDE_BASE_URL.to_string(),
    );
    let claude_enc: String = store.get_or("/translate/claudeApiKeyEnc", String::new());
    s.claude_api_key = unprotect_secret_from_storage(&claude_enc);
    s.claude_model = store.get_or("/translate/claudeModel", DEFAULT_CLAUDE_MODEL.to_string());
    s.prompt_preset = normalize_prompt_preset(&store.get_or(
        "/translate/promptPreset",
        PROMPT_PRESET_ACCURATE.to_string(),
    ));
    s.custom_system_prompt = store.get_or("/translate/customSystemPrompt", String::new());
    s.glossary_text = store.get_or("/translate/glossaryText", String::new());
    s.active_profile_id = store
        .get_or("/translate/activeProfileId", String::new())
        .trim()
        .to_string();
    s.timeout_ms = store
        .get_or("/translate/timeoutMs", DEFAULT_TIMEOUT_MS)
        .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
    s.selection_icon_enabled = store.get_or("/translate/selectionIconEnabled", false);
    s.selection_icon_blacklist = store.get_or(
        "/translate/selectionIconBlacklist",
        DEFAULT_SELECTION_ICON_BLACKLIST.to_string(),
    );
    s.triple_space_translate_enabled = store.get_or("/translate/tripleSpaceTranslateEnabled", false);
    s.vlm_ocr_enabled = store.get_or("/translate/vlmOcrEnabled", false);
    s.vlm_ocr_model = store.get_or("/translate/vlmOcrModel", String::new());

    if let Some(Value::Array(arr)) = store.get_value("/translate/profiles") {
        let mut loaded = Vec::with_capacity(arr.len().min(MAX_TRANSLATION_PROFILES));
        for item in &arr {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let raw_key = obj
                .get("apiKeyEnc")
                .or_else(|| obj.get("apiKey"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let raw_app = obj
                .get("appIdEnc")
                .or_else(|| obj.get("appId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let p = sanitize_profile_for_storage(&TranslationProfile {
                id: obj
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                kind: obj
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                display_name: obj
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                base_url: obj
                    .get("baseUrl")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                model: obj
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                api_key: unprotect_secret_from_storage(raw_key),
                app_id: unprotect_secret_from_storage(raw_app),
                region: obj
                    .get("region")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                priority: obj
                    .get("priority")
                    .and_then(Value::as_i64)
                    .unwrap_or(loaded.len() as i64) as i32,
            });
            if is_valid_profile_id_token(&p.id)
                && !p.kind.is_empty()
                && !loaded.iter().any(|e: &TranslationProfile| e.id == p.id)
            {
                loaded.push(p);
            }
            if loaded.len() >= MAX_TRANSLATION_PROFILES {
                break;
            }
        }
        s.profiles = loaded;
    }

    if s.profiles.is_empty() {
        s.profiles = migrate_legacy_to_profiles(&s);
    }
    if !s.active_profile_id.is_empty() && find_profile_by_id(&s, &s.active_profile_id).is_none() {
        s.active_profile_id.clear();
    }

    let raw_compare: Vec<String> = store.get_or(
        "/translate/compareEngines",
        vec![
            PROVIDER_INDEX_TRANSLATE.to_string(),
            PROVIDER_EDGE_FREE.to_string(),
            PROVIDER_GOOGLE_FREE.to_string(),
        ],
    );
    s.compare_engines = sanitize_compare_engines(&raw_compare, &s.profiles);
    s
}

/// 将翻译设置 DPAPI 加密持久化至 `ConfigStore`（绝不明文存盘 `apiKey` / `appId`）。
pub fn save_settings_to_store(
    store: &ConfigStore,
    settings: &TranslationSettings,
) -> Result<bool, String> {
    let sanitized_profiles: Vec<TranslationProfile> = settings
        .profiles
        .iter()
        .map(sanitize_profile_for_storage)
        .filter(|p| is_valid_profile_id_token(&p.id) && !p.kind.is_empty())
        .take(MAX_TRANSLATION_PROFILES)
        .collect();

    let profiles_json: Vec<Value> = sanitized_profiles
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "kind": p.kind,
                "displayName": p.display_name,
                "baseUrl": p.base_url,
                "model": p.model,
                "apiKeyEnc": protect_secret_for_storage(&p.api_key),
                "appIdEnc": protect_secret_for_storage(&p.app_id),
                "region": p.region,
                "enabled": p.enabled,
                "priority": p.priority,
            })
        })
        .collect();

    let compare = sanitize_compare_engines(&settings.compare_engines, &sanitized_profiles);
    let stored_provider = if is_supported_provider_id(&settings.provider) {
        let trimmed = settings.provider.trim();
        if trimmed.eq_ignore_ascii_case("free_auto") {
            "free_auto"
        } else {
            trimmed
        }
    } else {
        DEFAULT_PROVIDER
    };
    let patch = json!({
        "translate": {
            "provider": stored_provider,
            "freePrimary": if settings.free_primary == FREE_PRIMARY_GOOGLE { FREE_PRIMARY_GOOGLE } else { FREE_PRIMARY_EDGE },
            "targetLang": canonicalize_language_code(&settings.target_lang),
            "secondaryTargetLang": canonicalize_language_code(&settings.secondary_target_lang),
            "openaiBaseUrl": settings.openai_base_url.trim(),
            "openaiApiKey": protect_secret_for_storage(settings.openai_api_key.trim()),
            "openaiModel": settings.openai_model.trim(),
            "deeplBaseUrl": settings.deepl_base_url.trim(),
            "deeplApiKey": protect_secret_for_storage(settings.deepl_api_key.trim()),
            "claudeBaseUrl": settings.claude_base_url.trim(),
            "claudeApiKeyEnc": protect_secret_for_storage(settings.claude_api_key.trim()),
            "claudeModel": settings.claude_model.trim(),
            "promptPreset": normalize_prompt_preset(&settings.prompt_preset),
            "customSystemPrompt": settings.custom_system_prompt,
            "glossaryText": settings.glossary_text,
            "compareEngines": compare,
            "activeProfileId": settings.active_profile_id.trim(),
            "profiles": profiles_json,
            "timeoutMs": settings.timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
            "selectionIconEnabled": settings.selection_icon_enabled,
            "selectionIconBlacklist": settings.selection_icon_blacklist,
            "tripleSpaceTranslateEnabled": settings.triple_space_translate_enabled,
            "vlmOcrEnabled": settings.vlm_ocr_enabled,
            "vlmOcrModel": settings.vlm_ocr_model.trim(),
        }
    });

    store.merge_patch(&patch, "/translate")
}

#[cfg(test)]
mod profile_debug_redaction_tests {
    use super::*;

    #[test]
    fn debug_formatting_redacts_secrets_on_profile_and_settings() {
        let mut prof = TranslationProfile::default();
        prof.id = "p1".to_string();
        prof.kind = PROVIDER_TENCENT_TMT.to_string();
        prof.display_name = "Tencent".to_string();
        prof.api_key = "super-secret-api-key-123".to_string();
        prof.app_id = "AKID-secret-app-id-456".to_string();
        let prof_dbg = format!("{prof:?}");
        assert!(!prof_dbg.contains("super-secret-api-key-123"));
        assert!(!prof_dbg.contains("AKID-secret-app-id-456"));
        assert!(prof_dbg.contains("[REDACTED]"));

        let mut settings = TranslationSettings::default();
        settings.openai_api_key = "sk-openai-plain-secret".to_string();
        settings.deepl_api_key = "deepl-plain-secret:fx".to_string();
        settings.claude_api_key = "sk-ant-plain-secret".to_string();
        settings.profiles = vec![prof];
        let st_dbg = format!("{settings:?}");
        assert!(!st_dbg.contains("sk-openai-plain-secret"));
        assert!(!st_dbg.contains("deepl-plain-secret:fx"));
        assert!(!st_dbg.contains("sk-ant-plain-secret"));
        assert!(!st_dbg.contains("super-secret-api-key-123"));
        assert!(!st_dbg.contains("AKID-secret-app-id-456"));
        assert!(st_dbg.contains("[REDACTED]"));
    }
}
