//! 文本扩展器核心数据类型、`#523` `AppScopeMode` 多态作用域分发、冲突检测与 11 敏感进程最高一票否决。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::{
    DEFAULT_SENSITIVE_PROCESSES, EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS,
    EXTERNAL_SCRIPT_MAX_TIMEOUT_MS, EXTERNAL_SCRIPT_MIN_TIMEOUT_MS, MAX_BUFFER_LEN,
    MAX_REGEX_PATTERN_LEN,
};

/// 短语触发模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerMode {
    /// 敲完触发词最后一个字符立刻展开。
    #[default]
    Immediate,
    /// 敲完触发词后再按分隔符（Space / Tab / Enter）才展开。
    Delimiter,
}

/// 触发词匹配模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    #[default]
    Exact,
    Wildcard,
    Regex,
}

impl MatchMode {
    #[inline]
    pub const fn priority_rank(self) -> u8 {
        match self {
            Self::Exact => 0,
            Self::Wildcard => 1,
            Self::Regex => 2,
        }
    }
}

/// 展开内容生成模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentMode {
    #[default]
    Text,
    Lua,
    ExternalScript,
}

/// `#523` 单条规则生效应用范围多态策略枚举。
///
/// 优先级铁律：`Whitelist(0) > Blacklist(1) > All(2)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppScopeMode {
    #[default]
    All,
    Whitelist,
    Blacklist,
}

impl AppScopeMode {
    /// 作用域特异性排序权重（越小越优先）：`Whitelist(0) > Blacklist(1) > All(2)`。
    #[inline]
    pub const fn specificity_rank(self) -> u8 {
        match self {
            Self::Whitelist => 0,
            Self::Blacklist => 1,
            Self::All => 2,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Whitelist => "whitelist",
            Self::Blacklist => "blacklist",
            Self::All => "all",
        }
    }

    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "whitelist" | "include" | "only" | "1" => Self::Whitelist,
            "blacklist" | "exclude" | "except" | "2" => Self::Blacklist,
            _ => Self::All,
        }
    }

    /// 多态策略分发：判断在当前 `apps` 集合下是否允许对 `target_process` 生效。
    pub fn applies_to(&self, apps: &[String], target_process: &str) -> bool {
        match self {
            Self::All => true,
            Self::Whitelist => {
                let target = strip_process_name(target_process);
                if target.is_empty() || apps.is_empty() {
                    return false;
                }
                apps.iter().any(|app| process_name_equals(app, target))
            }
            Self::Blacklist => {
                let target = strip_process_name(target_process);
                if target.is_empty() {
                    return true;
                }
                !apps.iter().any(|app| process_name_equals(app, target))
            }
        }
    }
}

/// 外部脚本配置规范。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextExpanderExternalScript {
    pub language: String,
    pub code: String,
    pub interpreter_path: String,
    pub timeout_ms: u32,
}

impl Default for TextExpanderExternalScript {
    fn default() -> Self {
        Self {
            language: "powershell".to_string(),
            code: String::new(),
            interpreter_path: String::new(),
            timeout_ms: EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS,
        }
    }
}

/// 单条文本扩展规则。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextExpanderRule {
    pub id: String,
    pub trigger: String,
    pub replacement: String,
    pub label: String,
    pub enabled: bool,
    pub mode: TriggerMode,
    pub case_sensitive: bool,
    pub hit_count: u32,
    pub fullwidth_sensitive: bool,
    pub keep_delimiter: bool,
    pub match_mode: MatchMode,
    pub content_mode: ContentMode,
    pub lua_script: String,
    pub external_script: TextExpanderExternalScript,
    pub app_scope_mode: AppScopeMode,
    pub apps: Vec<String>,
}

impl Default for TextExpanderRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            trigger: String::new(),
            replacement: String::new(),
            label: String::new(),
            enabled: true,
            mode: TriggerMode::Immediate,
            case_sensitive: false,
            hit_count: 0,
            fullwidth_sensitive: false,
            keep_delimiter: true,
            match_mode: MatchMode::Exact,
            content_mode: ContentMode::Text,
            lua_script: String::new(),
            external_script: TextExpanderExternalScript::default(),
            app_scope_mode: AppScopeMode::All,
            apps: Vec::new(),
        }
    }
}

/// 文本扩展器模块配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextExpanderSettings {
    pub enabled: bool,
    pub auto_exclude_sensitive_apps: bool,
    pub restore_clipboard: bool,
    pub excluded_processes: Vec<String>,
}

