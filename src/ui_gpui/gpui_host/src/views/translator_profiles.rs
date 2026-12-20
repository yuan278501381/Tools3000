// ─────────────────────────────────────────────────────────────────────────────
// translator_profiles.rs — 翻译多服务槽位解析与多引擎并行对照校验逻辑
// ─────────────────────────────────────────────────────────────────────────────

use serde_json::Value;

use crate::i18n;

pub(super) const MIN_COMPARE_ENGINES: usize = 1;
pub(super) const MAX_COMPARE_ENGINES: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(super) struct CompareEngineSpec {
    pub(super) id: &'static str,
    pub(super) label_zh: &'static str,
    pub(super) label_en: &'static str,
    pub(super) needs_key: bool,
}

pub(super) const COMPARE_ENGINES: &[CompareEngineSpec] = &[
    CompareEngineSpec { id: "index_translate", label_zh: "Index-Translate", label_en: "Index-Translate", needs_key: false },
    CompareEngineSpec { id: "edge_free", label_zh: "Edge", label_en: "Edge", needs_key: false },
    CompareEngineSpec { id: "google_free", label_zh: "Google", label_en: "Google", needs_key: false },
    CompareEngineSpec { id: "deepl", label_zh: "DeepL", label_en: "DeepL", needs_key: true },
    CompareEngineSpec { id: "openai_compatible", label_zh: "AI 大模型", label_en: "AI LLM", needs_key: true },
    CompareEngineSpec { id: "claude", label_zh: "Claude", label_en: "Claude", needs_key: true },
];

pub(super) fn default_compare_engines() -> Vec<String> {
    vec![
        "index_translate".to_string(),
        "edge_free".to_string(),
        "google_free".to_string(),
    ]
}

/// 解析后端 `profiles` 数组中已启用的 `(profile.id, display_name)` 槽位列表
pub(super) fn parse_enabled_profiles(val: &Value) -> Vec<(String, String)> {
    let Some(profs) = val.get("profiles").and_then(Value::as_array) else {
        return Vec::new();
    };
    profs
        .iter()
        .filter_map(|p| {
            let obj = p.as_object()?;
            if !obj.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                return None;
            }
            let id = obj.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            let disp = obj
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| id.clone());
            Some((id, disp))
        })
        .collect()
}

pub(super) fn engine_display_name(provider_id: &str, fallback_name: &str) -> String {
    for spec in COMPARE_ENGINES {
        if spec.id.eq_ignore_ascii_case(provider_id) {
            return i18n::t_or_str("", spec.label_zh, spec.label_en);
        }
    }
    if !fallback_name.trim().is_empty() {
        fallback_name.trim().to_string()
    } else {
        provider_id.to_string()
    }
}

pub(super) fn engine_needs_key(provider_id: &str) -> bool {
    COMPARE_ENGINES
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(provider_id))
        .map(|s| s.needs_key)
        .unwrap_or(false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineToggleGuard {
    MinOneRequired,
    MaxFourReached,
    UnknownEngine,
}

fn match_allowed_engine_id<'a>(raw_id: &str, allowed_ids: &'a [String]) -> Option<&'a String> {
    let trimmed = raw_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(exact) = allowed_ids.iter().find(|a| a.eq_ignore_ascii_case(trimmed)) {
        return Some(exact);
    }
    let low = trimmed.to_ascii_lowercase();
    let mapped_builtin = match low.as_str() {
        "index_translate" | "bilibili" => Some("builtin_index_translate"),
        "edge" | "edge_free" | "free_edge" | "microsoft_edge" => Some("builtin_edge_free"),
        "google" | "google_free" | "free_google" => Some("builtin_google_free"),
        "openai" | "openai_compatible" => Some("openai_legacy"),
        "deepl" => Some("deepl_legacy"),
        "claude" => Some("claude_legacy"),
        _ => None,
    };
    if let Some(alias) = mapped_builtin {
        if let Some(found) = allowed_ids.iter().find(|a| a.eq_ignore_ascii_case(alias)) {
            return Some(found);
        }
    }
    None
}

/// 按允许的引擎/槽位 ID 集合规范化并保序去重（上限 4 家；allowed_ids 为空时回退固定 COMPARE_ENGINES）
pub fn normalize_compare_engines_with_allowed(
    raw: &[String],
    allowed_ids: &[String],
) -> Vec<String> {
    if allowed_ids.is_empty() {
        return normalize_compare_engines(raw);
    }
    let mut out = Vec::new();
    for id in raw {
        if let Some(matched) = match_allowed_engine_id(id, allowed_ids) {
            if !out.iter().any(|x: &String| x == matched) && out.len() < MAX_COMPARE_ENGINES {
                out.push(matched.clone());
            }
        }
    }
    if out.is_empty() {
        allowed_ids.iter().take(3.min(MAX_COMPARE_ENGINES)).cloned().collect()
    } else {
        out
    }
}

