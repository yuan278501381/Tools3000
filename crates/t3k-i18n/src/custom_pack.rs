//! 自定义语言包 (`.t3klang.json`) 安全加载、10MB 限流、占位符 1:1 对齐、0 Emoji 与防毒化校验引擎。
//!
//! 严格对照原 C++ `UiI18n.cpp` 全部安全红线：
//! 1. 文件体积严格限流 `<= 10 MiB`（抗重解析点与目录误读）；
//! 2. 安全 ID 校验：`2..=32` ASCII 匹配 `^[A-Za-z0-9][A-Za-z0-9_-]{1,31}$`，彻底杜绝路径穿越；
//! 3. 占位符 1:1 严格对齐：位置占位符 `{0},{1}` 集合对齐 + `printf` 占位符对齐 + 拦截危险 `%n` +
//!    `ui` 树 `{{expr}}` 插值语法与最大 16 层嵌套深度校验；
//! 4. 0 原生 Unicode Emoji 红线校验；
//! 5. 防未翻译英文原键毒化校验：严禁非英语语言包把英文原键按原样覆写进非英语界面（放行中英同形专有名词）。

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_logging::contains_native_emoji;
use t3k_system::fs_atomic::path_contains_reparse_point;

use crate::catalog::{
    UiLanguage, normalize_tag_ascii, parse_language_tag, try_parse_official_language_tag,
};
use crate::constants::{
    CUSTOM_LANGUAGE_PACK_SCHEMA_VERSION, CUSTOM_LANGUAGE_SETTING_PREFIX, CUSTOM_PACK_FILE_SUFFIX,
    CUSTOM_PACK_ID_MAX_LEN, CUSTOM_PACK_ID_MIN_LEN, DEFAULT_FALLBACK_LOCALE,
    MAX_CUSTOM_LANGUAGE_PACK_BYTES, MAX_UI_NESTING_DEPTH, NATIVE_COMPOSITE_KEY_SEP,
};

/// 单文件自定义语言包元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomLanguagePackMeta {
    pub id: String,
    pub name: String,
    pub native_name: String,
    pub dir: String,
    pub base_locale: String,
    pub app_version: String,
    pub author: String,
}

impl Default for CustomLanguagePackMeta {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            native_name: String::new(),
            dir: "ltr".to_string(),
            base_locale: DEFAULT_FALLBACK_LOCALE.to_string(),
            app_version: String::new(),
            author: String::new(),
        }
    }
}

/// 自定义语言包轻量枚举摘要（绝不常驻大翻译表）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomLanguagePackSummary {
    pub meta: CustomLanguagePackMeta,
    pub file_path: PathBuf,
    pub ui_entry_count: usize,
    pub native_entry_count: usize,
    pub is_official_override: bool,
    pub official_tag: String,
    pub file_size_bytes: u64,
    pub modified_unix: i64,
}

/// 自定义语言包完整体检结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomLanguagePackValidationResult {
    pub valid: bool,
    pub meta: CustomLanguagePackMeta,
    pub ui_entry_count: usize,
    pub native_entry_count: usize,
    pub is_official_override: bool,
    pub official_tag: String,
    pub emoji_violation_count: usize,
    pub untranslated_poison_count: usize,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// 校验自定义语言包安全 ID（仅允许 2..=32 ASCII 字符且匹配 `^[A-Za-z0-9][A-Za-z0-9_-]{1,31}$`）。
