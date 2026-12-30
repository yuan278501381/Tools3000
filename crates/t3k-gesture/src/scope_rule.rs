//! 按进程 / 窗口类 / 窗口标题 / 全屏多态作用域分发规则引擎。
//!
//! 严格对照原 C++ `src/gesture/ScopeRule.{h,cpp}`：
//! - 优先级：窗口句柄 > 窗口标题 > 窗口类名 > 桌面/任务栏 > 显式进程规则 > 内置浏览器通用 (`"browser"`) > 全局默认 (`""`)；
//! - 线性时间通配符匹配（免疫 ReDoS）+ 全屏游戏自动免打扰裁决。

use std::sync::Mutex;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::constants::{DESKTOP_SPECIAL_PROFILE_NAME, TASKBAR_SPECIAL_PROFILE_NAME};

/// 作用域规则匹配模式（同时兼容 C++ 整数 `0/1/2` 与字符串格式）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum MatchMode {
    #[default]
    Exact = 0,
    Wildcard = 1,
    Regex = 2,
    Contains = 3,
}

impl MatchMode {
    pub const fn to_cpp_index(self) -> u8 {
        match self {
            Self::Exact => 0,
            Self::Wildcard => 1,
            Self::Regex => 2,
            Self::Contains => 3,
        }
    }

    pub const fn from_cpp_index(idx: i64) -> Self {
        match idx {
            1 => Self::Wildcard,
            2 => Self::Regex,
            3 => Self::Contains,
            _ => Self::Exact,
        }
    }
}

impl<'de> Deserialize<'de> for MatchMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let v = Value::deserialize(deserializer)?;
        if let Some(n) = v.as_i64() {
            return Ok(Self::from_cpp_index(n));
        }
        if let Some(s) = v.as_str() {
            return Ok(match s.trim().to_ascii_lowercase().as_str() {
                "wildcard" | "1" => Self::Wildcard,
                "regex" | "2" => Self::Regex,
                "contains" | "3" => Self::Contains,
                _ => Self::Exact,
            });
        }
        Ok(Self::Exact)
    }
}

/// 作用域规则生效动作（同时兼容 C++ 整数 `0/1/2` 与字符串格式）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RuleEffect {
    #[default]
    Enable = 0,
    Disable = 1,
    UseProfile = 2,
}

impl RuleEffect {
    pub const fn to_cpp_index(self) -> u8 {
        match self {
            Self::Enable => 0,
            Self::Disable => 1,
            Self::UseProfile => 2,
        }
    }

    pub const fn from_cpp_index(idx: i64) -> Self {
        match idx {
            1 => Self::Disable,
            2 => Self::UseProfile,
            _ => Self::Enable,
        }
    }
}

impl<'de> Deserialize<'de> for RuleEffect {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let v = Value::deserialize(deserializer)?;
        if let Some(n) = v.as_i64() {
            return Ok(Self::from_cpp_index(n));
        }
        if let Some(s) = v.as_str() {
            return Ok(match s.trim().to_ascii_lowercase().as_str() {
                "disable" | "1" => Self::Disable,
                "use_profile" | "useprofile" | "2" => Self::UseProfile,
                _ => Self::Enable,
            });
        }
        Ok(Self::Enable)
    }
}

/// 单条作用域规则。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeRule {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub process_name: String,
    #[serde(default)]
    pub window_class: String,
    #[serde(default)]
    pub window_title: String,
    #[serde(default)]
    pub window_handle: usize,
    #[serde(default)]
    pub match_mode: MatchMode,
    #[serde(default)]
    pub effect: RuleEffect,
    #[serde(default)]
    pub profile_name: String,
}

const fn default_true() -> bool {
    true
}

/// 待评估的窗口上下文（零 Win32 阻塞依赖）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowScopeContext {
    pub hwnd: usize,
    pub process_name: String,
    pub class_name: String,
    pub window_title: String,
    pub is_desktop: bool,
    pub is_taskbar: bool,
    pub is_fullscreen_or_game: bool,
}

/// 线性时间大小写不敏感通配符匹配（`*` / `?`，免疫 ReDoS）。
pub fn wildcard_match_ignore_case(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn match_single_token(mode: MatchMode, rule_val: &str, actual: &str) -> bool {
    match mode {
        MatchMode::Exact => {
            rule_val.eq_ignore_ascii_case(actual)
                || rule_val.to_lowercase() == actual.to_lowercase()
        }
        MatchMode::Wildcard => wildcard_match_ignore_case(rule_val, actual),
        MatchMode::Regex | MatchMode::Contains => {
            if rule_val.contains('*') || rule_val.contains('?') {
                wildcard_match_ignore_case(rule_val, actual)
            } else {
                actual.to_lowercase().contains(&rule_val.to_lowercase())
            }
        }
    }
}

fn match_field(mode: MatchMode, rule_val: &str, actual: &str) -> bool {
    if rule_val.contains(';') || rule_val.contains(',') {
        return rule_val
            .split([';', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|tok| match_single_token(mode, tok, actual));
    }
    match_single_token(mode, rule_val.trim(), actual)
}

impl ScopeRule {
    /// 导出与原版 C++ `config.json` 与 GPUI 设置页 100% 兼容的作用域规则 JSON（整数 `matchMode`/`effect`）。
    pub fn to_compat_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "enabled": self.enabled,
            "processName": self.process_name,
            "windowClass": self.window_class,
            "windowTitle": self.window_title,
            "windowHandle": self.window_handle,
            "matchMode": self.match_mode.to_cpp_index(),
            "effect": self.effect.to_cpp_index(),
            "profileName": self.profile_name,
        })
    }

    pub fn matches(&self, ctx: &WindowScopeContext) -> bool {
        if !self.enabled {
            return false;
        }
        let has_any = self.window_handle != 0
            || !self.process_name.is_empty()
            || !self.window_class.is_empty()
            || !self.window_title.is_empty();
        if !has_any {
            return false;
        }
        if self.window_handle != 0 && self.window_handle != ctx.hwnd {
            return false;
        }
        if !self.process_name.is_empty() {
            let proc_base = ctx
                .process_name
                .rsplit_once(['\\', '/'])
                .map_or(ctx.process_name.as_str(), |(_, f)| f);
            if !match_field(self.match_mode, &self.process_name, proc_base) {
                return false;
            }
        }
        if !self.window_class.is_empty()
            && !match_field(self.match_mode, &self.window_class, &ctx.class_name)
        {
            return false;
        }
        if !self.window_title.is_empty()
            && !match_field(self.match_mode, &self.window_title, &ctx.window_title)
        {
            return false;
        }
        true
    }
}