/// 切换单个对比引擎或已配置 profile.id 勾选态（严格 1..=4 家）
pub fn toggle_compare_engine_with_allowed(
    current: &[String],
    engine_id: &str,
    allowed_ids: &[String],
) -> Result<Vec<String>, EngineToggleGuard> {
    if allowed_ids.is_empty() {
        return toggle_compare_engine(current, engine_id);
    }
    let Some(matched) = match_allowed_engine_id(engine_id, allowed_ids) else {
        return Err(EngineToggleGuard::UnknownEngine);
    };
    let mut next = normalize_compare_engines_with_allowed(current, allowed_ids);
    if let Some(pos) = next.iter().position(|id| id == matched) {
        if next.len() <= MIN_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MinOneRequired);
        }
        next.remove(pos);
        Ok(next)
    } else {
        if next.len() >= MAX_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MaxFourReached);
        }
        next.push(matched.clone());
        Ok(next)
    }
}

/// 规范化并保序去重多引擎列表（过滤未知引擎，保底 1..=4 家）
pub fn normalize_compare_engines(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in raw {
        let low = id.trim().to_ascii_lowercase();
        let mapped = match low.as_str() {
            "openai" => "openai_compatible",
            "edge" | "free_edge" | "microsoft_edge" => "edge_free",
            "google" | "free_google" => "google_free",
            "bilibili" => "index_translate",
            other => other,
        };
        if let Some(spec) = COMPARE_ENGINES.iter().find(|s| s.id == mapped) {
            if !out.iter().any(|x: &String| x == spec.id) && out.len() < MAX_COMPARE_ENGINES {
                out.push(spec.id.to_string());
            }
        }
    }
    if out.is_empty() {
        default_compare_engines()
    } else {
        out
    }
}