pub fn is_valid_custom_pack_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < CUSTOM_PACK_ID_MIN_LEN || bytes.len() > CUSTOM_PACK_ID_MAX_LEN {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 从 `"custom:<id>"` 提取通过安全校验的包 ID。
pub fn extract_custom_pack_id(raw_setting: &str) -> Option<String> {
    let trimmed = raw_setting.trim();
    if trimmed.len() <= CUSTOM_LANGUAGE_SETTING_PREFIX.len() {
        return None;
    }
    if !trimmed[..CUSTOM_LANGUAGE_SETTING_PREFIX.len()]
        .eq_ignore_ascii_case(CUSTOM_LANGUAGE_SETTING_PREFIX)
    {
        return None;
    }
    let id = &trimmed[CUSTOM_LANGUAGE_SETTING_PREFIX.len()..];
    is_valid_custom_pack_id(id).then(|| id.to_string())
}

/// 判断配置值是否为合法 `"custom:<id>"` 扩展语种格式。
pub fn is_custom_language_setting(raw_setting: &str) -> bool {
    extract_custom_pack_id(raw_setting).is_some()
}

/// 在指定自定义语言包目录中解析安全文件路径（ID 非法返回 `None`）。
pub fn resolve_custom_pack_file_path_in_dir(custom_dir: &Path, id: &str) -> Option<PathBuf> {
    let trimmed = id.trim();
    if !is_valid_custom_pack_id(trimmed) {
        return None;
    }
    let stem = try_parse_official_language_tag(trimmed)
        .map(UiLanguage::canonical_tag)
        .unwrap_or(trimmed);
    Some(custom_dir.join(format!("{stem}{CUSTOM_PACK_FILE_SUFFIX}")))
}

fn is_pure_ascii_with_letter(s: &str) -> bool {
    let mut has_letter = false;
    for b in s.bytes() {
        if b >= 0x80 {
            return false;
        }
        if b.is_ascii_alphabetic() {
            has_letter = true;
        }
    }
    has_letter
}

/// 判定自定义语言包原生条目是否为「未翻译恒等英文原键毒化条目」。
///
/// 防护场景：避免老旧导出工具把非英语语言包中的缺失条目写成 `"Settings": "Settings"`，
/// 反向覆盖官方内置译文。对中英文原本完全同形的专有名词（如 `"OCR"` / `"PDF"` / `"MP4 (HEVC)"`）予以放行。
pub fn is_untranslated_identity_native_overlay_entry(
    target_lang: UiLanguage,
    key: &str,
    value: &str,
    built_in_zh: &str,
    built_in_en: &str,
) -> bool {
    if target_lang == UiLanguage::EnUS || value.is_empty() {
        return false;
    }
    if !is_pure_ascii_with_letter(value) {
        return false;
    }
    let key_en = match key.find(NATIVE_COMPOSITE_KEY_SEP) {
        Some(sep) => &key[sep + NATIVE_COMPOSITE_KEY_SEP.len()..],
        None => key,
    };
    let matches_english_key =
        value == key || value == key_en || (!built_in_en.is_empty() && value == built_in_en);
    if !matches_english_key {
        return false;
    }
    // 中英文原本同形的专有名词（如 "MP4 (HEVC)" / "OCR" / "PDF" / "DPI"）不视为毒化
    if !built_in_zh.is_empty() && !built_in_en.is_empty() && built_in_zh == built_in_en {
        return false;
    }
    true
}

/// 提取字符串中所有 `{0}`, `{1}` 位置占位符（按字典序排序以便集合 1:1 严格比对）。
pub fn extract_positional_placeholders(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < bytes.len() && bytes[j] == b'}' {
                out.push(text[i..=j].to_string());
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out.sort();
    out
}

fn is_printf_conversion_char(b: u8) -> bool {
    matches!(
        b,
        b'd' | b'i'
            | b'u'
            | b'o'
            | b'x'
            | b'X'
            | b'f'
            | b'F'
            | b'e'
            | b'E'
            | b'g'
            | b'G'
            | b'a'
            | b'A'
            | b'c'
            | b's'
            | b'p'
            | b'n'
            | b'S'
    )
}

/// 提取 `printf` 风格占位符，同时检测危险 `%n` 与悬挂未转义 `%`。
pub fn extract_printf_placeholders(text: &str) -> (Vec<String>, bool, bool) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut out = Vec::new();
    let mut has_unsafe_n = false;
    let mut has_dangling = false;
    let mut i = 0usize;

    while i < n {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        if i + 1 >= n {
            has_dangling = true;
            break;
        }
        if bytes[i + 1] == b'%' {
            i += 2;
            continue;
        }
        let mut j = i + 1;
        while j < n && matches!(bytes[j], b'-' | b'+' | b' ' | b'#' | b'0') {
            j += 1;
        }
        while j < n && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j < n && bytes[j] == b'.' {
            j += 1;
            while j < n && bytes[j].is_ascii_digit() {
                j += 1;
            }
        }
        if j + 2 < n
            && bytes[j] == b'I'
            && ((bytes[j + 1] == b'6' && bytes[j + 2] == b'4')
                || (bytes[j + 1] == b'3' && bytes[j + 2] == b'2'))
        {
            j += 3;
        } else if j + 1 < n
            && ((bytes[j] == b'h' && bytes[j + 1] == b'h')
                || (bytes[j] == b'l' && bytes[j + 1] == b'l'))
        {
            j += 2;
        } else if j < n && matches!(bytes[j], b'h' | b'l' | b'z' | b't' | b'j' | b'L' | b'I') {
            j += 1;
        }

        if j < n && is_printf_conversion_char(bytes[j]) {
            if bytes[j] == b'n' {
                has_unsafe_n = true;
            }
            out.push(text[i..=j].to_string());
            i = j + 1;
        } else {
            has_dangling = true;
            i += 1;
        }
    }

    (out, has_unsafe_n, has_dangling)
}

fn check_ui_interpolation_syntax(text: &str) -> Result<(), &'static str> {
    let bytes = text.as_bytes();
    let mut in_expr = false;
    let mut expr_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if in_expr {
                return Err("unclosed '{{'");
            }
            in_expr = true;
            expr_start = i + 2;
            i += 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            if !in_expr {
                return Err("unmatched '}}'");
            }
            if text[expr_start..i].trim().is_empty() {
                return Err("empty '{{}}'");
            }
            in_expr = false;
            i += 2;
        } else {
            i += 1;
        }
    }
    if in_expr {
        return Err("unclosed '{{'");
    }
    Ok(())
}

