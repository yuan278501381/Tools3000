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
        let trimmed = id.trim();
        if let Some(matched) = allowed_ids.iter().find(|a| a.eq_ignore_ascii_case(trimmed)) {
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
    let tid = engine_id.trim();
    let Some(matched) = allowed_ids.iter().find(|a| a.eq_ignore_ascii_case(tid)) else {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
