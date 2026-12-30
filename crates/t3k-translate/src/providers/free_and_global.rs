use super::*;

// ── 1. Edge/Bing Free ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BingTranslatorCreds {
    pub ig: String,
    pub iid: String,
    pub key: String,
    pub token: String,
}

/// 从 Bing/Edge 翻译页 HTML 提取 `IG`、`IID`、`key`、`token`。
pub fn parse_bing_translator_credentials(html_body: &str) -> Option<BingTranslatorCreds> {
    let ig_pos = html_body.find("IG:\"")?;
    let ig_start = ig_pos + 4;
    let ig_end = html_body[ig_start..].find('"')? + ig_start;
    let ig = html_body[ig_start..ig_end].trim();
    if ig.is_empty() || ig.len() > 64 {
        return None;
    }

    let iid = if let Some(iid_pos) = html_body.find("data-iid=\"") {
        let s = iid_pos + 10;
        if let Some(e_rel) = html_body[s..].find('"')
            && e_rel > 0
            && e_rel <= 64
        {
            html_body[s..s + e_rel].to_string()
        } else {
            "translator.5023".to_string()
        }
    } else {
        "translator.5023".to_string()
    };

    let helper_pos = html_body.find("params_AbusePreventionHelper")?;
    let lb_rel = html_body[helper_pos..].find('[')?;
    let lb = helper_pos + lb_rel;
    let comma_rel = html_body[lb + 1..].find(',')?;
    let comma = lb + 1 + comma_rel;
    let key = html_body[lb + 1..comma].trim();
    if key.is_empty() || key.len() > 32 || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let q1_rel = html_body[comma + 1..].find('"')?;
    let q1 = comma + 1 + q1_rel;
    let q2_rel = html_body[q1 + 1..].find('"')?;
    if q2_rel == 0 || q2_rel > 256 {
        return None;
    }
    let token = &html_body[q1 + 1..q1 + 1 + q2_rel];

    Some(BingTranslatorCreds {
        ig: ig.to_string(),
        iid,
        key: key.to_string(),
        token: token.to_string(),
    })
}

/// 合并既有 `Cookie` 请求头与多条响应 `Set-Cookie` 头（去重同名 Cookie）。
pub fn merge_cookie_header(existing_cookie_header: &str, set_cookies: &[String]) -> String {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut upsert = |kv_raw: &str| {
        let kv = kv_raw.trim();
        let Some((k, v)) = kv.split_once('=') else {
            return;
        };
        let name = k.trim();
        let val = v.trim();
        if name.is_empty() {
            return;
        }
        if let Some(existing) = pairs.iter_mut().find(|(n, _)| n == name) {
            existing.1 = val.to_string();
        } else {
            pairs.push((name.to_string(), val.to_string()));
        }
    };

    for seg in existing_cookie_header.split(';') {
        upsert(seg);
    }
    for cookie_line in set_cookies {
        let first_part = cookie_line.split(';').next().unwrap_or(cookie_line);
        upsert(first_part);
    }

    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// 构造 Edge/Bing `ttranslatev3` POST 请求（支持自定义 `base_origin` 供本地 loopback mock 测试）。
#[allow(clippy::too_many_arguments)]
pub fn build_edge_translate_request(
    base_origin_or_host: &str,
    creds: &BingTranslatorCreds,
    req_seq: u32,
    cookie_header: &str,
    text: &str,
    source_lang: &str,
    target_lang: &str,
    timeout_ms: i32,
) -> ProviderHttpRequest {
    let origin = if base_origin_or_host.starts_with("http://")
        || base_origin_or_host.starts_with("https://")
    {
        base_origin_or_host.trim_end_matches('/').to_string()
    } else {
        format!("https://{}", base_origin_or_host.trim_end_matches('/'))
    };
    let from_lang = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto-detect".to_string()
    } else {
        to_edge_lang_code(source_lang)
    };
    let to_lang = to_edge_lang_code(target_lang);

    let url = format!(
        "{origin}/ttranslatev3?isVertical=1&IG={}&IID={}.{}",
        percent_encode_utf8(&creds.ig),
        percent_encode_utf8(&creds.iid),
        req_seq.max(1)
    );
    let body = format!(
        "fromLang={}&to={}&text={}&token={}&key={}",
        percent_encode_utf8(&from_lang),
        percent_encode_utf8(&to_lang),
        percent_encode_utf8(text),
        percent_encode_utf8(&creds.token),
        percent_encode_utf8(&creds.key)
    );

    let mut headers = vec![
        (
            "Content-Type".to_string(),
            "application/x-www-form-urlencoded; charset=utf-8".to_string(),
        ),
        ("Accept".to_string(), "*/*".to_string()),
        ("Referer".to_string(), format!("{origin}/translator")),
        ("Origin".to_string(), origin),
    ];
    if !cookie_header.trim().is_empty() {
        headers.push(("Cookie".to_string(), cookie_header.trim().to_string()));
    }

    ProviderHttpRequest {
        method: "POST".to_string(),
        url,
        headers,
        body,
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    }
}

