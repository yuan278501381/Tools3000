//! OpenAI 兼容 `LlmCompletionClient` 请求构造、SSE 流式解析、`todo.aiStatus`/`todo.aiParse`/`todo.aiBreakdown`
//! 结构化提取与 `VlmVisionOcr` 0..1000 归一化坐标还原纯逻辑。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::constants::{
    DEFAULT_CLAUDE_BASE_URL, DEFAULT_CLAUDE_MODEL, DEFAULT_GEMINI_BASE_URL, DEFAULT_GEMINI_MODEL,
    DEFAULT_OLLAMA_BASE_URL, DEFAULT_OLLAMA_MODEL, DEFAULT_OPENAI_BASE_URL, DEFAULT_OPENAI_MODEL,
    MAX_TODO_DRAFT_STEPS, MAX_TODO_DRAFT_TASKS, PROFILE_ID_CLAUDE_LEGACY, PROFILE_ID_OPENAI_LEGACY,
    PROVIDER_CLAUDE, PROVIDER_GEMINI, PROVIDER_OLLAMA, PROVIDER_OPENAI_COMPATIBLE,
};
use crate::policy::{
    is_keyless_public_openai_url, is_loopback_http_url, normalize_claude_messages_url,
    normalize_openai_chat_url,
};
use crate::profiles::{
    TranslationProfile, TranslationSettings, normalize_profile_kind, resolve_active_profile,
};
use crate::providers::{
    normalize_gemini_generate_url, normalize_ollama_chat_url, parse_claude_single_response,
    parse_claude_sse_line, parse_gemini_response, parse_gemini_sse_line,
    parse_ollama_ndjson_line, parse_ollama_response, parse_openai_single_response,
    strip_think_and_fences,
};

const MIN_LLM_TIMEOUT_MS: i32 = 8_000;
const MAX_LLM_TIMEOUT_MS: i32 = 45_000;

/// 通用大模型协议族。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmEndpointKind {
    #[default]
    OpenAiCompatible,
    Claude,
    Gemini,
    Ollama,
}

/// 选出的通用大模型端点规格。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmEndpointSpec {
    pub available: bool,
    pub is_claude: bool,
    #[serde(default)]
    pub endpoint_kind: LlmEndpointKind,
    pub profile_id: String,
    pub display_name: String,
    pub full_url: String,
    pub model: String,
    #[serde(skip_serializing)]
    pub api_key: String,
    pub timeout_ms: i32,
    pub unavailable_reason: String,
}

impl Default for LlmEndpointSpec {
    fn default() -> Self {
        Self {
            available: false,
            is_claude: false,
            endpoint_kind: LlmEndpointKind::OpenAiCompatible,
            profile_id: String::new(),
            display_name: String::new(),
            full_url: String::new(),
            model: String::new(),
            api_key: String::new(),
            timeout_ms: 25_000,
            unavailable_reason: String::new(),
        }
    }
}

/// 构造出的 LLM HTTP 请求规格（纯数据结构，支持真实传输与离线断言）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmHttpRequestSpec {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub stream: bool,
}

/// LLM 补全执行结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmCompletionResult {
    pub success: bool,
    pub raw_text: String,
    pub model_used: String,
    pub provider_name: String,
    pub error_code: String,
    pub error_message: String,
    pub elapsed_ms: u32,
}

/// `todo.aiParse` 解析产出的待办草稿。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedTodoDraft {
    pub title: String,
    pub due_date: String,
    pub reminder_at: String,
    pub recurrence: String,
    pub important: bool,
    pub in_my_day: bool,
    pub list_hint: String,
    pub tags: Vec<String>,
    pub steps: Vec<String>,
    pub note: String,
}

/// SSE 流式片段解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseChunkEvent {
    Delta(String),
    Done,
    Ignore,
}

/// VLM 视觉 OCR 模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VlmOcrMode {
    General,
    Formula,
    Table,
    Handwriting,
}

/// 多模态结构化识别单行文本及还原后的原图像素包围盒。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlmRegionLine {
    pub text: String,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    pub has_bbox: bool,
}

/// 多模态结构化带坐标识别结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlmStructuredOcrResult {
    pub success: bool,
    pub lines: Vec<VlmRegionLine>,
    pub raw_text: String,
    pub has_bboxes: bool,
    pub model_used: String,
    pub error_code: String,
    pub error_detail: String,
}