fn parse_meta_from_doc(
    doc: &Value,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
    emoji_count: &mut usize,
) -> Option<(CustomLanguagePackMeta, bool, String)> {
    let obj = doc.as_object()?;
    let schema_ver = obj.get("schemaVersion").and_then(Value::as_i64);
    if schema_ver != Some(CUSTOM_LANGUAGE_PACK_SCHEMA_VERSION) {
        errors.push("Unsupported or missing schemaVersion (expected 1)".to_string());
        return None;
    }

    let Some(meta_obj) = obj.get("meta").and_then(Value::as_object) else {
        errors.push("Missing or invalid meta object".to_string());
        return None;
    };

    let Some(raw_id) = meta_obj.get("id").and_then(Value::as_str) else {
        errors.push("Missing or invalid meta.id".to_string());
        return None;
    };
    let trimmed_id = raw_id.trim();
    if !is_valid_custom_pack_id(trimmed_id) {
        errors.push(
            "Invalid meta.id (must be 2-32 ASCII chars matching [A-Za-z0-9][A-Za-z0-9_-]*)"
                .to_string(),
        );
        return None;
    }

    let mut meta = CustomLanguagePackMeta::default();
    let (is_official_override, official_tag) =
        if let Some(official) = try_parse_official_language_tag(trimmed_id) {
            let tag = official.canonical_tag().to_string();
            meta.id = tag.clone();
            (true, tag)
        } else {
            meta.id = trimmed_id.to_string();
            (false, String::new())
        };

    let default_base = if is_official_override {
        official_tag.clone()
    } else {
        DEFAULT_FALLBACK_LOCALE.to_string()
    };

    if let Some(base_val) = meta_obj.get("baseLocale")
        && !base_val.is_null()
    {
        let Some(raw_base) = base_val.as_str() else {
            errors.push("meta.baseLocale must be a string".to_string());
            return None;
        };
        let t = raw_base.trim();
        if t.is_empty() {
            meta.base_locale = default_base;
        } else if let Some(parsed) = try_parse_official_language_tag(t) {
            meta.base_locale = parsed.canonical_tag().to_string();
        } else {
            warnings.push(format!(
                "Unknown meta.baseLocale \"{t}\", falling back to {default_base}"
            ));
            meta.base_locale = default_base;
        }
    } else {
        meta.base_locale = default_base;
    }

    let base_enum = parse_language_tag(&meta.base_locale);
    let default_dir = if base_enum.is_rtl() { "rtl" } else { "ltr" };

    if let Some(dir_val) = meta_obj.get("dir")
        && !dir_val.is_null()
    {
        let Some(raw_dir) = dir_val.as_str() else {
            errors.push("meta.dir must be \"ltr\" or \"rtl\"".to_string());
            return None;
        };
        let lower_dir = normalize_tag_ascii(raw_dir);
        if lower_dir.is_empty() {
            meta.dir = default_dir.to_string();
        } else if lower_dir == "ltr" || lower_dir == "rtl" {
            meta.dir = lower_dir;
        } else {
            errors.push("Invalid meta.dir (must be \"ltr\" or \"rtl\")".to_string());
            return None;
        }
    } else {
        meta.dir = default_dir.to_string();
    }

    if let Some(v) = meta_obj.get("name")
        && !v.is_null()
    {
        let Some(s) = v.as_str() else {
            errors.push("meta.name must be a string".to_string());
            return None;
        };
        meta.name = s.trim().to_string();
    }
    if let Some(v) = meta_obj.get("nativeName")
        && !v.is_null()
    {
        let Some(s) = v.as_str() else {
            errors.push("meta.nativeName must be a string".to_string());
            return None;
        };
        meta.native_name = s.trim().to_string();
    }
    if meta.name.is_empty() && !meta.native_name.is_empty() {
        meta.name = meta.native_name.clone();
    }
    if meta.native_name.is_empty() && !meta.name.is_empty() {
        meta.native_name = meta.name.clone();
    }
    if meta.name.is_empty() {
        if let Some(official) = try_parse_official_language_tag(&meta.id) {
            meta.name = official.english_name().to_string();
            meta.native_name = official.native_name().to_string();
        } else {
            meta.name = meta.id.clone();
            meta.native_name = meta.id.clone();
        }
    }

    if contains_native_emoji(&meta.name) || contains_native_emoji(&meta.native_name) {
        *emoji_count += 1;
        errors.push("Native Unicode Emoji is forbidden in meta.name/nativeName".to_string());
    }

    if let Some(s) = meta_obj.get("appVersion").and_then(Value::as_str) {
        meta.app_version = s.trim().to_string();
    }
    if let Some(s) = meta_obj.get("author").and_then(Value::as_str) {
        meta.author = s.trim().to_string();
    }

    Some((meta, is_official_override, official_tag))
}