/// 判定进程名是否属于主流桌面浏览器（对齐 `v1.7.25` 全部 22 款浏览器名单与 Issue #481 同构 SSOT）。
pub fn is_known_browser_process_name(process_name: &str) -> bool {
    let base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f)
        .trim()
        .to_ascii_lowercase();
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    matches!(
        stem,
        "chrome"
            | "msedge"
            | "firefox"
            | "brave"
            | "vivaldi"
            | "opera"
            | "arc"
            | "zen"
            | "floorp"
            | "librewolf"
            | "waterfox"
            | "chromium"
            | "thorium"
            | "centbrowser"
            | "360chrome"
            | "360chromex"
            | "360se"
            | "qqbrowser"
            | "sogouexplorer"
            | "quark"
            | "yandex"
            | "iexplore"
    )
}

#[derive(Default)]
struct ScopeRuleState {
    rules: Vec<ScopeRule>,
    browser_fallback_enabled: bool,
    auto_bypass_fullscreen: bool,
}

/// 多态作用域规则分发引擎。
pub struct ScopeRuleEngine {
    state: Mutex<ScopeRuleState>,
}

impl Default for ScopeRuleEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ScopeRuleEngine {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ScopeRuleState {
                rules: Vec::new(),
                browser_fallback_enabled: true,
                auto_bypass_fullscreen: true,
            }),
        }
    }

    pub fn set_browser_fallback_enabled(&self, enabled: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .browser_fallback_enabled = enabled;
    }

    pub fn set_auto_bypass_fullscreen(&self, enabled: bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .auto_bypass_fullscreen = enabled;
    }

    pub fn set_rules(&self, rules: Vec<ScopeRule>) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).rules = rules;
    }

    pub fn add_rule(&self, rule: ScopeRule) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.rules.retain(|r| r.id != rule.id);
        guard.rules.push(rule);
    }

    pub fn remove_rule(&self, rule_id: &str) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rules
            .retain(|r| r.id != rule_id);
    }

    pub fn get_rules(&self) -> Vec<ScopeRule> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rules
            .clone()
    }

    /// 评估窗口应使用的 Profile 名称：
    /// - `Some("")`：全局默认 Profile；
    /// - `Some("browser" | ...)`：专属 Profile；
    /// - `None`：当前窗口禁用手势。
    pub fn evaluate(&self, ctx: &WindowScopeContext) -> Option<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());

        let eval_tier = |predicate: fn(&ScopeRule) -> bool| -> Option<Option<String>> {
            for r in &guard.rules {
                if !r.enabled || !predicate(r) || !r.matches(ctx) {
                    continue;
                }
                return match r.effect {
                    RuleEffect::Disable => Some(None),
                    RuleEffect::UseProfile => Some(Some(r.profile_name.clone())),
                    RuleEffect::Enable => Some(Some(String::new())),
                };
            }
            None
        };

        // 1. 窗口句柄规则（最高优先级）
        if let Some(res) = eval_tier(|r| r.window_handle != 0) {
            return res;
        }
        // 2. 窗口标题规则
        if let Some(res) = eval_tier(|r| r.window_handle == 0 && !r.window_title.is_empty()) {
            return res;
        }
        // 3. 窗口类名规则
        if let Some(res) = eval_tier(|r| {
            r.window_handle == 0 && r.window_title.is_empty() && !r.window_class.is_empty()
        }) {
            return res;
        }
        // 4. 桌面 / 任务栏特殊目标
        if ctx.is_desktop {
            return Some(DESKTOP_SPECIAL_PROFILE_NAME.to_string());
        }
        if ctx.is_taskbar {
            return Some(TASKBAR_SPECIAL_PROFILE_NAME.to_string());
        }
        // 5. 显式进程规则
        if let Some(res) = eval_tier(|r| {
            r.window_handle == 0
                && r.window_title.is_empty()
                && r.window_class.is_empty()
                && !r.process_name.is_empty()
        }) {
            return res;
        }
        // 6. 全屏/独占游戏自动免打扰（用户未显式配置专属规则时生效）
        if guard.auto_bypass_fullscreen && ctx.is_fullscreen_or_game {
            return None;
        }
        // 7. 内置浏览器通用兜底 ("browser")
        if guard.browser_fallback_enabled && is_known_browser_process_name(&ctx.process_name) {
            return Some("browser".to_string());
        }
        // 8. 全局默认
        Some(String::new())
    }
}