/// 可插拔 LLM 补全执行器（DIP）。
pub trait LlmCompletionExecutor: Send + Sync {
    fn complete(
        &self,
        spec: &LlmEndpointSpec,
        system_prompt: &str,
        user_prompt: &str,
    ) -> LlmCompletionResult;
}

/// 默认离线桩（严格遵守按需联网原则，未配置在线传输时安全返回 `OFFLINE_EXECUTOR`）。
pub struct OfflineLlmExecutor;

impl LlmCompletionExecutor for OfflineLlmExecutor {
    fn complete(
        &self,
        spec: &LlmEndpointSpec,
        _system_prompt: &str,
        _user_prompt: &str,
    ) -> LlmCompletionResult {
        if !spec.available {
            return LlmCompletionResult {
                error_code: "LLM_NOT_CONFIGURED".to_string(),
                error_message: spec.unavailable_reason.clone(),
                ..Default::default()
            };
        }
        LlmCompletionResult {
            model_used: spec.model.clone(),
            provider_name: spec.display_name.clone(),
            error_code: "TRANSPORT_NOT_ATTACHED".to_string(),
            error_message: "LLM network transport is not attached in offline mode".to_string(),
            ..Default::default()
        }
    }
}

fn try_build_spec_from_profile(
    prof: &TranslationProfile,
    default_timeout_ms: i32,
) -> Option<LlmEndpointSpec> {
    if !prof.enabled {
        return None;
    }
    let kind = normalize_profile_kind(&prof.kind);
    if kind == PROVIDER_OPENAI_COMPATIBLE {
        let raw_url = if prof.base_url.trim().is_empty() {
            DEFAULT_OPENAI_BASE_URL
        } else {
            prof.base_url.trim()
        };
        let full_url = normalize_openai_chat_url(raw_url)?;
        // 严格过滤专职翻译的免费免 Key 公网端点（如 Bilibili Index-Translate）
        if is_keyless_public_openai_url(&full_url) {
            return None;
        }
        let is_local = is_loopback_http_url(&full_url);
        if prof.api_key.trim().is_empty() && !is_local {
            return None;
        }
        return Some(LlmEndpointSpec {
            available: true,
            is_claude: false,
            endpoint_kind: LlmEndpointKind::OpenAiCompatible,
            profile_id: prof.id.clone(),
            display_name: if prof.display_name.trim().is_empty() {
                "OpenAI Compatible".to_string()
            } else {
                prof.display_name.clone()
            },
            full_url,
            model: if prof.model.trim().is_empty() {
                DEFAULT_OPENAI_MODEL.to_string()
            } else {
                prof.model.clone()
            },
            api_key: prof.api_key.clone(),
            timeout_ms: default_timeout_ms.clamp(MIN_LLM_TIMEOUT_MS, MAX_LLM_TIMEOUT_MS),
            unavailable_reason: String::new(),
        });
    }

    if kind == PROVIDER_CLAUDE {
        let raw_url = if prof.base_url.trim().is_empty() {
            DEFAULT_CLAUDE_BASE_URL
        } else {
            prof.base_url.trim()
        };
        let full_url = normalize_claude_messages_url(raw_url)?;
        if prof.api_key.trim().is_empty() && !is_loopback_http_url(&full_url) {
            return None;
        }
        return Some(LlmEndpointSpec {
            available: true,
            is_claude: true,
            endpoint_kind: LlmEndpointKind::Claude,
            profile_id: prof.id.clone(),
            display_name: if prof.display_name.trim().is_empty() {
                "Claude".to_string()
            } else {
                prof.display_name.clone()
            },
            full_url,
            model: if prof.model.trim().is_empty() {
                DEFAULT_CLAUDE_MODEL.to_string()
            } else {
                prof.model.clone()
            },
            api_key: prof.api_key.clone(),
            timeout_ms: default_timeout_ms.clamp(MIN_LLM_TIMEOUT_MS, MAX_LLM_TIMEOUT_MS),
            unavailable_reason: String::new(),
        });
    }

    if kind == PROVIDER_GEMINI {
        let raw_url = if prof.base_url.trim().is_empty() {
            DEFAULT_GEMINI_BASE_URL
        } else {
            prof.base_url.trim()
        };
        let model = if prof.model.trim().is_empty() {
            DEFAULT_GEMINI_MODEL.to_string()
        } else {
            prof.model.trim().to_string()
        };
        let full_url = normalize_gemini_generate_url(raw_url, &model, &prof.api_key, false)?;
        if prof.api_key.trim().is_empty() && !is_loopback_http_url(&full_url) {
            return None;
        }
        return Some(LlmEndpointSpec {
            available: true,
            is_claude: false,
            endpoint_kind: LlmEndpointKind::Gemini,
            profile_id: prof.id.clone(),
            display_name: if prof.display_name.trim().is_empty() {
                "Gemini".to_string()
            } else {
                prof.display_name.clone()
            },
            full_url,
            model,
            api_key: prof.api_key.clone(),
            timeout_ms: default_timeout_ms.clamp(MIN_LLM_TIMEOUT_MS, MAX_LLM_TIMEOUT_MS),
            unavailable_reason: String::new(),
        });
    }

    if kind == PROVIDER_OLLAMA {
        let raw_url = if prof.base_url.trim().is_empty() {
            DEFAULT_OLLAMA_BASE_URL
        } else {
            prof.base_url.trim()
        };
        let (full_url, is_oai) = normalize_ollama_chat_url(raw_url)?;
        return Some(LlmEndpointSpec {
            available: true,
            is_claude: false,
            endpoint_kind: if is_oai {
                LlmEndpointKind::OpenAiCompatible
            } else {
                LlmEndpointKind::Ollama
            },
            profile_id: prof.id.clone(),
            display_name: if prof.display_name.trim().is_empty() {
                "Ollama".to_string()
            } else {
                prof.display_name.clone()
            },
            full_url,
            model: if prof.model.trim().is_empty() {
                DEFAULT_OLLAMA_MODEL.to_string()
            } else {
                prof.model.clone()
            },
            api_key: prof.api_key.clone(),
            timeout_ms: default_timeout_ms.clamp(MIN_LLM_TIMEOUT_MS, MAX_LLM_TIMEOUT_MS),
            unavailable_reason: String::new(),
        });
    }
    None
}