fn validate_ui_tree_recursive(
    node: &serde_json::Map<String, Value>,
    prefix: &str,
    depth: usize,
    res: &mut CustomLanguagePackValidationResult,
) {
    if depth > MAX_UI_NESTING_DEPTH {
        res.errors.push(format!(
            "UI object nesting exceeds maximum depth ({MAX_UI_NESTING_DEPTH}) at: {prefix}"
        ));
        return;
    }
    for (k, val) in node {
        let key_path = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match val {
            Value::Object(child) => {
                validate_ui_tree_recursive(child, &key_path, depth + 1, res);
            }
            Value::String(text) => {
                if !text.is_empty() {
                    res.ui_entry_count += 1;
                }
                if let Err(err_kind) = check_ui_interpolation_syntax(text) {
                    res.errors.push(format!(
                        "Invalid interpolation ({err_kind}) in ui key \"{key_path}\""
                    ));
                }
                if contains_native_emoji(text) {
                    res.emoji_violation_count += 1;
                    res.errors.push(format!(
                        "Native Unicode Emoji is forbidden in ui key \"{key_path}\""
                    ));
                }
            }
            Value::Null => {}
            _ => {
                res.errors.push(format!(
                    "Invalid value type in ui key \"{key_path}\" (expected string or object)"
                ));
            }
        }
    }
}

/// 对原始字节流执行自定义语言包全套安全体检（10MB 限流、UTF-8 BOM、安全 ID、占位符 1:1、0 Emoji、防英文原键毒化）。
pub fn validate_custom_language_pack_bytes(raw_bytes: &[u8]) -> CustomLanguagePackValidationResult {
    let mut res = CustomLanguagePackValidationResult::default();
    if raw_bytes.is_empty() {
        res.errors.push("Language pack JSON is empty".to_string());
        return res;
    }
    if raw_bytes.len() > MAX_CUSTOM_LANGUAGE_PACK_BYTES {
        res.errors
            .push("Language pack exceeds maximum size limit (10 MB)".to_string());
        return res;
    }
    let stripped = raw_bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw_bytes);
    let Ok(text) = std::str::from_utf8(stripped) else {
        res.errors.push("Invalid UTF-8 encoding".to_string());
        return res;
    };
    validate_custom_language_pack_json(text)
}