impl Default for TextExpanderSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_exclude_sensitive_apps: true,
            restore_clipboard: true,
            excluded_processes: Vec::new(),
        }
    }
}

/// 开箱示例规则。
pub fn default_sample_rules() -> Vec<TextExpanderRule> {
    vec![
        TextExpanderRule {
            id: "sample_date".to_string(),
            trigger: ";date".to_string(),
            replacement: "{{date}}".to_string(),
            label: "Current Date".to_string(),
            ..Default::default()
        },
        TextExpanderRule {
            id: "sample_now".to_string(),
            trigger: ";now".to_string(),
            replacement: "{{datetime}}".to_string(),
            label: "Current Date & Time".to_string(),
            ..Default::default()
        },
        TextExpanderRule {
            id: "sample_thx".to_string(),
            trigger: ";thx".to_string(),
            replacement: "Thanks for reaching out!".to_string(),
            label: "Quick Thanks".to_string(),
            ..Default::default()
        },
    ]
}

/// 剥离引号与路径前缀的零分配进程名视图提取。
pub fn strip_process_name(raw: &str) -> &str {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = s[pos + 1..].trim();
    }
    s
}

/// 零堆分配进程名等价判定（兼容大小写、路径前缀与省略 `.exe` 后缀）。
pub fn process_name_equals(a: &str, b: &str) -> bool {
    let va = strip_process_name(a);
    let vb = strip_process_name(b);
    if va.is_empty() || vb.is_empty() {
        return false;
    }
    if va.eq_ignore_ascii_case(vb) {
        return true;
    }
    let a_has_dot = va.contains('.');
    let b_has_dot = vb.contains('.');
    if !a_has_dot && b_has_dot && vb.len() == va.len() + 4 {
        return vb[..va.len()].eq_ignore_ascii_case(va)
            && vb[va.len()..].eq_ignore_ascii_case(".exe");
    }
    if !b_has_dot && a_has_dot && va.len() == vb.len() + 4 {
        return va[..vb.len()].eq_ignore_ascii_case(vb)
            && va[vb.len()..].eq_ignore_ascii_case(".exe");
    }
    false
}

/// 归一化单个进程名：剥除引号与路径前缀、转小写 ASCII，无扩展名自动补 `.exe`。
pub fn normalize_rule_app_name(raw: &str) -> String {
    let stripped = strip_process_name(raw);
    if stripped.is_empty() {
        return String::new();
    }
    let mut lower = stripped.to_ascii_lowercase();
    if !lower.contains('.') {
        lower.push_str(".exe");
    }
    lower
}

/// 归一化规则应用列表：去空白、剥路径、小写并保持顺序去重。
pub fn normalize_rule_apps(raw: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let cleaned = normalize_rule_app_name(entry);
        if !cleaned.is_empty() && !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
    out
}

/// 解析逗号/分号/换行（含中文全角 `，` 与 `；`）分隔的应用列表字符串。
pub fn parse_rule_apps_string(csv: &str) -> Vec<String> {
    let raw: Vec<String> = csv
        .split([',', ';', '\n', '\r', '，', '；'])
        .map(ToString::to_string)
        .collect();
    normalize_rule_apps(&raw)
}

/// 判断单条规则是否对指定前台进程生效。
#[inline]
pub fn rule_applies_to_process(rule: &TextExpanderRule, lower_exe_name: &str) -> bool {
    rule.app_scope_mode.applies_to(&rule.apps, lower_exe_name)
}

/// 模块级最高一票否决权判定：
/// 只要进程命中内置 11 个敏感进程（`auto_exclude_sensitive_apps == true`）或命中全局 `excluded_processes`，
/// 无条件返回 `true`（一票否决），**严禁任何单条规则的 `AppScopeMode::Whitelist` 绕过**！
pub fn is_globally_vetoed_process(settings: &TextExpanderSettings, process_name: &str) -> bool {
    let target = strip_process_name(process_name);
    if target.is_empty() {
        return false;
    }
    if settings.auto_exclude_sensitive_apps
        && DEFAULT_SENSITIVE_PROCESSES
            .iter()
            .any(|&p| process_name_equals(p, target))
    {
        return true;
    }
    settings
        .excluded_processes
        .iter()
        .any(|p| process_name_equals(p, target))
}