/// 从翻译配置中自动筛选最优通用大模型槽位（严格剔除 Edge/Google/DeepL/Index-Translate 专职翻译通道）。
pub fn select_best_llm_profile(settings: &TranslationSettings) -> LlmEndpointSpec {
    if let Some(active) = resolve_active_profile(settings)
        && let Some(spec) = try_build_spec_from_profile(active, settings.timeout_ms)
    {
        return spec;
    }

    let mut enabled: Vec<&TranslationProfile> =
        settings.profiles.iter().filter(|p| p.enabled).collect();
    enabled.sort_by_key(|p| p.priority);
    for prof in enabled {
        if let Some(spec) = try_build_spec_from_profile(prof, settings.timeout_ms) {
            return spec;
        }
    }

    if !settings.openai_base_url.trim().is_empty() {
        let legacy = TranslationProfile {
            id: PROFILE_ID_OPENAI_LEGACY.to_string(),
            kind: PROVIDER_OPENAI_COMPATIBLE.to_string(),
            display_name: if settings.openai_model.trim().is_empty() {
                "OpenAI Compatible".to_string()
            } else {
                settings.openai_model.clone()
            },
            base_url: settings.openai_base_url.clone(),
            model: settings.openai_model.clone(),
            api_key: settings.openai_api_key.clone(),
            enabled: true,
            ..Default::default()
        };
        if let Some(spec) = try_build_spec_from_profile(&legacy, settings.timeout_ms) {
            return spec;
        }
    }

    if !settings.claude_api_key.trim().is_empty() {
        let legacy = TranslationProfile {
            id: PROFILE_ID_CLAUDE_LEGACY.to_string(),
            kind: PROVIDER_CLAUDE.to_string(),
            display_name: if settings.claude_model.trim().is_empty() {
                "Claude".to_string()
            } else {
                settings.claude_model.clone()
            },
            base_url: settings.claude_base_url.clone(),
            model: settings.claude_model.clone(),
            api_key: settings.claude_api_key.clone(),
            enabled: true,
            ..Default::default()
        };
        if let Some(spec) = try_build_spec_from_profile(&legacy, settings.timeout_ms) {
            return spec;
        }
    }

    LlmEndpointSpec {
        available: false,
        unavailable_reason: "not_configured".to_string(),
        ..Default::default()
    }
}

