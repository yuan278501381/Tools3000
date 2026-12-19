// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_translate.rs — 3 场景渐进式翻译通道与 BYOK 预设工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// Bilibili Index-Translate 免费 AI 翻译默认地址与 3 档模型
pub(super) const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";

pub(super) const INDEX_TRANSLATE_MODELS: &[(&str, &str, &str)] = &[
    ("Index-Translate-2B", "极速 2B", "毫秒低延迟，适合高频划词速查"),
    ("Index-Translate-9B", "均衡 9B (推荐)", "速度与译文自然度最佳平衡"),
    ("Index-Translate-35B-A3B", "旗舰 35B-A3B", "长句语境与技术术语更精准"),
];

/// BYOK 6 大一键预设（含原生 Anthropic Claude）
#[derive(Clone, Copy)]
pub(super) struct TranslateByokPreset {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    kind: &'static str, // "openai" | "deepl" | "claude"
    base_url: &'static str,
    model: &'static str,
}

pub(super) const DEFAULT_CLAUDE_BASE_URL: &str = "https://api.anthropic.com/v1";
pub(super) const DEFAULT_CLAUDE_MODEL: &str = "claude-3-5-haiku-latest";

pub(super) const DEFAULT_NIUTRANS_BASE_URL: &str = "https://api.niutrans.com/NiuTransServer/translation";
pub(super) const DEFAULT_BAIDU_BASE_URL: &str = "https://fanyi-api.baidu.com/api/trans/vip/translate";
pub(super) const DEFAULT_TENCENT_TMT_BASE_URL: &str = "https://tmt.tencentcloudapi.com/";
pub(super) const DEFAULT_TENCENT_TMT_REGION: &str = "ap-guangzhou";
pub(super) const DEFAULT_VOLC_TRANSLATE_BASE_URL: &str = "https://translate.volcengineapi.com/";
pub(super) const DEFAULT_VOLC_TRANSLATE_REGION: &str = "cn-north-1";
pub(super) const DEFAULT_AZURE_TRANSLATOR_BASE_URL: &str = "https://api.cognitive.microsofttranslator.com/translate";

pub(super) const MAX_COMPARE_ENGINES: usize = 4;
pub(super) const MAX_TRANSLATE_PROFILES: usize = 32;

/// 翻译服务目录项（SSOT 单一事实源，按界面语言智能排序 4 组展示）
#[derive(Clone, Copy, Debug)]
pub(super) struct TranslateServiceSpec {
    pub catalog_id: &'static str,
    /// 严格对齐后端 11 种规范 kind
    pub kind: &'static str,
    pub display_name_zh: &'static str,
    pub display_name_en: &'static str,
    pub badge_zh: &'static str,
    pub badge_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
    pub region: &'static str,
    pub needs_api_key: bool,
    pub needs_app_id: bool,
    pub uses_region: bool,
    /// zh-CN 模式分组序号 (0..3) 与组内排序
    pub zh_group: u8,
    pub zh_order: u16,
    /// 非 zh-CN（繁中/日/韩/欧美/东南亚/RTL 等 15 语种）分组序号 (0..3) 与组内排序
    pub intl_group: u8,
    pub intl_order: u16,
    /// 中英文搜索关键词（空格分隔）
    pub keywords: &'static str,
}

/// 全量 25 家翻译服务目录（SSOT：免 Key 免费 / 国内大模型 / 国内传统机翻 / 国际与本地）
pub(super) const TRANSLATE_SERVICE_CATALOG: &[TranslateServiceSpec] = &[
    // ── 免 Key 免费 ──────────────────────────────────────────────────────────
    TranslateServiceSpec {
        catalog_id: "index_translate",
        kind: "index_translate",
        display_name_zh: "Bilibili Index-Translate",
        display_name_en: "Bilibili Index-Translate",
        badge_zh: "免 Key",
        badge_en: "Keyless",
        desc_zh: "免费 AI 翻译，2B / 9B / 35B 三档可选，译文自然",
        desc_en: "CN/APAC tuned free AI translation (2B / 9B / 35B)",
        base_url: INDEX_TRANSLATE_BASE_URL,
        model: "Index-Translate-9B",
        region: "",
        needs_api_key: false,
        needs_app_id: false,
        uses_region: false,
        zh_group: 0,
        zh_order: 10,
        intl_group: 0,
        intl_order: 30,
        keywords: "bilibili index translate free keyless ai",
    },
    TranslateServiceSpec {
        catalog_id: "edge_free",
        kind: "edge_free",
        display_name_zh: "Microsoft Edge",
        display_name_en: "Microsoft Edge",
        badge_zh: "短词极速",
        badge_en: "Fast Free",
        desc_zh: "免 Key 微软免费通道，划词与短句低延迟响应",
        desc_en: "Keyless Microsoft Edge translator for instant lookups",
        base_url: "",
        model: "",
        region: "",
        needs_api_key: false,
        needs_app_id: false,
        uses_region: false,
        zh_group: 0,
        zh_order: 20,
        intl_group: 0,
        intl_order: 10,
        keywords: "microsoft edge free keyless",
    },
    TranslateServiceSpec {
        catalog_id: "google_free",
        kind: "google_free",
        display_name_zh: "Google 翻译",
        display_name_en: "Google Translate",
        badge_zh: "免 Key",
        badge_en: "Keyless",
        desc_zh: "免 Key 全球语种覆盖广，适合多语种互译与兜底",
        desc_en: "Keyless broad multilingual coverage and reliable fallback",
        base_url: "",
        model: "",
        region: "",
        needs_api_key: false,
        needs_app_id: false,
        uses_region: false,
        zh_group: 0,
        zh_order: 30,
        intl_group: 0,
        intl_order: 20,
        keywords: "google translate free keyless",
    },
    // ── 国内大模型（OpenAI 兼容） ────────────────────────────────────────────
    TranslateServiceSpec {
        catalog_id: "siliconflow",
        kind: "openai_compatible",
        display_name_zh: "硅基流动 SiliconFlow",
        display_name_en: "SiliconFlow",
        badge_zh: "国内高速",
        badge_en: "CN Fast",
        desc_zh: "国内直连低延迟，默认 Qwen2.5-7B 性价比出色",
        desc_en: "OpenAI-compatible endpoint powered by Qwen2.5-7B",
        base_url: "https://api.siliconflow.cn/v1",
        model: "Qwen/Qwen2.5-7B-Instruct",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 10,
        intl_group: 3,
        intl_order: 30,
        keywords: "siliconflow qwen",
    },
    TranslateServiceSpec {
        catalog_id: "dashscope",
        kind: "openai_compatible",
        display_name_zh: "通义千问 DashScope",
        display_name_en: "Qwen DashScope",
        badge_zh: "翻译专模",
        badge_en: "MT Model",
        desc_zh: "阿里云百炼 qwen-mt-turbo 专用翻译模型，兼顾术语准确",
        desc_en: "Alibaba DashScope dedicated qwen-mt-turbo translation model",
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen-mt-turbo",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 20,
        intl_group: 3,
        intl_order: 20,
        keywords: "dashscope qwen aliyun",
    },
    TranslateServiceSpec {
        catalog_id: "zhipu",
        kind: "openai_compatible",
        display_name_zh: "智谱 GLM",
        display_name_en: "Zhipu GLM",
        badge_zh: "长句/术语",
        badge_en: "Context",
        desc_zh: "智谱开放平台 glm-4-flash，中文语义与长句润色流畅",
        desc_en: "Zhipu AI glm-4-flash OpenAI-compatible API",
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        model: "glm-4-flash",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 30,
        intl_group: 3,
        intl_order: 40,
        keywords: "zhipu glm bigmodel",
    },
    TranslateServiceSpec {
        catalog_id: "deepseek",
        kind: "openai_compatible",
        display_name_zh: "DeepSeek",
        display_name_en: "DeepSeek",
        badge_zh: "长句/术语",
        badge_en: "Tech/Long",
        desc_zh: "技术文档与复杂长句理解力突出，兼容标准 OpenAI 协议",
        desc_en: "Strong technical and long-context translation",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 40,
        intl_group: 3,
        intl_order: 10,
        keywords: "deepseek chat",
    },
    TranslateServiceSpec {
        catalog_id: "volc_ark",
        kind: "openai_compatible",
        display_name_zh: "火山方舟 Doubao",
        display_name_en: "Volcengine Ark (Doubao)",
        badge_zh: "短词极速",
        badge_en: "Low Latency",
        desc_zh: "字节火山方舟豆包轻量模型，高并发低延迟翻译",
        desc_en: "ByteDance Volcengine Ark Doubao Lite endpoint",
        base_url: "https://ark.cn-beijing.volces.com/api/v3",
        model: "doubao-1-5-lite-32k-250115",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 50,
        intl_group: 3,
        intl_order: 50,
        keywords: "volcengine ark doubao bytedance",
    },
    TranslateServiceSpec {
        catalog_id: "hunyuan",
        kind: "openai_compatible",
        display_name_zh: "腾讯混元",
        display_name_en: "Tencent Hunyuan",
        badge_zh: "国内高速",
        badge_en: "CN Fast",
        desc_zh: "腾讯云混元开放平台 hunyuan-lite，国内直连稳定",
        desc_en: "Tencent Cloud Hunyuan OpenAI-compatible API",
        base_url: "https://api.hunyuan.cloud.tencent.com/v1",
        model: "hunyuan-lite",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 60,
        intl_group: 3,
        intl_order: 60,
        keywords: "tencent hunyuan",
    },
    TranslateServiceSpec {
        catalog_id: "moonshot",
        kind: "openai_compatible",
        display_name_zh: "Kimi Moonshot",
        display_name_en: "Kimi Moonshot",
        badge_zh: "长句/术语",
        badge_en: "Long Text",
        desc_zh: "月之暗面 moonshot-v1-8k，适合长段上下文自然翻译",
        desc_en: "Moonshot AI Kimi OpenAI-compatible API",
        base_url: "https://api.moonshot.cn/v1",
        model: "moonshot-v1-8k",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 70,
        intl_group: 3,
        intl_order: 70,
        keywords: "kimi moonshot",
    },
    TranslateServiceSpec {
        catalog_id: "minimax",
        kind: "openai_compatible",
        display_name_zh: "MiniMax",
        display_name_en: "MiniMax",
        badge_zh: "自然表达",
        badge_en: "Natural",
        desc_zh: "MiniMax 开放平台 abab6.5s-chat，口语化润色自然",
        desc_en: "MiniMax abab6.5s-chat OpenAI-compatible API",
        base_url: "https://api.minimax.chat/v1",
        model: "abab6.5s-chat",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 1,
        zh_order: 80,
        intl_group: 3,
        intl_order: 80,
        keywords: "minimax abab",
    },
    // ── 国内传统机翻 ────────────────────────────────────────────────────────
    TranslateServiceSpec {
        catalog_id: "niutrans",
        kind: "niutrans",
        display_name_zh: "小牛翻译 NiuTrans",
        display_name_en: "NiuTrans",
        badge_zh: "官方机翻",
        badge_en: "Official MT",
        desc_zh: "仅需单一 API Key，多语种覆盖全且稳定高并发",
        desc_en: "Single API key machine translation with wide language support",
        base_url: DEFAULT_NIUTRANS_BASE_URL,
        model: "",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 2,
        zh_order: 10,
        intl_group: 3,
        intl_order: 90,
        keywords: "niutrans",
    },
    TranslateServiceSpec {
        catalog_id: "baidu",
        kind: "baidu",
        display_name_zh: "百度翻译",
        display_name_en: "Baidu Translate",
        badge_zh: "官方机翻",
        badge_en: "Official MT",
        desc_zh: "百度开放平台 App ID + Secret Key，经典中英及小语种",
        desc_en: "Baidu Translate Open Platform (App ID + Secret Key)",
        base_url: DEFAULT_BAIDU_BASE_URL,
        model: "",
        region: "",
        needs_api_key: true,
        needs_app_id: true,
        uses_region: false,
        zh_group: 2,
        zh_order: 20,
        intl_group: 3,
        intl_order: 100,
        keywords: "baidu fanyi",
    },
    TranslateServiceSpec {
        catalog_id: "tencent_tmt",
        kind: "tencent_tmt",
        display_name_zh: "腾讯云 TMT",
        display_name_en: "Tencent Cloud TMT",
        badge_zh: "官方机翻",
        badge_en: "Official MT",
        desc_zh: "TC3-HMAC-SHA256 签名直连，SecretId + SecretKey + 区域",
        desc_en: "Tencent Cloud TMT (SecretId + SecretKey + Region)",
        base_url: DEFAULT_TENCENT_TMT_BASE_URL,
        model: "",
        region: DEFAULT_TENCENT_TMT_REGION,
        needs_api_key: true,
        needs_app_id: true,
        uses_region: true,
        zh_group: 2,
        zh_order: 30,
        intl_group: 3,
        intl_order: 110,
        keywords: "tencent tmt",
    },
    TranslateServiceSpec {
        catalog_id: "volc_translate",
        kind: "volc_translate",
        display_name_zh: "火山翻译",
        display_name_en: "Volcengine Translate",
        badge_zh: "官方机翻",
        badge_en: "Official MT",
        desc_zh: "字节火山机器翻译 v4 签名，AccessKey + SecretKey + 区域",
        desc_en: "Volcengine Translate v4 API (AK + SK + Region)",
        base_url: DEFAULT_VOLC_TRANSLATE_BASE_URL,
        model: "",
        region: DEFAULT_VOLC_TRANSLATE_REGION,
        needs_api_key: true,
        needs_app_id: true,
        uses_region: true,
        zh_group: 2,
        zh_order: 40,
        intl_group: 3,
        intl_order: 120,
        keywords: "volcengine translate",
    },
    // ── 国际、专业与本地 ─────────────────────────────────────────────────────
    TranslateServiceSpec {
        catalog_id: "openai",
        kind: "openai_compatible",
        display_name_zh: "OpenAI",
        display_name_en: "OpenAI",
        badge_zh: "长句/术语",
        badge_en: "Quality LLM",
        desc_zh: "gpt-4o-mini 兼顾多语种译文质量与高性价比",
        desc_en: "OpenAI gpt-4o-mini for crisp multilingual translation",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 10,
        intl_group: 1,
        intl_order: 10,
        keywords: "openai gpt gpt-4o chatgpt",
    },
    TranslateServiceSpec {
        catalog_id: "claude",
        kind: "claude",
        display_name_zh: "Claude",
        display_name_en: "Anthropic Claude",
        badge_zh: "长句/术语",
        badge_en: "Nuanced",
        desc_zh: "Anthropic 原生协议，长文润色与专业语境表现优异",
        desc_en: "Native Anthropic Claude Messages API",
        base_url: DEFAULT_CLAUDE_BASE_URL,
        model: DEFAULT_CLAUDE_MODEL,
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 20,
        intl_group: 1,
        intl_order: 20,
        keywords: "claude anthropic haiku sonnet",
    },
    TranslateServiceSpec {
        catalog_id: "gemini",
        kind: "openai_compatible",
        display_name_zh: "Gemini",
        display_name_en: "Google Gemini",
        badge_zh: "长句/术语",
        badge_en: "Multilingual",
        desc_zh: "Google gemini-2.5-flash 兼容端点，多语种极速",
        desc_en: "Google Gemini 2.5 Flash OpenAI-compatible API",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 30,
        intl_group: 1,
        intl_order: 30,
        keywords: "gemini google flash",
    },
    TranslateServiceSpec {
        catalog_id: "deepl",
        kind: "deepl",
        display_name_zh: "DeepL",
        display_name_en: "DeepL",
        badge_zh: "专业机翻",
        badge_en: "Pro MT",
        desc_zh: "自动识别 Free (:fx) 与 Pro 密钥，欧美语系标杆",
        desc_en: "Auto-detects Free (:fx) and Pro keys; gold standard for EU languages",
        base_url: "",
        model: "",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 40,
        intl_group: 1,
        intl_order: 40,
        keywords: "deepl pro free",
    },
    TranslateServiceSpec {
        catalog_id: "azure_translator",
        kind: "azure_translator",
        display_name_zh: "Azure Translator",
        display_name_en: "Azure Translator",
        badge_zh: "官方机翻",
        badge_en: "Enterprise MT",
        desc_zh: "微软企业级机翻，Subscription Key + 可选 Region",
        desc_en: "Microsoft Azure AI Translator (Key + optional Region)",
        base_url: DEFAULT_AZURE_TRANSLATOR_BASE_URL,
        model: "",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: true,
        zh_group: 3,
        zh_order: 50,
        intl_group: 1,
        intl_order: 50,
        keywords: "azure microsoft translator",
    },
    TranslateServiceSpec {
        catalog_id: "openrouter",
        kind: "openai_compatible",
        display_name_zh: "OpenRouter",
        display_name_en: "OpenRouter",
        badge_zh: "聚合网关",
        badge_en: "Aggregator",
        desc_zh: "单一密钥自由切换全球主流大模型路由",
        desc_en: "Single API key routing across leading global LLMs",
        base_url: "https://openrouter.ai/api/v1",
        model: "openai/gpt-4o-mini",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 60,
        intl_group: 1,
        intl_order: 60,
        keywords: "openrouter router aggregator",
    },
    TranslateServiceSpec {
        catalog_id: "groq",
        kind: "openai_compatible",
        display_name_zh: "Groq",
        display_name_en: "Groq",
        badge_zh: "短词极速",
        badge_en: "Ultra Fast",
        desc_zh: "LPU 硬件推理极速响应，适合实时高频翻译",
        desc_en: "Ultra-low-latency LPU inference for fast translation",
        base_url: "https://api.groq.com/openai/v1",
        model: "llama-3.3-70b-versatile",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 70,
        intl_group: 1,
        intl_order: 70,
        keywords: "groq lpu llama fast",
    },
    TranslateServiceSpec {
        catalog_id: "ollama",
        kind: "openai_compatible",
        display_name_zh: "Ollama 本地",
        display_name_en: "Ollama Local",
        badge_zh: "本地离线",
        badge_en: "Offline Local",
        desc_zh: "连接本机 127.0.0.1:11434，数据完全不出本机免 Key",
        desc_en: "Private local models via 127.0.0.1:11434 with no API key",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
        region: "",
        needs_api_key: false,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 80,
        intl_group: 2,
        intl_order: 10,
        keywords: "ollama local offline privacy",
    },
    TranslateServiceSpec {
        catalog_id: "lm_studio",
        kind: "openai_compatible",
        display_name_zh: "LM Studio 本地",
        display_name_en: "LM Studio Local",
        badge_zh: "本地离线",
        badge_en: "Offline Local",
        desc_zh: "连接本机 127.0.0.1:1234 OpenAI 兼容服务，隐私离线",
        desc_en: "Private local server via 127.0.0.1:1234",
        base_url: "http://127.0.0.1:1234/v1",
        model: "local-model",
        region: "",
        needs_api_key: false,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 90,
        intl_group: 2,
        intl_order: 20,
        keywords: "lm studio lmstudio local offline",
    },
    TranslateServiceSpec {
        catalog_id: "custom_openai",
        kind: "openai_compatible",
        display_name_zh: "自定义 OpenAI 兼容",
        display_name_en: "Custom OpenAI-Compatible",
        badge_zh: "自定义",
        badge_en: "Custom",
        desc_zh: "接入任意自建网关、OneAPI / NewAPI 或私有推理端点",
        desc_en: "Connect any self-hosted gateway or compatible endpoint",
        base_url: "",
        model: "",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 100,
        intl_group: 2,
        intl_order: 30,
        keywords: "custom openai gateway oneapi newapi",
    },
];

