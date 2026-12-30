//! 置顶启动项与 SafePath 存活标注、排除规则规整、安全数学/单位换算与 Everything 1.4 外部桥接纯策略。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_system::safe_path::{
    PathMediaClass, ProbeStatus, classify_path_media, is_network_or_remote_media,
};

use crate::catalog::{SearchSafePathProber, normalize_target_dedup_key};
use crate::constants::{
    DEFAULT_HOME_SECTION_ORDER, MAX_EXCLUDE_ITEMS, MAX_EXCLUDE_UTF8_BYTES,
    MAX_EXCLUDED_FILE_PATTERN_BYTES, MAX_EXCLUDED_FILE_PATTERNS, MAX_FORMAT_ITEMS,
    MAX_FORMAT_UTF8_BYTES, MAX_PINNED_ARGS_BYTES, MAX_PINNED_CATEGORIES,
    MAX_PINNED_CATEGORY_NAME_BYTES, MAX_PINNED_KEYWORD_BYTES, MAX_PINNED_KEYWORDS_PER_ITEM,
    MAX_PINNED_LAUNCH_ITEMS, MAX_PINNED_TITLE_BYTES,
};

// ── 4. 置顶启动项与 SafePath 存活标注 ───────────────────────────────────────

/// 归一化快捷启动页 3 大区块顺序。
pub fn normalize_home_section_order(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr) = raw.as_array() {
        for item in arr {
            if let Some(s) = item.as_str() {
                let id = s.trim();
                if DEFAULT_HOME_SECTION_ORDER.contains(&id) && seen.insert(id.to_string()) {
                    out.push(id.to_string());
                }
            }
        }
    }
    for &def in &DEFAULT_HOME_SECTION_ORDER {
        if seen.insert(def.to_string()) {
            out.push(def.to_string());
        }
    }
    out
}

fn infer_pinned_kind(target: &str, is_dir: bool) -> &'static str {
    let low = target.trim().to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        "bookmark"
    } else if low.starts_with("cmd://") || low.starts_with("ws://") {
        "command"
    } else if low.starts_with("shell:appsfolder") {
        "app"
    } else if is_dir {
        "folder"
    } else if low.ends_with(".lnk") || low.ends_with(".url") || low.ends_with(".appref-ms") {
        "shortcut"
    } else if low.ends_with(".exe")
        || low.ends_with(".bat")
        || low.ends_with(".cmd")
        || low.ends_with(".msc")
    {
        "app"
    } else {
        "file"
    }
}

fn derive_default_title(target: &str) -> String {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("http://")
        || low.starts_with("https://")
        || low.starts_with("cmd://")
        || low.starts_with("ws://")
        || low.starts_with("shell:")
    {
        return trimmed.chars().take(MAX_PINNED_TITLE_BYTES).collect();
    }
    let mut norm = trimmed.to_string();
    while norm.len() > 3 && (norm.ends_with('\\') || norm.ends_with('/')) {
        norm.pop();
    }
    let mut leaf = norm
        .rsplit_once(['\\', '/'])
        .map_or(norm.as_str(), |(_, f)| f)
        .to_string();
    let leaf_low = leaf.to_ascii_lowercase();
    for ext in [".lnk", ".exe", ".url", ".appref-ms"] {
        if leaf.len() > ext.len() && leaf_low.ends_with(ext) {
            leaf.truncate(leaf.len() - ext.len());
            break;
        }
    }
    if leaf.is_empty() { norm } else { leaf }
}

fn sanitize_keyword_list(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_text = |text: &str| {
        for part in text.split([',', ';', '\n', '\r']) {
            if out.len() >= MAX_PINNED_KEYWORDS_PER_ITEM {
                break;
            }
            let tok = part.trim();
            if tok.is_empty() || tok.len() > MAX_PINNED_KEYWORD_BYTES {
                continue;
            }
            if seen.insert(tok.to_ascii_lowercase()) {
                out.push(tok.to_string());
            }
        }
    };
    if let Some(arr) = raw.as_array() {
        for entry in arr {
            if let Some(s) = entry.as_str() {
                push_text(s);
            }
        }
    } else if let Some(s) = raw.as_str() {
        push_text(s);
    }
    out
}