pub fn parse_edge_translate_response(body: &str, expected_count: usize) -> EdgeParseOutcome {
    let Ok(doc) = serde_json::from_str::<Value>(body) else {
        return EdgeParseOutcome::Invalid("edge_invalid_json".to_string());
    };
    if let Some(obj) = doc.as_object() {
        if obj.get("statusCode").and_then(Value::as_i64) == Some(205) {
            return EdgeParseOutcome::TokenExpired;
        }
        return EdgeParseOutcome::Invalid("edge_unexpected_object".to_string());
    }
    let Some(arr) = doc.as_array() else {
        return EdgeParseOutcome::Invalid("edge_invalid_root".to_string());
    };
    if arr.len() != expected_count {
        return EdgeParseOutcome::Invalid("edge_count_mismatch".to_string());
    }
    let mut translations = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for entry in arr {
        if detected.is_empty()
            && let Some(lang) = entry
                .pointer("/detectedLanguage/language")
                .and_then(Value::as_str)
        {
            detected = canonicalize_language_code(lang);
        }
        let Some(text) = entry
            .pointer("/translations/0/text")
            .and_then(Value::as_str)
        else {
            return EdgeParseOutcome::Invalid("edge_missing_text".to_string());
        };
        translations.push(text.to_string());
    }
    EdgeParseOutcome::Ok {
        translations,
        detected_lang: detected,
    }
}

// ── 2. Google Free (gtx) & 3. Google Cloud Translation API v2 ────────────────

pub fn build_google_free_request(
    base_url_override: Option<&str>,
    text: &str,
    source_lang: &str,
    target_lang: &str,
    timeout_ms: i32,
) -> ProviderHttpRequest {
    let sl = if source_lang.trim().is_empty() || source_lang.eq_ignore_ascii_case("auto") {
        "auto".to_string()
    } else {
        to_google_lang_code(source_lang)
    };
    let tl = to_google_lang_code(target_lang);
    let base = base_url_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/'))
        .unwrap_or("https://translate.googleapis.com/translate_a/single");

    let url = format!(
        "{base}?client=gtx&sl={}&tl={}&dt=t&q={}",
        percent_encode_utf8(&sl),
        percent_encode_utf8(&tl),
        percent_encode_utf8(text)
    );
    ProviderHttpRequest {
        method: "GET".to_string(),
        url,
        headers: vec![("Accept".to_string(), "application/json".to_string())],
        body: String::new(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    }
}

/// 切分 Google Free `[[T3K_SEG_91827]]` 哨兵分段输出（兼容翻译引擎附带额外空格/全角括号）。
pub fn split_google_sentinel_parts(merged: &str) -> Vec<String> {
    if !merged.contains(GOOGLE_FREE_BATCH_SENTINEL_CORE) {
        return vec![merged.to_string()];
    }
    let mut parts = Vec::new();
    let mut rest = merged;
    while let Some(core_pos) = rest.find(GOOGLE_FREE_BATCH_SENTINEL_CORE) {
        let mut left_cut = core_pos;
        let bytes = rest.as_bytes();
        while left_cut > 0 && matches!(bytes[left_cut - 1], b'[' | b' ' | b'\r' | b'\n') {
            left_cut -= 1;
        }
        parts.push(rest[..left_cut].trim().to_string());

        let mut right_start = core_pos + GOOGLE_FREE_BATCH_SENTINEL_CORE.len();
        while right_start < bytes.len() && matches!(bytes[right_start], b']' | b' ' | b'\r' | b'\n')
        {
            right_start += 1;
        }
        rest = &rest[right_start..];
    }
    parts.push(rest.trim().to_string());
    parts
}

pub fn join_google_sentinel_segments(segments: &[&str]) -> String {
    segments.join(GOOGLE_FREE_BATCH_SENTINEL)
}

pub fn parse_google_translate_response(body: &str) -> Result<(String, String), String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "google_invalid_json".to_string())?;
    let Some(outer) = doc.as_array() else {
        return Err("google_invalid_root".to_string());
    };
    let Some(segs) = outer.first().and_then(Value::as_array) else {
        return Err("google_missing_segments".to_string());
    };
    let mut merged = String::new();
    for seg in segs {
        if let Some(piece) = seg.as_array().and_then(|a| a.first()).and_then(Value::as_str) {
            merged.push_str(piece);
        }
    }
    if merged.is_empty() {
        return Err("google_empty_translation".to_string());
    }
    let detected = outer
        .get(2)
        .and_then(Value::as_str)
        .map(canonicalize_language_code)
        .unwrap_or_default();
    Ok((merged, detected))
}

