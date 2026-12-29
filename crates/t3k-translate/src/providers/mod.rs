//! 纯 Rust 16+ 翻译引擎协议编解码、签名原语、响应解析与敏感凭据脱敏器。
//!
//! 本模块不直接发起网络 I/O（传输层由 `t3k-app::translate_gateway` 经动态 `winhttp.dll` 执行），
//! 确保 100% 离线确定性单元测试、x64/ARM64 全兼容与零新增外部 crate 依赖。

use std::collections::BTreeMap;

use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use md5::{Digest as _, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::constants::{
    DEFAULT_ALI_TRANSLATE_BASE_URL, DEFAULT_AZURE_TRANSLATOR_BASE_URL, DEFAULT_BAIDU_BASE_URL, DEFAULT_GEMINI_BASE_URL, DEFAULT_GOOGLE_API_BASE_URL,
    DEFAULT_NIUTRANS_BASE_URL, DEFAULT_OLLAMA_BASE_URL, DEFAULT_TENCENT_TMT_BASE_URL,
    DEFAULT_TENCENT_TMT_REGION, DEFAULT_VOLC_TRANSLATE_BASE_URL, DEFAULT_VOLC_TRANSLATE_REGION,
    DEFAULT_YOUDAO_BASE_URL, GOOGLE_FREE_BATCH_SENTINEL, GOOGLE_FREE_BATCH_SENTINEL_CORE,
    MAX_TIMEOUT_MS, MIN_TIMEOUT_MS, PROVIDER_ALI_TRANSLATE, PROVIDER_AZURE_TRANSLATOR,
    PROVIDER_BAIDU, PROVIDER_NIUTRANS, PROVIDER_TENCENT_TMT, PROVIDER_VOLC_TRANSLATE,
    PROVIDER_YOUDAO,
};
use crate::llm_client::extract_json_payload;
use crate::policy::{canonicalize_language_code, is_loopback_http_url};
use crate::profiles::TranslationProfile;

type HmacSha256 = Hmac<Sha256>;

const TENCENT_TMT_SERVICE: &str = "tmt";
const TENCENT_TMT_VERSION: &str = "2018-03-21";
const VOLC_TRANSLATE_SERVICE: &str = "translate";
const VOLC_TRANSLATE_VERSION: &str = "2020-06-01";
const VOLC_TRANSLATE_ACTION: &str = "TranslateText";
const ALI_TRANSLATE_VERSION: &str = "2018-10-12";
const ALI_TRANSLATE_ACTION: &str = "TranslateGeneral";
const AZURE_API_VERSION: &str = "3.0";

#[inline]
fn p_err(code: &str, detail: impl Into<String>) -> (String, String) {
    (code.to_string(), detail.into())
}

fn form_headers() -> Vec<(String, String)> {
    vec![
        ("Content-Type".into(), "application/x-www-form-urlencoded; charset=utf-8".into()),
        ("Accept".into(), "application/json".into()),
    ]
}

fn json_headers() -> Vec<(String, String)> {
    vec![
        ("Content-Type".into(), "application/json; charset=utf-8".into()),
        ("Accept".into(), "application/json".into()),
    ]
}

/// 统一标准化 HTTP 请求描述（供各引擎签名构造与 WinHTTP 执行器/单元测试共享）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub timeout_ms: i32,
}

/// Edge/Bing 响应解析结果（区分成功译文与 205 Token 失效）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeParseOutcome {
    Ok {
        translations: Vec<String>,
        detected_lang: String,
    },
    TokenExpired,
    Invalid(String),
}


/// 默认区域引擎端点回退。
pub fn default_base_url_for_kind(kind: &str) -> &'static str {
    match kind {
        PROVIDER_NIUTRANS => DEFAULT_NIUTRANS_BASE_URL,
        PROVIDER_BAIDU => DEFAULT_BAIDU_BASE_URL,
        PROVIDER_YOUDAO => DEFAULT_YOUDAO_BASE_URL,
        PROVIDER_TENCENT_TMT => DEFAULT_TENCENT_TMT_BASE_URL,
        PROVIDER_VOLC_TRANSLATE => DEFAULT_VOLC_TRANSLATE_BASE_URL,
        PROVIDER_ALI_TRANSLATE => DEFAULT_ALI_TRANSLATE_BASE_URL,
        PROVIDER_AZURE_TRANSLATOR => DEFAULT_AZURE_TRANSLATOR_BASE_URL,
        _ => "",
    }
}

pub fn is_regional_kind(kind: &str) -> bool {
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


mod common;
mod free_and_global;
mod llm_wire;
mod regional;
#[cfg(test)]
mod tests;

pub use common::*;
pub use free_and_global::*;
pub use llm_wire::*;
pub use regional::*;