/// 规整并去重 `/search/pinnedCategories` 自定义分类数组（上限 24 个）。
pub fn sanitize_pinned_categories_json(raw: &Value) -> Value {
    let Some(arr) = raw.as_array() else {
        return Value::Array(Vec::new());
    };
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_names = HashSet::new();
    let mut seq = 1usize;
    for entry in arr {
        if out.len() >= MAX_PINNED_CATEGORIES {
            break;
        }
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let mut name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if name.is_empty() {
            continue;
        }
        if name.len() > MAX_PINNED_CATEGORY_NAME_BYTES {
            name = name.chars().take(MAX_PINNED_CATEGORY_NAME_BYTES).collect();
        }
        if !seen_names.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let mut id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if id.is_empty() || !seen_ids.insert(id.clone()) {
            loop {
                id = format!("pcat_{seq}");
                seq += 1;
                if seen_ids.insert(id.clone()) {
                    break;
                }
            }
        }
        let color = obj
            .get("color")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or_default()
            .to_string();
        out.push(json!({ "id": id, "name": name, "color": color }));
    }
    Value::Array(out)
}

/// 规整并去重 `/search/pinnedItems` 数组（上限 200 条）。
pub fn sanitize_pinned_items_json(raw: &Value) -> Value {
    let Some(arr) = raw.as_array() else {
        return Value::Array(Vec::new());
    };
    let mut out = Vec::new();
    let mut seen_targets = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut seq = 1usize;

    for item in arr {
        if out.len() >= MAX_PINNED_LAUNCH_ITEMS {
            break;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let target = obj
            .get("target")
            .or_else(|| obj.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if target.is_empty() {
            continue;
        }
        let key = normalize_target_dedup_key(target);
        if key.is_empty() || !seen_targets.insert(key) {
            continue;
        }
        let is_dir = obj
            .get("isDirectory")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let raw_kind = obj
            .get("kind")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let kind = if matches!(
            raw_kind.as_str(),
            "app" | "shortcut" | "file" | "folder" | "bookmark" | "command"
        ) {
            raw_kind
        } else {
            infer_pinned_kind(target, is_dir).to_string()
        };
        let effective_dir = is_dir || kind == "folder";

        let mut title = obj
            .get("title")
            .or_else(|| obj.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if title.is_empty() {
            title = derive_default_title(target);
        }
        if title.len() > MAX_PINNED_TITLE_BYTES {
            title = title.chars().take(MAX_PINNED_TITLE_BYTES).collect();
        }
        let mut args = obj
            .get("args")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if args.len() > MAX_PINNED_ARGS_BYTES {
            args = args.chars().take(MAX_PINNED_ARGS_BYTES).collect();
        }
        let keywords = obj
            .get("keywords")
            .or_else(|| obj.get("keyword"))
            .map(sanitize_keyword_list)
            .unwrap_or_default();

        let mut id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if id.is_empty() || !seen_ids.insert(id.clone()) {
            loop {
                id = format!("pitem_{seq}");
                seq += 1;
                if seen_ids.insert(id.clone()) {
                    break;
                }
            }
        }
        out.push(json!({
            "id": id,
            "kind": kind,
            "title": title,
            "target": target,
            "args": args,
            "keywords": keywords,
            "showOnHome": obj.get("showOnHome").and_then(Value::as_bool).unwrap_or(true),
            "isDirectory": effective_dir,
            "categoryId": obj.get("categoryId").and_then(Value::as_str).unwrap_or_default(),
            "launchCount": obj.get("launchCount").and_then(Value::as_u64).unwrap_or(0),
            "lastLaunchedAt": obj.get("lastLaunchedAt").and_then(Value::as_u64).unwrap_or(0),
        }));
    }
    Value::Array(out)
}

/// 为固定项附加路径存活标注（100% 经 `t3k_system::safe_path` 探测，云占位/网络离线安全标注绝不水化或阻塞）。
pub fn annotate_pinned_items_missing_status_safe(
    mut items: Value,
    prober: &dyn SearchSafePathProber,
) -> Value {
    let Some(arr) = items.as_array_mut() else {
        return Value::Array(Vec::new());
    };
    for item in arr {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let target = obj
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let low = target.to_ascii_lowercase();
        let is_uri = low.starts_with("http://")
            || low.starts_with("https://")
            || low.starts_with("cmd://")
            || low.starts_with("ws://")
            || low.starts_with("shell:");
        let mut missing = false;
        let mut cloud_placeholder = false;
        if !target.is_empty() && !is_uri {
            let media = classify_path_media(target);
            // 网络共享/映射盘不盲目探测，防离线挂死
            if !is_network_or_remote_media(media) && media != PathMediaClass::CdRom {
                let probe = prober.probe(target, true);
                match probe.status {
                    ProbeStatus::NotFound => missing = true,
                    ProbeStatus::CloudPlaceholderBlocked => cloud_placeholder = true,
                    _ => {}
                }
            }
        }
        obj.insert("missing".to_string(), Value::Bool(missing));
        if cloud_placeholder {
            obj.insert("cloudPlaceholder".to_string(), Value::Bool(true));
        }
    }
    items
}

/// 精确匹配本地启动项自定义关键词并生成置顶直达命中 (#215)。
pub fn match_pinned_items_for_exact_keyword(pinned_items: &Value, raw_query: &str) -> Vec<Value> {
    let Some(arr) = pinned_items.as_array() else {
        return Vec::new();
    };
    let q_low = raw_query.trim().to_ascii_lowercase();
    if q_low.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(kws) = obj.get("keywords").and_then(Value::as_array) else {
            continue;
        };
        let matched_kw = kws
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|kw| !kw.is_empty() && kw.to_ascii_lowercase() == q_low);
        let Some(kw) = matched_kw else {
            continue;
        };
        let target = obj
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if target.is_empty() {
            continue;
        }
        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("app");
        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let is_dir = obj
            .get("isDirectory")
            .and_then(Value::as_bool)
            .unwrap_or(kind == "folder");
        let result_type = if kind == "folder" { "file" } else { kind };
        matches.push(json!({
            "name": if title.is_empty() { derive_default_title(target) } else { title.to_string() },
            "path": target,
            "isDirectory": is_dir,
            "resultType": result_type,
            "score": 1_000_000.0,
            "launcherScore": 1_000_000,
            "topHitPinned": true,
            "pinnedKeywordMatch": true,
            "matchedKeyword": kw,
            "pinnedItemId": obj.get("id").and_then(Value::as_str).unwrap_or_default(),
        }));
    }
    matches
}

/// 将精确命中的置顶启动项前置并按规范化路径去重。
pub fn prepend_pinned_keyword_matches(exact_matches: &[Value], existing: &[Value]) -> Vec<Value> {
    if exact_matches.is_empty() {
        return existing.to_vec();
    }
    let mut out = Vec::with_capacity(exact_matches.len() + existing.len());
    let mut seen = HashSet::new();
    for m in exact_matches {
        if let Some(p) = m.get("path").and_then(Value::as_str) {
            let key = normalize_target_dedup_key(p);
            if !key.is_empty() {
                seen.insert(key);
            }
        }
        out.push(m.clone());
    }
    for item in existing {
        if let Some(p) = item.get("path").and_then(Value::as_str) {
            let key = normalize_target_dedup_key(p);
            if !key.is_empty() && seen.contains(&key) {
                continue;
            }
        }
        out.push(item.clone());
    }
    out
}

// ── 5. 排除规则规整 ──────────────────────────────────────────────────────────

pub fn normalize_format_list_json(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |tok: &str| {
        let clean = tok.trim().trim_start_matches('.').trim().to_ascii_lowercase();
        if !clean.is_empty()
            && clean.len() <= MAX_FORMAT_UTF8_BYTES
            && out.len() < MAX_FORMAT_ITEMS
            && seen.insert(clean.clone())
        {
            out.push(clean);
        }
    };
    if let Some(arr) = raw.as_array() {
        for v in arr {
            if let Some(s) = v.as_str() {
                push(s);
            }
        }
    } else if let Some(s) = raw.as_str() {
        for part in s.split([',', ';']) {
            push(part);
        }
    }
    out
}

pub fn normalize_excluded_path_list_json(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |tok: &str| {
        let mut s = tok.trim();
        if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
            s = &s[1..s.len() - 1];
        }
        if s.is_empty() || s.len() > MAX_EXCLUDE_UTF8_BYTES {
            return;
        }
        let mut cleaned = s.replace('/', "\\");
        while cleaned.len() > 3 && cleaned.ends_with('\\') {
            cleaned.pop();
        }
        if !cleaned.is_empty()
            && out.len() < MAX_EXCLUDE_ITEMS
            && seen.insert(cleaned.to_ascii_lowercase())
        {
            out.push(cleaned);
        }
    };
    if let Some(arr) = raw.as_array() {
        for v in arr {
            if let Some(s) = v.as_str() {
                push(s);
            }
        }
    } else if let Some(s) = raw.as_str() {
        for part in s.split([';', '\r', '\n']) {
            push(part);
        }
    }
    out
}

