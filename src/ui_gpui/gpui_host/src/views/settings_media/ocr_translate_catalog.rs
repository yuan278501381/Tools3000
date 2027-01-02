// ─────────────────────────────────────────────────────────────────────────────
// settings_media/ocr_translate_catalog.rs — 翻译服务目录、排序/搜索/标签/校验辅助与目录单测
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// Bilibili Index-Translate 免费 AI 翻译默认地址与 3 档模型
pub(super) const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";

pub(super) const INDEX_TRANSLATE_MODELS: &[(&str, &str, &str)] = &[
    ("Index-Translate-2B", "极速 2B", "毫秒低延迟，适合高频划词速查"),
    ("Index-Translate-9B", "均衡 9B (推荐)", "速度与译文自然度最佳平衡"),
    ("Index-Translate-35B-A3B", "旗舰 35B-A3B", "长句语境与技术术语更精准"),
];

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

/// 全量 26 家翻译服务目录（SSOT：免 Key 免费 / 国内大模型 / 国内传统机翻 / 国际与本地）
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
        catalog_id: "aiapi_network",
        kind: "openai_compatible",
        display_name_zh: "AI API (aiapi.network)",
        display_name_en: "AI API (aiapi.network)",
        badge_zh: "聚合网关",
        badge_en: "Aggregator",
        desc_zh: "单一密钥调用多家实验室的模型，兼容标准 OpenAI 协议",
        desc_en: "One API key for models from several labs, OpenAI-compatible",
        base_url: "https://api.aiapi.network/v1",
        model: "glm-5.3-flash",
        region: "",
        needs_api_key: true,
        needs_app_id: false,
        uses_region: false,
        zh_group: 3,
        zh_order: 75,
        intl_group: 1,
        intl_order: 80,
        keywords: "aiapi aiapi.network aggregator",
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

use tools3000_settings_model::region::RegionProfile;