/// 对自定义语言包 UTF-8 JSON 字符串执行完整体检。
pub fn validate_custom_language_pack_json(raw_json: &str) -> CustomLanguagePackValidationResult {
    let mut res = CustomLanguagePackValidationResult::default();
    if raw_json.is_empty() {
        res.errors.push("Language pack JSON is empty".to_string());
        return res;
    }
    if raw_json.len() > MAX_CUSTOM_LANGUAGE_PACK_BYTES {
        res.errors
            .push("Language pack exceeds maximum size limit (10 MB)".to_string());
        return res;
    }
    let stripped = raw_json.strip_prefix('\u{FEFF}').unwrap_or(raw_json);
    let Ok(doc) = serde_json::from_str::<Value>(stripped) else {
        res.errors
            .push("Invalid JSON syntax or malformed structure".to_string());
        return res;
    };
    let Some(root_obj) = doc.as_object() else {
        res.errors
            .push("Root JSON value must be an object".to_string());
        return res;
    };

    if let Some((meta, is_official, official_tag)) = parse_meta_from_doc(
        &doc,
        &mut res.errors,
        &mut res.warnings,
        &mut res.emoji_violation_count,
    ) {
        res.meta = meta;
        res.is_official_override = is_official;
        res.official_tag = official_tag;
    }

    let target_lang = parse_language_tag(&res.meta.base_locale);

    if let Some(ui_val) = root_obj.get("ui")
        && !ui_val.is_null()
    {
        match ui_val.as_object() {
            Some(ui_map) => validate_ui_tree_recursive(ui_map, "", 0, &mut res),
            None => res
                .errors
                .push("Field \"ui\" must be a JSON object".to_string()),
        }
    }

    if let Some(native_val) = root_obj.get("native")
        && !native_val.is_null()
    {
        match native_val.as_object() {
            None => res
                .errors
                .push("Field \"native\" must be a JSON object".to_string()),
            Some(native_map) => {
                for (key, val) in native_map {
                    let Some(text) = val.as_str() else {
                        res.errors.push(format!(
                            "Invalid value type in native key \"{key}\" (must be string)"
                        ));
                        continue;
                    };
                    if text.is_empty() {
                        continue;
                    }
                    res.native_entry_count += 1;

                    let (built_in_zh, base_en) = match key.find(NATIVE_COMPOSITE_KEY_SEP) {
                        Some(sep) => (
                            &key[..sep],
                            &key[sep + NATIVE_COMPOSITE_KEY_SEP.len()..],
                        ),
                        None => ("", key.as_str()),
                    };

                    // 1. 位置占位符 {0}, {1} 1:1 对齐校验
                    let base_pos = extract_positional_placeholders(base_en);
                    let val_pos = extract_positional_placeholders(text);
                    if base_pos != val_pos {
                        res.errors.push(format!(
                            "Positional placeholder mismatch in native key \"{key}\""
                        ));
                    }

                    // 2. printf 占位符 1:1 对齐与 %n 危险格式符拦截
                    let (base_pf, _, _) = extract_printf_placeholders(base_en);
                    let (val_pf, val_unsafe_n, val_dangling_pct) = extract_printf_placeholders(text);
                    if val_unsafe_n {
                        res.errors.push(format!(
                            "Unsafe %n format specifier in native key \"{key}\""
                        ));
                    } else if base_pf != val_pf {
                        res.errors.push(format!(
                            "Printf placeholder mismatch in native key \"{key}\""
                        ));
                    } else if !base_pf.is_empty() && val_dangling_pct {
                        res.errors.push(format!(
                            "Unescaped '%' character in printf native key \"{key}\""
                        ));
                    }

                    // 3. 0 原生 Unicode Emoji 红线校验
                    if contains_native_emoji(text) {
                        res.emoji_violation_count += 1;
                        res.errors.push(format!(
                            "Native Unicode Emoji is forbidden in native key \"{key}\""
                        ));
                    }

                    // 4. 防未翻译英文原键毒化校验
                    if is_untranslated_identity_native_overlay_entry(
                        target_lang,
                        key,
                        text,
                        built_in_zh,
                        base_en,
                    ) {
                        res.untranslated_poison_count += 1;
                        res.errors.push(format!(
                            "Untranslated English identity entry poisons non-English locale in native key \"{key}\""
                        ));
                    }
                }
            }
        }
    }

    res.valid = res.errors.is_empty();
    res
}