/// `#523` 多态作用域冲突判定：
/// - `Whitelist` vs `Whitelist`：仅当两者 `apps` 存在交集时冲突（不同应用允许同一触发词共存）；
/// - `Whitelist` vs `All` / `Blacklist`：不冲突（允许白名单覆盖全局默认或黑名单兜底）；
/// - `All` vs `All` / `All` vs `Blacklist` / `Blacklist` vs `Blacklist`：冲突（存在未排除应用内兜底歧义）。
pub fn rules_have_scope_conflict(a: &TextExpanderRule, b: &TextExpanderRule) -> bool {
    match (a.app_scope_mode, b.app_scope_mode) {
        (AppScopeMode::Whitelist, AppScopeMode::Whitelist) => a
            .apps
            .iter()
            .any(|pa| b.apps.iter().any(|pb| process_name_equals(pa, pb))),
        (AppScopeMode::Whitelist, _) | (_, AppScopeMode::Whitelist) => false,
        _ => true,
    }
}

pub fn clamp_external_script_timeout_ms(timeout_ms: u32) -> u32 {
    timeout_ms.clamp(EXTERNAL_SCRIPT_MIN_TIMEOUT_MS, EXTERNAL_SCRIPT_MAX_TIMEOUT_MS)
}

pub fn normalize_script_language(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pwsh" | "ps7" => "pwsh".to_string(),
        "python" | "py" | "python3" => "python".to_string(),
        "node" | "nodejs" | "js" => "node".to_string(),
        "ahk" | "autohotkey" => "ahk".to_string(),
        "auto" => "auto".to_string(),
        "custom" => "custom".to_string(),
        _ => "powershell".to_string(),
    }
}