/// 构造 OpenAI 兼容、Claude Messages、Gemini 或 Ollama 请求体与请求头（支持流式与非流式模式）。
pub fn build_llm_completion_request(
    spec: &LlmEndpointSpec,
    system_prompt: &str,
    user_prompt: &str,
    stream: bool,
) -> LlmHttpRequestSpec {
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        (
            "Accept".to_string(),
            if stream {
                "text/event-stream".to_string()
            } else {
                "application/json".to_string()
            },
        ),
    ];

    let effective_kind = if spec.is_claude {
        LlmEndpointKind::Claude
    } else {
        spec.endpoint_kind
    };

    let mut url = spec.full_url.clone();
    let body = match effective_kind {
        LlmEndpointKind::Claude => {
            if !spec.api_key.trim().is_empty() {
                headers.push(("x-api-key".to_string(), spec.api_key.clone()));
            }
            headers.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
            json!({
                "model": spec.model,
                "max_tokens": 2048,
                "temperature": 0.2,
                "stream": stream,
                "system": system_prompt,
                "messages": [
                    { "role": "user", "content": user_prompt }
                ],
            })
        }
        LlmEndpointKind::Gemini => {
            if stream && url.contains(":generateContent") {
                url = url.replace(":generateContent", ":streamGenerateContent?alt=sse");
                if url.contains("?alt=sse?") {
                    url = url.replacen("?alt=sse?", "?alt=sse&", 1);
                }
            }
            if !spec.api_key.trim().is_empty() {
                headers.push(("x-goog-api-key".to_string(), spec.api_key.trim().to_string()));
            }
            json!({
                "systemInstruction": {
                    "parts": [{ "text": system_prompt }]
                },
                "contents": [{
                    "role": "user",
                    "parts": [{ "text": user_prompt }]
                }],
                "generationConfig": {
                    "temperature": 0.2
                }
            })
        }
        LlmEndpointKind::Ollama => {
            if !spec.api_key.trim().is_empty() {
                headers.push((
                    "Authorization".to_string(),
                    format!("Bearer {}", spec.api_key.trim()),
                ));
            }
            json!({
                "model": spec.model,
                "stream": stream,
                "options": { "temperature": 0.2 },
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt },
                ],
            })
        }
        LlmEndpointKind::OpenAiCompatible => {
            if !spec.api_key.trim().is_empty() {
                headers.push((
                    "Authorization".to_string(),
                    format!("Bearer {}", spec.api_key.trim()),
                ));
            }
            json!({
                "model": spec.model,
                "temperature": 0.2,
                "stream": stream,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt },
                ],
            })
        }
    };

    LlmHttpRequestSpec {
        url,
        headers,
        body,
        stream,
    }
}

/// 聚合 Claude SSE 流式响应文本。
pub fn accumulate_claude_sse_stream(sse_body: &str) -> String {
    let mut out = String::new();
    for line in sse_body.lines() {
        if let Some(delta) = parse_claude_sse_line(line) {
            out.push_str(&delta);
        }
    }
    out
}

/// 聚合 Gemini SSE 流式响应文本。
pub fn accumulate_gemini_sse_stream(sse_body: &str) -> String {
    let mut out = String::new();
    for line in sse_body.lines() {
        if let Some(delta) = parse_gemini_sse_line(line) {
            out.push_str(&delta);
        }
    }
    out
}

/// 聚合 Ollama NDJSON 流式响应文本。
pub fn accumulate_ollama_ndjson_stream(ndjson_body: &str) -> String {
    let mut out = String::new();
    for line in ndjson_body.lines() {
        if let Some((piece, done)) = parse_ollama_ndjson_line(line) {
            out.push_str(&piece);
            if done {
                break;
            }
        }
    }
    out
}

