//! `t3k-translate` 不可变业务常量单一事实源（SSOT）。

pub const TRANSLATE_MODULE_ID: &str = "translate";

pub const PROVIDER_AUTO_FREE: &str = "auto_free";
pub const PROVIDER_INDEX_TRANSLATE: &str = "index_translate";
pub const PROVIDER_EDGE_FREE: &str = "edge_free";
pub const PROVIDER_GOOGLE_FREE: &str = "google_free";
pub const PROVIDER_GOOGLE_API: &str = "google_api";
pub const PROVIDER_OPENAI_COMPATIBLE: &str = "openai_compatible";
pub const PROVIDER_DEEPL: &str = "deepl";
pub const PROVIDER_CLAUDE: &str = "claude";
pub const PROVIDER_GEMINI: &str = "gemini";
pub const PROVIDER_OLLAMA: &str = "ollama";
pub const PROVIDER_NIUTRANS: &str = "niutrans";
pub const PROVIDER_BAIDU: &str = "baidu";
pub const PROVIDER_YOUDAO: &str = "youdao";
pub const PROVIDER_TENCENT_TMT: &str = "tencent_tmt";
pub const PROVIDER_VOLC_TRANSLATE: &str = "volc_translate";
pub const PROVIDER_ALI_TRANSLATE: &str = "ali_translate";
pub const PROVIDER_AZURE_TRANSLATOR: &str = "azure_translator";

/// 全部 16 类受支持的独立服务槽位 kind（3 类免 Key + 13 类 BYOK/本地模型）。
pub const ALL_SUPPORTED_PROFILE_KINDS: &[&str] = &[
    PROVIDER_INDEX_TRANSLATE,
    PROVIDER_EDGE_FREE,
    PROVIDER_GOOGLE_FREE,
    PROVIDER_GOOGLE_API,
    PROVIDER_OPENAI_COMPATIBLE,
    PROVIDER_DEEPL,
    PROVIDER_CLAUDE,
    PROVIDER_GEMINI,
    PROVIDER_OLLAMA,
    PROVIDER_NIUTRANS,
    PROVIDER_BAIDU,
    PROVIDER_YOUDAO,
    PROVIDER_TENCENT_TMT,
    PROVIDER_VOLC_TRANSLATE,
    PROVIDER_ALI_TRANSLATE,
    PROVIDER_AZURE_TRANSLATOR,
];

pub const DEFAULT_PROVIDER: &str = PROVIDER_OPENAI_COMPATIBLE;
pub const FREE_PRIMARY_EDGE: &str = "edge";
pub const FREE_PRIMARY_GOOGLE: &str = "google";

pub const PROFILE_ID_INDEX_TRANSLATE: &str = "builtin_index_translate";
pub const PROFILE_ID_EDGE_FREE: &str = "builtin_edge_free";
pub const PROFILE_ID_GOOGLE_FREE: &str = "builtin_google_free";
pub const PROFILE_ID_OPENAI_LEGACY: &str = "legacy_openai_compatible";
pub const PROFILE_ID_DEEPL_LEGACY: &str = "legacy_deepl";
pub const PROFILE_ID_CLAUDE_LEGACY: &str = "legacy_claude";

pub const TARGET_LANG_AUTO: &str = "auto";
pub const DEFAULT_SECONDARY_TARGET_LANG: &str = "en";

pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_CLAUDE_BASE_URL: &str = "https://api.anthropic.com/v1";
pub const DEFAULT_CLAUDE_MODEL: &str = "claude-3-5-haiku-latest";
pub const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.0-flash";
pub const DEFAULT_OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
pub const DEFAULT_OLLAMA_MODEL: &str = "qwen2.5:7b";
pub const DEFAULT_GOOGLE_API_BASE_URL: &str =
    "https://translation.googleapis.com/language/translate/v2";
pub const INDEX_TRANSLATE_HOST: &str = "index-translate.bilibili.com";
pub const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";
pub const INDEX_TRANSLATE_DEFAULT_MODEL: &str = "Index-Translate-9B";

pub const DEFAULT_NIUTRANS_BASE_URL: &str = "https://api.niutrans.com/NiuTransServer/translation";
pub const DEFAULT_BAIDU_BASE_URL: &str = "https://fanyi-api.baidu.com/api/trans/vip/translate";
pub const DEFAULT_YOUDAO_BASE_URL: &str = "https://openapi.youdao.com/api";
pub const DEFAULT_TENCENT_TMT_BASE_URL: &str = "https://tmt.tencentcloudapi.com/";
pub const DEFAULT_TENCENT_TMT_REGION: &str = "ap-guangzhou";
pub const DEFAULT_VOLC_TRANSLATE_BASE_URL: &str = "https://translate.volcengineapi.com/";
pub const DEFAULT_VOLC_TRANSLATE_REGION: &str = "cn-north-1";
pub const DEFAULT_ALI_TRANSLATE_BASE_URL: &str = "https://mt.cn-hangzhou.aliyuncs.com/";
pub const DEFAULT_ALI_TRANSLATE_REGION: &str = "cn-hangzhou";
pub const DEFAULT_AZURE_TRANSLATOR_BASE_URL: &str =
    "https://api.cognitive.microsofttranslator.com/translate";
pub const DEFAULT_DICTIONARY_API_URL: &str = "https://api.dictionaryapi.dev/api/v2/entries/en";

pub const EDGE_TOKEN_CACHE_TTL_SECS: u64 = 480;
pub const EDGE_MAX_CHUNK_CHARS: usize = 920;
pub const GOOGLE_FREE_BATCH_SENTINEL: &str = "\n[[T3K_SEG_91827]]\n";
pub const GOOGLE_FREE_BATCH_SENTINEL_CORE: &str = "T3K_SEG_91827";
pub const GOOGLE_FREE_MAX_CHUNK_CHARS: usize = 3_800;

pub const PROMPT_PRESET_ACCURATE: &str = "accurate";
pub const PROMPT_PRESET_ACADEMIC: &str = "academic";
pub const PROMPT_PRESET_NATURAL: &str = "natural";
pub const PROMPT_PRESET_CODE: &str = "code";
pub const PROMPT_PRESET_POLISH: &str = "polish";
pub const PROMPT_PRESET_CUSTOM: &str = "custom";

pub const DEFAULT_SELECTION_ICON_BLACKLIST: &str =
    "Code.exe,devenv.exe,WindowsTerminal.exe,cmd.exe,powershell.exe,pwsh.exe";

pub const DPAPI_SECRET_PREFIX: &str = "dpapi:";

pub const DEFAULT_TIMEOUT_MS: i32 = 15_000;
pub const MIN_TIMEOUT_MS: i32 = 3_000;
pub const MAX_TIMEOUT_MS: i32 = 60_000;

pub const MAX_GLOSSARY_ENTRIES: usize = 120;
pub const MAX_COMPARE_ENGINES: usize = 4;
pub const MAX_TRANSLATION_PROFILES: usize = 32;
pub const AUTO_CJK_THRESHOLD_RATIO: f32 = 0.28;

pub const MAX_TODO_DRAFT_TASKS: usize = 20;
pub const MAX_TODO_DRAFT_STEPS: usize = 10;