pub fn build_google_api_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    profile: &TranslationProfile,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let api_key = profile.api_key.trim();
    if api_key.is_empty() {
        return Err((
            "missing_api_key".to_string(),
            "Google Translation API key is required".to_string(),
        ));
    }
    let base = if profile.base_url.trim().is_empty() {
        DEFAULT_GOOGLE_API_BASE_URL
    } else {
        profile.base_url.trim()
    };
    let ep = parse_safe_endpoint_url(base, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    let sep = if ep.normalized_url.contains('?') { '&' } else { '?' };
    let url = format!(
        "{}{}key={}",
        ep.normalized_url,
        sep,
        percent_encode_utf8(api_key)
    );

    let dst = to_google_lang_code(target_lang);
    let mut payload = json!({
        "q": texts,
        "target": dst,
        "format": "text",
    });
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        payload["source"] = json!(to_google_lang_code(source_lang));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url,
        headers: vec![
            (
                "Content-Type".to_string(),
                "application/json; charset=utf-8".to_string(),
            ),
            ("Accept".to_string(), "application/json".to_string()),
        ],
        body: payload.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_google_api_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), (String, String)> {
    let doc: Value = serde_json::from_str(body).map_err(|_| p_err("invalid_response", "google_api_invalid_json"))?;
    if let Some(err_obj) = doc.get("error").and_then(Value::as_object) {
        let code = err_obj.get("code").and_then(Value::as_i64).unwrap_or(500);
        let msg = err_obj.get("message").and_then(Value::as_str).unwrap_or("google_api_error");
        let err_code = match code {
            401 | 403 => "auth_failed",
            429 => "rate_limited",
            400 if msg.to_ascii_lowercase().contains("language") => "unsupported_language",
            _ => "http_error",
        };
        return Err(p_err(err_code, format!("google_api_{code}: {msg}")));
    }
    let arr = doc.pointer("/data/translations").and_then(Value::as_array)
        .ok_or_else(|| p_err("invalid_response", "google_api_missing_translations"))?;
    if arr.len() != expected_count {
        return Err(p_err("invalid_response", "google_api_count_mismatch"));
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for item in arr {
        let txt = item.get("translatedText").and_then(Value::as_str)
            .ok_or_else(|| p_err("invalid_response", "google_api_missing_text"))?;
        if detected.is_empty()
            && let Some(src) = item.get("detectedSourceLanguage").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

// ── 4. DeepL ─────────────────────────────────────────────────────────────────

pub fn build_deepl_request(
    texts: &[String],
    source_lang: &str,
    target_lang: &str,
    custom_base_url: &str,
    api_key: &str,
    timeout_ms: i32,
) -> Result<ProviderHttpRequest, (String, String)> {
    let key = api_key.trim();
    let full_url = crate::policy::normalize_deepl_url(custom_base_url, key).ok_or_else(|| {
        (
            "invalid_endpoint".to_string(),
            "Invalid DeepL endpoint URL".to_string(),
        )
    })?;
    parse_safe_endpoint_url(&full_url, true)
        .map_err(|e| ("invalid_endpoint".to_string(), e))?;
    if key.is_empty() && !is_loopback_http_url(&full_url) {
        return Err((
            "missing_api_key".to_string(),
            "DeepL API key is required".to_string(),
        ));
    }

    let mut payload = json!({
        "text": texts,
        "target_lang": to_deepl_target_lang_code(target_lang),
    });
    if !source_lang.trim().is_empty() && !source_lang.eq_ignore_ascii_case("auto") {
        let src_code = to_deepl_source_lang_code(source_lang);
        if !src_code.is_empty() {
            payload["source_lang"] = json!(src_code);
        }
    }

    let mut headers = vec![(
        "Content-Type".to_string(),
        "application/json; charset=utf-8".to_string(),
    )];
    if !key.is_empty() {
        headers.push(("Authorization".to_string(), format!("DeepL-Auth-Key {key}")));
    }

    Ok(ProviderHttpRequest {
        method: "POST".to_string(),
        url: full_url,
        headers,
        body: payload.to_string(),
        timeout_ms: timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS),
    })
}

pub fn parse_deepl_translate_response(
    body: &str,
    expected_count: usize,
) -> Result<(Vec<String>, String), String> {
    let doc: Value =
        serde_json::from_str(body).map_err(|_| "deepl_invalid_json".to_string())?;
    let Some(arr) = doc.get("translations").and_then(Value::as_array) else {
        return Err("deepl_missing_translations".to_string());
    };
    if arr.len() != expected_count {
        return Err("deepl_count_mismatch".to_string());
    }
    let mut out = Vec::with_capacity(expected_count);
    let mut detected = String::new();
    for item in arr {
        if detected.is_empty()
            && let Some(src) = item.get("detected_source_language").and_then(Value::as_str)
        {
            detected = canonicalize_language_code(src);
        }
        let Some(txt) = item.get("text").and_then(Value::as_str) else {
            return Err("deepl_missing_text".to_string());
        };
        out.push(txt.to_string());
    }
    Ok((out, detected))
}