pub fn normalize_single_excluded_file_pattern(token: &str) -> String {
    let mut s = token.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if s.is_empty() || s.len() > MAX_EXCLUDED_FILE_PATTERN_BYTES || s.contains(['/', '\\']) {
        return String::new();
    }
    if s.len() > 5 && s[..5].eq_ignore_ascii_case("file:") {
        s = s[5..].trim();
    }
    if s.is_empty() {
        return String::new();
    }
    let has_wild = s.contains(['*', '?']);
    if !has_wild {
        match s.find('.') {
            None => return format!("*.{}", s.to_ascii_lowercase()),
            Some(0) if s.len() > 1 && !s[1..].contains('.') => {
                let tail = s[1..].to_ascii_lowercase();
                if tail.len() <= 8
                    && tail.bytes().all(|b| b.is_ascii_alphanumeric())
                    && tail != "gitignore"
                    && tail != "env"
                {
                    return format!("*.{tail}");
                }
            }
            _ => {}
        }
        return s.to_string();
    }
    if let Some(rest) = s.strip_prefix("*.")
        && !rest.contains(['*', '?'])
    {
        return format!("*.{}", rest.to_ascii_lowercase());
    }
    s.to_string()
}

pub fn normalize_excluded_file_pattern_list_json(raw: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut split_push = |text: &str| {
        for tok in text.split([',', ';', '\r', '\n', ' ', '\t']) {
            let norm = normalize_single_excluded_file_pattern(tok);
            if !norm.is_empty()
                && out.len() < MAX_EXCLUDED_FILE_PATTERNS
                && seen.insert(norm.to_ascii_lowercase())
            {
                out.push(norm);
            }
        }
    };
    if let Some(arr) = raw.as_array() {
        for v in arr {
            if let Some(s) = v.as_str() {
                split_push(s);
            }
        }
    } else if let Some(s) = raw.as_str() {
        split_push(s);
    }
    out
}