/// 前端解析后的独立翻译服务槽位模型（仅保存脱敏凭据状态，绝不持有旧明文密钥）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TranslateProfileItem {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub base_url: String,
    pub model: String,
    pub region: String,
    pub enabled: bool,
    pub priority: i64,
    pub has_api_key: bool,
    pub api_key_masked: String,
    pub has_app_id: bool,
    pub app_id_masked: String,
}

/// 严格判定是否为简体中文主locale（繁中 zh-TW / zh-HK / zh-Hant 及其他 15 语种均归入国际优先序）
pub(super) fn is_zh_cn_locale(locale: &str) -> bool {
    let low = locale.trim().to_ascii_lowercase().replace('_', "-");
    matches!(low.as_str(), "zh" | "zh-cn" | "zh-hans" | "zh-sg")
        || low.starts_with("zh-cn-")
        || low.starts_with("zh-hans-")
}

/// 返回按界面语言智能排序且经关键词筛选的 4 组服务目录
pub(super) fn grouped_service_catalog_for_locale(
    locale: &str,
    query: &str,
) -> Vec<(&'static str, &'static str, Vec<&'static TranslateServiceSpec>)> {
    let zh_cn = is_zh_cn_locale(locale);
    let q = query.trim().to_ascii_lowercase();
    let group_defs: [(u8, &'static str, &'static str); 4] = if zh_cn {
        [
            (0, "免 Key 免费", "Keyless Free"),
            (1, "国内大模型", "China LLMs"),
            (2, "国内传统机翻", "China Machine Translation"),
            (3, "国际与本地", "Global & Local"),
        ]
    } else {
        [
            (0, "免 Key 免费", "Keyless Free"),
            (1, "国际与专业", "Global & Pro"),
            (2, "本地与自定义", "Local & Custom"),
            (3, "亚太 / 国内服务", "APAC / China Services"),
        ]
    };

    let mut out = Vec::new();
    for (gid, title_zh, title_en) in group_defs {
        let mut items: Vec<&'static TranslateServiceSpec> = TRANSLATE_SERVICE_CATALOG
            .iter()
            .filter(|spec| {
                let sg = if zh_cn { spec.zh_group } else { spec.intl_group };
                if sg != gid {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let loc_name = i18n::t_or_str("", spec.display_name_zh, spec.display_name_en).to_lowercase();
                let loc_badge = i18n::t_or_str("", spec.badge_zh, spec.badge_en).to_lowercase();
                let loc_desc = i18n::t_or_str("", spec.desc_zh, spec.desc_en).to_lowercase();
                spec.display_name_zh.to_lowercase().contains(&q)
                    || spec.display_name_en.to_lowercase().contains(&q)
                    || loc_name.contains(&q)
                    || loc_badge.contains(&q)
                    || loc_desc.contains(&q)
                    || spec.kind.to_ascii_lowercase().contains(&q)
                    || spec.catalog_id.to_ascii_lowercase().contains(&q)
                    || spec.desc_zh.to_lowercase().contains(&q)
                    || spec.desc_en.to_lowercase().contains(&q)
                    || spec.keywords.to_ascii_lowercase().contains(&q)
            })
            .collect();
        items.sort_by_key(|spec| if zh_cn { spec.zh_order } else { spec.intl_order });
        if !items.is_empty() {
            out.push((title_zh, title_en, items));
        }
    }
    out
}

/// 严格对齐 C++ `isValidProfileIdToken`（仅 ASCII 字母/数字/`_`/`-`/`.`，长度 1..=64）
pub(super) fn is_valid_profile_id_token(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

/// 为新增服务生成稳定且唯一的 profile ID
pub(super) fn generate_next_profile_id(base_catalog_id: &str, existing_ids: &[String]) -> String {
    let sanitized: String = base_catalog_id
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(56)
        .collect();
    let stem = if sanitized.is_empty() {
        "custom_service".to_string()
    } else {
        sanitized
    };
    if !existing_ids.iter().any(|x| x.eq_ignore_ascii_case(&stem)) {
        return stem;
    }
    for n in 2..=999 {
        let cand = format!("{stem}_{n}");
        if is_valid_profile_id_token(&cand)
            && !existing_ids.iter().any(|x| x.eq_ignore_ascii_case(&cand))
        {
            return cand;
        }
    }
    format!("{stem}_x")
}

/// 从 `translate.getSettings` JSON 中解析多服务槽位列表（保持 priority 升序）
pub(super) fn parse_translate_profiles(tr: Option<&Value>) -> Vec<TranslateProfileItem> {
    let Some(arr) = tr.and_then(|v| v.get("profiles")).and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut items: Vec<TranslateProfileItem> = arr
        .iter()
        .filter_map(|raw| {
            let obj = raw.as_object()?;
            let id = obj.get("id").and_then(Value::as_str)?.trim().to_string();
            let kind = obj.get("kind").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() || kind.is_empty() {
                return None;
            }
            Some(TranslateProfileItem {
                id,
                kind,
                display_name: obj
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                base_url: obj
                    .get("baseUrl")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                model: obj
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                region: obj
                    .get("region")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                priority: obj.get("priority").and_then(Value::as_i64).unwrap_or(0),
                has_api_key: obj.get("hasApiKey").and_then(Value::as_bool).unwrap_or(false),
                api_key_masked: obj
                    .get("apiKeyMasked")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                has_app_id: obj.get("hasAppId").and_then(Value::as_bool).unwrap_or(false),
                app_id_masked: obj
                    .get("appIdMasked")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect();
    items.sort_by_key(|p| p.priority);
    items
}

/// 序列化单个槽位元数据（严禁携带掩码串，以免覆盖真实凭据）
pub(super) fn profile_metadata_json(p: &TranslateProfileItem) -> Value {
    json!({
        "id": p.id,
        "kind": p.kind,
        "displayName": p.display_name,
        "baseUrl": p.base_url,
        "model": p.model,
        "region": p.region,
        "enabled": p.enabled,
        "priority": p.priority,
    })
}

/// 序列化完整 `profiles` 写回载荷（仅在目标槽位按需附带新密钥或清除标志）
pub(super) fn build_profiles_write_payload(
    profiles: &[TranslateProfileItem],
    target_id: &str,
    new_api_key: Option<&str>,
    clear_api_key: bool,
    new_app_id: Option<&str>,
    clear_app_id: bool,
) -> Value {
    let arr: Vec<Value> = profiles
        .iter()
        .map(|p| {
            let mut val = profile_metadata_json(p);
            if p.id == target_id {
                if let Some(obj) = val.as_object_mut() {
                    if clear_api_key {
                        obj.insert("clearApiKey".into(), json!(true));
                    } else if let Some(k) = new_api_key.map(str::trim).filter(|s| !s.is_empty()) {
                        obj.insert("apiKey".into(), json!(k));
                    }
                    if clear_app_id {
                        obj.insert("clearAppId".into(), json!(true));
                    } else if let Some(a) = new_app_id.map(str::trim).filter(|s| !s.is_empty()) {
                        obj.insert("appId".into(), json!(a));
                    }
                }
            }
            val
        })
        .collect();
    Value::Array(arr)
}

/// 根据已有槽位匹配目录元数据（用于推荐徽标与图标显示）
pub(super) fn catalog_spec_for_profile(p: &TranslateProfileItem) -> Option<&'static TranslateServiceSpec> {
    let low_kind = p.kind.trim().to_ascii_lowercase();
    let low_url = p.base_url.trim().to_ascii_lowercase();
    if low_kind == "index_translate" {
        return TRANSLATE_SERVICE_CATALOG.iter().find(|s| s.catalog_id == "index_translate");
    }
    if low_kind == "edge_free" || low_kind == "google_free" || low_kind == "claude"
        || low_kind == "deepl" || low_kind == "niutrans" || low_kind == "baidu"
        || low_kind == "tencent_tmt" || low_kind == "volc_translate"
        || low_kind == "azure_translator"
    {
        return TRANSLATE_SERVICE_CATALOG.iter().find(|s| s.kind == low_kind);
    }
    if low_kind == "openai_compatible" && !low_url.is_empty() {
        if let Some(found) = TRANSLATE_SERVICE_CATALOG
            .iter()
            .find(|s| !s.base_url.is_empty() && low_url.starts_with(&s.base_url.to_ascii_lowercase()))
        {
            return Some(found);
        }
    }
    TRANSLATE_SERVICE_CATALOG.iter().find(|s| s.catalog_id == "custom_openai")
}

/// 槽位列表卡片的场景推荐徽标（非 zh-CN 下对 Index-Translate 显式标注「中文/亚太优化」）
pub(super) fn profile_badge_label(p: &TranslateProfileItem, locale: &str) -> String {
    if p.kind.eq_ignore_ascii_case("index_translate") && !is_zh_cn_locale(locale) {
        return i18n::t_or_str("", "中文/亚太优化", "CN/APAC Tuned");
    }
    if p.kind.eq_ignore_ascii_case("openai_compatible") && is_local_ollama_url(&p.base_url) {
        return i18n::t_or_str("", "本地离线", "Offline Local");
    }
    if let Some(spec) = catalog_spec_for_profile(p) {
        return i18n::t_or_str("", spec.badge_zh, spec.badge_en);
    }
    i18n::t_or_str("", "自定义", "Custom")
}

/// 规范化多引擎对照勾选项（保留 1..=4 家，去重）
pub(super) fn toggle_profile_compare_selection(
    current: &[String],
    target_id: &str,
) -> Result<Vec<String>, &'static str> {
    let tid = target_id.trim();
    if tid.is_empty() {
        return Err("empty");
    }
    let mut next: Vec<String> = Vec::new();
    for id in current {
        let s = id.trim();
        if !s.is_empty() && !next.iter().any(|x| x == s) {
            next.push(s.to_string());
        }
    }
    if let Some(pos) = next.iter().position(|x| x == tid) {
        if next.len() <= 1 {
            return Err("min_one");
        }
        next.remove(pos);
        Ok(next)
    } else {
        if next.len() >= MAX_COMPARE_ENGINES {
            return Err("max_four");
        }
        next.push(tid.to_string());
        Ok(next)
    }
}

/// 按服务 kind 给出精简协议说明
pub(super) fn profile_kind_label(kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "index_translate" | "bilibili" => i18n::t_or_str("", "Bilibili 免费 AI", "Bilibili Free AI"),
        "edge_free" | "edge" => i18n::t_or_str("", "Microsoft Edge 免费", "Microsoft Edge Free"),
        "google_free" | "google" => i18n::t_or_str("", "Google 免费", "Google Free"),
        "openai_compatible" | "openai" => i18n::t_or_str("", "OpenAI 兼容", "OpenAI-Compatible"),
        "claude" | "anthropic" => i18n::t_or_str("", "Claude 原生", "Native Claude"),
        "deepl" => i18n::t_or_str("", "DeepL 专业", "DeepL Pro/Free"),
        "niutrans" => i18n::t_or_str("", "小牛翻译", "NiuTrans"),
        "baidu" => i18n::t_or_str("", "百度翻译", "Baidu Translate"),
        "tencent_tmt" => i18n::t_or_str("", "腾讯云 TMT", "Tencent Cloud TMT"),
        "volc_translate" => i18n::t_or_str("", "火山翻译", "Volcengine Translate"),
        "azure_translator" => i18n::t_or_str("", "Azure Translator", "Azure Translator"),
        other => other.to_string(),
    }
}

pub(super) const CLAUDE_MODEL_PRESETS: &[(&str, &str, &str)] = &[
    ("claude-3-5-haiku-latest", "Claude 3.5 Haiku（极速）", "Claude 3.5 Haiku (Fast)"),
    ("claude-sonnet-4-20250514", "Claude Sonnet 4（旗舰）", "Claude Sonnet 4 (Flagship)"),
];

pub(super) const TRANSLATE_PROMPT_PRESETS: &[(&str, &str, &str)] = &[
    ("accurate", "精准忠实", "Accurate"),
    ("academic", "学术论文", "Academic"),
    ("natural", "自然口语", "Natural"),
    ("code", "代码技术", "Code & Tech"),
    ("polish", "润色改写", "Polish"),
    ("custom", "自定义", "Custom"),
];

pub(super) const TRANSLATE_BYOK_PRESETS: &[TranslateByokPreset] = &[
    TranslateByokPreset {
        id: "openai",
        label_zh: "OpenAI",
        label_en: "OpenAI",
        kind: "openai",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
    },
    TranslateByokPreset {
        id: "claude",
        label_zh: "Claude",
        label_en: "Claude",
        kind: "claude",
        base_url: DEFAULT_CLAUDE_BASE_URL,
        model: DEFAULT_CLAUDE_MODEL,
    },
    TranslateByokPreset {
        id: "deepseek",
        label_zh: "DeepSeek",
        label_en: "DeepSeek",
        kind: "openai",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
    },
    TranslateByokPreset {
        id: "gemini",
        label_zh: "Gemini",
        label_en: "Gemini",
        kind: "openai",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
    },
    TranslateByokPreset {
        id: "deepl",
        label_zh: "DeepL",
        label_en: "DeepL",
        kind: "deepl",
        base_url: "",
        model: "",
    },
    TranslateByokPreset {
        id: "ollama",
        label_zh: "Ollama 本地",
        label_en: "Ollama Local",
        kind: "openai",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
    },
];


pub(super) fn is_bilibili_index_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u == "https://index-translate.bilibili.com"
        || u.starts_with("https://index-translate.bilibili.com/")
}

pub(super) fn is_local_ollama_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://127.0.0.1")
        || u.starts_with("https://127.0.0.1")
        || u.starts_with("http://localhost")
        || u.starts_with("https://localhost")
        || u.starts_with("http://[::1]")
        || u.starts_with("https://[::1]")
}


/// 将翻译后端返回的英文通道代码转换为清晰自然的多语言说明，杜绝裸英文代码泄漏
pub(super) fn friendly_translate_provider_label(raw: &str) -> String {
    let norm = raw.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" => String::new(),
        "free_auto" | "free" => i18n::tr_zh_str("当前通道：免费聚合（自动兜底）"),
        "edge" | "free_edge" | "edge_free" | "microsoft_edge" => i18n::tr_zh_str("当前通道：Microsoft Edge 免费源"),
        "google" | "free_google" | "google_free" => i18n::tr_zh_str("当前通道：Google 免费源"),
        "openai" | "openai_compatible" => i18n::tr_zh_str("当前通道：OpenAI 兼容接口"),
        "deepl" => i18n::tr_zh_str("当前通道：DeepL 专业接口"),
        "claude" | "anthropic" => i18n::t_or_str(
            "",
            "当前通道：Anthropic Claude 原生接口",
            "Channel: Native Anthropic Claude",
        ),
        "index_translate" | "bilibili" => i18n::tr_zh_str("当前通道：免费 AI 翻译 (Index-Translate)"),
        "niutrans" => i18n::t_or_str("", "当前通道：小牛翻译 (NiuTrans)", "Channel: NiuTrans"),
        "baidu" => i18n::t_or_str("", "当前通道：百度翻译", "Channel: Baidu Translate"),
        "tencent_tmt" => i18n::t_or_str("", "当前通道：腾讯云机器翻译 (TMT)", "Channel: Tencent Cloud TMT"),
        "volc_translate" => i18n::t_or_str("", "当前通道：火山翻译 (Volcengine)", "Channel: Volcengine Translate"),
        "azure_translator" => i18n::t_or_str("", "当前通道：Azure Translator", "Channel: Azure Translator"),
        "siliconflow" => i18n::t_or_str("", "当前通道：硅基流动 SiliconFlow", "Channel: SiliconFlow"),
        "dashscope" => i18n::t_or_str("", "当前通道：通义千问 DashScope", "Channel: Qwen DashScope"),
        "zhipu" => i18n::t_or_str("", "当前通道：智谱 GLM", "Channel: Zhipu GLM"),
        "deepseek" => i18n::t_or_str("", "当前通道：DeepSeek", "Channel: DeepSeek"),
        "volc_ark" => i18n::t_or_str("", "当前通道：火山方舟 Doubao", "Channel: Volcengine Ark"),
        "hunyuan" => i18n::t_or_str("", "当前通道：腾讯混元", "Channel: Tencent Hunyuan"),
        "moonshot" => i18n::t_or_str("", "当前通道：Kimi Moonshot", "Channel: Kimi Moonshot"),
        "minimax" => i18n::t_or_str("", "当前通道：MiniMax", "Channel: MiniMax"),
        "gemini" => i18n::t_or_str("", "当前通道：Google Gemini", "Channel: Google Gemini"),
        "openrouter" => i18n::t_or_str("", "当前通道：OpenRouter", "Channel: OpenRouter"),
        "groq" => i18n::t_or_str("", "当前通道：Groq", "Channel: Groq"),
        "ollama" => i18n::t_or_str("", "当前通道：Ollama 本地模型", "Channel: Ollama Local"),
        "lm_studio" => i18n::t_or_str("", "当前通道：LM Studio 本地模型", "Channel: LM Studio Local"),
        _ => i18n::tr_zh_fmt_str("当前通道：{{v1}}", &[("v1", &format!("{}", raw.trim()))]),
    }
}