/// 解析兼容 JSON 对象到 `TextExpanderRule`（兼容 `apps` 为数组或逗号字符串、兼容缺省 `mode`）。
pub fn parse_rule_from_json(value: &Value) -> Result<TextExpanderRule, &'static str> {
    let Some(obj) = value.as_object() else {
        return Err("invalid_rule");
    };
    let Some(trigger) = obj.get("trigger").and_then(Value::as_str) else {
        return Err("invalid_rule");
    };
    if trigger.is_empty() {
        return Err("empty_trigger");
    }

    let match_mode = match obj.get("matchMode") {
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "wildcard" | "glob" | "1" => MatchMode::Wildcard,
            "regex" | "regexp" | "2" => MatchMode::Regex,
            _ => MatchMode::Exact,
        },
        Some(Value::Number(n)) => match n.as_i64() {
            Some(1) => MatchMode::Wildcard,
            Some(2) => MatchMode::Regex,
            _ => MatchMode::Exact,
        },
        _ => MatchMode::Exact,
    };

    let content_mode = match obj.get("contentMode") {
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "lua" | "lua_inline" | "1" => ContentMode::Lua,
            "external_script" | "external" | "script" | "2" => ContentMode::ExternalScript,
            _ => ContentMode::Text,
        },
        Some(Value::Number(n)) => match n.as_i64() {
            Some(1) => ContentMode::Lua,
            Some(2) => ContentMode::ExternalScript,
            _ => ContentMode::Text,
        },
        _ => ContentMode::Text,
    };

    let replacement = match obj.get("replacement").and_then(Value::as_str) {
        Some(s) => s.to_string(),
        None if content_mode == ContentMode::Text => return Err("invalid_rule"),
        None => String::new(),
    };

    let default_mode = if match_mode == MatchMode::Exact {
        TriggerMode::Immediate
    } else {
        TriggerMode::Delimiter
    };
    let mode = match obj.get("mode") {
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "delimiter" | "boundary" | "1" => TriggerMode::Delimiter,
            "immediate" | "instant" | "0" => TriggerMode::Immediate,
            _ => default_mode,
        },
        Some(Value::Number(n)) => match n.as_i64() {
            Some(1) => TriggerMode::Delimiter,
            Some(0) => TriggerMode::Immediate,
            _ => default_mode,
        },
        _ => default_mode,
    };

    let app_scope_mode = match obj.get("appScopeMode") {
        Some(Value::String(s)) => AppScopeMode::parse_loose(s),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(1) => AppScopeMode::Whitelist,
            Some(2) => AppScopeMode::Blacklist,
            _ => AppScopeMode::All,
        },
        _ => AppScopeMode::All,
    };

    let apps = if app_scope_mode == AppScopeMode::All {
        Vec::new()
    } else {
        match obj.get("apps") {
            Some(Value::Array(arr)) => {
                let raw: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
                normalize_rule_apps(&raw)
            }
            Some(Value::String(csv)) => parse_rule_apps_string(csv),
            _ => Vec::new(),
        }
    };

    let mut external_script = TextExpanderExternalScript::default();
    if let Some(ext) = obj.get("externalScript").and_then(Value::as_object) {
        if let Some(lang) = ext
            .get("language")
            .or_else(|| ext.get("interpreter"))
            .and_then(Value::as_str)
        {
            external_script.language = normalize_script_language(lang);
        }
        if let Some(code) = ext
            .get("code")
            .or_else(|| ext.get("scriptCode"))
            .and_then(Value::as_str)
        {
            external_script.code = code.to_string();
        }
        if let Some(path) = ext
            .get("interpreterPath")
            .or_else(|| ext.get("externalInterpreterPath"))
            .and_then(Value::as_str)
        {
            external_script.interpreter_path = path.trim().to_string();
        }
        if let Some(ms) = ext.get("timeoutMs").and_then(Value::as_u64) {
            external_script.timeout_ms = clamp_external_script_timeout_ms(ms as u32);
        }
    }

    Ok(TextExpanderRule {
        id: obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        trigger: trigger.to_string(),
        replacement,
        label: obj
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        mode,
        case_sensitive: obj
            .get("caseSensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        hit_count: obj.get("hitCount").and_then(Value::as_u64).unwrap_or(0) as u32,
        fullwidth_sensitive: obj
            .get("fullwidthSensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        keep_delimiter: obj
            .get("keepDelimiter")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        match_mode,
        content_mode,
        lua_script: obj
            .get("luaScript")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        external_script,
        app_scope_mode,
        apps,
    })
}

/// 校验单条规则合法性（空触发词、换行、超长、裸通配符、非法正则、空白作用域应用表等）。
pub fn validate_rule_candidate(rule: &TextExpanderRule) -> Result<(), &'static str> {
    if rule.trigger.is_empty() {
        return Err("empty_trigger");
    }
    if rule.trigger.chars().any(|c| c == '\r' || c == '\n') {
        return Err("trigger_invalid_newline");
    }
    let char_len = rule.trigger.chars().count();
    match rule.match_mode {
        MatchMode::Regex => {
            if char_len > MAX_REGEX_PATTERN_LEN {
                return Err("trigger_too_long");
            }
            crate::matcher::validate_regex_pattern(&rule.trigger, rule.case_sensitive)?;
        }
        MatchMode::Wildcard => {
            if char_len > MAX_BUFFER_LEN {
                return Err("trigger_too_long");
            }
            if !rule.trigger.chars().any(|c| c != '*' && c != '?') {
                return Err("wildcard_needs_literal");
            }
        }
        MatchMode::Exact => {
            if char_len > MAX_BUFFER_LEN {
                return Err("trigger_too_long");
            }
        }
    }

    match rule.content_mode {
        ContentMode::Lua if rule.lua_script.trim().is_empty() => return Err("empty_lua_script"),
        ContentMode::ExternalScript if rule.external_script.code.trim().is_empty() => {
            return Err("empty_external_script");
        }
        _ => {}
    }

    if rule.app_scope_mode != AppScopeMode::All && rule.apps.is_empty() {
        return Err("empty_scope_apps");
    }
    Ok(())
}

/// 检查候选规则是否与现有规则集发生精确冲突（遵守 `#523` 跨应用白名单共存原则）。
pub fn has_duplicate_trigger(rules: &[TextExpanderRule], candidate: &TextExpanderRule) -> bool {
    for existing in rules {
        if !candidate.id.is_empty() && existing.id == candidate.id {
            continue;
        }
        if existing.mode != candidate.mode || existing.match_mode != candidate.match_mode {
            continue;
        }
        if !rules_have_scope_conflict(existing, candidate) {
            continue;
        }
        if candidate.match_mode == MatchMode::Regex {
            if existing.trigger == candidate.trigger {
                return true;
            }
            continue;
        }
        let strict_case = candidate.case_sensitive && existing.case_sensitive;
        let strict_fw = candidate.fullwidth_sensitive && existing.fullwidth_sensitive;
        if crate::matcher::normalize_rule_string(&existing.trigger, strict_case, strict_fw)
            == crate::matcher::normalize_rule_string(&candidate.trigger, strict_case, strict_fw)
        {
            return true;
        }
    }
    false
}