// ── 6. 轻量安全数学表达式与单位换算 ──────────────────────────────────────────

/// 实时计算/单位换算结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantCalcResult {
    pub expression: String,
    pub display_value: String,
    pub numeric_value: f64,
    pub unit: String,
}

/// 进程内零依赖安全数学表达式与常见单位换算求值器（例如 `2*(3+4)`、`1024mb to gb`、`100c to f`）。
pub fn evaluate_instant_math_or_unit(raw_query: &str) -> Option<InstantCalcResult> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }
    if let Some(unit_res) = try_evaluate_unit_conversion(trimmed) {
        return Some(unit_res);
    }
    let expr = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
    // 纯数字不触发计算器，必须包含至少一个运算符
    if !expr.bytes().any(|b| matches!(b, b'+' | b'-' | b'*' | b'/' | b'^')) {
        return None;
    }
    let val = eval_arithmetic_expr(expr)?;
    if !val.is_finite() {
        return None;
    }
    Some(InstantCalcResult {
        expression: expr.to_string(),
        display_value: format_clean_number(val),
        numeric_value: val,
        unit: String::new(),
    })
}

fn format_clean_number(v: f64) -> String {
    if (v.fract()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn try_evaluate_unit_conversion(raw: &str) -> Option<InstantCalcResult> {
    let lower = raw.to_ascii_lowercase();
    let (left, right) = lower
        .split_once(" to ")
        .or_else(|| lower.split_once(" in "))?;
    let left = left.trim();
    let to_unit = right.trim();
    if left.is_empty() || to_unit.is_empty() {
        return None;
    }
    let num_end = left
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != '+')?;
    let value: f64 = left[..num_end].trim().parse().ok()?;
    let from_unit = left[num_end..].trim();
    if !value.is_finite() || from_unit.is_empty() {
        return None;
    }

    // 温度换算
    let converted = match (from_unit, to_unit) {
        ("c" | "celsius", "f" | "fahrenheit") => Some(value * 9.0 / 5.0 + 32.0),
        ("f" | "fahrenheit", "c" | "celsius") => Some((value - 32.0) * 5.0 / 9.0),
        ("c" | "celsius", "k" | "kelvin") => Some(value + 273.15),
        ("k" | "kelvin", "c" | "celsius") => Some(value - 273.15),
        _ => None,
    }
    .or_else(|| {
        // 长度（米为基准）
        let len_factor = |u: &str| -> Option<f64> {
            match u {
                "mm" => Some(0.001),
                "cm" => Some(0.01),
                "m" => Some(1.0),
                "km" => Some(1000.0),
                "in" | "inch" => Some(0.0254),
                "ft" | "feet" => Some(0.3048),
                "mi" | "mile" => Some(1609.344),
                _ => None,
            }
        };
        Some(value * len_factor(from_unit)? / len_factor(to_unit)?)
    })
    .or_else(|| {
        // 存储（字节为基准，1024 进制）
        let bytes_factor = |u: &str| -> Option<f64> {
            match u {
                "b" | "byte" | "bytes" => Some(1.0),
                "kb" | "kib" => Some(1024.0),
                "mb" | "mib" => Some(1024.0 * 1024.0),
                "gb" | "gib" => Some(1024.0 * 1024.0 * 1024.0),
                "tb" | "tib" => Some(1024.0 * 1024.0 * 1024.0 * 1024.0),
                _ => None,
            }
        };
        Some(value * bytes_factor(from_unit)? / bytes_factor(to_unit)?)
    })
    .or_else(|| {
        // 质量（克为基准）
        let mass_factor = |u: &str| -> Option<f64> {
            match u {
                "mg" => Some(0.001),
                "g" => Some(1.0),
                "kg" => Some(1000.0),
                "lb" | "lbs" => Some(453.59237),
                "oz" => Some(28.349523125),
                _ => None,
            }
        };
        Some(value * mass_factor(from_unit)? / mass_factor(to_unit)?)
    })?;

    if !converted.is_finite() {
        return None;
    }
    Some(InstantCalcResult {
        expression: raw.to_string(),
        display_value: format!("{} {}", format_clean_number(converted), to_unit),
        numeric_value: converted,
        unit: to_unit.to_string(),
    })
}

struct ExprParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_add_sub(&mut self) -> Option<f64> {
        let mut lhs = self.parse_mul_div()?;
        loop {
            self.skip_ws();
            let Some(&op) = self.bytes.get(self.pos) else {
                break;
            };
            if op != b'+' && op != b'-' {
                break;
            }
            self.pos += 1;
            let rhs = self.parse_mul_div()?;
            lhs = if op == b'+' { lhs + rhs } else { lhs - rhs };
        }
        Some(lhs)
    }

    fn parse_mul_div(&mut self) -> Option<f64> {
        let mut lhs = self.parse_pow()?;
        loop {
            self.skip_ws();
            let Some(&op) = self.bytes.get(self.pos) else {
                break;
            };
            if op != b'*' && op != b'/' {
                break;
            }
            self.pos += 1;
            let rhs = self.parse_pow()?;
            if op == b'/' {
                if rhs.abs() < 1e-15 {
                    return None;
                }
                lhs /= rhs;
            } else {
                lhs *= rhs;
            }
        }
        Some(lhs)
    }

    fn parse_pow(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'^') {
            self.pos += 1;
            let exp = self.parse_pow()?;
            return Some(base.powf(exp));
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(&b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(&b'-') => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'(') {
            self.pos += 1;
            let val = self.parse_add_sub()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b')') {
                return None;
            }
            self.pos += 1;
            return Some(val);
        }
        let start = self.pos;
        let mut seen_dot = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        let mut val: f64 = std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse()
            .ok()?;
        if self.bytes.get(self.pos) == Some(&b'%') {
            self.pos += 1;
            val *= 0.01;
        }
        Some(val)
    }
}