/// 统一提取非流式或流式 LLM 文本输出（自动剥离 `<think>` 与外层代码围栏）。
pub fn extract_llm_completion_text(
    kind: LlmEndpointKind,
    body: &str,
    is_sse_or_stream: bool,
) -> Result<String, String> {
    if is_sse_or_stream {
        let raw = match kind {
            LlmEndpointKind::Claude => accumulate_claude_sse_stream(body),
            LlmEndpointKind::Gemini => accumulate_gemini_sse_stream(body),
            LlmEndpointKind::Ollama => accumulate_ollama_ndjson_stream(body),
            LlmEndpointKind::OpenAiCompatible => accumulate_openai_sse_stream(body),
        };
        let cleaned = strip_think_and_fences(&raw);
        if !cleaned.is_empty() {
            return Ok(cleaned);
        }
    }
    match kind {
        LlmEndpointKind::Claude => parse_claude_single_response(body),
        LlmEndpointKind::Gemini => parse_gemini_response(body).map(|s| strip_think_and_fences(&s)),
        LlmEndpointKind::Ollama => parse_ollama_response(body).map(|s| strip_think_and_fences(&s)),
        LlmEndpointKind::OpenAiCompatible => parse_openai_single_response(body),
    }
}

/// 解析 VLM 纯文本识别模式响应（OpenAI Vision / Claude Vision）。
pub fn parse_vlm_text_response(is_claude: bool, body: &str) -> Result<String, String> {
    if is_claude {
        parse_claude_single_response(body)
    } else {
        parse_openai_single_response(body)
    }
}

/// 解析单行 OpenAI 兼容 SSE 流式数据块（`data: {...}` / `data: [DONE]`）。
pub fn parse_openai_sse_line(line: &str) -> SseChunkEvent {
    let trimmed = line.trim();
    let Some(data) = trimmed.strip_prefix("data:") else {
        return SseChunkEvent::Ignore;
    };
    let payload = data.trim();
    if payload == "[DONE]" {
        return SseChunkEvent::Done;
    }
    let Ok(doc) = serde_json::from_str::<Value>(payload) else {
        return SseChunkEvent::Ignore;
    };
    if let Some(content) = doc
        .pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
        && !content.is_empty()
    {
        return SseChunkEvent::Delta(content.to_string());
    }
    SseChunkEvent::Ignore
}

/// 聚合完整 OpenAI SSE 流式响应文本。
pub fn accumulate_openai_sse_stream(sse_body: &str) -> String {
    let mut out = String::new();
    for line in sse_body.lines() {
        match parse_openai_sse_line(line) {
            SseChunkEvent::Delta(delta) => out.push_str(&delta),
            SseChunkEvent::Done => break,
            SseChunkEvent::Ignore => {}
        }
    }
    out
}

/// 剥离 `<think>...</think>` 推理块与 Markdown 代码围栏，提取首个字符串感知配对的 JSON 对象或数组。
pub fn extract_json_payload(raw_model_text: &str) -> String {
    let mut cleaned = strip_think_blocks(raw_model_text);

    if let Some(fence_start) = cleaned.find("```")
        && let Some(rel_nl) = cleaned[fence_start + 3..].find('\n')
    {
        let content_start = fence_start + 3 + rel_nl + 1;
        if let Some(rel_end) = cleaned[content_start..].find("```") {
            cleaned = cleaned[content_start..content_start + rel_end].to_string();
        }
    }

    let Some((start_pos, open_ch)) = cleaned
        .char_indices()
        .find(|&(_, ch)| ch == '{' || ch == '[')
    else {
        return cleaned.trim().to_string();
    };
    let close_ch = if open_ch == '{' { '}' } else { ']' };

    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in cleaned[start_pos..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            continue;
        }
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                let end_exclusive = start_pos + idx + ch.len_utf8();
                return cleaned[start_pos..end_exclusive].to_string();
            }
        }
    }
    cleaned[start_pos..].trim().to_string()
}

fn strip_think_blocks(input: &str) -> String {
    let mut out = input.to_string();
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(open) = lower.find("<think>") else {
            break;
        };
        if let Some(close_rel) = lower[open + 7..].find("</think>") {
            let end = open + 7 + close_rel + 8;
            out.replace_range(open..end, "");
        } else {
            out.truncate(open);
            break;
        }
    }
    out
}

fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