/// 切换单个对比引擎勾选态：严格保证 1..=4 家并去重保序
pub fn toggle_compare_engine(
    current: &[String],
    engine_id: &str,
) -> Result<Vec<String>, EngineToggleGuard> {
    let Some(spec) = COMPARE_ENGINES
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(engine_id.trim()))
    else {
        return Err(EngineToggleGuard::UnknownEngine);
    };
    let mut next = normalize_compare_engines(current);
    if let Some(pos) = next.iter().position(|id| id == spec.id) {
        if next.len() <= MIN_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MinOneRequired);
        }
        next.remove(pos);
        Ok(next)
    } else {
        if next.len() >= MAX_COMPARE_ENGINES {
            return Err(EngineToggleGuard::MaxFourReached);
        }
        next.push(spec.id.to_string());
        Ok(next)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineTranslationItem {
    pub provider_id: String,
    pub display_name: String,
    pub success: bool,
    pub text: String,
    pub elapsed_ms: u64,
    pub error: String,
}

pub fn parse_multi_translate_response(
    val: &Value,
) -> (bool, String, String, Vec<EngineTranslationItem>) {
    let success = val.get("success").and_then(Value::as_bool).unwrap_or(false);
    let detected = val
        .get("detectedSourceLang")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let effective = val
        .get("effectiveTargetLang")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let results = val
        .get("results")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|r| {
                    let provider_id = r
                        .get("providerId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let display_name = r
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let ok = r.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let text = r
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let elapsed_ms = r.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
                    let error = r
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    EngineTranslationItem {
                        provider_id,
                        display_name,
                        success: ok,
                        text,
                        elapsed_ms,
                        error,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    (success, detected, effective, results)
}

/// 逐引擎异步回流合并：将单路响应归一化回指定槽位 ID，按用户选中的引擎顺序稳定排序，防并发乱序跳动
pub(super) fn merge_single_engine_result(
    engine_results: &mut Vec<EngineTranslationItem>,
    selected_order: &[String],
    engine_id: &str,
    resolved_display_name: String,
    resp: &Value,
    mut parsed_results: Vec<EngineTranslationItem>,
) -> bool {
    let mut item = if !parsed_results.is_empty() {
        parsed_results.remove(0)
    } else {
        EngineTranslationItem {
            provider_id: engine_id.to_string(),
            display_name: resolved_display_name.clone(),
            success: false,
            text: String::new(),
            elapsed_ms: 0,
            error: resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("request_failed")
                .to_string(),
        }
    };
    item.provider_id = engine_id.to_string();
    item.display_name = if !resolved_display_name.trim().is_empty() {
        resolved_display_name
    } else {
        engine_display_name(engine_id, &item.display_name)
    };
    let got_success = item.success;
    engine_results.retain(|r| !r.provider_id.eq_ignore_ascii_case(engine_id));
    engine_results.push(item);
    engine_results.sort_by_key(|r| {
        selected_order
            .iter()
            .position(|id| id.eq_ignore_ascii_case(&r.provider_id))
            .unwrap_or(usize::MAX)
    });
    got_success
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compare_engine_toggle_enforces_min_1_max_4_and_deduplication() {
        let base = vec![
            "index_translate".to_string(),
            "edge_free".to_string(),
            "google_free".to_string(),
        ];
        // 添加第 4 家成功
        let four = toggle_compare_engine(&base, "claude").expect("4th engine allowed");
        assert_eq!(four.len(), 4);
        assert!(four.contains(&"claude".to_string()));

        // 再加第 5 家触发上限拦截
        assert_eq!(
            toggle_compare_engine(&four, "deepl"),
            Err(EngineToggleGuard::MaxFourReached)
        );

        // 依次取消到仅剩 1 家
        let three = toggle_compare_engine(&four, "claude").unwrap();
        let two = toggle_compare_engine(&three, "google_free").unwrap();
        let one = toggle_compare_engine(&two, "edge_free").unwrap();
        assert_eq!(one, vec!["index_translate".to_string()]);

        // 仅剩 1 家时禁止取消
        assert_eq!(
            toggle_compare_engine(&one, "index_translate"),
            Err(EngineToggleGuard::MinOneRequired)
        );

        // 去重与别名规范化
        let norm = normalize_compare_engines(&[
            "openai".to_string(),
            "openai_compatible".to_string(),
            "edge".to_string(),
            "unknown_x".to_string(),
        ]);
        assert_eq!(
            norm,
            vec!["openai_compatible".to_string(), "edge_free".to_string()]
        );

        // 自定义已配置 profile.id 多引擎对照（1..=4 上下限）
        let allowed = vec![
            "siliconflow".to_string(),
            "baidu".to_string(),
            "tencent_tmt".to_string(),
            "volc_translate".to_string(),
            "azure_translator".to_string(),
        ];
        let p_norm = normalize_compare_engines_with_allowed(
            &["siliconflow".to_string(), "baidu".to_string(), "ghost".to_string()],
            &allowed,
        );
        assert_eq!(p_norm, vec!["siliconflow".to_string(), "baidu".to_string()]);
        let p3 = toggle_compare_engine_with_allowed(&p_norm, "tencent_tmt", &allowed).unwrap();
        let p4 = toggle_compare_engine_with_allowed(&p3, "volc_translate", &allowed).unwrap();
        assert_eq!(
            toggle_compare_engine_with_allowed(&p4, "azure_translator", &allowed),
            Err(EngineToggleGuard::MaxFourReached)
        );
    }

    #[test]
    fn issue_382_single_enabled_builtin_slot_never_revives_disabled_edge_or_google() {
        let allowed = vec!["builtin_index_translate".to_string()];
        // 直接传槽位 ID
        assert_eq!(
            normalize_compare_engines_with_allowed(
                &["builtin_index_translate".to_string()],
                &allowed
            ),
            vec!["builtin_index_translate".to_string()]
        );
        // 旧配置遗留别名也必须精确映射至唯一启用的 builtin_index_translate，绝不复活 edge/google
        assert_eq!(
            normalize_compare_engines_with_allowed(
                &[
                    "index_translate".to_string(),
                    "edge_free".to_string(),
                    "google_free".to_string(),
                ],
                &allowed
            ),
            vec!["builtin_index_translate".to_string()]
        );
    }

    #[test]
    fn issue_382_async_per_engine_merge_preserves_order_when_fast_engine_finishes_second_slot_first() {
        let selected = vec![
            "builtin_edge_free".to_string(),
            "builtin_index_translate".to_string(),
        ];
        let mut results = Vec::new();
        // 第二家先完成（快引擎立刻上屏）
        let resp_fast = json!({
            "success": true,
            "results": [{
                "providerId": "index_translate",
                "displayName": "Index-Translate",
                "success": true,
                "text": "快引擎先出字",
                "elapsedMs": 120,
                "error": ""
            }]
        });
        let (_, _, _, parsed_fast) = parse_multi_translate_response(&resp_fast);
        assert!(merge_single_engine_result(
            &mut results,
            &selected,
            "builtin_index_translate",
            "Index-Translate".to_string(),
            &resp_fast,
            parsed_fast,
        ));
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "builtin_index_translate");

        // 第一家后完成（失败也不覆盖快引擎，且按选定顺序排到第 0 位）
        let resp_slow_err = json!({
            "success": false,
            "error": "HTTP 403",
            "results": []
        });
        let (_, _, _, parsed_err) = parse_multi_translate_response(&resp_slow_err);
        assert!(!merge_single_engine_result(
            &mut results,
            &selected,
            "builtin_edge_free",
            "Edge".to_string(),
            &resp_slow_err,
            parsed_err,
        ));
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].provider_id, "builtin_edge_free");
        assert!(!results[0].success);
        assert_eq!(results[1].provider_id, "builtin_index_translate");
        assert!(results[1].success);
    }
}