fn eval_arithmetic_expr(expr: &str) -> Option<f64> {
    let mut parser = ExprParser {
        bytes: expr.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_add_sub()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return None;
    }
    Some(val)
}

// ── 7. Everything 1.4 外部桥接纯策略 ─────────────────────────────────────────

pub const EVERYTHING_FLAG_MATCH_CASE: u32 = 0x0000_0001;
pub const EVERYTHING_FLAG_MATCH_WHOLE_WORD: u32 = 0x0000_0002;
pub const EVERYTHING_FLAG_MATCH_PATH: u32 = 0x0000_0004;
pub const EVERYTHING_FLAG_REGEX: u32 = 0x0000_0008;

/// 外部 Everything 1.4 IPC 翻译结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedEverythingQuery {
    pub query: String,
    pub match_path: bool,
    pub case_sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
}

fn split_external_tokens_preserving_quotes(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
        } else if !in_quotes && ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_drive_or_unc_prefix(tok: &str) -> bool {
    let b = tok.as_bytes();
    tok.starts_with(r"\\")
        || tok.starts_with("//")
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

fn apply_whole_word_flag_to_query(cleaned: &str) -> String {
    let tokens = split_external_tokens_preserving_quotes(cleaned);
    let mut mapped = Vec::with_capacity(tokens.len());
    for tok in tokens {
        if tok == "|" || tok.eq_ignore_ascii_case("OR") {
            mapped.push("|".to_string());
            continue;
        }
        let (neg, body) = match tok.strip_prefix('!') {
            Some(rest) if !rest.is_empty() => (true, rest),
            _ => (false, tok.as_str()),
        };
        let body_low = body.to_ascii_lowercase();
        let already_mod = body_low.starts_with("ww:")
            || body_low.starts_with("wholeword:")
            || body_low.starts_with("noww:")
            || body_low.starts_with("nowholeword:")
            || body_low.starts_with("regex:")
            || body_low.starts_with("r:");
        let is_quoted = body.len() >= 2 && body.starts_with('"') && body.ends_with('"');
        let inner = if is_quoted {
            &body[1..body.len() - 1]
        } else {
            body
        };
        let skip_ww = already_mod
            || inner.is_empty()
            || is_drive_or_unc_prefix(inner)
            || inner.contains(['*', '?', '\\', '/'])
            || (!is_quoted && body.contains(':'));
        if skip_ww {
            mapped.push(tok);
        } else if neg {
            mapped.push(format!("!ww:{body}"));
        } else {
            mapped.push(format!("ww:{body}"));
        }
    }
    mapped.join(" ")
}

/// 将外部 Everything 1.4 查询（DOpus / TC / Listary 等）归一化为 Tools3000 查询表达式。
pub fn translate_external_everything_query(
    raw_query: &str,
    search_flags: u32,
) -> TranslatedEverythingQuery {
    let mut cleaned = raw_query.trim().replace(['<', '>'], " ");
    while cleaned.contains("  ") {
        cleaned = cleaned.replace("  ", " ");
    }
    let cleaned = cleaned.trim().to_string();
    let is_regex = (search_flags & EVERYTHING_FLAG_REGEX) != 0;
    let whole_word = (search_flags & EVERYTHING_FLAG_MATCH_WHOLE_WORD) != 0;
    let query = if is_regex && !cleaned.is_empty() && !cleaned.to_ascii_lowercase().starts_with("regex:") {
        format!("regex:{cleaned}")
    } else if whole_word && !is_regex && !cleaned.is_empty() {
        apply_whole_word_flag_to_query(&cleaned)
    } else {
        cleaned
    };
    TranslatedEverythingQuery {
        query,
        match_path: (search_flags & EVERYTHING_FLAG_MATCH_PATH) != 0,
        case_sensitive: (search_flags & EVERYTHING_FLAG_MATCH_CASE) != 0,
        regex: is_regex,
        whole_word,
    }
}

/// 外部 Everything 桥接礼貌避让策略：若系统存在非本进程的原生 Everything 窗口，立即避让。
#[inline]
pub const fn should_yield_to_native_everything(
    bridge_enabled: bool,
    native_everything_running: bool,
) -> bool {
    !bridge_enabled || native_everything_running
}

