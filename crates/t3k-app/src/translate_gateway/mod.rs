//! 翻译网关适配器 (`translate_gateway.rs`)：
//! 真实动态 `winhttp.dll` 多源翻译执行器、通用 LLM 补全执行器、词典查词与 VLM 视觉 OCR 传输层。
//!
//! 严格遵循：
//! - 冷启动零静态导入（按需经 `crate::http_client` 动态加载 `winhttp.dll`）；
//! - `network.airgapMode` 硬拦截（公网请求 100% 阻断，可选本机环回放行）；
//! - 全路径异常与日志脱敏（严禁在日志或返回值中泄露 `api_key`/`secret`/`token`）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_logging::t3k_warn;
use t3k_translate::constants::*;
use t3k_translate::*;

use crate::compliance_guard::ComplianceGuard;
use crate::http_client::{
    HttpFullResponse, HttpRequestOptions, http_post_sse_stream, http_request_with_options,
};

const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const INDEX_TRANSLATE_USER_AGENT: &str = "Index-Translate-Client/1.0";
const API_CLIENT_USER_AGENT: &str = "Tools3000/1.7 (Windows)";

static NONCE_SEQ: AtomicU64 = AtomicU64::new(1);

fn unix_now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn next_nonce_string() -> String {
    if let Ok(hex) = t3k_backup::crypto::generate_random_hex_128() {
        return hex;
    }
    let seq = NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_else(|e| e.duration().as_nanos());
    format!("{nanos:x}_{seq}")
}

#[cfg(test)]
mod nonce_tests {
    use super::*;

    #[test]
    fn next_nonce_string_returns_unique_128bit_hex() {
        let a = next_nonce_string();
        let b = next_nonce_string();
        assert_eq!(a.len(), 32);
        assert_eq!(b.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}

fn tr_err(
    provider_id: &str,
    display_name: &str,
    code: impl Into<String>,
    detail: impl Into<String>,
    started: Instant,
) -> SingleEngineTranslateResult {
    SingleEngineTranslateResult {
        provider_id: provider_id.to_string(),
        display_name: display_name.to_string(),
        success: false,
        error_code: code.into(),
        error_detail: detail.into(),
        elapsed_ms: started.elapsed().as_millis() as u32,
        ..Default::default()
    }
}

fn llm_err(
    spec: &LlmEndpointSpec,
    code: &str,
    msg: impl Into<String>,
    started: Instant,
) -> LlmCompletionResult {
    LlmCompletionResult {
        model_used: spec.model.clone(),
        provider_name: spec.display_name.clone(),
        error_code: code.to_string(),
        error_message: msg.into(),
        elapsed_ms: started.elapsed().as_millis() as u32,
        ..Default::default()
    }
}

fn vlm_err(
    model: &str,
    code: &str,
    detail: impl Into<String>,
    fallback: bool,
    started: Instant,
) -> VlmRecognizeOutcome {
    let msg = detail.into();
    VlmRecognizeOutcome {
        model_used: model.to_string(),
        error_code: code.to_string(),
        error_detail: msg.clone(),
        error: if msg.is_empty() { Some(code.to_string()) } else { Some(msg) },
        fallback_recommended: fallback,
        elapsed_ms: started.elapsed().as_millis() as u32,
        ..Default::default()
    }
}

fn is_airgap_blocked_for_url(
    config: &ConfigStore,
    compliance: Option<&ComplianceGuard>,
    url: &str,
) -> bool {
    let airgap = match compliance {
        Some(c) => c.is_airgap_mode_enabled(config),
        None => config.is_airgap_mode_enabled(),
    };
    if !airgap {
        return false;
    }
    let allow_loopback = config.get_or("/network/allowLoopbackInAirgap", false)
        || config.get_or("/translate/allowLocalInAirgap", false);
    !(allow_loopback && is_loopback_http_url(url))
}

struct ResolvedEngineTarget<'a> {
    engine_id: &'a str,
    display_name: &'a str,
    kind: &'a str,
    profile: &'a TranslationProfile,
}

fn configured_proxy_url(config: &ConfigStore) -> Option<String> {
    let p1 = config.get_or("/network/proxyUrl", String::new());
    if !p1.trim().is_empty() {
        return Some(p1.trim().to_string());
    }
    let p2 = config.get_or("/translate/proxyUrl", String::new());
    if !p2.trim().is_empty() {
        return Some(p2.trim().to_string());
    }
    None
}

fn map_http_status_to_error_code(status_code: u16) -> &'static str {
    match status_code {
        401 | 403 => "auth_failed",
        429 | 456 => "rate_limited",
        _ => "http_error",
    }
}

fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}


mod engine_executor;
mod llm_and_dict;
mod vlm_ocr;
#[cfg(test)]
mod tests;

pub use engine_executor::*;
pub use llm_and_dict::*;
pub use vlm_ocr::*;