/// 带 10MB 硬限流与抗重解析点校验的自定义语言包安全读盘。
pub fn read_bounded_custom_pack_file(path: &Path) -> Option<(Vec<u8>, u64, i64)> {
    if path.as_os_str().is_empty() || path_contains_reparse_point(path) {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_CUSTOM_LANGUAGE_PACK_BYTES as u64 {
        return None;
    }
    let modified_unix = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(meta.len() as usize);
    let mut limited = file.by_ref().take((MAX_CUSTOM_LANGUAGE_PACK_BYTES as u64) + 1);
    limited.read_to_end(&mut buf).ok()?;
    if buf.is_empty() || buf.len() > MAX_CUSTOM_LANGUAGE_PACK_BYTES {
        return None;
    }
    Some((buf, meta.len(), modified_unix))
}

/// 已加载的自定义语言包完整快照（元数据 + 扁平化 `ui` 键 + `native` 覆盖键）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedCustomLanguagePack {
    pub meta: CustomLanguagePackMeta,
    pub file_path: PathBuf,
    pub ui_entries: HashMap<String, String>,
    pub native_entries: HashMap<String, String>,
}

/// 从指定路径读取并解析自定义语言包元数据（限流 10MB、抗重解析点）。
pub fn load_custom_pack_meta_from_file(
    path: &Path,
) -> Option<(CustomLanguagePackMeta, bool, String)> {
    let (bytes, _, _) = read_bounded_custom_pack_file(path)?;
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let text = std::str::from_utf8(stripped).ok()?;
    let doc: Value = serde_json::from_str(text).ok()?;
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut emoji_count = 0usize;
    let parsed = parse_meta_from_doc(&doc, &mut errors, &mut warnings, &mut emoji_count)?;
    errors.is_empty().then_some(parsed)
}

fn flatten_ui_entries_recursive(
    node: &serde_json::Map<String, Value>,
    prefix: &str,
    depth: usize,
    out: &mut HashMap<String, String>,
) {
    if depth > MAX_UI_NESTING_DEPTH {
        return;
    }
    for (k, val) in node {
        let key_path = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match val {
            Value::Object(child) => flatten_ui_entries_recursive(child, &key_path, depth + 1, out),
            Value::String(s) if !s.is_empty() => {
                out.insert(key_path, s.clone());
            }
            _ => {}
        }
    }
}