impl SettingsAppView {
    /// OCR Tab 2 (`translate`): 3 场景渐进式翻译通道（修复 `"free_auto"` + 免费 AI 3 档 + BYOK 5 预设 + 连通测试回显）
    pub(super) fn render_ocr_translate_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tr = self.domains.get("translate");
        let raw_provider = tr
            .and_then(|v| v.get("provider"))
            .and_then(Value::as_str)
            .unwrap_or("openai")
            .to_string();
        let backend_base_url = tr
            .and_then(|v| v.get("openaiBaseUrl"))
            .and_then(Value::as_str)
            .unwrap_or(INDEX_TRANSLATE_BASE_URL)
            .to_string();
        let backend_model = tr
            .and_then(|v| v.get("openaiModel"))
            .and_then(Value::as_str)
            .unwrap_or("Index-Translate-9B")
            .to_string();
        let free_primary = tr
            .and_then(|v| v.get("freePrimary"))
            .and_then(Value::as_str)
            .unwrap_or("edge")
            .to_string();
        let has_openai_key = tr
            .and_then(|v| v.get("hasOpenaiApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let openai_masked = tr
            .and_then(|v| v.get("openaiApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_deepl_ep = tr
            .and_then(|v| v.get("deeplEndpoint"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_deepl_key = tr
            .and_then(|v| v.get("hasDeeplApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let deepl_masked = tr
            .and_then(|v| v.get("deeplApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_claude_url = tr
            .and_then(|v| v.get("claudeBaseUrl"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_CLAUDE_BASE_URL)
            .to_string();
        let backend_claude_model = tr
            .and_then(|v| v.get("claudeModel"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_CLAUDE_MODEL)
            .to_string();
        let has_claude_key = tr
            .and_then(|v| v.get("hasClaudeKey").or_else(|| v.get("hasClaudeApiKey")))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let claude_masked = tr
            .and_then(|v| v.get("claudeApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let active_prompt_preset = tr
            .and_then(|v| v.get("promptPreset"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("accurate")
            .to_string();
        let backend_custom_prompt = tr
            .and_then(|v| v.get("customSystemPrompt"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_glossary = tr
            .and_then(|v| v.get("glossaryText"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let open_win_hotkey = self
            .domains
            .get("hotkeys")
            .and_then(|h| h.get("Open Translator"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Alt+Shift+T")
            .to_string();
        let target_lang = tr
            .and_then(|v| v.get("targetLang"))
            .and_then(Value::as_str)
            .unwrap_or("zh-Hans")
            .to_string();
        let secondary_lang = tr
            .and_then(|v| v.get("secondaryTargetLang"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_string();
        let timeout_sec = tr
            .and_then(|v| v.get("timeoutSec"))
            .and_then(Value::as_i64)
            .unwrap_or(15);

        // 惰性创建并自动与后端首次同步 BYOK（含 Claude）及风格/术语表输入框
        let url_inp =
            self.get_or_create_input("tr-openai-url", "https://api.openai.com/v1", window, cx);
        let model_inp = self.get_or_create_input("tr-openai-model", "gpt-4o-mini", window, cx);
        let key_inp_ph = if has_openai_key {
            i18n::tr_zh_str("留空保持已保存密钥不变，或粘贴新 Key 覆盖")
        } else {
            i18n::tr_zh_str("输入 API Key（Ollama 本地无需填写）")
        };
        let key_inp = self.get_or_create_secret_input("tr-openai-key", &key_inp_ph, window, cx);
        let deepl_ep_inp = self.get_or_create_input(
            "tr-deepl-ep",
            &i18n::tr_zh_str("留空自动识别 Free / Pro（或填写自定义代理 Endpoint）"),
            window,
            cx,
        );
        let deepl_key_ph = if has_deepl_key {
            i18n::tr_zh_str("留空保持已保存 DeepL Key 不变，或粘贴新 Key 覆盖")
        } else {
            i18n::tr_zh_str("输入 DeepL Auth Key（例如 xxxx:fx）")
        };
        let deepl_key_inp = self.get_or_create_secret_input("tr-deepl-key", &deepl_key_ph, window, cx);
        let claude_url_inp = self.get_or_create_input(
            "tr-claude-url-wb",
            DEFAULT_CLAUDE_BASE_URL,
            window,
            cx,
        );
        let claude_model_inp = self.get_or_create_input(
            "tr-claude-model-wb",
            DEFAULT_CLAUDE_MODEL,
            window,
            cx,
        );
        let claude_key_ph = if has_claude_key {
            i18n::t_or_str(
                "",
                "留空保持已保存 Claude Key 不变，或粘贴新 Key 覆盖",
                "Leave blank to keep saved Claude key, or paste a new key",
            )
        } else {
            i18n::t_or_str(
                "",
                "输入 Anthropic API Key（例如 sk-ant-...）",
                "Enter Anthropic API Key (e.g. sk-ant-...)",
            )
        };
        let claude_key_inp =
            self.get_or_create_secret_input("tr-claude-key-wb", &claude_key_ph, window, cx);
        let custom_prompt_area = self.get_or_create_textarea_bilingual(
            "tr-custom-prompt-area",
            "例如：你是一名资深技术翻译专家，请保留代码块与专有名词原文，输出地道简洁的中文译文...",
            "e.g. You are a senior technical translator. Preserve code tokens and translate naturally...",
            3,
            7,
            window,
            cx,
        );
        let glossary_area = self.get_or_create_textarea_bilingual(
            "tr-glossary-area",
            "每行一条术语映射（原词 = 译词），例如：\nWorkspace = 工作区\nSnapZones = 磁吸分屏",
            "One mapping per line (Source = Target), e.g.:\nWorkspace = Project Space\nSnapZones = Snap Layout",
            3,
            8,
            window,
            cx,
        );

        // 当后端值首次返回或变化时同步未编辑草稿
        let sync_pairs: &[(&str, &gpui_kit::Entity<InputState>, &str)] = &[
            ("tr-openai-url", &url_inp, &backend_base_url),
            ("tr-openai-model", &model_inp, &backend_model),
            ("tr-deepl-ep", &deepl_ep_inp, &backend_deepl_ep),
            ("tr-claude-url-wb", &claude_url_inp, &backend_claude_url),
            ("tr-claude-model-wb", &claude_model_inp, &backend_claude_model),
        ];
        for (k, ent, bval) in sync_pairs {
            let prev = self
                .text_input_last_backend
                .get(*k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != *bval {
                let ui_now = ent.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = (*bval).to_string();
                    ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert((*k).to_string(), (*bval).to_string());
            }
        }
        for (k, area, bval) in [
            ("tr-custom-prompt-area", &custom_prompt_area, backend_custom_prompt.as_str()),
            ("tr-glossary-area", &glossary_area, backend_glossary.as_str()),
        ] {
            let prev = self
                .text_input_last_backend
                .get(k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != bval {
                let ui_now = area.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = bval.to_string();
                    area.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert(k.to_string(), bval.to_string());
            }
        }

        let derived_mode = if raw_provider.eq_ignore_ascii_case("free_auto")
            || raw_provider.eq_ignore_ascii_case("auto_free")
            || raw_provider.eq_ignore_ascii_case("free")
        {
            "free_dual"
        } else if (raw_provider.eq_ignore_ascii_case("openai")
            || raw_provider.eq_ignore_ascii_case("openai_compatible"))
            && is_bilibili_index_url(&backend_base_url)
        {
            "free_ai"
        } else {
            "custom"
        };
        let ui_mode = self
            .ui_strings
            .get("tr_ui_mode")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(derived_mode)
            .to_string();

        let custom_sub = self
            .ui_strings
            .get("tr_custom_sub")
            .filter(|s| matches!(s.as_str(), "openai" | "deepl" | "claude"))
            .map(String::as_str)
            .unwrap_or(if raw_provider.eq_ignore_ascii_case("deepl") {
                "deepl"
            } else if raw_provider.eq_ignore_ascii_case("claude") {
                "claude"
            } else {
                "openai"
            })
            .to_string();

        let cur_url_draft = url_inp.read(cx).value().trim().to_string();
        let is_local_ollama =
            ui_mode == "custom" && custom_sub == "openai" && is_local_ollama_url(&cur_url_draft);

        let badge_text = if is_local_ollama {
            i18n::tr_zh_str("本地离线大模型 (Ollama)")
        } else if ui_mode == "free_ai" {
            i18n::tr_zh_str("公网免费 AI 翻译 (免 Key)")
        } else if ui_mode == "free_dual" {
            i18n::tr_zh_str("免配置双源通道")
        } else if custom_sub == "claude" {
            i18n::t_or_str(
                "",
                "Anthropic Claude 原生通道 (DPAPI 加密)",
                "Anthropic Claude Native (DPAPI)",
            )
        } else {
            i18n::tr_zh_str("自有 API (DPAPI 本地加密)")
        };

        let testing = self.ui_flags.get("tr_testing").copied().unwrap_or(false);
        let test_res = self.ui_values.get("tr_test_res").cloned();

        let url_for_mode = url_inp.clone();
        let model_for_mode = model_inp.clone();
        let url_for_save = url_inp.clone();
        let model_for_save = model_inp.clone();
        let key_for_save = key_inp.clone();
        let dep_for_save = deepl_ep_inp.clone();
        let dkey_for_save = deepl_key_inp.clone();
        let claude_url_for_save = claude_url_inp.clone();
        let claude_model_for_save = claude_model_inp.clone();
        let claude_key_for_save = claude_key_inp.clone();

        let url_for_test = url_inp.clone();
        let model_for_test = model_inp.clone();
        let key_for_test = key_inp.clone();
        let dep_for_test = deepl_ep_inp.clone();
        let dkey_for_test = deepl_key_inp.clone();
        let claude_url_for_test = claude_url_inp.clone();
        let claude_model_for_test = claude_model_inp.clone();
        let claude_key_for_test = claude_key_inp.clone();
        let ui_mode_for_test = ui_mode.clone();
        let custom_sub_for_test = custom_sub.clone();
        let custom_sub_for_save = custom_sub.clone();
        let glossary_line_count = glossary_area
            .read(cx)
            .value()
            .lines()
            .filter(|line| line.contains('=') && !line.trim().starts_with('#'))
            .count();

        v_flex()
            .gap(px(12.0))
            // 顶部高定快捷卡片：直开独立翻译工作台 + 实时快捷键键帽
            .child(
                gradient_hero_card(pal)
                    .p(px(14.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(36.0))
                                            .flex_shrink_0()
                                            .rounded(px(10.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("globe", 18.0)
                                                    .text_color(pal.accent_text),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "独立多引擎对照翻译工作台",
                                                        "Standalone Multi-Engine Translator",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("下方翻译通道与互译语种同时作用于「全局划词翻译」、「无弹窗原位替换」与「截屏原位译图」。")),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(kbd_combo_compact(&open_win_hotkey, pal))
                                    .child(
                                        std_button(
                                            "tr-open-standalone-win",
                                            i18n::t_or(
                                                "",
                                                "打开独立翻译窗口",
                                                "Open Translator Window",
                                            ),
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if is_ipc_connected() {
                                                this.invoke_host_action(
                                                    "translate.openWindow",
                                                    json!({}),
                                                    i18n::t_or_str(
                                                        "",
                                                        "已打开独立翻译窗口",
                                                        "Opened standalone translator window",
                                                    ),
                                                    cx,
                                                );
                                            } else {
                                                push_host_command(HostUiCommand::ShowTranslator {
                                                    initial_text: None,
                                                    auto_translate: false,
                                                });
                                            }
                                        })),
                                    ),
                            ),
                    ),
            )
            // 已配置多翻译服务槽位管理 + 16 语种智能排序分组添加面板 + 多引擎对照勾选（#345）
            .child(self.render_translate_profiles_card(pal, is_narrow, window, cx))
            // 核心 3 场景通道工作台卡（保留兼容旧预设与一键快捷切换）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("globe", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("翻译通道与凭据工作台")),
                                    ),
                            )
                            .child(status_pill(
                                if is_local_ollama || ui_mode != "custom" {
                                    pal.success
                                } else {
                                    pal.accent
                                },
                                badge_text,
                                pal,
                            )),
                    )
                    // 3 选 1 场景卡片
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "free_ai",
                                        "sparkles",
                                        i18n::tr_zh_str("免费 AI 翻译 (默认)"),
                                        i18n::tr_zh_str("Bilibili Index-Translate · 免 Key 开箱即用，译文自然"),
                                    ),
                                    (
                                        "free_dual",
                                        "zap",
                                        i18n::tr_zh_str("免费极速双源"),
                                        i18n::tr_zh_str("Microsoft Edge / Google 免费双通道自动故障切换"),
                                    ),
                                    (
                                        "custom",
                                        "lock",
                                        i18n::tr_zh_str("自有 API / 本地模型"),
                                        i18n::t_or_str(
                                            "",
                                            "接入 OpenAI / Claude / DeepSeek / Gemini / DeepL 或本地 Ollama",
                                            "Connect OpenAI / Claude / DeepSeek / Gemini / DeepL or local Ollama",
                                        ),
                                    ),
                                ]
                                .into_iter()
                                .map(|(mid, ic, title, desc)| {
                                    let active = ui_mode == mid;
                                    let u_m = url_for_mode.clone();
                                    let m_m = model_for_mode.clone();
                                    let cur_raw_prov = raw_provider.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("tr-scene-{mid}")))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .p(px(12.0))
                                        .rounded(px(R_CARD))
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(if active { pal.accent_soft } else { pal.wash })
                                        })
                                        .cursor_pointer()
                                        .gap(px(4.5))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ui_values.remove("tr_test_res");
                                            this.ui_strings
                                                .insert("tr_ui_mode".into(), mid.to_string());
                                            match mid {
                                                "free_ai" => {
                                                    let cur_m =
                                                        m_m.read(cx).value().trim().to_string();
                                                    let pref_m = if INDEX_TRANSLATE_MODELS
                                                        .iter()
                                                        .any(|(id, _, _)| *id == cur_m)
                                                    {
                                                        cur_m
                                                    } else {
                                                        "Index-Translate-9B".to_string()
                                                    };
                                                    u_m.update(cx, |s, cx| {
                                                        s.set_value(
                                                            INDEX_TRANSLATE_BASE_URL,
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    m_m.update(cx, |s, cx| {
                                                        s.set_value(pref_m.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(INDEX_TRANSLATE_BASE_URL),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(pref_m),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                            "openaiModel": pref_m,
                                                        }),
                                                        i18n::tr_zh_str("已切换为免费 AI 翻译 (Index-Translate)"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                "free_dual" => {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("free_auto"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "free_auto" }),
                                                        i18n::tr_zh_str("已切换为免费聚合（自动兜底）双源通道"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                _ => {
                                                    if cur_raw_prov.eq_ignore_ascii_case("deepl") {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "deepl".into(),
                                                        );
                                                    } else if cur_raw_prov
                                                        .eq_ignore_ascii_case("claude")
                                                    {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "claude".into(),
                                                        );
                                                    } else {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "openai".into(),
                                                        );
                                                        let u_now =
                                                            u_m.read(cx).value().trim().to_string();
                                                        if u_now.is_empty()
                                                            || is_bilibili_index_url(&u_now)
                                                        {
                                                            u_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "https://api.openai.com/v1",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            m_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "gpt-4o-mini",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                        }
                                                    }
                                                    cx.notify();
                                                }
                                            }
                                        }))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(lucide_svg(ic, 14.0).text_color(
                                                            if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_primary
                                                                })
                                                                .child(title),
                                                        ),
                                                )
                                                .when(active, |r| {
                                                    r.child(
                                                        lucide_svg("check", 13.5)
                                                            .text_color(pal.accent_text),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    )
                    // ── 场景 1 展开：免费 AI 3 档模型选择 ──────────────────────
                    .when(ui_mode == "free_ai", |col| {
                        let m_sel = model_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(9.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("选择免费 AI 模型档位（Bilibili Index-Translate）")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .w_full()
                                        .min_w_0()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir())
                                        .gap(px(8.0))
                                        .children(INDEX_TRANSLATE_MODELS.iter().map(
                                            |(mid, lbl, desc)| {
                                                let active = backend_model
                                                    .eq_ignore_ascii_case(mid);
                                                let mid_s = (*mid).to_string();
                                                let m_c = m_sel.clone();
                                                v_flex()
                                                    .id(SharedString::from(format!("tr-idx-{mid}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .p(px(10.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.surface_bg)
                                                    .border(px(if active { 1.5 } else { 1.0 }))
                                                    .border_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.border_subtle
                                                    })
                                                    .hover(move |s| s.bg(pal.wash))
                                                    .cursor_pointer()
                                                    .gap(px(3.0))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.ui_values.remove("tr_test_res");
                                                            m_c.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    mid_s.clone(),
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            let dom = this
                                                                .domains
                                                                .entry("translate".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "provider",
                                                                json!("openai"),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiBaseUrl",
                                                                json!(INDEX_TRANSLATE_BASE_URL),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiModel",
                                                                json!(mid_s),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "translate.updateSettings",
                                                                json!({
                                                                    "provider": "openai",
                                                                    "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                                    "openaiModel": mid_s,
                                                                }),
                                                                i18n::tr_zh_fmt_str(
                                                                    "已切换免费 AI 模型：{{model}}",
                                                                    &[("model", &i18n::tr_zh_str(lbl))],
                                                                ),
                                                                "ocr",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        h_dir()
                                                            .items_center()
                                                            .justify_between()
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::tr_zh(*lbl)),
                                                            )
                                                            .when(active, |r| {
                                                                r.child(
                                                                    lucide_svg("check", 12.5)
                                                                        .text_color(pal.accent_text),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh(*desc)),
                                                    )
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("公共免 Key 服务如遇高峰拥堵将自动回退至免费双源引擎，无需手动干预。")),
                                ),
                        )
                    })
                    // ── 场景 2 展开：免费极速双源首选线路 ──────────────────────
                    .when(ui_mode == "free_dual", |col| {
                        col.child(
                            h_dir()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_str("优先尝试引擎（失败自动秒切备用源）")),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("当前通道：免费聚合（自动兜底），免配置并支持 Edge / Google 双源容灾切换")),
                                        ),
                                )
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "tr-dual-edge",
                                                i18n::tr_zh_str("Microsoft Edge 优先"),
                                                free_primary.eq_ignore_ascii_case("edge"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("edge"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "edge"
                                                    }),
                                                    i18n::tr_zh_str("已设 Edge 为免费双源优先引擎"),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "tr-dual-google",
                                                i18n::tr_zh_str("Google 优先"),
                                                free_primary.eq_ignore_ascii_case("google"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("google"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "google"
                                                    }),
                                                    i18n::tr_zh_str("已设 Google 为免费双源优先引擎"),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // ── 场景 3 展开：自有 API / 本地模型 (BYOK 5 预设 + 表单) ──
                    .when(ui_mode == "custom", |col| {
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(11.0))
                                // 5 大一键预设芯片
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("一键预设：")),
                                        )
                                        .children(TRANSLATE_BYOK_PRESETS.iter().map(|pre| {
                                            let active = if pre.kind == "deepl" {
                                                custom_sub == "deepl"
                                            } else if pre.kind == "claude" {
                                                custom_sub == "claude"
                                            } else {
                                                custom_sub == "openai"
                                                    && cur_url_draft
                                                        .eq_ignore_ascii_case(pre.base_url)
                                            };
                                            let p = *pre;
                                            let u_p = url_inp.clone();
                                            let m_p = model_inp.clone();
                                            let cu_p = claude_url_inp.clone();
                                            let cm_p = claude_model_inp.clone();
                                            selectable_chip(
                                                SharedString::from(format!("tr-byok-{}", p.id)),
                                                i18n::t_or_str("", p.label_zh, p.label_en),
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_values.remove("tr_test_res");
                                                this.ui_strings
                                                    .insert("tr_ui_mode".into(), "custom".into());
                                                this.ui_strings.insert(
                                                    "tr_custom_sub".into(),
                                                    p.kind.to_string(),
                                                );
                                                if p.kind == "deepl" {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("deepl"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "deepl" }),
                                                        i18n::tr_zh_str("已切换至 DeepL 专业翻译通道"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else if p.kind == "claude" {
                                                    let cur_cu = cu_p.read(cx).value().trim().to_string();
                                                    let eff_cu = if cur_cu.is_empty() {
                                                        p.base_url.to_string()
                                                    } else {
                                                        cur_cu
                                                    };
                                                    let cur_cm = cm_p.read(cx).value().trim().to_string();
                                                    let eff_cm = if cur_cm.is_empty() {
                                                        p.model.to_string()
                                                    } else {
                                                        cur_cm
                                                    };
                                                    cu_p.update(cx, |s, cx| {
                                                        s.set_value(eff_cu.clone(), window, cx)
                                                    });
                                                    cm_p.update(cx, |s, cx| {
                                                        s.set_value(eff_cm.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "provider", json!("claude"));
                                                    write_dotted_value(dom, "claudeBaseUrl", json!(eff_cu));
                                                    write_dotted_value(dom, "claudeModel", json!(eff_cm));
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "claude",
                                                            "claudeBaseUrl": eff_cu,
                                                            "claudeModel": eff_cm,
                                                        }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已切换至 Anthropic Claude 原生通道",
                                                            "Switched to native Anthropic Claude provider",
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else {
                                                    u_p.update(cx, |s, cx| {
                                                        s.set_value(p.base_url, window, cx)
                                                    });
                                                    m_p.update(cx, |s, cx| {
                                                        s.set_value(p.model, window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(p.base_url),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(p.model),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": p.base_url,
                                                            "openaiModel": p.model,
                                                        }),
                                                        i18n::tr_zh_fmt_str(
                                                            "已应用 {{name}} 预设参数",
                                                            &[("name", &i18n::t_or_str("", p.label_zh, p.label_en))],
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                            }))
                                        })),
                                )
                                // OpenAI 兼容 / Claude 原生 / DeepL 具体表单
                                .child(if custom_sub == "claude" {
                                    let cur_claude_model_draft =
                                        claude_model_inp.read(cx).value().trim().to_string();
                                    let cm_preset_inp = claude_model_inp.clone();
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude 接口地址 (Base URL)",
                                                                    "Claude API Base URL",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&claude_url_inp).cleanable(true)),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude 模型名称",
                                                                    "Claude Model",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&claude_model_inp).cleanable(true)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or(
                                                            "",
                                                            "推荐模型：",
                                                            "Presets:",
                                                        )),
                                                )
                                                .children(CLAUDE_MODEL_PRESETS.iter().map(|&(mid, lzh, len)| {
                                                    let active = cur_claude_model_draft
                                                        .eq_ignore_ascii_case(mid);
                                                    let m_inp_c = cm_preset_inp.clone();
                                                    selectable_chip(
                                                        SharedString::from(format!("tr-claude-m-{mid}")),
                                                        i18n::t_or_str("", lzh, len),
                                                        active,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        m_inp_c.update(cx, |s, cx| s.set_value(mid, window, cx));
                                                        let dom = this
                                                            .domains
                                                            .entry("translate".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "claudeModel", json!(mid));
                                                        this.invoke_host_action_and_refresh(
                                                            "translate.updateSettings",
                                                            json!({ "provider": "claude", "claudeModel": mid }),
                                                            i18n::t_or_str(
                                                                "",
                                                                "已切换 Claude 模型预设",
                                                                "Updated Claude model preset",
                                                            ),
                                                            "ocr",
                                                            cx,
                                                        );
                                                    }))
                                                })),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude API Key（本机 DPAPI 加密存储）",
                                                                    "Claude API Key (DPAPI Encrypted)",
                                                                )),
                                                        )
                                                        .when(has_claude_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !claude_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                claude_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&claude_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_claude_key, |r| {
                                                            let ck_clr = claude_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-claude-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        ck_clr.update(cx, |s, cx| {
                                                                            s.set_value("", window, cx)
                                                                        });
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearClaudeApiKey": true }),
                                                                            i18n::t_or_str(
                                                                                "",
                                                                                "已清除已保存的 Claude API Key",
                                                                                "Cleared saved Claude API key",
                                                                            ),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else if custom_sub == "openai" {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("接口地址 (API Base URL)")),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&url_inp).cleanable(true)),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("模型名称")),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&model_inp).cleanable(true)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("API Key（本机加密存储）")),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !openai_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                openai_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            let k_clr = key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-oai-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        k_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearOpenaiApiKey": true }),
                                                                            i18n::tr_zh_str("已清除已保存的 OpenAI API Key"),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("DeepL 授权密钥（本机加密存储）")),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !deepl_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                deepl_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&deepl_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            let dk_clr = deepl_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-dl-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        dk_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearDeeplApiKey": true }),
                                                                            i18n::tr_zh_str("已清除已保存的 DeepL Key"),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("DeepL 接口地址（可选，留空自动识别免费版 / 专业版）")),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .child(Input::new(&deepl_ep_inp).cleanable(true)),
                                                ),
                                        )
                                        .into_any_element()
                                }),
                        )
                    })
                    // ── 底部固定操作栏（保存凭据 + 增强连通性测试 + 原地回显卡片） ──
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(flat_divider(pal))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .when(ui_mode == "custom", |r| {
                                        r.child(
                                            std_button(
                                                "tr-save-byok",
                                                i18n::tr_zh_str("保存凭据与配置"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let payload = if custom_sub_for_save == "claude" {
                                                    let u = claude_url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = claude_model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = claude_key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("claude"));
                                                    obj.insert(
                                                        "claudeBaseUrl".into(),
                                                        json!(if u.is_empty() {
                                                            DEFAULT_CLAUDE_BASE_URL.to_string()
                                                        } else {
                                                            u
                                                        }),
                                                    );
                                                    obj.insert(
                                                        "claudeModel".into(),
                                                        json!(if m.is_empty() {
                                                            DEFAULT_CLAUDE_MODEL.to_string()
                                                        } else {
                                                            m
                                                        }),
                                                    );
                                                    if !k.is_empty() {
                                                        obj.insert("claudeApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else if custom_sub_for_save == "openai" {
                                                    let u = url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("openai"));
                                                    obj.insert("openaiBaseUrl".into(), json!(u));
                                                    obj.insert("openaiModel".into(), json!(m));
                                                    if !k.is_empty() {
                                                        obj.insert("openaiApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else {
                                                    let ep = dep_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = dkey_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("deepl"));
                                                    obj.insert("deeplEndpoint".into(), json!(ep));
                                                    if !k.is_empty() {
                                                        obj.insert("deeplApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                };
                                                let k_clear = key_for_save.clone();
                                                let dk_clear = dkey_for_save.clone();
                                                let ck_clear = claude_key_for_save.clone();
                                                this.call_rpc_media_cb(
                                                    "translate.updateSettings",
                                                    payload,
                                                    6000,
                                                    window,
                                                    cx,
                                                    move |view, resp, window, cx| {
                                                        let ok = resp
                                                            .get("success")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        if !ok {
                                                            let err = resp
                                                                .get("error")
                                                                .and_then(Value::as_str)
                                                                .map(friendly_backend_error)
                                                                .unwrap_or_else(|| i18n::tr_zh_str("保存翻译凭据失败"));
                                                            view.toast_text = Some((err, true));
                                                            return;
                                                        }
                                                        if let Some(s) = resp.get("settings") {
                                                            view.domains
                                                                .insert("translate".into(), s.clone());
                                                        }
                                                        k_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        dk_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        ck_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已保存翻译凭据与通道配置"),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("ocr", cx);
                                                    },
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "tr-test-conn",
                                            if testing {
                                                i18n::tr_zh_str("正在探测翻译连通性...")
                                            } else {
                                                i18n::tr_zh_str("测试翻译连通性")
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .when(ui_mode != "custom", |b| b.primary())
                                        .when(ui_mode == "custom", |b| b.outline())
                                        .disabled(testing)
                                        .icon(t3k_btn_icon("zap"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let eff_provider = match ui_mode_for_test.as_str() {
                                                "free_dual" => "free_auto",
                                                "free_ai" => "openai",
                                                _ => custom_sub_for_test.as_str(),
                                            };
                                            let mut cand = serde_json::Map::new();
                                            cand.insert("provider".into(), json!(eff_provider));
                                            cand.insert("targetLang".into(), json!(target_lang));
                                            cand.insert(
                                                "secondaryTargetLang".into(),
                                                json!(secondary_lang),
                                            );
                                            cand.insert("freePrimary".into(), json!(free_primary));
                                            cand.insert("timeoutSec".into(), json!(timeout_sec));
                                            if eff_provider == "openai" {
                                                let u = if ui_mode_for_test == "free_ai" {
                                                    INDEX_TRANSLATE_BASE_URL.to_string()
                                                } else {
                                                    url_for_test.read(cx).value().trim().to_string()
                                                };
                                                let m = model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("openaiBaseUrl".into(), json!(u));
                                                cand.insert("openaiModel".into(), json!(m));
                                                let k =
                                                    key_for_test.read(cx).value().trim().to_string();
                                                if ui_mode_for_test == "custom" && !k.is_empty() {
                                                    cand.insert("openaiApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "claude" {
                                                let u = claude_url_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                let m = claude_model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert(
                                                    "claudeBaseUrl".into(),
                                                    json!(if u.is_empty() {
                                                        DEFAULT_CLAUDE_BASE_URL.to_string()
                                                    } else {
                                                        u
                                                    }),
                                                );
                                                cand.insert(
                                                    "claudeModel".into(),
                                                    json!(if m.is_empty() {
                                                        DEFAULT_CLAUDE_MODEL.to_string()
                                                    } else {
                                                        m
                                                    }),
                                                );
                                                let k = claude_key_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("claudeApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "deepl" {
                                                let ep = dep_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("deeplEndpoint".into(), json!(ep));
                                                let k = dkey_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("deeplApiKey".into(), json!(k));
                                                }
                                            }
                                            this.ui_flags.insert("tr_testing".into(), true);
                                            this.ui_values.remove("tr_test_res");
                                            cx.notify();
                                            this.call_rpc_media_cb(
                                                "translate.testConnection",
                                                Value::Object(cand),
                                                (timeout_sec.max(5) as u64 + 5) * 1000,
                                                window,
                                                cx,
                                                |view, resp, _, _| {
                                                    view.ui_flags
                                                        .insert("tr_testing".into(), false);
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    let ms = resp
                                                        .get("elapsedMs")
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(0);
                                                    view.ui_values
                                                        .insert("tr_test_res".into(), resp.clone());
                                                    if ok {
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_fmt_str("翻译通道探测通过，耗时 {{ms}} ms", &[("ms", &format!("{}", ms))]),
                                                            false,
                                                        ));
                                                    } else {
                                                        let err = resp
                                                            .get("errorMessage")
                                                            .or_else(|| resp.get("errorCode"))
                                                            .or_else(|| resp.get("error"))
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("翻译连通性测试失败"));
                                                        view.toast_text = Some((err, true));
                                                    }
                                                },
                                            );
                                        })),
                                    ),
                            )
                            // 原地回显测试结果卡片
                            .when_some(test_res, |col, res| {
                                let ok = res
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let used = res
                                    .get("providerUsed")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let elapsed = res.get("elapsedMs").and_then(Value::as_i64);
                                let sample = res
                                    .get("sampleOutput")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let err_msg = res
                                    .get("errorMessage")
                                    .or_else(|| res.get("errorCode"))
                                    .or_else(|| res.get("error"))
                                    .and_then(Value::as_str)
                                    .map(friendly_backend_error)
                                    .unwrap_or_else(|| i18n::tr_zh_str("连接探测失败"));

                                col.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(if ok {
                                            pal.border_subtle
                                        } else {
                                            pal.danger
                                        })
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .gap(px(7.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(status_pill(
                                                    if ok { pal.success } else { pal.danger },
                                                    if ok { i18n::tr_zh_str("连通正常") } else { i18n::tr_zh_str("探测失败") },
                                                    pal,
                                                ))
                                                .when(!used.is_empty(), |r| {
                                                    r.child(inline_code_pill(
                                                        friendly_translate_provider_label(&used),
                                                        pal,
                                                    ))
                                                })
                                                .when_some(elapsed.filter(|&e| e >= 0), |r, ms| {
                                                    r.child(inline_code_pill(
                                                        format!("{ms} ms"),
                                                        pal,
                                                    ))
                                                }),
                                        )
                                        .child(if ok && !sample.is_empty() {
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(format!("Hello, Tools3000! -> {sample}"))
                                        } else if ok {
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("接口握手成功，通道可用。"))
                                        } else {
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.danger)
                                                .child(err_msg)
                                        }),
                                )
                            }),
                    ),
            )
            // AI 翻译风格预设与专业术语表高定卡片
            .child({
                let prompt_area_save = custom_prompt_area.clone();
                let glossary_area_save = glossary_area.clone();
                let is_custom_prompt = active_prompt_preset.eq_ignore_ascii_case("custom");
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("sparkles", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "AI 翻译风格与专业术语表",
                                                "AI Translation Style & Custom Glossary",
                                            )),
                                    ),
                            )
                            .when(glossary_line_count > 0, |r| {
                                let badge = i18n::tr_zh_fmt_str(
                                    "已配置 {{count}} 条术语",
                                    &[("count", &glossary_line_count.to_string())],
                                );
                                r.child(status_pill(pal.accent, badge, pal))
                            }),
                    )
                    // 6 档场景预设分段芯片
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "",
                                        "场景风格预设（作用于 Index-Translate / OpenAI / Claude 通道）",
                                        "Style Preset (applies to Index-Translate / OpenAI / Claude)",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(TRANSLATE_PROMPT_PRESETS.iter().map(|&(pid, lzh, len)| {
                                        let active = active_prompt_preset.eq_ignore_ascii_case(pid);
                                        selectable_chip(
                                            SharedString::from(format!("tr-preset-{pid}")),
                                            i18n::t_or_str("", lzh, len),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "promptPreset", json!(pid));
                                            this.invoke_host_action_and_refresh(
                                                "translate.updateSettings",
                                                json!({ "promptPreset": pid }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已更新 AI 翻译场景风格预设",
                                                    "Updated AI translation style preset",
                                                ),
                                                "ocr",
                                                cx,
                                            );
                                        }))
                                    })),
                            ),
                    )
                    // 自定义 System Prompt（仅选中 custom 时渐进展开）
                    .when(is_custom_prompt, |card| {
                        let p_save = prompt_area_save.clone();
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "自定义系统提示词 (System Prompt)",
                                                    "Custom System Prompt",
                                                )),
                                        )
                                        .child(
                                            std_button(
                                                "tr-save-custom-prompt",
                                                i18n::t_or("", "保存提示词", "Save Prompt"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let val = p_save.read(cx).value().to_string();
                                                this.text_input_last_backend.insert(
                                                    "tr-custom-prompt-area".into(),
                                                    val.clone(),
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "customSystemPrompt",
                                                    json!(val),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "promptPreset": "custom",
                                                        "customSystemPrompt": val,
                                                    }),
                                                    i18n::t_or_str(
                                                        "",
                                                        "已保存自定义翻译系统提示词",
                                                        "Saved custom translation system prompt",
                                                    ),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                .child(div().w_full().min_w_0().child(Textarea::new(&custom_prompt_area))),
                        )
                    })
                    .child(flat_divider(pal))
                    // 专业术语表
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(7.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "专业术语表（强制统一译名）",
                                                        "Custom Glossary (Enforce Exact Terms)",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "每行一条映射，格式为「术语 = 译文」（以 # 开头视为注释），例如：Workspace = 工作区",
                                                        "One entry per line using 'Term = Translation' (lines starting with # are comments), e.g. Workspace = Project Space",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            "tr-save-glossary",
                                            i18n::t_or("", "保存术语表", "Save Glossary"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let val = glossary_area_save.read(cx).value().to_string();
                                            this.text_input_last_backend.insert(
                                                "tr-glossary-area".into(),
                                                val.clone(),
                                            );
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "glossaryText", json!(val));
                                            this.invoke_host_action_and_refresh(
                                                "translate.updateSettings",
                                                json!({ "glossaryText": val }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已保存专业术语表",
                                                    "Saved custom translation glossary",
                                                ),
                                                "ocr",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                            .child(div().w_full().min_w_0().child(Textarea::new(&glossary_area))),
                    )
            })
    }

    /// 渲染「已配置翻译服务」管理卡片、页内分组添加面板与多引擎并行对照勾选区
    fn render_translate_profiles_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = i18n::locale_code();
        let tr = self.domains.get("translate").cloned();
        let profiles = parse_translate_profiles(tr.as_ref());
        let active_profile_id = tr
            .as_ref()
            .and_then(|v| v.get("activeProfileId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let compare_engines: Vec<String> = tr
            .as_ref()
            .and_then(|v| v.get("compareEngines"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| {
                vec![
                    "index_translate".to_string(),
                    "edge_free".to_string(),
                    "google_free".to_string(),
                ]
            });
        let target_lang = tr
            .as_ref()
            .and_then(|v| v.get("targetLang"))
            .and_then(Value::as_str)
            .unwrap_or("zh-Hans")
            .to_string();
        let secondary_lang = tr
            .as_ref()
            .and_then(|v| v.get("secondaryTargetLang"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_string();
        let timeout_sec = tr
            .as_ref()
            .and_then(|v| v.get("timeoutSec"))
            .and_then(Value::as_i64)
            .unwrap_or(15);

        let picker_open = self
            .ui_flags
            .get("tr_add_picker_open")
            .copied()
            .unwrap_or(false);
        let editing_id = self
            .ui_strings
            .get("tr_editing_profile_id")
            .cloned()
            .unwrap_or_default();
        let locale_badge = if is_zh_cn_locale(&locale) {
            i18n::t_or_str("", "已按简体中文优化排序", "Sorted for Simplified Chinese")
        } else {
            i18n::t_or_str("", "已按当前语言智能排序", "Sorted for current locale")
        };

        let mut card = elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(lucide_svg("sliders-horizontal", 15.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or("", "已配置翻译服务", "Configured Translation Services")),
                            )
                            .child(status_pill(
                                pal.accent,
                                fmt_bilingual(
                                    "{{count}} 个槽位",
                                    "{{count}} profiles",
                                    &[("count", &profiles.len().to_string())],
                                ),
                                pal,
                            ))
                            .child(micro_tag(locale_badge, false, pal)),
                    )
                    .child(
                        std_button(
                            "tr-add-profile-toggle",
                            if picker_open {
                                i18n::t_or("", "收起服务目录", "Close Catalog")
                            } else {
                                i18n::t_or("", "+ 添加翻译服务", "+ Add Service")
                            },
                            BTN_H_COMPACT,
                        )
                        .when(!picker_open, |b| b.primary())
                        .when(picker_open, |b| b.outline())
                        .icon(t3k_btn_icon(if picker_open { "x" } else { "plus" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_flags
                                .insert("tr_add_picker_open".into(), !picker_open);
                            cx.notify();
                        })),
                    ),
            );

        // 1. 页内分组添加翻译服务面板
        if picker_open {
            card = card.child(self.render_translate_add_picker(&locale, &profiles, &active_profile_id, pal, is_narrow, window, cx));
        }

        // 2. 已配置服务卡片列表
        if profiles.is_empty() {
            card = card.child(
                v_flex()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "暂无独立服务槽位，点击右上角「+ 添加翻译服务」创建互不干扰的多账号配置，或直接使用下方快捷通道。",
                                "No isolated service profiles yet. Click \"+ Add Service\" above to add accounts without credential conflicts, or use the quick channels below.",
                            )),
                    ),
            );
        } else {
            let mut list_col = v_flex().w_full().min_w_0().gap(px(8.0));
            for prof in &profiles {
                let is_active = !active_profile_id.is_empty() && active_profile_id == prof.id;
                let is_editing = editing_id == prof.id;
                let badge = profile_badge_label(prof, &locale);
                let kind_lbl = profile_kind_label(&prof.kind);
                let test_flag_key = format!("tr_prof_testing:{}", prof.id);
                let test_res_key = format!("tr_prof_test_res:{}", prof.id);
                let is_testing = self.ui_flags.get(&test_flag_key).copied().unwrap_or(false);
                let test_res = self.ui_values.get(&test_res_key).cloned();

                let summary = {
                    let mut parts = vec![kind_lbl];
                    if !prof.model.trim().is_empty() {
                        parts.push(prof.model.trim().to_string());
                    }
                    if !prof.region.trim().is_empty() {
                        parts.push(prof.region.trim().to_string());
                    }
                    if !prof.base_url.trim().is_empty() {
                        let short = prof
                            .base_url
                            .trim()
                            .trim_start_matches("https://")
                            .trim_start_matches("http://");
                        parts.push(short.to_string());
                    }
                    parts.join(" · ")
                };

                let title_disp = if prof.display_name.trim().is_empty() {
                    profile_kind_label(&prof.kind)
                } else {
                    prof.display_name.trim().to_string()
                };

                let pid_active = prof.id.clone();
                let pid_toggle = prof.id.clone();
                let pid_edit = prof.id.clone();
                let pid_del = prof.id.clone();
                let pid_test = prof.id.clone();
                let prof_for_test = prof.clone();
                let profiles_for_toggle = profiles.clone();
                let profiles_for_del = profiles.clone();
                let active_for_del = active_profile_id.clone();
                let title_for_toast = title_disp.clone();
                let target_for_test = target_lang.clone();
                let secondary_for_test = secondary_lang.clone();

                let mut prof_card = v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(12.0))
                    .rounded(px(R_CARD))
                    .bg(if is_active {
                        pal.accent_soft
                    } else {
                        pal.surface_elevated
                    })
                    .border(px(if is_active || is_editing { 1.5 } else { 1.0 }))
                    .border_color(if is_active {
                        pal.accent
                    } else if is_editing {
                        pal.accent_border
                    } else {
                        pal.border_hairline
                    })
                    .gap(px(9.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(200.0))
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div().size(px(7.5)).rounded(px(99.0)).bg(if !prof.enabled {
                                                    pal.text_muted
                                                } else if is_active {
                                                    pal.success
                                                } else {
                                                    pal.accent
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(title_disp.clone()),
                                            )
                                            .child(micro_tag(badge, prof.kind.eq_ignore_ascii_case("index_translate") || prof.kind.eq_ignore_ascii_case("edge_free") || prof.kind.eq_ignore_ascii_case("google_free"), pal))
                                            .when(is_active, |r| {
                                                r.child(status_pill(
                                                    pal.success,
                                                    i18n::t_or("", "当前主通道", "Primary"),
                                                    pal,
                                                ))
                                            })
                                            .when(prof.has_api_key, |r| {
                                                let masked = if prof.api_key_masked.is_empty() {
                                                    i18n::t_or_str("", "已存 Key", "Key Saved")
                                                } else {
                                                    prof.api_key_masked.clone()
                                                };
                                                r.child(inline_code_pill(masked, pal))
                                            })
                                            .when(prof.has_app_id, |r| {
                                                let masked = if prof.app_id_masked.is_empty() {
                                                    i18n::t_or_str("", "已存 ID", "ID Saved")
                                                } else {
                                                    prof.app_id_masked.clone()
                                                };
                                                r.child(inline_code_pill(masked, pal))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(ltr_isolate(&summary)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .when(!is_active && prof.enabled, |r| {
                                        let name_ok = title_for_toast.clone();
                                        r.child(
                                            std_button(
                                                SharedString::from(format!("tr-prof-use-{}", prof.id)),
                                                i18n::t_or("", "设为当前", "Set Active"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("star"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "activeProfileId",
                                                    json!(pid_active),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({ "activeProfileId": pid_active }),
                                                    fmt_bilingual(
                                                        "已将「{{name}}」设为当前主翻译通道",
                                                        "Set \"{{name}}\" as primary translator",
                                                        &[("name", &name_ok)],
                                                    ),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            SharedString::from(format!("tr-prof-test-{}", prof.id)),
                                            if is_testing {
                                                i18n::t_or("", "测速中...", "Testing...")
                                            } else {
                                                i18n::t_or("", "测试连接", "Test")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(is_testing)
                                        .icon(t3k_btn_icon("zap"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let tf = format!("tr_prof_testing:{pid_test}");
                                            let tr_k = format!("tr_prof_test_res:{pid_test}");
                                            this.ui_flags.insert(tf.clone(), true);
                                            this.ui_values.remove(&tr_k);
                                            cx.notify();
                                            let payload = json!({
                                                "profileId": pid_test,
                                                "profile": profile_metadata_json(&prof_for_test),
                                                "targetLang": target_for_test,
                                                "secondaryTargetLang": secondary_for_test,
                                                "timeoutSec": timeout_sec,
                                            });
                                            this.call_rpc_media_cb(
                                                "translate.testConnection",
                                                payload,
                                                (timeout_sec.max(5) as u64 + 5) * 1000,
                                                window,
                                                cx,
                                                move |view, resp, _, _| {
                                                    view.ui_flags.insert(tf.clone(), false);
                                                    view.ui_values.insert(tr_k.clone(), resp.clone());
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    let ms = resp
                                                        .get("elapsedMs")
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(0);
                                                    if ok {
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_fmt_str(
                                                                "翻译通道探测通过，耗时 {{ms}} ms",
                                                                &[("ms", &ms.to_string())],
                                                            ),
                                                            false,
                                                        ));
                                                    } else {
                                                        let err = resp
                                                            .get("errorMessage")
                                                            .or_else(|| resp.get("errorCode"))
                                                            .or_else(|| resp.get("error"))
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::tr_zh_str("翻译连通性测试失败")
                                                            });
                                                        view.toast_text = Some((err, true));
                                                    }
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            SharedString::from(format!("tr-prof-edit-{}", prof.id)),
                                            if is_editing {
                                                i18n::t_or("", "收起", "Hide")
                                            } else {
                                                i18n::t_or("", "编辑", "Edit")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .when(is_editing, |b| b.primary())
                                        .when(!is_editing, |b| b.outline())
                                        .icon(t3k_btn_icon(if is_editing { "chevron-up" } else { "pencil" }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_editing {
                                                this.ui_strings.remove("tr_editing_profile_id");
                                            } else {
                                                this.ui_strings.insert(
                                                    "tr_editing_profile_id".into(),
                                                    pid_edit.clone(),
                                                );
                                            }
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        Switch::new(SharedString::from(format!("tr-prof-en-{}", prof.id)))
                                            .checked(prof.enabled)
                                            .on_change(cx.listener(move |this, next, window, cx| {
                                                let mut next_profs = profiles_for_toggle.clone();
                                                for p in &mut next_profs {
                                                    if p.id == pid_toggle {
                                                        p.enabled = *next;
                                                    }
                                                }
                                                let write_arr = build_profiles_write_payload(
                                                    &next_profs,
                                                    "",
                                                    None,
                                                    false,
                                                    None,
                                                    false,
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "profiles", write_arr.clone());
                                                this.call_rpc_media_cb(
                                                    "translate.updateSettings",
                                                    json!({ "profiles": write_arr }),
                                                    6000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, _| {
                                                        let ok = resp
                                                            .get("success")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        if !ok {
                                                            let err = resp
                                                                .get("error")
                                                                .and_then(Value::as_str)
                                                                .map(friendly_backend_error)
                                                                .unwrap_or_else(|| {
                                                                    i18n::t_or_str("", "更新服务状态失败", "Failed to update service status")
                                                                });
                                                            view.toast_text = Some((err, true));
                                                            return;
                                                        }
                                                        if let Some(s) = resp.get("settings") {
                                                            view.domains.insert("translate".into(), s.clone());
                                                        }
                                                    },
                                                );
                                            })),
                                    )
                                    .child(
                                        media_flat_trash_button(
                                            SharedString::from(format!("tr-prof-del-{}", prof.id)),
                                            i18n::t_or("", "删除此翻译服务", "Delete this service"),
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let next_profs: Vec<TranslateProfileItem> = profiles_for_del
                                                .iter()
                                                .filter(|p| p.id != pid_del)
                                                .cloned()
                                                .collect();
                                            let next_active = if active_for_del == pid_del {
                                                next_profs
                                                    .iter()
                                                    .find(|p| p.enabled)
                                                    .map(|p| p.id.clone())
                                                    .unwrap_or_default()
                                            } else {
                                                active_for_del.clone()
                                            };
                                            let write_arr = build_profiles_write_payload(
                                                &next_profs,
                                                "",
                                                None,
                                                false,
                                                None,
                                                false,
                                            );
                                            // 清理该槽位的本地输入句柄与测速缓存，严防凭据残留
                                            for suffix in ["name", "url", "model", "region", "appid", "apikey"] {
                                                let key = format!("tr-prof-{pid_del}-{suffix}");
                                                this.text_inputs.remove(&key);
                                                this.text_input_last_backend.remove(&key);
                                            }
                                            this.ui_flags.remove(&format!("tr_prof_testing:{pid_del}"));
                                            this.ui_values.remove(&format!("tr_prof_test_res:{pid_del}"));
                                            if this
                                                .ui_strings
                                                .get("tr_editing_profile_id")
                                                .map(String::as_str)
                                                == Some(pid_del.as_str())
                                            {
                                                this.ui_strings.remove("tr_editing_profile_id");
                                            }
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "profiles", write_arr.clone());
                                            write_dotted_value(dom, "activeProfileId", json!(next_active));
                                            this.call_rpc_media_cb(
                                                "translate.updateSettings",
                                                json!({
                                                    "profiles": write_arr,
                                                    "activeProfileId": next_active,
                                                }),
                                                6000,
                                                window,
                                                cx,
                                                |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::t_or_str("", "删除翻译服务失败", "Failed to delete service")
                                                            });
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    if let Some(s) = resp.get("settings") {
                                                        view.domains.insert("translate".into(), s.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::t_or_str("", "已删除翻译服务槽位", "Deleted translation service profile"),
                                                        false,
                                                    ));
                                                },
                                            );
                                        })),
                                    ),
                            ),
                    );

                // 单槽位测试连接结果就地回显
                if let Some(res) = test_res {
                    let ok = res.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let elapsed = res.get("elapsedMs").and_then(Value::as_i64);
                    let sample = res
                        .get("sampleOutput")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let err_msg = res
                        .get("errorMessage")
                        .or_else(|| res.get("errorCode"))
                        .or_else(|| res.get("error"))
                        .and_then(Value::as_str)
                        .map(friendly_backend_error)
                        .unwrap_or_else(|| i18n::tr_zh_str("连接探测失败"));
                    prof_card = prof_card.child(
                        h_dir()
                            .w_full()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if ok { pal.border_subtle } else { pal.danger })
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(status_pill(
                                if ok { pal.success } else { pal.danger },
                                if ok {
                                    i18n::tr_zh_str("连通正常")
                                } else {
                                    i18n::tr_zh_str("探测失败")
                                },
                                pal,
                            ))
                            .when_some(elapsed.filter(|&e| e >= 0), |r, ms| {
                                r.child(inline_code_pill(format!("{ms} ms"), pal))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if ok { pal.text_secondary } else { pal.danger })
                                    .child(if ok && !sample.is_empty() {
                                        format!("Hello, Tools3000! -> {sample}")
                                    } else if ok {
                                        i18n::tr_zh_str("接口握手成功，通道可用。")
                                    } else {
                                        err_msg
                                    }),
                            ),
                    );
                }

                // 展开单槽位专属参数编辑表单
                if is_editing {
                    prof_card = prof_card.child(self.render_translate_profile_editor(
                        prof,
                        &profiles,
                        &target_lang,
                        &secondary_lang,
                        timeout_sec,
                        pal,
                        is_narrow,
                        window,
                        cx,
                    ));
                }

                list_col = list_col.child(prof_card);
            }
            card = card.child(list_col);
        }

        // 3. 多引擎并行对照勾选区（最多 4 家，优先从已配置 profiles 中选取 profile.id）
        let compare_options: Vec<(String, String, bool)> = if !profiles.is_empty() {
            profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    let lbl = if p.display_name.trim().is_empty() {
                        profile_kind_label(&p.kind)
                    } else {
                        p.display_name.trim().to_string()
                    };
                    let checked = compare_engines.iter().any(|c| c == &p.id);
                    (p.id.clone(), lbl, checked)
                })
                .collect()
        } else {
            vec![
                ("index_translate", "Index-Translate"),
                ("edge_free", "Edge"),
                ("google_free", "Google"),
                ("openai_compatible", "AI LLM"),
                ("claude", "Claude"),
                ("deepl", "DeepL"),
            ]
            .into_iter()
            .map(|(id, lbl)| {
                let checked = compare_engines.iter().any(|c| c == id);
                (id.to_string(), lbl.to_string(), checked)
            })
            .collect()
        };

        card.child(flat_divider(pal)).child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(7.0))
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or(
                                    "",
                                    "独立翻译窗口 · 多引擎并行对照（最多 4 家）",
                                    "Translator Window · Parallel Compare Engines (up to 4)",
                                )),
                        )
                        .child(micro_tag(
                            format!("{}/{MAX_COMPARE_ENGINES}", compare_engines.len().min(MAX_COMPARE_ENGINES)),
                            false,
                            pal,
                        )),
                )
                .child(
                    h_dir()
                        .w_full()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(compare_options.into_iter().map(|(cid, lbl, checked)| {
                            let cur_sel = compare_engines.clone();
                            let cid_click = cid.clone();
                            selectable_chip(
                                SharedString::from(format!("tr-cmp-prof-{cid}")),
                                lbl,
                                checked,
                                pal,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match toggle_profile_compare_selection(&cur_sel, &cid_click) {
                                    Ok(next) => {
                                        let dom = this
                                            .domains
                                            .entry("translate".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "compareEngines", json!(next));
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "compareEngines": next }),
                                            i18n::t_or_str(
                                                "",
                                                "已更新多引擎并行对照列表",
                                                "Updated parallel compare engines",
                                            ),
                                            "ocr",
                                            cx,
                                        );
                                    }
                                    Err("min_one") => {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "至少保留 1 个并行对照引擎",
                                                "Keep at least 1 compare engine selected",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                    }
                                    Err("max_four") => {
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "最多同时并行对照 4 家翻译引擎",
                                                "Select at most 4 engines for parallel comparison",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                    }
                                    Err(_) => {}
                                }
                            }))
                        })),
                ),
        )
    }

    /// 渲染页内「+ 添加翻译服务」分组面板（按 16 语种智能排序 + 实时关键词筛选）
    #[allow(clippy::too_many_arguments)]
    fn render_translate_add_picker(
        &mut self,
        locale: &str,
        existing_profiles: &[TranslateProfileItem],
        active_profile_id: &str,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search_inp = self.get_or_create_input(
            "tr-add-picker-search",
            &i18n::t_or_str(
                "",
                "搜索服务名、厂商或协议（如 硅基流动 / DeepSeek / 百度 / Azure / Ollama）...",
                "Search provider, vendor, or protocol (e.g. OpenAI / DeepL / Azure / Ollama)...",
            ),
            window,
            cx,
        );
        let query = search_inp.read(cx).value().trim().to_string();
        let groups = grouped_service_catalog_for_locale(locale, &query);
        let existing_ids: Vec<String> = existing_profiles.iter().map(|p| p.id.clone()).collect();
        let zh_cn = is_zh_cn_locale(locale);

        let mut panel = v_flex()
            .w_full()
            .min_w_0()
            .p(px(14.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.accent_border)
            .gap(px(12.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(Input::new(&search_inp).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "tr-add-picker-close",
                            i18n::t_or("", "关闭 (Esc)", "Close (Esc)"),
                            BTN_H_COMPACT,
                        )
                        .ghost()
                        .icon(t3k_btn_icon("x"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_flags.insert("tr_add_picker_open".into(), false);
                            cx.notify();
                        })),
                    ),
            );

        if groups.is_empty() {
            panel = panel.child(
                div()
                    .py(px(14.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "未找到匹配的翻译服务，请尝试更短的关键词",
                        "No matching services found. Try a shorter keyword.",
                    )),
            );
        } else {
            for (g_zh, g_en, specs) in groups {
                panel = panel.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(7.0))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or("", g_zh, g_en)),
                                )
                                .child(micro_tag(specs.len().to_string(), false, pal)),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(px(8.0))
                                .children(specs.into_iter().map(|spec| {
                                    let existing_clone = existing_profiles.to_vec();
                                    let existing_ids_clone = existing_ids.clone();
                                    let active_clone = active_profile_id.to_string();
                                    let title = i18n::t_or_str("", spec.display_name_zh, spec.display_name_en);
                                    let badge = if spec.catalog_id == "index_translate" && !zh_cn {
                                        i18n::t_or_str("", "中文/亚太优化", "CN/APAC Tuned")
                                    } else {
                                        i18n::t_or_str("", spec.badge_zh, spec.badge_en)
                                    };
                                    let desc = i18n::t_or_str("", spec.desc_zh, spec.desc_en);
                                    let title_toast = title.clone();
                                    let at_limit = existing_profiles.len() >= MAX_TRANSLATE_PROFILES;

                                    v_flex()
                                        .id(SharedString::from(format!("tr-cat-{}", spec.catalog_id)))
                                        .when(is_narrow, |d| d.w_full())
                                        .when(!is_narrow, |d| d.w(px(230.0)))
                                        .min_w_0()
                                        .p(px(10.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                        .gap(px(4.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if at_limit {
                                                this.toast_text = Some((
                                                    i18n::t_or_str(
                                                        "",
                                                        "已达到最多 32 个翻译服务槽位上限",
                                                        "Maximum of 32 translation profiles reached",
                                                    ),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let new_id = generate_next_profile_id(
                                                spec.catalog_id,
                                                &existing_ids_clone,
                                            );
                                            let next_prio = existing_clone
                                                .iter()
                                                .map(|p| p.priority)
                                                .max()
                                                .unwrap_or(-1)
                                                + 1;
                                            let new_prof = TranslateProfileItem {
                                                id: new_id.clone(),
                                                kind: spec.kind.to_string(),
                                                display_name: title_toast.clone(),
                                                base_url: spec.base_url.to_string(),
                                                model: spec.model.to_string(),
                                                region: spec.region.to_string(),
                                                enabled: true,
                                                priority: next_prio,
                                                has_api_key: false,
                                                api_key_masked: String::new(),
                                                has_app_id: false,
                                                app_id_masked: String::new(),
                                            };
                                            let mut next_profs = existing_clone.clone();
                                            next_profs.push(new_prof);
                                            let write_arr = build_profiles_write_payload(
                                                &next_profs,
                                                "",
                                                None,
                                                false,
                                                None,
                                                false,
                                            );
                                            let next_active = if active_clone.is_empty() {
                                                new_id.clone()
                                            } else {
                                                active_clone.clone()
                                            };
                                            this.ui_flags.insert("tr_add_picker_open".into(), false);
                                            this.ui_strings
                                                .insert("tr_editing_profile_id".into(), new_id.clone());
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "profiles", write_arr.clone());
                                            if active_clone.is_empty() {
                                                write_dotted_value(
                                                    dom,
                                                    "activeProfileId",
                                                    json!(next_active),
                                                );
                                            }
                                            let added_label = title_toast.clone();
                                            this.call_rpc_media_cb(
                                                "translate.updateSettings",
                                                json!({
                                                    "profiles": write_arr,
                                                    "activeProfileId": next_active,
                                                }),
                                                6000,
                                                window,
                                                cx,
                                                move |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::t_or_str(
                                                                    "",
                                                                    "创建翻译服务失败",
                                                                    "Failed to create service profile",
                                                                )
                                                            });
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    if let Some(s) = resp.get("settings") {
                                                        view.domains.insert("translate".into(), s.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        fmt_bilingual(
                                                            "已添加「{{name}}」，请完善下方参数并保存",
                                                            "Added \"{{name}}\". Configure parameters below and save.",
                                                            &[("name", &added_label)],
                                                        ),
                                                        false,
                                                    ));
                                                },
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
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(title),
                                                )
                                                .child(micro_tag(badge, !spec.needs_api_key, pal)),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                })),
                        ),
                );
            }
        }

        panel
    }

    /// 渲染单个服务槽位的专属参数编辑表单（所有 InputState 严格按 profile.id 隔离）
    #[allow(clippy::too_many_arguments)]
    fn render_translate_profile_editor(
        &mut self,
        prof: &TranslateProfileItem,
        all_profiles: &[TranslateProfileItem],
        target_lang: &str,
        secondary_lang: &str,
        timeout_sec: i64,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pid = prof.id.clone();
        let kind = prof.kind.to_ascii_lowercase();
        let k_name = format!("tr-prof-{pid}-name");
        let k_url = format!("tr-prof-{pid}-url");
        let k_model = format!("tr-prof-{pid}-model");
        let k_region = format!("tr-prof-{pid}-region");
        let k_appid = format!("tr-prof-{pid}-appid");
        let k_apikey = format!("tr-prof-{pid}-apikey");

        let name_inp = self.get_or_create_input(
            &k_name,
            &i18n::t_or_str("", "例如：硅基流动-主力", "e.g. OpenAI-Work"),
            window,
            cx,
        );
        let url_ph = match kind.as_str() {
            "deepl" => i18n::t_or_str("", "留空自动识别 Free / Pro", "Leave blank for auto Free/Pro"),
            "niutrans" => DEFAULT_NIUTRANS_BASE_URL.to_string(),
            "baidu" => DEFAULT_BAIDU_BASE_URL.to_string(),
            "tencent_tmt" => DEFAULT_TENCENT_TMT_BASE_URL.to_string(),
            "volc_translate" => DEFAULT_VOLC_TRANSLATE_BASE_URL.to_string(),
            "azure_translator" => DEFAULT_AZURE_TRANSLATOR_BASE_URL.to_string(),
            "claude" => DEFAULT_CLAUDE_BASE_URL.to_string(),
            _ => "https://api.openai.com/v1".to_string(),
        };
        let url_inp = self.get_or_create_input(&k_url, &url_ph, window, cx);
        let model_inp = self.get_or_create_input(
            &k_model,
            if kind == "claude" { DEFAULT_CLAUDE_MODEL } else { "gpt-4o-mini" },
            window,
            cx,
        );
        let region_ph = match kind.as_str() {
            "tencent_tmt" => DEFAULT_TENCENT_TMT_REGION,
            "volc_translate" => DEFAULT_VOLC_TRANSLATE_REGION,
            _ => "eastus / global",
        };
        let region_inp = self.get_or_create_input(&k_region, region_ph, window, cx);

        let app_id_label = match kind.as_str() {
            "baidu" => i18n::t_or_str("", "百度 App ID（DPAPI 加密）", "Baidu App ID (DPAPI Encrypted)"),
            "tencent_tmt" => i18n::t_or_str("", "腾讯云 SecretId（DPAPI 加密）", "Tencent SecretId (DPAPI Encrypted)"),
            "volc_translate" => i18n::t_or_str("", "火山 AccessKey / AK（DPAPI 加密）", "Volcengine AccessKey / AK (DPAPI Encrypted)"),
            _ => i18n::t_or_str("", "App ID（DPAPI 加密）", "App ID (DPAPI Encrypted)"),
        };
        let api_key_label = match kind.as_str() {
            "baidu" => i18n::t_or_str("", "百度 Secret Key（DPAPI 加密）", "Baidu Secret Key (DPAPI Encrypted)"),
            "tencent_tmt" => i18n::t_or_str("", "腾讯云 SecretKey（DPAPI 加密）", "Tencent SecretKey (DPAPI Encrypted)"),
            "volc_translate" => i18n::t_or_str("", "火山 SecretKey / SK（DPAPI 加密）", "Volcengine SecretKey / SK (DPAPI Encrypted)"),
            "azure_translator" => i18n::t_or_str("", "Azure Subscription Key（DPAPI 加密）", "Azure Subscription Key (DPAPI Encrypted)"),
            "niutrans" => i18n::t_or_str("", "小牛翻译 API Key（DPAPI 加密）", "NiuTrans API Key (DPAPI Encrypted)"),
            "deepl" => i18n::t_or_str("", "DeepL Auth Key（DPAPI 加密）", "DeepL Auth Key (DPAPI Encrypted)"),
            "claude" => i18n::t_or_str("", "Claude API Key（DPAPI 加密）", "Claude API Key (DPAPI Encrypted)"),
            _ => i18n::t_or_str("", "API Key（DPAPI 加密，本地模型留空）", "API Key (DPAPI Encrypted, blank for local)"),
        };

        let appid_ph = if prof.has_app_id {
            i18n::t_or_str("", "留空保持已保存凭据不变，或输入新值覆盖", "Leave blank to keep saved value, or enter new")
        } else {
            i18n::t_or_str("", "输入 App ID / SecretId / AccessKey", "Enter App ID / SecretId / AccessKey")
        };
        let apikey_ph = if prof.has_api_key {
            i18n::t_or_str("", "留空保持已保存密钥不变，或粘贴新 Key 覆盖", "Leave blank to keep saved key, or paste new key")
        } else {
            i18n::t_or_str("", "输入 API Key / SecretKey", "Enter API Key / SecretKey")
        };

        let appid_inp = self.get_or_create_secret_input(&k_appid, &appid_ph, window, cx);
        let apikey_inp = self.get_or_create_secret_input(&k_apikey, &apikey_ph, window, cx);

        // 仅同步元数据字段（绝不将任何掩码或旧密钥填入密码输入框）
        for (key, ent, bval) in [
            (k_name.as_str(), &name_inp, prof.display_name.as_str()),
            (k_url.as_str(), &url_inp, prof.base_url.as_str()),
            (k_model.as_str(), &model_inp, prof.model.as_str()),
            (k_region.as_str(), &region_inp, prof.region.as_str()),
        ] {
            let prev = self
                .text_input_last_backend
                .get(key)
                .map(String::as_str)
                .unwrap_or("");
            if prev != bval {
                let ui_now = ent.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = bval.to_string();
                    ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert(key.to_string(), bval.to_string());
            }
        }

        let spec_opt = catalog_spec_for_profile(prof);
        let needs_model = matches!(kind.as_str(), "openai_compatible" | "claude");
        let needs_url = !matches!(kind.as_str(), "edge_free" | "google_free" | "index_translate");
        let needs_api_key = spec_opt
            .map(|s| s.needs_api_key || s.catalog_id == "ollama" || s.catalog_id == "lm_studio")
            .unwrap_or(!matches!(kind.as_str(), "edge_free" | "google_free" | "index_translate"))
            && !matches!(kind.as_str(), "edge_free" | "google_free" | "index_translate");
        let needs_app_id = spec_opt
            .map(|s| s.needs_app_id)
            .unwrap_or_else(|| matches!(kind.as_str(), "baidu" | "tencent_tmt" | "volc_translate"));
        let needs_region = spec_opt
            .map(|s| s.uses_region)
            .unwrap_or_else(|| matches!(kind.as_str(), "tencent_tmt" | "volc_translate" | "azure_translator"));

        let mut form = v_flex()
            .w_full()
            .min_w_0()
            .p(px(12.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(9.0))
            // 展示名称
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "服务显示名称（可区分多账号）", "Display Name")),
                    )
                    .child(Input::new(&name_inp).cleanable(true)),
            );

        // 免 Key Index-Translate 3 档模型切换
        if kind == "index_translate" {
            let model_for_idx = model_inp.clone();
            let cur_m = model_inp.read(cx).value().trim().to_string();
            form = form.child(
                v_flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "选择免费 AI 模型档位", "Select Free AI Model Tier")),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .flex_wrap()
                            .children(INDEX_TRANSLATE_MODELS.iter().map(|&(mid, lbl, _)| {
                                let m_c = model_for_idx.clone();
                                selectable_chip(
                                    SharedString::from(format!("tr-prof-idx-{pid}-{mid}")),
                                    i18n::tr_zh_str(lbl),
                                    cur_m.eq_ignore_ascii_case(mid),
                                    pal,
                                )
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    m_c.update(cx, |s, cx| s.set_value(mid, window, cx));
                                }))
                            })),
                    ),
            );
        }

        if matches!(kind.as_str(), "edge_free" | "google_free") {
            form = form.child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "免 Key 公共通道开箱即用，无需填写密钥或接口地址。",
                        "Keyless public channel works out of the box with no credentials required.",
                    )),
            );
        }

        // URL / 模型 / 区域字段
        if needs_url || needs_model || needs_region {
            let mut row = div()
                .w_full()
                .min_w_0()
                .flex()
                .when(is_narrow, |d| d.flex_col())
                .when(!is_narrow, |d| d.flex_row_dir())
                .gap(px(10.0));
            if needs_url {
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or("", "接口地址 (Endpoint / Base URL，可选留空走默认)", "Endpoint / Base URL (blank for default)")),
                        )
                        .child(Input::new(&url_inp).cleanable(true)),
                );
            }
            if needs_model {
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or("", "模型名称", "Model")),
                        )
                        .child(Input::new(&model_inp).cleanable(true)),
                );
            }
            if needs_region {
                let reg_lbl = if kind == "azure_translator" {
                    i18n::t_or_str("", "区域 Region（可选，多区域资源必填）", "Region (optional; required for regional resources)")
                } else {
                    i18n::t_or_str("", "区域 Region", "Region")
                };
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(reg_lbl),
                        )
                        .child(Input::new(&region_inp).cleanable(true)),
                );
            }
            form = form.child(row);
        }

        // AppID / SecretId / AccessKey 字段
        if needs_app_id {
            let pid_clr_app = pid.clone();
            let all_clr_app = all_profiles.to_vec();
            let appid_clr_inp = appid_inp.clone();
            form = form.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(app_id_label),
                            )
                            .when(prof.has_app_id, |r| {
                                r.child(
                                    h_dir()
                                        .gap(px(4.0))
                                        .items_center()
                                        .child(lucide_svg("shield", 12.0).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.success)
                                                .child(i18n::tr_zh_str("已安全存储")),
                                        )
                                        .when(!prof.app_id_masked.is_empty(), |rr| {
                                            rr.child(inline_code_pill(prof.app_id_masked.clone(), pal))
                                        }),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&appid_inp).mask_toggle().cleanable(true)))
                            .when(prof.has_app_id, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("tr-prof-clr-app-{pid}")),
                                        i18n::t_or("", "清除 ID", "Clear ID"),
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        appid_clr_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                        let write_arr = build_profiles_write_payload(
                                            &all_clr_app,
                                            &pid_clr_app,
                                            None,
                                            false,
                                            None,
                                            true,
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "profiles": write_arr }),
                                            i18n::t_or_str("", "已清除该服务的 App ID / SecretId / AK", "Cleared saved App ID / SecretId / AK"),
                                            "ocr",
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    ),
            );
        }

        // API Key / SecretKey 字段
        if needs_api_key {
            let pid_clr_key = pid.clone();
            let all_clr_key = all_profiles.to_vec();
            let apikey_clr_inp = apikey_inp.clone();
            form = form.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(api_key_label),
                            )
                            .when(prof.has_api_key, |r| {
                                r.child(
                                    h_dir()
                                        .gap(px(4.0))
                                        .items_center()
                                        .child(lucide_svg("shield", 12.0).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.success)
                                                .child(i18n::tr_zh_str("已安全存储")),
                                        )
                                        .when(!prof.api_key_masked.is_empty(), |rr| {
                                            rr.child(inline_code_pill(prof.api_key_masked.clone(), pal))
                                        }),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(8.0))
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&apikey_inp).mask_toggle().cleanable(true)))
                            .when(prof.has_api_key, |r| {
                                r.child(
                                    std_button(
                                        SharedString::from(format!("tr-prof-clr-key-{pid}")),
                                        i18n::tr_zh_str("清除密钥"),
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        apikey_clr_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                        let write_arr = build_profiles_write_payload(
                                            &all_clr_key,
                                            &pid_clr_key,
                                            None,
                                            true,
                                            None,
                                            false,
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "translate.updateSettings",
                                            json!({ "profiles": write_arr }),
                                            i18n::t_or_str("", "已清除该服务的 API Key / SecretKey", "Cleared saved API Key / SecretKey"),
                                            "ocr",
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    ),
            );
        }

        // 保存与临时草稿测速按钮
        let n_save = name_inp.clone();
        let u_save = url_inp.clone();
        let m_save = model_inp.clone();
        let r_save = region_inp.clone();
        let a_save = appid_inp.clone();
        let k_save = apikey_inp.clone();
        let pid_save = pid.clone();
        let all_save = all_profiles.to_vec();

        let n_test = name_inp;
        let u_test = url_inp;
        let m_test = model_inp;
        let r_test = region_inp;
        let a_test = appid_inp;
        let k_test = apikey_inp;
        let pid_test = pid.clone();
        let kind_test = prof.kind.clone();
        let target_test = target_lang.to_string();
        let secondary_test = secondary_lang.to_string();
        let test_flag_key = format!("tr_prof_testing:{pid}");
        let is_testing = self.ui_flags.get(&test_flag_key).copied().unwrap_or(false);

        form.child(
            h_dir()
                .pt(px(2.0))
                .gap(px(8.0))
                .flex_wrap()
                .items_center()
                .child(
                    std_button(
                        SharedString::from(format!("tr-prof-save-{pid}")),
                        i18n::t_or("", "保存此服务配置", "Save Service Profile"),
                        BTN_H_STANDARD,
                    )
                    .primary()
                    .icon(t3k_btn_icon("check"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let new_name = n_save.read(cx).value().trim().to_string();
                        let new_url = u_save.read(cx).value().trim().to_string();
                        let new_model = m_save.read(cx).value().trim().to_string();
                        let new_region = r_save.read(cx).value().trim().to_string();
                        let new_app = a_save.read(cx).value().trim().to_string();
                        let new_key = k_save.read(cx).value().trim().to_string();

                        let mut next_profs = all_save.clone();
                        for p in &mut next_profs {
                            if p.id == pid_save {
                                if !new_name.is_empty() {
                                    p.display_name = new_name.clone();
                                }
                                p.base_url = new_url.clone();
                                p.model = new_model.clone();
                                p.region = new_region.clone();
                            }
                        }
                        let write_arr = build_profiles_write_payload(
                            &next_profs,
                            &pid_save,
                            if new_key.is_empty() { None } else { Some(&new_key) },
                            false,
                            if new_app.is_empty() { None } else { Some(&new_app) },
                            false,
                        );
                        let a_clr = a_save.clone();
                        let k_clr = k_save.clone();
                        this.call_rpc_media_cb(
                            "translate.updateSettings",
                            json!({ "profiles": write_arr }),
                            6000,
                            window,
                            cx,
                            move |view, resp, window, cx| {
                                let ok = resp
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(true);
                                if !ok {
                                    let err = resp
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .map(friendly_backend_error)
                                        .unwrap_or_else(|| {
                                            i18n::t_or_str("", "保存服务配置失败", "Failed to save service profile")
                                        });
                                    view.toast_text = Some((err, true));
                                    return;
                                }
                                if let Some(s) = resp.get("settings") {
                                    view.domains.insert("translate".into(), s.clone());
                                }
                                // 保存成功后立即清空内存中的明文秘钥输入框，绝不残留
                                a_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                k_clr.update(cx, |s, cx| s.set_value("", window, cx));
                                view.toast_text = Some((
                                    i18n::t_or_str("", "已保存翻译服务配置与加密凭据", "Saved service profile and encrypted credentials"),
                                    false,
                                ));
                                view.fetch_domain_for_page("ocr", cx);
                            },
                        );
                    })),
                )
                .child(
                    std_button(
                        SharedString::from(format!("tr-prof-draft-test-{pid}")),
                        if is_testing {
                            i18n::t_or("", "测速中...", "Testing...")
                        } else {
                            i18n::t_or("", "测试当前草稿", "Test Draft")
                        },
                        BTN_H_STANDARD,
                    )
                    .outline()
                    .disabled(is_testing)
                    .icon(t3k_btn_icon("zap"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let tf = format!("tr_prof_testing:{pid_test}");
                        let tr_k = format!("tr_prof_test_res:{pid_test}");
                        let mut cand_prof = json!({
                            "id": pid_test,
                            "kind": kind_test,
                            "displayName": n_test.read(cx).value().trim().to_string(),
                            "baseUrl": u_test.read(cx).value().trim().to_string(),
                            "model": m_test.read(cx).value().trim().to_string(),
                            "region": r_test.read(cx).value().trim().to_string(),
                        });
                        let k_val = k_test.read(cx).value().trim().to_string();
                        let a_val = a_test.read(cx).value().trim().to_string();
                        if let Some(obj) = cand_prof.as_object_mut() {
                            if !k_val.is_empty() {
                                obj.insert("apiKey".into(), json!(k_val));
                            }
                            if !a_val.is_empty() {
                                obj.insert("appId".into(), json!(a_val));
                            }
                        }
                        this.ui_flags.insert(tf.clone(), true);
                        this.ui_values.remove(&tr_k);
                        cx.notify();
                        this.call_rpc_media_cb(
                            "translate.testConnection",
                            json!({
                                "profileId": pid_test,
                                "profile": cand_prof,
                                "targetLang": target_test,
                                "secondaryTargetLang": secondary_test,
                                "timeoutSec": timeout_sec,
                            }),
                            (timeout_sec.max(5) as u64 + 5) * 1000,
                            window,
                            cx,
                            move |view, resp, _, _| {
                                view.ui_flags.insert(tf.clone(), false);
                                view.ui_values.insert(tr_k.clone(), resp.clone());
                                let ok = resp
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let ms = resp
                                    .get("elapsedMs")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0);
                                if ok {
                                    view.toast_text = Some((
                                        i18n::tr_zh_fmt_str(
                                            "草稿探测通过，耗时 {{ms}} ms",
                                            &[("ms", &ms.to_string())],
                                        ),
                                        false,
                                    ));
                                } else {
                                    let err = resp
                                        .get("errorMessage")
                                        .or_else(|| resp.get("errorCode"))
                                        .or_else(|| resp.get("error"))
                                        .and_then(Value::as_str)
                                        .map(friendly_backend_error)
                                        .unwrap_or_else(|| i18n::tr_zh_str("翻译连通性测试失败"));
                                    view.toast_text = Some((err, true));
                                }
                            },
                        );
                    })),
                ),
        )
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_aware_catalog_orders_zh_cn_and_intl_differently() {
        assert!(is_zh_cn_locale("zh-CN"));
        assert!(is_zh_cn_locale("zh-Hans"));
        assert!(is_zh_cn_locale("zh"));
        assert!(!is_zh_cn_locale("zh-TW"));
        assert!(!is_zh_cn_locale("zh-HK"));
        assert!(!is_zh_cn_locale("en-US"));
        assert!(!is_zh_cn_locale("ja-JP"));
        assert!(!is_zh_cn_locale("ar-SA"));

        let zh_groups = grouped_service_catalog_for_locale("zh-CN", "");
        assert_eq!(zh_groups.len(), 4);
        assert_eq!(zh_groups[0].2[0].catalog_id, "index_translate");
        assert_eq!(zh_groups[1].2[0].catalog_id, "siliconflow");
        assert_eq!(zh_groups[2].2[0].catalog_id, "niutrans");
        assert_eq!(zh_groups[3].2[0].catalog_id, "openai");

        // 繁中 zh-TW 与欧美/阿语等 15 语种均走国际优先序，不把国内服务硬塞最前面
        for loc in ["zh-TW", "en-US", "ja-JP", "ar-SA"] {
            let g = grouped_service_catalog_for_locale(loc, "");
            assert_eq!(g.len(), 4);
            assert_eq!(g[0].2[0].catalog_id, "edge_free");
            assert_eq!(g[0].2[1].catalog_id, "google_free");
            assert_eq!(g[0].2[2].catalog_id, "index_translate");
            assert_eq!(g[1].2[0].catalog_id, "openai");
            assert_eq!(g[2].2[0].catalog_id, "ollama");
            assert_eq!(g[3].2[0].catalog_id, "deepseek");
        }
    }

    #[test]
    fn catalog_search_and_profile_id_generation_and_compare_limits() {
        let hits = grouped_service_catalog_for_locale("zh-CN", "硅基流动");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].2[0].catalog_id, "siliconflow");

        let azure = grouped_service_catalog_for_locale("en-US", "azure");
        assert_eq!(azure.len(), 1);
        assert_eq!(azure[0].2[0].kind, "azure_translator");

        let existing = vec!["baidu".to_string(), "baidu_2".to_string()];
        let next = generate_next_profile_id("baidu", &existing);
        assert_eq!(next, "baidu_3");
        assert!(is_valid_profile_id_token(&next));

        let s1 = vec!["p1".to_string(), "p2".to_string(), "p3".to_string()];
        let s2 = toggle_profile_compare_selection(&s1, "p4").unwrap();
        assert_eq!(s2.len(), 4);
        assert_eq!(toggle_profile_compare_selection(&s2, "p5"), Err("max_four"));
        assert_eq!(
            toggle_profile_compare_selection(&["p1".to_string()], "p1"),
            Err("min_one")
        );
    }

    #[test]
    fn friendly_labels_cover_all_new_regional_and_llm_adapters() {
        assert!(friendly_translate_provider_label("niutrans").contains("NiuTrans")
            || friendly_translate_provider_label("niutrans").contains("小牛"));
        assert!(!friendly_translate_provider_label("baidu").is_empty());
        assert!(!friendly_translate_provider_label("tencent_tmt").is_empty());
        assert!(!friendly_translate_provider_label("volc_translate").is_empty());
        assert!(!friendly_translate_provider_label("azure_translator").is_empty());
        assert!(!friendly_translate_provider_label("openrouter").is_empty());
        assert!(!friendly_translate_provider_label("groq").is_empty());
        assert!(!friendly_translate_provider_label("lm_studio").is_empty());
    }
}
