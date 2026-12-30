//! 英文单词词典纯协议解析与提示词构造（Free Dictionary API + LLM JSON 兜底，支持可配置 `endpoint` 环回 Mock 测试）。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::DEFAULT_DICTIONARY_API_URL;
use crate::llm_client::extract_json_payload;
use crate::providers::percent_encode_utf8;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictMeaning {
    pub part_of_speech: String,
    pub definitions: Vec<String>,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordLookupResult {
    pub success: bool,
    pub is_word: bool,
    pub word: String,
    pub phonetic_us: String,
    pub phonetic_uk: String,
    pub audio_us: String,
    pub audio_uk: String,
    pub meanings: Vec<DictMeaning>,
    pub forms: Vec<String>,
    pub source: String,
    pub error: String,
}

/// 严格判断去首尾空白后是否为单个英文词（长度 2..=36，仅 ASCII 字母及词内连字符/撇号）。
pub fn is_lookup_eligible_word(text: &str) -> bool {
    let trimmed = text.trim();
    let len = trimmed.len();
    if !(2..=36).contains(&len) {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if !bytes[0].is_ascii_alphabetic() || !bytes[len - 1].is_ascii_alphabetic() {
        return false;
    }
    let mut letter_count = 0usize;
    let mut prev = 0u8;
    for &b in bytes {
        if b.is_ascii_alphabetic() {
            letter_count += 1;
        } else if b == b'-' || b == b'\'' {
            if prev == b'-' || prev == b'\'' {
                return false;
            }
        } else {
            return false;
        }
        prev = b;
    }
    letter_count >= 2
}

/// 构造 Free Dictionary API 请求 URL（支持可选 `endpoint` 覆盖供本地环回 mock 测试）。
pub fn build_free_dictionary_url(word: &str, endpoint_override: Option<&str>) -> String {
    let lower = word.trim().to_ascii_lowercase();
    let encoded = percent_encode_utf8(&lower);
    let base = endpoint_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_DICTIONARY_API_URL);
    if base.contains("{word}") {
        base.replace("{word}", &encoded)
    } else {
        format!("{}/{}", base.trim_end_matches('/'), encoded)
    }
}

/// 纯离线解析 Free Dictionary API JSON 响应（`phoneticUs` / `phoneticUk` / `audioUs` / `audioUk` / `meanings`）。
pub fn parse_free_dictionary_api_json(word: &str, body: &str) -> WordLookupResult {
    let mut res = WordLookupResult {
        word: word.trim().to_string(),
        is_word: !word.trim().is_empty(),
        source: "dictionaryapi".to_string(),
        ..Default::default()
    };

    let Ok(doc) = serde_json::from_str::<Value>(body) else {
        res.error = "dictionary_json_parse_failed".to_string();
        return res;
    };
    let Some(entries) = doc.as_array() else {
        res.error = "no_definitions".to_string();
        return res;
    };
    if entries.is_empty() {
        res.error = "no_definitions".to_string();
        return res;
    }

    let mut generic_phonetics: Vec<String> = Vec::new();
    let mut generic_audios: Vec<String> = Vec::new();

    for entry in entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        if let Some(w) = obj.get("word").and_then(Value::as_str).map(str::trim)
            && !w.is_empty()
        {
            res.word = w.to_string();
        }
        if let Some(ph) = obj.get("phonetic").and_then(Value::as_str).map(str::trim)
            && !ph.is_empty()
        {
            generic_phonetics.push(ph.to_string());
        }

        if let Some(phonetics) = obj.get("phonetics").and_then(Value::as_array) {
            for ph_val in phonetics {
                let Some(ph_obj) = ph_val.as_object() else {
                    continue;
                };
                let ph_text = ph_obj
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let ph_audio = ph_obj
                    .get("audio")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let low_audio = ph_audio.to_ascii_lowercase();
                let is_us = low_audio.contains("-us.")
                    || low_audio.contains("_us.")
                    || low_audio.contains("/us/");
                let is_uk = low_audio.contains("-uk.")
                    || low_audio.contains("_uk.")
                    || low_audio.contains("/uk/");
                if is_us {
                    if res.phonetic_us.is_empty() && !ph_text.is_empty() {
                        res.phonetic_us = ph_text.to_string();
                    }
                    if res.audio_us.is_empty() && !ph_audio.is_empty() {
                        res.audio_us = ph_audio.to_string();
                    }
                } else if is_uk {
                    if res.phonetic_uk.is_empty() && !ph_text.is_empty() {
                        res.phonetic_uk = ph_text.to_string();
                    }
                    if res.audio_uk.is_empty() && !ph_audio.is_empty() {
                        res.audio_uk = ph_audio.to_string();
                    }
                } else {
                    if !ph_text.is_empty() {
                        generic_phonetics.push(ph_text.to_string());
                    }
                    if !ph_audio.is_empty() {
                        generic_audios.push(ph_audio.to_string());
                    }
                }
            }
        }

        if let Some(meanings) = obj.get("meanings").and_then(Value::as_array) {
            for m_val in meanings {
                let Some(m_obj) = m_val.as_object() else {
                    continue;
                };
                let pos = m_obj
                    .get("partOfSpeech")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default();
                let Some(defs) = m_obj.get("definitions").and_then(Value::as_array) else {
                    continue;
                };

                let target_idx = if let Some(idx) =
                    res.meanings.iter().position(|m| m.part_of_speech == pos)
                {
                    idx
                } else {
                    if res.meanings.len() >= 6 {
                        continue;
                    }
                    res.meanings.push(DictMeaning {
                        part_of_speech: pos.to_string(),
                        definitions: Vec::new(),
                        examples: Vec::new(),
                    });
                    res.meanings.len() - 1
                };

                let target = &mut res.meanings[target_idx];
                for def_val in defs {
                    let Some(def_obj) = def_val.as_object() else {
                        continue;
                    };
                    if target.definitions.len() < 4
                        && let Some(d) = def_obj
                            .get("definition")
                            .and_then(Value::as_str)
                            .map(str::trim)
                        && !d.is_empty()
                        && !target.definitions.iter().any(|e| e == d)
                    {
                        target.definitions.push(d.to_string());
                    }
                    if target.examples.len() < 4
                        && let Some(ex) = def_obj
                            .get("example")
                            .and_then(Value::as_str)
                            .map(str::trim)
                        && !ex.is_empty()
                        && !target.examples.iter().any(|e| e == ex)
                    {
                        target.examples.push(ex.to_string());
                    }
                }
            }
        }
    }

    res.meanings.retain(|m| !m.definitions.is_empty());

    for ph in generic_phonetics {
        if res.phonetic_us.is_empty() {
            res.phonetic_us = ph;
        } else if res.phonetic_uk.is_empty() && ph != res.phonetic_us {
            res.phonetic_uk = ph;
        }
    }
    for au in generic_audios {
        if res.audio_us.is_empty() {
            res.audio_us = au;
        } else if res.audio_uk.is_empty() && au != res.audio_us {
            res.audio_uk = au;
        }
    }

    res.success = !res.meanings.is_empty();
    if !res.success {
        res.error = "no_definitions".to_string();
    }
    res
}