/// 从指定路径安全加载自定义语言包 `native` 覆盖条目（自动跳过非字符串或空条目）。
pub fn load_custom_pack_native_entries_from_file(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some((bytes, _, _)) = read_bounded_custom_pack_file(path) else {
        return out;
    };
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let Ok(text) = std::str::from_utf8(stripped) else {
        return out;
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else {
        return out;
    };
    let Some(Value::Object(native_map)) = root.get("native") else {
        return out;
    };
    for (k, v) in native_map {
        if let Value::String(s) = v
            && !k.is_empty()
            && !s.is_empty()
        {
            out.insert(k.clone(), s.clone());
        }
    }
    out
}

/// 从指定路径安全加载自定义语言包扁平化 `ui` 条目（限制最大 16 层嵌套）。
pub fn load_custom_pack_ui_entries_from_file(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some((bytes, _, _)) = read_bounded_custom_pack_file(path) else {
        return out;
    };
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let Ok(text) = std::str::from_utf8(stripped) else {
        return out;
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else {
        return out;
    };
    let Some(Value::Object(ui_map)) = root.get("ui") else {
        return out;
    };
    flatten_ui_entries_recursive(ui_map, "", 0, &mut out);
    out
}

/// 从指定自定义语言包目录按安全 ID 加载完整语言包快照（10MB 限流 + 元数据校验 + 抗路径穿越）。
pub fn load_custom_pack_from_dir(custom_dir: &Path, id: &str) -> Option<LoadedCustomLanguagePack> {
    let file_path = resolve_custom_pack_file_path_in_dir(custom_dir, id)?;
    let (bytes, _, _) = read_bounded_custom_pack_file(&file_path)?;
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let text = std::str::from_utf8(stripped).ok()?;
    let doc: Value = serde_json::from_str(text).ok()?;
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut emoji_count = 0usize;
    let (meta, _, _) = parse_meta_from_doc(&doc, &mut errors, &mut warnings, &mut emoji_count)?;
    if !errors.is_empty() {
        return None;
    }

    let mut ui_entries = HashMap::new();
    if let Some(ui_map) = doc.get("ui").and_then(Value::as_object) {
        flatten_ui_entries_recursive(ui_map, "", 0, &mut ui_entries);
    }

    let mut native_entries = HashMap::new();
    if let Some(native_map) = doc.get("native").and_then(Value::as_object) {
        for (k, v) in native_map {
            if let Some(s) = v.as_str()
                && !k.is_empty()
                && !s.is_empty()
            {
                native_entries.insert(k.clone(), s.to_string());
            }
        }
    }

    Some(LoadedCustomLanguagePack {
        meta,
        file_path,
        ui_entries,
        native_entries,
    })
}

fn count_ui_leaf_strings(node: &serde_json::Map<String, Value>, depth: usize) -> usize {
    if depth > MAX_UI_NESTING_DEPTH {
        return 0;
    }
    let mut count = 0;
    for val in node.values() {
        match val {
            Value::Object(child) => count += count_ui_leaf_strings(child, depth + 1),
            Value::String(s) if !s.is_empty() => count += 1,
            _ => {}
        }
    }
    count
}

/// 枚举指定目录下全部合法自定义语言包轻量摘要。
pub fn list_custom_language_packs(custom_dir: &Path) -> Vec<CustomLanguagePackSummary> {
    let mut summaries = Vec::new();
    let Ok(entries) = fs::read_dir(custom_dir) else {
        return summaries;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(CUSTOM_PACK_FILE_SUFFIX) {
            continue;
        }
        let Some((bytes, file_size_bytes, modified_unix)) = read_bounded_custom_pack_file(&path)
        else {
            continue;
        };
        let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        let Ok(text) = std::str::from_utf8(stripped) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        let mut emoji_count = 0usize;
        let Some((meta, is_official_override, official_tag)) =
            parse_meta_from_doc(&doc, &mut errors, &mut warnings, &mut emoji_count)
        else {
            continue;
        };
        if !errors.is_empty() {
            continue;
        }
        let ui_entry_count = doc
            .get("ui")
            .and_then(Value::as_object)
            .map(|m| count_ui_leaf_strings(m, 0))
            .unwrap_or(0);
        let native_entry_count = doc
            .get("native")
            .and_then(Value::as_object)
            .map(|m| {
                m.values()
                    .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    .count()
            })
            .unwrap_or(0);

        summaries.push(CustomLanguagePackSummary {
            meta,
            file_path: path,
            ui_entry_count,
            native_entry_count,
            is_official_override,
            official_tag,
            file_size_bytes,
            modified_unix,
        });
    }
    summaries.sort_by(|a, b| a.meta.id.cmp(&b.meta.id));
    summaries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_pack_id_validation_blocks_traversal_and_invalid_chars() {
        assert!(is_valid_custom_pack_id("uk-UA"));
        assert!(is_valid_custom_pack_id("my_pack_01"));
        assert!(!is_valid_custom_pack_id("a")); // 过短
        assert!(!is_valid_custom_pack_id("-bad")); // 首字符非字母数字
        assert!(!is_valid_custom_pack_id("../evil")); // 路径穿越
        assert!(!is_valid_custom_pack_id("bad space"));
        assert!(!is_valid_custom_pack_id(&"a".repeat(33)));

        assert_eq!(extract_custom_pack_id("custom:uk-UA"), Some("uk-UA".to_string()));
        assert_eq!(extract_custom_pack_id("CUSTOM:../evil"), None);
    }

    #[test]
    fn validates_size_limit_placeholders_zero_emoji_and_untranslated_poisoning() {
        // 1. 合法自定义包通过体检
        let good = r#"{
            "schemaVersion": 1,
            "meta": {
                "id": "uk-UA",
                "name": "Ukrainian",
                "nativeName": "Українська",
                "dir": "ltr",
                "baseLocale": "ru-RU"
            },
            "ui": {
                "general": { "title": "Налаштування {{name}}" }
            },
            "native": {
                "导出 {0} 个到 {1}||Export {0} to {1}": "Експортувати {1} ({0})",
                "OCR||OCR": "OCR"
            }
        }"#;
        let ok_res = validate_custom_language_pack_json(good);
        assert!(ok_res.valid, "errors={:?}", ok_res.errors);
        assert_eq!(ok_res.ui_entry_count, 1);
        assert_eq!(ok_res.native_entry_count, 2);

        // 2. 超过 10MB 限流拦截
        let oversized = vec![b' '; MAX_CUSTOM_LANGUAGE_PACK_BYTES + 1];
        let size_res = validate_custom_language_pack_bytes(&oversized);
        assert!(!size_res.valid);
        assert!(size_res.errors.iter().any(|e| e.contains("10 MB")));

        // 3. 占位符失配 + 危险 %n + 原生 Emoji + 未翻译英文原键毒化 全部拦截
        let bad = format!(
            r#"{{
                "schemaVersion": 1,
                "meta": {{ "id": "zh-CN", "baseLocale": "zh-CN", "dir": "ltr" }},
                "ui": {{ "bad": "Hello {} {{{{unclosed" }},
                "native": {{
                    "导出 {{0}} 个||Export {{0}} items": "缺少占位符",
                    "日志 %d||Log %d": "危险 %n",
                    "设置||Settings": "Settings"
                }}
            }}"#,
            "\u{1F680}"
        );
        let bad_res = validate_custom_language_pack_json(&bad);
        assert!(!bad_res.valid);
        assert!(bad_res.emoji_violation_count >= 1);
        assert!(bad_res.untranslated_poison_count >= 1);
        assert!(
            bad_res
                .errors
                .iter()
                .any(|e| e.contains("Positional placeholder mismatch"))
        );
        assert!(bad_res.errors.iter().any(|e| e.contains("Unsafe %n")));
        assert!(bad_res.errors.iter().any(|e| e.contains("Emoji")));
        assert!(bad_res.errors.iter().any(|e| e.contains("poisons")));
    }

    #[test]
    fn identity_poison_check_allows_shared_acronyms_and_en_us_only() {
        // 中英同形专有名词（如 OCR / PDF / MP4 (HEVC)）绝不误判为毒化
        assert!(!is_untranslated_identity_native_overlay_entry(
            UiLanguage::ZhCN,
            "OCR||OCR",
            "OCR",
            "OCR",
            "OCR"
        ));
        assert!(!is_untranslated_identity_native_overlay_entry(
            UiLanguage::JaJP,
            "MP4 (HEVC)||MP4 (HEVC)",
            "MP4 (HEVC)",
            "MP4 (HEVC)",
            "MP4 (HEVC)"
        ));
        // 非英语下把英文原键原样写死必须拦截
        assert!(is_untranslated_identity_native_overlay_entry(
            UiLanguage::ZhCN,
            "智能消除||Inpaint",
            "Inpaint",
            "智能消除",
            "Inpaint"
        ));
        // 英语目标本身允许英文恒等值
        assert!(!is_untranslated_identity_native_overlay_entry(
            UiLanguage::EnUS,
            "智能消除||Inpaint",
            "Inpaint",
            "智能消除",
            "Inpaint"
        ));
    }

    #[test]
    fn loads_custom_pack_payload_and_ui_entries_from_dir() {
        let dir = std::env::temp_dir().join(format!("t3k_i18n_load_pack_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let pack_path = dir.join("uk-UA.t3klang.json");
        fs::write(
            &pack_path,
            r#"{
                "schemaVersion": 1,
                "meta": {
                    "id": "uk-UA",
                    "name": "Ukrainian",
                    "nativeName": "Українська",
                    "dir": "ltr",
                    "baseLocale": "ru-RU"
                },
                "ui": {
                    "general": { "title": "Загальні" },
                    "nested": { "sub": { "label": "Мітка" } }
                },
                "native": {
                    "保存||Save": "Зберегти"
                }
            }"#,
        )
        .unwrap();

        let loaded = load_custom_pack_from_dir(&dir, "uk-UA").expect("should load uk-UA pack");
        assert_eq!(loaded.meta.id, "uk-UA");
        assert_eq!(loaded.ui_entries.get("general.title").map(String::as_str), Some("Загальні"));
        assert_eq!(loaded.ui_entries.get("nested.sub.label").map(String::as_str), Some("Мітка"));
        assert_eq!(loaded.native_entries.get("保存||Save").map(String::as_str), Some("Зберегти"));
        assert_eq!(
            load_custom_pack_ui_entries_from_file(&pack_path).get("general.title").map(String::as_str),
            Some("Загальні")
        );
        assert!(load_custom_pack_from_dir(&dir, "../evil").is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