fn is_valid_reminder_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 16
        && is_valid_iso_date(&s[..10])
        && (b[10] == b'T' || b[10] == b' ')
        && b[11].is_ascii_digit()
        && b[12].is_ascii_digit()
        && b[13] == b':'
        && b[14].is_ascii_digit()
        && b[15].is_ascii_digit()
}

fn normalize_recurrence_token(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "daily" => "daily".to_string(),
        "weekdays" | "workdays" => "weekdays".to_string(),
        "weekly" => "weekly".to_string(),
        "monthly" => "monthly".to_string(),
        "yearly" | "annual" | "annually" => "yearly".to_string(),
        _ => "none".to_string(),
    }
}

fn strip_leading_bullet_or_number(raw: &str) -> String {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
        return rest.trim().to_string();
    }
    let digit_len = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len > 0 && digit_len < s.len() {
        let tail = &s[digit_len..];
        if let Some(rest) = tail
            .strip_prefix('.')
            .or_else(|| tail.strip_prefix(')'))
            .or_else(|| tail.strip_prefix('\u{3001}'))
        {
            return rest.trim().to_string();
        }
    }
    s.to_string()
}

/// 解析 `todo.aiParse` 模型输出为结构化待办草稿列表（上限 20 条，每条子步骤上限 10 条）。
pub fn parse_todo_ai_parse_response(raw_model_text: &str) -> Result<Vec<ParsedTodoDraft>, &'static str> {
    let payload = extract_json_payload(raw_model_text);
    let parsed: Value = serde_json::from_str(&payload).map_err(|_| "invalid_json")?;

    let items: Vec<Value> = if let Some(arr) = parsed.as_array() {
        arr.clone()
    } else if let Some(arr) = parsed.get("tasks").and_then(Value::as_array) {
        arr.clone()
    } else if parsed.is_object() && parsed.get("title").and_then(Value::as_str).is_some() {
        vec![parsed]
    } else {
        return Err("missing_tasks_array");
    };

    let mut drafts = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }

        let due_raw = obj
            .get("due_date")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let due_date = if is_valid_iso_date(due_raw) {
            due_raw.to_string()
        } else {
            String::new()
        };

        let rem_raw = obj
            .get("reminder_at")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let reminder_at = if is_valid_reminder_prefix(rem_raw) {
            format!("{}T{}", &rem_raw[..10], &rem_raw[11..16])
        } else {
            String::new()
        };

        let mut tags = Vec::new();
        if let Some(arr) = obj.get("tags").and_then(Value::as_array) {
            for t in arr {
                if let Some(s) = t.as_str() {
                    let clean = s.trim().trim_start_matches('#').trim();
                    if !clean.is_empty()
                        && !tags
                            .iter()
                            .any(|e: &String| e.eq_ignore_ascii_case(clean))
                        && tags.len() < 8
                    {
                        tags.push(clean.to_string());
                    }
                }
            }
        }

        let mut steps = Vec::new();
        if let Some(arr) = obj.get("steps").and_then(Value::as_array) {
            for st in arr {
                let raw_step = if let Some(s) = st.as_str() {
                    Some(s)
                } else {
                    st.get("title").and_then(Value::as_str)
                };
                if let Some(rs) = raw_step {
                    let clean = strip_leading_bullet_or_number(rs);
                    if !clean.is_empty() && steps.len() < MAX_TODO_DRAFT_STEPS {
                        steps.push(clean);
                    }
                }
            }
        }

        drafts.push(ParsedTodoDraft {
            title,
            due_date,
            reminder_at,
            recurrence: normalize_recurrence_token(
                obj.get("recurrence")
                    .and_then(Value::as_str)
                    .unwrap_or("none"),
            ),
            important: obj
                .get("important")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            in_my_day: obj
                .get("in_my_day")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            list_hint: obj
                .get("list_hint")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string(),
            tags,
            steps,
            note: obj
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string(),
        });
        if drafts.len() >= MAX_TODO_DRAFT_TASKS {
            break;
        }
    }

    if drafts.is_empty() {
        return Err("empty_tasks");
    }
    Ok(drafts)
}