/// 构造 LLM 词典兜底提示词（仅返回严格 JSON）。
pub fn build_dictionary_ai_fallback_prompt(word: &str) -> String {
    format!(
        "Give a concise English dictionary entry for the word \"{}\". \
         Return ONLY valid JSON: \
         {{\"phoneticUs\":\"/.../\",\"phoneticUk\":\"/.../\",\"forms\":[\"...\"],\
         \"meanings\":[{{\"partOfSpeech\":\"noun\",\"definitions\":[\"...\"],\"examples\":[\"...\"]}}]}}. \
         At most 3 meanings and 2 definitions each. No explanations or markdown fences.",
        word.trim()
    )
}

/// 解析 LLM 词典兜底 JSON 响应。
pub fn parse_dictionary_ai_fallback_json(word: &str, model_content: &str) -> WordLookupResult {
    let mut res = WordLookupResult {
        is_word: true,
        word: word.trim().to_string(),
        source: "ai_fallback".to_string(),
        ..Default::default()
    };

    let json_str = extract_json_payload(model_content);
    if json_str.trim().is_empty() {
        res.error = "ai_empty_dict_json".to_string();
        return res;
    }
    let Ok(doc) = serde_json::from_str::<Value>(&json_str) else {
        res.error = "ai_dict_parse_failed".to_string();
        return res;
    };
    let Some(obj) = doc.as_object() else {
        res.error = "ai_invalid_dict_json".to_string();
        return res;
    };

    if let Some(us) = obj.get("phoneticUs").and_then(Value::as_str).map(str::trim) {
        res.phonetic_us = us.to_string();
    }
    if let Some(uk) = obj.get("phoneticUk").and_then(Value::as_str).map(str::trim) {
        res.phonetic_uk = uk.to_string();
    }
    if let Some(forms) = obj.get("forms").and_then(Value::as_array) {
        for f in forms {
            if res.forms.len() >= 8 {
                break;
            }
            if let Some(s) = f.as_str().map(str::trim)
                && !s.is_empty()
            {
                res.forms.push(s.to_string());
            }
        }
    }
    if let Some(meanings) = obj.get("meanings").and_then(Value::as_array) {
        for m in meanings {
            if res.meanings.len() >= 6 {
                break;
            }
            let Some(m_obj) = m.as_object() else {
                continue;
            };
            let pos = m_obj
                .get("partOfSpeech")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            let mut defs = Vec::new();
            if let Some(arr) = m_obj.get("definitions").and_then(Value::as_array) {
                for d in arr {
                    if defs.len() >= 4 {
                        break;
                    }
                    if let Some(s) = d.as_str().map(str::trim)
                        && !s.is_empty()
                    {
                        defs.push(s.to_string());
                    }
                }
            }
            let mut examples = Vec::new();
            if let Some(arr) = m_obj.get("examples").and_then(Value::as_array) {
                for e in arr {
                    if examples.len() >= 4 {
                        break;
                    }
                    if let Some(s) = e.as_str().map(str::trim)
                        && !s.is_empty()
                    {
                        examples.push(s.to_string());
                    }
                }
            }
            if !defs.is_empty() {
                res.meanings.push(DictMeaning {
                    part_of_speech: pos,
                    definitions: defs,
                    examples,
                });
            }
        }
    }

    res.success = !res.meanings.is_empty();
    if !res.success {
        res.error = "ai_no_meanings".to_string();
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_eligibility_and_free_dictionary_parsing() {
        assert!(is_lookup_eligible_word("  serendipity "));
        assert!(is_lookup_eligible_word("well-known"));
        assert!(is_lookup_eligible_word("don't"));
        assert!(!is_lookup_eligible_word("a"));
        assert!(!is_lookup_eligible_word("hello world"));
        assert!(!is_lookup_eligible_word("中文"));

        let body = r#"[
          {
            "word": "hello",
            "phonetic": "/həˈloʊ/",
            "phonetics": [
              {"text": "/həˈloʊ/", "audio": "https://api.dictionaryapi.dev/media/pronunciations/en/hello-us.mp3"},
              {"text": "/həˈləʊ/", "audio": "https://api.dictionaryapi.dev/media/pronunciations/en/hello-uk.mp3"}
            ],
            "meanings": [
              {
                "partOfSpeech": "exclamation",
                "definitions": [
                  {"definition": "Used as a greeting.", "example": "Hello there!"}
                ]
              }
            ]
          }
        ]"#;
        let parsed = parse_free_dictionary_api_json("hello", body);
        assert!(parsed.success);
        assert_eq!(parsed.phonetic_us, "/həˈloʊ/");
        assert_eq!(parsed.phonetic_uk, "/həˈləʊ/");
        assert!(parsed.audio_us.contains("-us.mp3"));
        assert!(parsed.audio_uk.contains("-uk.mp3"));
        assert_eq!(parsed.meanings.len(), 1);
        assert_eq!(parsed.meanings[0].part_of_speech, "exclamation");
        assert_eq!(parsed.meanings[0].examples, vec!["Hello there!"]);
    }
}