/// 地区仅影响推荐分组与顺序，文案继续使用界面语言。
pub(super) fn grouped_service_catalog_for_region(
    region: RegionProfile,
    query: &str,
) -> Vec<(&'static str, &'static str, Vec<&'static TranslateServiceSpec>)> {
    let zh_cn = region == RegionProfile::MainlandChina;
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
            if p.id == target_id
                && let Some(obj) = val.as_object_mut() {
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
    if low_kind == "openai_compatible" && !low_url.is_empty()
        && let Some(found) = TRANSLATE_SERVICE_CATALOG
            .iter()
            .find(|s| !s.base_url.is_empty() && low_url.starts_with(&s.base_url.to_ascii_lowercase()))
        {
            return Some(found);
        }
    TRANSLATE_SERVICE_CATALOG.iter().find(|s| s.catalog_id == "custom_openai")
}

/// 槽位列表卡片的场景推荐徽标（其他地区下对 Index-Translate 显式标注「中文/亚太优化」）
pub(super) fn profile_badge_label(p: &TranslateProfileItem, region: RegionProfile) -> String {
    if p.kind.eq_ignore_ascii_case("index_translate") && region != RegionProfile::MainlandChina {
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

/// 单源互斥判定：仅当 `activeProfileId` 为空且 `provider` 指向免费聚合双源时，免费聚合双源模式为当前激活主通道
pub(super) fn is_free_auto_mode_active(active_profile_id: &str, raw_provider: &str) -> bool {
    if !active_profile_id.trim().is_empty() {
        return false;
    }
    let norm = raw_provider.trim().to_ascii_lowercase();
    matches!(norm.as_str(), "" | "free_auto" | "auto_free" | "free")
}

/// 构造切换至「免费聚合双源兜底模式」的标准 SSOT 写回载荷（显式清空 `activeProfileId` 防止旧槽位反杀）
pub(super) fn build_switch_free_auto_payload(free_primary: &str) -> Value {
    let normalized_primary = if free_primary.trim().eq_ignore_ascii_case("google") {
        "google"
    } else {
        "edge"
    };
    json!({
        "activeProfileId": "",
        "provider": "free_auto",
        "freePrimary": normalized_primary,
    })
}

/// 构造更新 Index-Translate 免费 AI 槽位模型档位的标准写回载荷（完整保留其他槽位元数据）
pub(super) fn build_index_translate_model_update_payload(
    profiles: &[TranslateProfileItem],
    profile_id: &str,
    new_model: &str,
) -> Value {
    let mut next_profs = profiles.to_vec();
    let trimmed_model = new_model.trim();
    for p in &mut next_profs {
        if p.id == profile_id && !trimmed_model.is_empty() {
            p.model = trimmed_model.to_string();
        }
    }
    build_profiles_write_payload(&next_profs, "", None, false, None, false)
}

/// 当用户关闭某个槽位的启用开关时，若该槽位正处于当前主通道，返回应自动切换的新 `activeProfileId`（空串表示回退免费聚合双源）
pub(super) fn resolve_next_active_after_disable(
    profiles: &[TranslateProfileItem],
    disabled_id: &str,
    current_active: &str,
) -> Option<String> {
    if current_active.trim().is_empty() || current_active.trim() != disabled_id.trim() {
        return None;
    }
    let fallback = profiles
        .iter()
        .find(|p| p.id != disabled_id && p.enabled)
        .map(|p| p.id.clone())
        .unwrap_or_default();
    Some(fallback)
}

/// 生成工作台顶栏「当前生效主通道」状态胶囊文本（与单源互斥高亮 100% 同源）
pub(super) fn active_channel_summary_label(
    active_profile_id: &str,
    raw_provider: &str,
    free_primary: &str,
    profiles: &[TranslateProfileItem],
) -> String {
    let trimmed_active = active_profile_id.trim();
    if is_free_auto_mode_active(trimmed_active, raw_provider) {
        return if free_primary.trim().eq_ignore_ascii_case("google") {
            i18n::t_or_str(
                "",
                "当前：免费聚合双源（Google 优先）",
                "Active: Free Dual Auto (Google First)",
            )
        } else {
            i18n::t_or_str(
                "",
                "当前：免费聚合双源（Edge 优先）",
                "Active: Free Dual Auto (Edge First)",
            )
        };
    }
    if !trimmed_active.is_empty()
        && let Some(prof) = profiles.iter().find(|p| p.id == trimmed_active) {
            let name = if prof.display_name.trim().is_empty() {
                profile_kind_label(&prof.kind)
            } else {
                prof.display_name.trim().to_string()
            };
            let display = if prof.kind.eq_ignore_ascii_case("index_translate") && !prof.model.trim().is_empty() {
                format!("{name} · {}", prof.model.trim())
            } else {
                name
            };
            return fmt_bilingual("当前：{{name}}", "Active: {{name}}", &[("name", &display)]);
        }
    friendly_translate_provider_label(raw_provider)
}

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
        "aiapi_network" => i18n::t_or_str("", "当前通道：AI API (aiapi.network)", "Channel: AI API (aiapi.network)"),
        "ollama" => i18n::t_or_str("", "当前通道：Ollama 本地模型", "Channel: Ollama Local"),
        "lm_studio" => i18n::t_or_str("", "当前通道：LM Studio 本地模型", "Channel: LM Studio Local"),
        _ => i18n::tr_zh_fmt_str("当前通道：{{v1}}", &[("v1", raw.trim())]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_controls_catalog_order() {
        let zh_groups = grouped_service_catalog_for_region(RegionProfile::MainlandChina, "");
        assert_eq!(zh_groups.len(), 4);
        assert_eq!(zh_groups[0].2[0].catalog_id, "index_translate");
        assert_eq!(zh_groups[1].2[0].catalog_id, "siliconflow");
        assert_eq!(zh_groups[2].2[0].catalog_id, "niutrans");
        assert_eq!(zh_groups[3].2[0].catalog_id, "openai");

        for loc in [RegionProfile::Global, RegionProfile::Japan] {
            let g = grouped_service_catalog_for_region(loc, "");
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
        let hits = grouped_service_catalog_for_region(RegionProfile::MainlandChina, "硅基流动");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].2[0].catalog_id, "siliconflow");

        let azure = grouped_service_catalog_for_region(RegionProfile::Global, "azure");
        assert_eq!(azure.len(), 1);
        assert_eq!(azure[0].2[0].kind, "azure_translator");

        let aiapi = grouped_service_catalog_for_region(RegionProfile::Global, "aiapi.network");
        assert_eq!(aiapi.len(), 1);
        assert_eq!(aiapi[0].2.len(), 1);
        assert_eq!(aiapi[0].2[0].catalog_id, "aiapi_network");
        assert_eq!(aiapi[0].2[0].base_url, "https://api.aiapi.network/v1");
        assert!(aiapi[0].2[0].needs_api_key);
        assert!(is_valid_profile_id_token(aiapi[0].2[0].catalog_id));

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
        assert!(friendly_translate_provider_label("aiapi_network").contains("aiapi.network"));
        assert!(!friendly_translate_provider_label("lm_studio").is_empty());
    }

    #[test]
    fn issue447_ssot_free_auto_and_profile_exclusivity_and_payloads() {
        // 1. 单源互斥：有 activeProfileId 时免费双源模式严格不高亮；清空 activeProfileId 且 provider=free_auto 时才高亮
        assert!(is_free_auto_mode_active("", "free_auto"));
        assert!(is_free_auto_mode_active("", "auto_free"));
        assert!(!is_free_auto_mode_active("builtin_index_translate", "free_auto"));
        assert!(!is_free_auto_mode_active("builtin_edge_free", "free_auto"));
        assert!(!is_free_auto_mode_active("", "openai"));
        assert!(!is_free_auto_mode_active("", "deepl"));

        // 2. 切换免费双源载荷必须显式带 activeProfileId="" 防止后端旧槽位反杀
        let p_google = build_switch_free_auto_payload("google");
        assert_eq!(p_google["activeProfileId"], json!(""));
        assert_eq!(p_google["provider"], json!("free_auto"));
        assert_eq!(p_google["freePrimary"], json!("google"));

        let p_edge = build_switch_free_auto_payload("edge");
        assert_eq!(p_edge["activeProfileId"], json!(""));
        assert_eq!(p_edge["provider"], json!("free_auto"));
        assert_eq!(p_edge["freePrimary"], json!("edge"));

        // 3. Index-Translate 免费 AI 槽位模型档位更新载荷保持其余槽位完好
        let profiles = vec![
            TranslateProfileItem {
                id: "builtin_index_translate".into(),
                kind: "index_translate".into(),
                display_name: "Index-Translate".into(),
                base_url: INDEX_TRANSLATE_BASE_URL.into(),
                model: "Index-Translate-9B".into(),
                region: String::new(),
                enabled: true,
                priority: 0,
                has_api_key: false,
                api_key_masked: String::new(),
                has_app_id: false,
                app_id_masked: String::new(),
            },
            TranslateProfileItem {
                id: "builtin_edge_free".into(),
                kind: "edge_free".into(),
                display_name: "Edge Translate".into(),
                base_url: String::new(),
                model: String::new(),
                region: String::new(),
                enabled: true,
                priority: 1,
                has_api_key: false,
                api_key_masked: String::new(),
                has_app_id: false,
                app_id_masked: String::new(),
            },
        ];

        let updated_arr = build_index_translate_model_update_payload(
            &profiles,
            "builtin_index_translate",
            "Index-Translate-35B-A3B",
        );
        let arr = updated_arr.as_array().expect("profiles payload must be array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], json!("builtin_index_translate"));
        assert_eq!(arr[0]["model"], json!("Index-Translate-35B-A3B"));
        assert_eq!(arr[1]["id"], json!("builtin_edge_free"));

        // 4. 禁用当前激活槽位时自动切到下一个启用槽位；无其他启用槽位时回退空串（免费聚合双源）
        assert_eq!(
            resolve_next_active_after_disable(&profiles, "builtin_edge_free", "builtin_index_translate"),
            None
        );
        assert_eq!(
            resolve_next_active_after_disable(&profiles, "builtin_index_translate", "builtin_index_translate"),
            Some("builtin_edge_free".to_string())
        );
        let only_one = vec![profiles[0].clone()];
        assert_eq!(
            resolve_next_active_after_disable(&only_one, "builtin_index_translate", "builtin_index_translate"),
            Some(String::new())
        );

        // 5. 顶栏生效主通道摘要与单源状态一致
        let sum_free = active_channel_summary_label("", "free_auto", "google", &profiles);
        assert!(sum_free.contains("Google"));
        let sum_idx = active_channel_summary_label("builtin_index_translate", "openai", "edge", &profiles);
        assert!(sum_idx.contains("Index-Translate"));
        assert!(sum_idx.contains("Index-Translate-9B"));
    }
}