/// 解析 `todo.aiBreakdown` 模型输出为 1..=10 条去重可执行子步骤。
pub fn parse_todo_ai_breakdown_response(raw_model_text: &str) -> Result<Vec<String>, &'static str> {
    let payload = extract_json_payload(raw_model_text);
    let parsed: Value = serde_json::from_str(&payload).map_err(|_| "invalid_json")?;
    let arr = if let Some(a) = parsed.as_array() {
        a
    } else if let Some(a) = parsed.get("steps").and_then(Value::as_array) {
        a
    } else {
        return Err("missing_steps_array");
    };

    let mut steps = Vec::new();
    for item in arr {
        let raw = if let Some(s) = item.as_str() {
            Some(s)
        } else {
            item.get("title").and_then(Value::as_str)
        };
        if let Some(text) = raw {
            let clean = strip_leading_bullet_or_number(text);
            if !clean.is_empty()
                && !steps
                    .iter()
                    .any(|e: &String| e.eq_ignore_ascii_case(&clean))
            {
                steps.push(clean);
                if steps.len() >= MAX_TODO_DRAFT_STEPS {
                    break;
                }
            }
        }
    }
    if steps.is_empty() {
        return Err("empty_steps");
    }
    Ok(steps)
}

/// 按 VLM OCR 识别场景构建高精度提示词。
pub fn build_vlm_prompt_for_mode(mode: VlmOcrMode) -> &'static str {
    match mode {
        VlmOcrMode::Formula => {
            "Extract all mathematical, scientific, and chemical formulas and surrounding text from this image accurately. Format inline equations with $...$ and display equations with $$...$$ using standard LaTeX syntax. Output ONLY the recognized content without explanations or outer markdown code fences."
        }
        VlmOcrMode::Table => {
            "Extract the table(s) from this image accurately, preserving column alignment, headers, numeric values, and merged-cell semantics. Output ONLY clean, properly aligned GitHub-Flavored Markdown table(s) without explanations or markdown code fences."
        }
        VlmOcrMode::Handwriting => {
            "Transcribe all handwritten text, annotations, lists, and numbers from this image with high accuracy. Preserve original reading order, indentation, and line breaks. Output ONLY the transcribed text without commentary."
        }
        VlmOcrMode::General => {
            "Perform high-accuracy OCR on this image. Extract all visible text verbatim, including vertical CJK text, multi-column layouts, mixed scripts, punctuation, and symbols. Preserve original paragraph structure and line breaks. Output ONLY the extracted text without explanations or markdown fences."
        }
    }
}

/// 构建 0..1000 归一化区域坐标结构化识别提示词。
pub fn build_structured_region_prompt() -> &'static str {
    "Perform high-accuracy OCR on this image and extract all visible text lines in natural reading order. Return ONLY a single valid JSON object with no markdown code fences and no extra explanation, matching this exact schema:\n{\"lines\":[{\"text\":\"exact recognized text\",\"bbox\":[x1,y1,x2,y2]}]}\nRules:\n1. bbox coordinates [x1,y1,x2,y2] are integers normalized to 0..1000 relative to image width and height (0=left/top, 1000=right/bottom, x1<x2, y1<y2).\n2. Preserve exact punctuation, symbols, numbers, CJK and Latin scripts verbatim.\n3. If no text is visible, return {\"lines\":[]}."
}

/// 构造 OpenAI 兼容 Vision Chat Completions 请求体。
pub fn build_openai_vision_payload(model: &str, prompt: &str, base64_png: &str) -> Value {
    let trimmed = base64_png.trim();
    let data_url = if trimmed.starts_with("data:") {
        trimmed.to_string()
    } else {
        format!("data:image/png;base64,{trimmed}")
    };
    json!({
        "model": model,
        "temperature": 0.0,
        "max_tokens": 4096,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": data_url } }
            ]
        }]
    })
}

/// 构造 Anthropic Claude Vision Messages 请求体。
pub fn build_claude_vision_payload(model: &str, prompt: &str, base64_png: &str) -> Value {
    let trimmed = base64_png.trim();
    let raw_b64 = if trimmed.starts_with("data:") {
        trimmed
            .split_once(',')
            .map_or(trimmed, |(_, rest)| rest)
    } else {
        trimmed
    };
    json!({
        "model": model,
        "max_tokens": 4096,
        "temperature": 0.0,
        "messages": [{
            "role": "user",
            "content": [
                {
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": "image/png",
                        "data": raw_b64
                    }
                },
                { "type": "text", "text": prompt }
            ]
        }]
    })
}

/// `VlmVisionOcr` 0..1000 归一化坐标还原纯逻辑：
/// - 自动剥离 `<think>` 与 Markdown 围栏；
/// - 校验 `[x1, y1, x2, y2]` 严格处于 `0..=1000` 且 `x1 < x2 && y1 < y2`，按图像尺寸精确还原像素坐标并钳位；
/// - 非 JSON 输出优雅降级为逐行纯文本且绝不丢内容。
pub fn parse_structured_regions_response(
    raw_response: &str,
    image_width: i32,
    image_height: i32,
) -> VlmStructuredOcrResult {
    let cleaned = strip_think_blocks(raw_response).trim().to_string();
    if cleaned.is_empty() {
        return VlmStructuredOcrResult {
            error_code: "empty_response".to_string(),
            error_detail: "Vision model returned empty content".to_string(),
            ..Default::default()
        };
    }

    let safe_w = image_width.max(1);
    let safe_h = image_height.max(1);
    let mut out = VlmStructuredOcrResult::default();

    let json_candidate = extract_json_payload(&cleaned);
    let parsed_opt = serde_json::from_str::<Value>(&json_candidate).ok();

    let arr_opt = parsed_opt.as_ref().and_then(|doc| {
        if let Some(lines) = doc.get("lines").and_then(Value::as_array) {
            Some(lines)
        } else {
            doc.as_array()
        }
    });

    if let Some(arr) = arr_opt {
        for item in arr {
            if let Some(s) = item.as_str() {
                let txt = s.trim();
                if !txt.is_empty() {
                    out.lines.push(VlmRegionLine {
                        text: txt.to_string(),
                        has_bbox: false,
                        ..Default::default()
                    });
                }
                continue;
            }
            let Some(obj) = item.as_object() else {
                continue;
            };
            let txt = obj
                .get("text")
                .or_else(|| obj.get("content"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if txt.is_empty() {
                continue;
            }

            let mut line = VlmRegionLine {
                text: txt.to_string(),
                ..Default::default()
            };

            let bbox_arr = obj
                .get("bbox")
                .or_else(|| obj.get("box"))
                .or_else(|| obj.get("box_2d"))
                .and_then(Value::as_array)
                .filter(|a| a.len() == 4);

            if let Some(coords_val) = bbox_arr {
                let coords: Option<Vec<f64>> = coords_val
                    .iter()
                    .map(|v| v.as_f64().filter(|f| f.is_finite()))
                    .collect();
                if let Some(c) = coords
                    && c[0] >= 0.0
                    && c[1] >= 0.0
                    && c[2] <= 1000.0
                    && c[3] <= 1000.0
                    && c[2] > c[0]
                    && c[3] > c[1]
                {
                    let px1 = ((c[0] / 1000.0) * f64::from(safe_w))
                        .round()
                        .clamp(0.0, f64::from(safe_w - 1)) as i32;
                    let py1 = ((c[1] / 1000.0) * f64::from(safe_h))
                        .round()
                        .clamp(0.0, f64::from(safe_h - 1)) as i32;
                    let px2 = ((c[2] / 1000.0) * f64::from(safe_w))
                        .round()
                        .clamp(f64::from(px1 + 1), f64::from(safe_w)) as i32;
                    let py2 = ((c[3] / 1000.0) * f64::from(safe_h))
                        .round()
                        .clamp(f64::from(py1 + 1), f64::from(safe_h)) as i32;
                    line.x1 = px1;
                    line.y1 = py1;
                    line.x2 = px2;
                    line.y2 = py2;
                    line.has_bbox = true;
                    out.has_bboxes = true;
                }
            }
            out.lines.push(line);
        }
    } else {
        // 优雅降级为逐行纯文本
        for raw_line in cleaned.lines() {
            let trimmed = raw_line.trim();
            if !trimmed.is_empty() {
                out.lines.push(VlmRegionLine {
                    text: trimmed.to_string(),
                    has_bbox: false,
                    ..Default::default()
                });
            }
        }
        out.has_bboxes = false;
    }

    out.raw_text = out
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    out.success = true;
    out
}
