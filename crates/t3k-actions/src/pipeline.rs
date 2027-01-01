//! `ActionPipelineEngine` 4 段式动作流状态机（条件 / 变量插值 / 步骤编排 / 错误中止）与超级面板上下文推荐。
//!
//! 1:1 对齐 `main:src/core/commands/ActionPipelineEngine.cpp`：
//! - 完整 `WorkflowDefinition`（含 `luaScript` / `externalScript` / `externalInterpreterPath` 与 `input`/`output`/`sceneTag` 序列化）；
//! - 40+ 标准文本/文件/图像/脚本步骤与 `lua:<name>` 前缀分发及 `region_capture` 选区触发钩子；
//! - `/workflows/presetOverrides` 单源预设覆写与 `mouseDragTrigger` 去重；
//! - `workflow.getAll` 完整目录（`superPanelBuiltins` / `capabilities` / `detectedInterpreters` / `inputs` / `steps` / `outputs`）；
//! - `superpanel.recommend` 完整上下文推荐（含 6 项 `builtin_preset` + 4 项兜底工具 + `"id"` + `"contextPreview"`）。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;

use crate::constants::{
    CFG_WORKFLOWS_ITEMS, CFG_WORKFLOWS_PRESET_OVERRIDES, MAX_PIPELINE_STEPS,
    MAX_REGEX_PATTERN_BYTES, TRANSLATE_IN_PLACE_DEFAULT_HOTKEY, TRANSLATE_IN_PLACE_HOTKEY_PATH,
    TRANSLATE_IN_PLACE_PRESET_ALIAS, TRANSLATE_IN_PLACE_PRESET_ID, ZH_CONVERT_HOTKEY_ALIAS_PATH,
    ZH_CONVERT_HOTKEY_PATH, ZH_CONVERT_PRESET_ID,
};
use crate::script_runner::{
    ExternalScriptSpec, clamp_external_script_timeout_ms, effective_external_interpreter_path,
    external_script_spec_from_json, external_script_spec_to_json, normalize_external_interpreter,
    run_external_script_with_pipe,
};
use crate::text_transforms::{
    apply_wrap_template, base64_decode, base64_encode, clean_pdf_newlines,
    compute_word_count_summary, convert_timestamp_smart, dedupe_lines, extract_urls,
    interpolate_variables, lcmap_chinese_convert_fallback, looks_like_code_or_json, looks_like_url,
    normalize_punctuation, normalize_spaces, parse_file_paths_input, run_file_hash_step,
    sort_lines, strip_markdown, to_camel_case, to_constant_case, to_kebab_case, to_pascal_case,
    to_snake_case, url_decode_utf8, url_encode_utf8,
};

/// 4 段式动作流生命周期阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineStage {
    /// 段 1：触发条件与进程白/黑名单门禁校验。
    TriggerCondition,
    /// 段 2：输入源采集与变量上下文装配。
    InputAcquisition,
    /// 段 3：有序步骤链执行（含变量插值与错误立即中止）。
    StepExecution,
    /// 段 4：输出动作分发。
    OutputDispatch,
    /// 执行完成。
    Completed,
    /// 中途条件跳过或错误中止。
    Aborted,
}

/// 段 1 条件判定规则（支持纯离线确定性求值）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowCondition {
    #[default]
    Always,
    NonEmpty,
    Contains {
        needle: String,
    },
    RegexMatch {
        pattern: String,
    },
    MinLength {
        min_chars: usize,
    },
    MaxLength {
        max_chars: usize,
    },
}

impl WorkflowCondition {
    pub fn evaluate(&self, input: &str) -> Result<bool, String> {
        match self {
            Self::Always => Ok(true),
            Self::NonEmpty => Ok(!input.trim().is_empty()),
            Self::Contains { needle } => Ok(input.contains(needle)),
            Self::RegexMatch { pattern } => {
                if pattern.len() > MAX_REGEX_PATTERN_BYTES {
                    return Err("condition_regex_too_long".to_string());
                }
                let re = Regex::new(pattern).map_err(|e| format!("condition_regex_error: {e}"))?;
                Ok(re.is_match(input))
            }
            Self::MinLength { min_chars } => Ok(input.chars().count() >= *min_chars),
            Self::MaxLength { max_chars } => Ok(input.chars().count() <= *max_chars),
        }
    }
}

/// 超级面板上下文场景枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionContextKind {
    #[default]
    General,
    SelectedText,
    UrlText,
    CodeOrJsonText,
    SelectedFiles,
    ClipboardImage,
}

/// 捕获的桌面上下文快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedContextSnapshot {
    pub kind: ActionContextKind,
    pub selected_text: String,
    pub selected_files: Vec<String>,
    pub clipboard_text: String,
    pub has_clipboard_image: bool,
    pub foreground_process: String,
    pub foreground_title: String,
    pub is_editable_focus: bool,
    pub cursor_x: i32,
    pub cursor_y: i32,
}

/// 4 段式动作流定义模型（1:1 对齐 `main:WorkflowDefinition`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinition {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin_preset: bool,
    #[serde(default = "default_input_source", alias = "input")]
    pub input_source: String,
    #[serde(default)]
    pub condition: WorkflowCondition,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default = "default_output_action", alias = "output")]
    pub output_action: String,
    #[serde(default = "default_target_lang")]
    pub target_lang: String,
    #[serde(default)]
    pub hotkey: String,
    #[serde(default)]
    pub app_whitelist: Vec<String>,
    #[serde(default)]
    pub app_blacklist: Vec<String>,
    #[serde(default)]
    pub lua_script: String,
    #[serde(default)]
    pub external_script: ExternalScriptSpec,
    #[serde(default)]
    pub external_interpreter_path: String,
    #[serde(default)]
    pub mouse_drag_trigger: String,
    #[serde(default)]
    pub step_pattern: String,
    #[serde(default)]
    pub step_replacement: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub variables: HashMap<String, String>,
}

fn default_icon() -> String {
    "zap".to_string()
}
fn default_true() -> bool {
    true
}
fn default_input_source() -> String {
    "selected_text".to_string()
}
fn default_output_action() -> String {
    "copy_clipboard".to_string()
}
fn default_target_lang() -> String {
    "auto".to_string()
}

impl Default for WorkflowDefinition {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            icon: default_icon(),
            enabled: true,
            builtin_preset: false,
            input_source: default_input_source(),
            condition: WorkflowCondition::Always,
            steps: Vec::new(),
            output_action: default_output_action(),
            target_lang: default_target_lang(),
            hotkey: String::new(),
            app_whitelist: Vec::new(),
            app_blacklist: Vec::new(),
            lua_script: String::new(),
            external_script: ExternalScriptSpec::default(),
            external_interpreter_path: String::new(),
            mouse_drag_trigger: String::new(),
            step_pattern: String::new(),
            step_replacement: String::new(),
            category: String::new(),
            variables: HashMap::new(),
        }
    }
}

/// 根据 `inputSource` 推导场景标签 (`sceneTag`)。
pub fn derive_scene_tag(input_source: &str) -> &'static str {
    match input_source.trim() {
        "selected_text" => "selected_text",
        "selected_files" => "selected_files",
        "region_capture" => "region_capture",
        "clipboard" => "clipboard",
        _ => "smart_auto",
    }
}

/// 规范化动作流分组标签（去首尾空白、上限 32 字节 UTF-8 安全截断）。
pub fn normalize_category(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() <= 32 {
        return trimmed.to_string();
    }
    let mut cut = 32;
    while cut > 0 && !trimmed.is_char_boundary(cut) {
        cut -= 1;
    }
    trimmed[..cut].to_string()
}

fn normalize_trigger_as_input_source(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "clipboard" => Some("clipboard"),
        "selected_text" => Some("selected_text"),
        "smart_auto" => Some("smart_auto"),
        "selected_files" => Some("selected_files"),
        "region_capture" => Some("region_capture"),
        _ => None,
    }
}

/// 将任意工作流 JSON（兼容 `input`/`inputSource`/`trigger`、`output`/`outputAction` 及扁平外部脚本草稿字段）解析为 `WorkflowDefinition`。
pub fn workflow_from_json(val: &Value) -> WorkflowDefinition {
    let Some(obj) = val.as_object() else {
        return WorkflowDefinition::default();
    };
    let mut wf = WorkflowDefinition {
        id: obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        name: obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        description: obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        icon: obj
            .get("icon")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("zap")
            .to_string(),
        enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        builtin_preset: obj
            .get("builtinPreset")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        input_source: obj
            .get("input")
            .or_else(|| obj.get("inputSource"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                obj.get("trigger")
                    .and_then(Value::as_str)
                    .and_then(normalize_trigger_as_input_source)
            })
            .unwrap_or("selected_text")
            .to_string(),
        condition: obj
            .get("condition")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
        steps: obj
            .get("steps")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        output_action: obj
            .get("output")
            .or_else(|| obj.get("outputAction"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("copy_clipboard")
            .to_string(),
        target_lang: obj
            .get("targetLang")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .to_string(),
        hotkey: obj
            .get("hotkey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        app_whitelist: parse_normalized_app_list_json(obj.get("appWhitelist")),
        app_blacklist: parse_normalized_app_list_json(obj.get("appBlacklist")),
        lua_script: obj
            .get("luaScript")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        external_script: obj
            .get("externalScript")
            .map(external_script_spec_from_json)
            .unwrap_or_default(),
        external_interpreter_path: String::new(),
        mouse_drag_trigger: normalize_mouse_drag_trigger(
            obj.get("mouseDragTrigger")
                .and_then(Value::as_str)
                .unwrap_or(""),
        ),
        step_pattern: obj
            .get("stepPattern")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        step_replacement: obj
            .get("stepReplacement")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        category: normalize_category(obj.get("category").and_then(Value::as_str).unwrap_or("")),
        variables: obj
            .get("variables")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
    };

    // 兼容顶层扁平外部脚本字段（与编辑器草稿及 main:workflowFromJson 完全一致）
    if let Some(interp) = obj.get("externalInterpreter").and_then(Value::as_str) {
        wf.external_script.interpreter = normalize_external_interpreter(interp);
    }
    if let Some(sp) = obj.get("externalScriptPath").and_then(Value::as_str) {
        wf.external_script.script_path = sp.trim().to_string();
    }
    if let Some(code) = obj
        .get("externalScriptBody")
        .or_else(|| obj.get("externalScriptCode"))
        .and_then(Value::as_str)
    {
        wf.external_script.script_code = code.to_string();
    }
    if let Some(args) = obj
        .get("externalScriptArgs")
        .or_else(|| obj.get("externalArgs"))
        .and_then(Value::as_str)
    {
        wf.external_script.args = args.to_string();
    }
    if let Some(ms) = obj.get("externalTimeoutMs").and_then(Value::as_u64) {
        wf.external_script.timeout_ms = clamp_external_script_timeout_ms(ms as u32);
    }
    let mut top_interp = obj
        .get("externalInterpreterPath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if top_interp.is_empty() {
        top_interp = effective_external_interpreter_path(&wf.external_script);
    }
    wf.external_interpreter_path = top_interp.clone();
    wf.external_script.external_interpreter_path = top_interp.clone();
    wf.external_script.interpreter_path = top_interp;
    wf
}

/// 将 `WorkflowDefinition` 序列化为 1:1 对齐 `main:workflowToJson` 的标准 JSON（同时提供 `input`/`output`/`sceneTag` 与 `inputSource`/`outputAction`）。
pub fn workflow_to_json(wf: &WorkflowDefinition) -> Value {
    let mut eff_interp = wf.external_interpreter_path.trim().to_string();
    if eff_interp.is_empty() {
        eff_interp = effective_external_interpreter_path(&wf.external_script);
    }
    let mut synced_ext = wf.external_script.clone();
    synced_ext.external_interpreter_path = eff_interp.clone();
    synced_ext.interpreter_path = eff_interp.clone();

    json!({
        "id": wf.id,
        "name": wf.name,
        "description": wf.description,
        "icon": wf.icon,
        "enabled": wf.enabled,
        "builtinPreset": wf.builtin_preset,
        "input": wf.input_source,
        "inputSource": wf.input_source,
        "sceneTag": derive_scene_tag(&wf.input_source),
        "steps": wf.steps,
        "output": wf.output_action,
        "outputAction": wf.output_action,
        "targetLang": wf.target_lang,
        "hotkey": wf.hotkey,
        "appWhitelist": wf.app_whitelist,
        "appBlacklist": wf.app_blacklist,
        "luaScript": wf.lua_script,
        "externalScript": external_script_spec_to_json(&synced_ext),
        "externalInterpreterPath": eff_interp,
        "mouseDragTrigger": normalize_mouse_drag_trigger(&wf.mouse_drag_trigger),
        "stepPattern": wf.step_pattern,
        "stepReplacement": wf.step_replacement,
        "category": normalize_category(&wf.category),
        "condition": wf.condition,
        "variables": wf.variables,
    })
}

/// 单步执行轨迹记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepExecutionTrace {
    pub step_name: String,
    pub success: bool,
    pub error: String,
    pub elapsed_ms: u64,
}

/// 4 段式动作流执行结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineExecutionResult {
    #[serde(default)]
    pub id: String,
    pub success: bool,
    pub stage_reached: Option<PipelineStage>,
    pub output: String,
    pub output_action: String,
    #[serde(default)]
    pub provider_used: String,
    pub error: String,
    pub failed_step: String,
    pub aborted_on_error: bool,
    pub skipped_by_condition: bool,
    pub elapsed_ms: u64,
    pub step_traces: Vec<StepExecutionTrace>,
}

/// 超级面板推荐动作胶囊。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedActionChip {
    pub action_id: String,
    pub label: String,
    pub subtitle: String,
    pub icon: String,
    pub category: String,
    pub priority: i32,
    pub builtin_id: String,
    pub workflow_category: String,
}

/// 超级面板内置项静态规格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuperPanelBuiltinSpec {
    pub id: &'static str,
    pub action_id: &'static str,
    pub group: &'static str,
    pub icon: &'static str,
    pub zh_title: &'static str,
    pub en_title: &'static str,
    pub zh_desc: &'static str,
    pub en_desc: &'static str,
    pub trigger_scene: &'static str,
    pub trigger_hint_zh: &'static str,
    pub trigger_hint_en: &'static str,
}

/// 16 项纯净超级面板内置项单一事实源（1:1 对齐 `main:kSuperPanelBuiltinCatalog`）。
pub const SUPER_PANEL_BUILTIN_CATALOG: &[SuperPanelBuiltinSpec] = &[
    SuperPanelBuiltinSpec { id: "sp.tool.screenshot", action_id: "builtin.screenshot", group: "tools", icon: "camera", zh_title: "智能屏幕截图", en_title: "Smart Screenshot", zh_desc: "标注、贴图、锤子长截图与录屏", en_desc: "Capture, annotate, scroll or pin", trigger_scene: "always", trigger_hint_zh: "快捷工具", trigger_hint_en: "Always" },
    SuperPanelBuiltinSpec { id: "sp.tool.search", action_id: "builtin.toggle_search", group: "tools", icon: "search", zh_title: "全局极速秒搜", en_title: "Instant Global Search", zh_desc: "全盘文件、应用与快捷计算", en_desc: "Files, apps, calculator & folders", trigger_scene: "always", trigger_hint_zh: "快捷工具", trigger_hint_en: "Always" },
    SuperPanelBuiltinSpec { id: "sp.tool.clipboard", action_id: "builtin.clipboard_history", group: "tools", icon: "clipboard-list", zh_title: "历史剪贴板", en_title: "Clipboard History", zh_desc: "极速检索最近 5000 条记录", en_desc: "Search recent 5000 clips", trigger_scene: "always", trigger_hint_zh: "快捷工具", trigger_hint_en: "Always" },
    SuperPanelBuiltinSpec { id: "sp.tool.todo", action_id: "builtin.open_todo", group: "tools", icon: "check-square", zh_title: "待办清单 To Do", en_title: "Open To Do", zh_desc: "纯 Rust 极速独立任务中心", en_desc: "Manage My Day & planned tasks", trigger_scene: "always", trigger_hint_zh: "快捷工具", trigger_hint_en: "Always" },
    SuperPanelBuiltinSpec { id: "sp.tool.window_switch", action_id: "builtin.window_quick_switch", group: "tools", icon: "layers", zh_title: "窗口极速切换器", en_title: "Window Quick Switch", zh_desc: "跨桌面直达任意活跃窗口", en_desc: "Jump across open windows", trigger_scene: "always", trigger_hint_zh: "快捷工具", trigger_hint_en: "Always" },
    SuperPanelBuiltinSpec { id: "sp.ctx.open_url", action_id: "builtin.open_url", group: "context", icon: "external-link", zh_title: "打开网页链接", en_title: "Open URL", zh_desc: "浏览器直达当前网址", en_desc: "Launch link in browser", trigger_scene: "url_text", trigger_hint_zh: "已识别网址", trigger_hint_en: "Selected URL" },
    SuperPanelBuiltinSpec { id: "sp.ctx.quick_translate", action_id: "builtin.quick_translate", group: "context", icon: "sparkles", zh_title: "划词翻译浮窗", en_title: "Quick Translate Popup", zh_desc: "光标旁即时译文、朗读查词与展开多引擎对照", en_desc: "Instant popup with TTS, dictionary & multi-engine view", trigger_scene: "selected_text", trigger_hint_zh: "选中文本", trigger_hint_en: "Selected Text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.web_search", action_id: "builtin.web_search", group: "context", icon: "search", zh_title: "网页搜索选中词", en_title: "Web Search Selection", zh_desc: "使用默认搜索引擎直达", en_desc: "Search selected text on web", trigger_scene: "selected_text", trigger_hint_zh: "选中文本", trigger_hint_en: "Selected Text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.base64_encode", action_id: "builtin.base64_encode", group: "context", icon: "code", zh_title: "Base64 编码复制", en_title: "Base64 Encode", zh_desc: "编码选中文本并写入剪贴板", en_desc: "Encode selection to Base64", trigger_scene: "selected_text", trigger_hint_zh: "选中文本", trigger_hint_en: "Selected Text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.url_encode", action_id: "builtin.url_encode", group: "context", icon: "link", zh_title: "URL 百分号编码", en_title: "URL Encode", zh_desc: "RFC 3986 安全编码复制", en_desc: "Percent-encode selection", trigger_scene: "selected_text", trigger_hint_zh: "选中文本", trigger_hint_en: "Selected Text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.quicklook", action_id: "builtin.quicklook", group: "context", icon: "eye", zh_title: "空格快速预览", en_title: "QuickLook Preview", zh_desc: "独立零连坐原生预览窗口", en_desc: "Open in isolated QuickLook sandbox", trigger_scene: "selected_files", trigger_hint_zh: "选中文件", trigger_hint_en: "Selected Files" },
    SuperPanelBuiltinSpec { id: "sp.ctx.pin_image_file", action_id: "builtin.pin_image_file", group: "context", icon: "pin", zh_title: "悬浮贴图置顶", en_title: "Pin Image On Top", zh_desc: "把选中图片直接贴在桌面", en_desc: "Pin selected image on screen", trigger_scene: "selected_image", trigger_hint_zh: "图片", trigger_hint_en: "Selected Image" },
    SuperPanelBuiltinSpec { id: "sp.ctx.picasa_viewer", action_id: "builtin.picasa_viewer", group: "context", icon: "image", zh_title: "极速看图打开", en_title: "Open in Picasa Viewer", zh_desc: "纯 Rust GPU 极速看图", en_desc: "View with native GPU image viewer", trigger_scene: "selected_image", trigger_hint_zh: "图片", trigger_hint_en: "Selected Image" },
    SuperPanelBuiltinSpec { id: "sp.ctx.file_locksmith", action_id: "builtin.file_locksmith", group: "context", icon: "lock-open", zh_title: "查看文件占用", en_title: "File Locksmith", zh_desc: "探测锁定进程并安全解除", en_desc: "Inspect processes locking this file", trigger_scene: "selected_files", trigger_hint_zh: "选中文件", trigger_hint_en: "Selected Files" },
    SuperPanelBuiltinSpec { id: "sp.ctx.copy_file_paths", action_id: "builtin.copy_file_paths", group: "context", icon: "copy", zh_title: "复制完整路径", en_title: "Copy Full Path", zh_desc: "写入纯文本路径到剪贴板", en_desc: "Copy absolute paths to clipboard", trigger_scene: "selected_files", trigger_hint_zh: "选中文件", trigger_hint_en: "Selected Files" },
    SuperPanelBuiltinSpec { id: "sp.ctx.paste_as_pin", action_id: "builtin.paste_as_pin", group: "context", icon: "pin", zh_title: "剪贴板图片贴图", en_title: "Pin Clipboard Image", zh_desc: "将截图悬浮置顶于屏幕", en_desc: "Pin clipboard image on screen", trigger_scene: "clipboard_image", trigger_hint_zh: "剪贴板图片", trigger_hint_en: "Clipboard Image" },
];

/// OCP 可扩展步骤函数类型（输入当前文本、工作流定义、动态插值变量表）。
pub type StepHandlerFn = Arc<
    dyn Fn(&str, &WorkflowDefinition, &HashMap<String, String>) -> Result<String, String>
        + Send
        + Sync,
>;

/// `lua:<name>` 命名 Lua 步骤执行钩子（由宿主绑定 Lua 运行时执行指定函数）。
pub type LuaNamedStepFn = Arc<
    dyn Fn(&str, &str, &WorkflowDefinition, &HashMap<String, String>) -> Result<String, String>
        + Send
        + Sync,
>;

/// `input_source == "region_capture"` 交互式选区截屏动作流派发钩子（由宿主唤起 P3 框选）。
pub type RegionWorkflowDispatcherFn =
    Arc<dyn Fn(&WorkflowDefinition, &DetectedContextSnapshot) -> Result<String, String> + Send + Sync>;

/// 段 2 动态输入采集钩子（当无显式输入且上下文文本为空时，即时采集当前前台选区或剪贴板）。
pub type InputCollectorFn = Arc<dyn Fn(&WorkflowDefinition) -> Option<String> + Send + Sync>;

/// 段 4 输出动作分发钩子（将最终文本写剪贴板、原位替换、弹译文窗、追加待办或打开链接）。
pub type OutputDispatcherFn =
    Arc<dyn Fn(&WorkflowDefinition, &DetectedContextSnapshot, &str) -> Result<(), String> + Send + Sync>;

fn normalize_exe_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let leaf = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    leaf.to_ascii_lowercase()
}

fn normalize_app_name_list(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for item in raw {
        let norm = normalize_exe_name(item);
        if !norm.is_empty() && seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    out
}

fn parse_normalized_app_list_json(val: Option<&Value>) -> Vec<String> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let raw: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    normalize_app_name_list(&raw)
}

fn escape_json_pointer_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

fn preset_override_pointer(preset_id: &str) -> String {
    format!(
        "{}/{}",
        CFG_WORKFLOWS_PRESET_OVERRIDES,
        escape_json_pointer_token(preset_id)
    )
}

fn build_preset_override_json(wf: &WorkflowDefinition) -> Value {
    json!({
        "enabled": wf.enabled,
        "hotkey": wf.hotkey.trim(),
        "mouseDragTrigger": normalize_mouse_drag_trigger(&wf.mouse_drag_trigger),
        "category": normalize_category(&wf.category),
        "appBlacklist": normalize_app_name_list(&wf.app_blacklist),
    })
}

/// 校验工作流是否允许在指定前台进程中运行（大小写不敏感白/黑名单判定）。
pub fn is_app_allowed_for_workflow(wf: &WorkflowDefinition, foreground_process: &str) -> bool {
    let norm_fg = normalize_exe_name(foreground_process);
    if !wf.app_blacklist.is_empty()
        && !norm_fg.is_empty()
        && wf
            .app_blacklist
            .iter()
            .any(|b| normalize_exe_name(b) == norm_fg)
    {
        return false;
    }
    if !wf.app_whitelist.is_empty() {
        if norm_fg.is_empty() {
            return false;
        }
        return wf
            .app_whitelist
            .iter()
            .any(|a| normalize_exe_name(a) == norm_fg);
    }
    true
}

/// 规范化鼠标直框拖拽触发器（硬护栏：裸左键/裸右键无修饰键一律拒绝）。
pub fn normalize_mouse_drag_trigger(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "none" || trimmed == "off" {
        return String::new();
    }
    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut button: Option<&'static str> = None;

    for token in trimmed.split('+').map(str::trim) {
        if token.is_empty() {
            return String::new();
        }
        match token {
            "ctrl" | "control" => has_ctrl = true,
            "alt" | "menu" => has_alt = true,
            "shift" => has_shift = true,
            "left" | "lbutton" | "mouse1" => {
                if button.is_some() {
                    return String::new();
                }
                button = Some("left");
            }
            "right" | "rbutton" | "mouse2" => {
                if button.is_some() {
                    return String::new();
                }
                button = Some("right");
            }
            "middle" | "mbutton" | "mouse3" => {
                if button.is_some() {
                    return String::new();
                }
                button = Some("middle");
            }
            "x1" | "mouse4" | "xbutton1" => {
                if button.is_some() {
                    return String::new();
                }
                button = Some("x1");
            }
            "x2" | "mouse5" | "xbutton2" => {
                if button.is_some() {
                    return String::new();
                }
                button = Some("x2");
            }
            _ => return String::new(),
        }
    }

    let Some(btn) = button else {
        return String::new();
    };
    if matches!(btn, "left" | "right") && !has_ctrl && !has_alt && !has_shift {
        return String::new();
    }
    let mut out = String::new();
    if has_ctrl {
        out.push_str("ctrl+");
    }
    if has_alt {
        out.push_str("alt+");
    }
    if has_shift {
        out.push_str("shift+");
    }
    out.push_str(btn);
    out
}

/// 智能桌面上下文分类（SSOT）。
pub fn classify_context(ctx: &DetectedContextSnapshot) -> ActionContextKind {
    if !ctx.selected_files.is_empty() {
        return ActionContextKind::SelectedFiles;
    }
    let trimmed = ctx.selected_text.trim();
    if !trimmed.is_empty() {
        if looks_like_url(trimmed) {
            return ActionContextKind::UrlText;
        }
        if looks_like_code_or_json(trimmed) {
            return ActionContextKind::CodeOrJsonText;
        }
        return ActionContextKind::SelectedText;
    }
    if ctx.has_clipboard_image {
        return ActionContextKind::ClipboardImage;
    }
    ActionContextKind::General
}

/// 将超级面板稳定内置 ID (`sp.*`) 解析为底层动作 ID (`builtin.*` / `preset.*`)。
pub fn resolve_super_panel_builtin_action_id(id_or_action: &str) -> String {
    let trimmed = id_or_action.trim();
    if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
        .iter()
        .find(|s| s.id == trimmed)
    {
        return spec.action_id.to_string();
    }
    match trimmed {
        "sp.tool.capture_ocr" => "preset.capture_ocr_copy".to_string(),
        "sp.tool.capture_translate" => "preset.capture_translate".to_string(),
        "sp.ctx.translate_replace" => TRANSLATE_IN_PLACE_PRESET_ID.to_string(),
        "sp.ctx.zh_convert" => ZH_CONVERT_PRESET_ID.to_string(),
        "sp.ctx.clean_copy" => "preset.clean_copy".to_string(),
        "sp.ctx.to_todo" => "preset.send_to_todo".to_string(),
        other => other.to_string(),
    }
}

fn canonical_preset_id(id: &str) -> String {
    if id == TRANSLATE_IN_PLACE_PRESET_ID || id == TRANSLATE_IN_PLACE_PRESET_ALIAS {
        TRANSLATE_IN_PLACE_PRESET_ID.to_string()
    } else {
        id.to_string()
    }
}

pub(crate) fn is_image_file_path(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    [
        ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".ico", ".tif", ".tiff", ".avif",
        ".heic", ".svg",
    ]
    .iter()
    .any(|ext| low.ends_with(ext))
}

pub(crate) fn truncate_preview_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut cut = max_bytes.saturating_sub(3);
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}...", &s[..cut])
}

/// 判断动作步骤在 `dry_run` 模式下是否属于会触发子进程、脚本、磁盘/剪贴板/网络/图像桥接的副作用步骤。
fn is_dry_run_side_effect_step(step_name: &str) -> bool {
    let trimmed = step_name.trim();
    trimmed.starts_with("lua:")
        || matches!(
            trimmed,
            "external_script"
                | "lua_inline"
                | "image_copy"
                | "image_save"
                | "image_translate"
                | "ocr"
                | "ocr_extract"
                | "ocr_vlm"
                | "qr_decode"
        )
}

/// 生成 `dry_run` 拦截副作用步骤后的纯静态执行计划摘要（零子进程/磁盘/剪贴板/网络副作用）。
fn format_dry_run_step_plan(step_name: &str, wf: &WorkflowDefinition, current_input: &str) -> String {
    let trimmed = step_name.trim();
    let input_chars = current_input.chars().count();
    if trimmed == "external_script" {
        let interp = normalize_external_interpreter(&wf.external_script.interpreter);
        format!(
            "[DRY-RUN PLAN] step=external_script interpreter={interp} (subprocess skipped; input_chars={input_chars})"
        )
    } else if trimmed == "lua_inline" || trimmed.starts_with("lua:") {
        format!(
            "[DRY-RUN PLAN] step={trimmed} (script skipped; input_chars={input_chars})"
        )
    } else {
        format!(
            "[DRY-RUN PLAN] step={trimmed} (side-effect skipped; input_chars={input_chars})"
        )
    }
}

/// 4 段式动作流与超级面板上下文推荐核心引擎。
pub struct ActionPipelineEngine {
    pub(crate) config: Arc<ConfigStore>,
    steps: Mutex<HashMap<String, StepHandlerFn>>,
    lua_named_handler: Mutex<Option<LuaNamedStepFn>>,
    region_dispatcher: Mutex<Option<RegionWorkflowDispatcherFn>>,
    input_collector: Mutex<Option<InputCollectorFn>>,
    output_dispatcher: Mutex<Option<OutputDispatcherFn>>,
}

impl ActionPipelineEngine {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        let engine = Self {
            config,
            steps: Mutex::new(HashMap::new()),
            lua_named_handler: Mutex::new(None),
            region_dispatcher: Mutex::new(None),
            input_collector: Mutex::new(None),
            output_dispatcher: Mutex::new(None),
        };
        engine.register_default_steps();
        engine
    }

    /// 注入段 2 实时输入源采集器（由 P1 宿主提供选区/剪贴板读取能力）。
    pub fn set_input_collector(&self, collector: InputCollectorFn) {
        *self
            .input_collector
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(collector);
    }

    /// 注入段 4 输出分发器（由 P1 宿主执行剪贴板写入、原位替换、弹译文窗、发待办或打开链接）。
    pub fn set_output_dispatcher(&self, dispatcher: OutputDispatcherFn) {
        *self
            .output_dispatcher
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(dispatcher);
    }

    /// 注入 `lua:<name>` 命名 Lua 函数步骤执行器（由 P1 宿主对接 Lua 沙箱）。
    pub fn set_lua_named_step_handler(&self, handler: LuaNamedStepFn) {
        *self
            .lua_named_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }

    /// 注入 `input_source == "region_capture"` 选区截屏动作流派发器（由 P1 宿主拉起 P3 框选）。
    pub fn set_region_workflow_dispatcher(&self, dispatcher: RegionWorkflowDispatcherFn) {
        *self
            .region_dispatcher
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(dispatcher);
    }

    /// 注册/扩展自定义处理步骤（OCP 开放封闭扩展点）。
    pub fn register_text_step<F>(&self, step_name: impl Into<String>, handler: F)
    where
        F: Fn(&str, &WorkflowDefinition, &HashMap<String, String>) -> Result<String, String>
            + Send
            + Sync
            + 'static,
    {
        let name = step_name.into();
        if name.is_empty() {
            return;
        }
        let mut g = match self.steps.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        g.insert(name, Arc::new(handler));
    }

    fn register_default_steps(&self) {
        self.register_text_step("trim_text", |in_s, _, _| Ok(in_s.trim().to_string()));
        self.register_text_step("clean_newlines", |in_s, _, _| Ok(clean_pdf_newlines(in_s)));
        self.register_text_step("normalize_spaces", |in_s, _, _| Ok(normalize_spaces(in_s)));
        self.register_text_step("normalize_punctuation", |in_s, _, _| {
            Ok(normalize_punctuation(in_s))
        });
        self.register_text_step("to_uppercase", |in_s, _, _| Ok(in_s.to_ascii_uppercase()));
        self.register_text_step("to_lowercase", |in_s, _, _| Ok(in_s.to_ascii_lowercase()));
        self.register_text_step("to_camel_case", |in_s, _, _| Ok(to_camel_case(in_s)));
        self.register_text_step("to_snake_case", |in_s, _, _| Ok(to_snake_case(in_s)));
        self.register_text_step("to_pascal_case", |in_s, _, _| Ok(to_pascal_case(in_s)));
        self.register_text_step("to_kebab_case", |in_s, _, _| Ok(to_kebab_case(in_s)));
        self.register_text_step("to_constant_case", |in_s, _, _| Ok(to_constant_case(in_s)));
        self.register_text_step("url_encode", |in_s, _, _| Ok(url_encode_utf8(in_s)));
        self.register_text_step("url_decode", |in_s, _, _| Ok(url_decode_utf8(in_s)));
        self.register_text_step("base64_encode", |in_s, _, _| Ok(base64_encode(in_s)));
        self.register_text_step("base64_decode", |in_s, _, _| {
            base64_decode(in_s).map_err(str::to_string)
        });
        self.register_text_step("extract_urls", |in_s, _, _| {
            let u = extract_urls(in_s);
            if u.is_empty() {
                Err("no_urls_found".to_string())
            } else {
                Ok(u)
            }
        });
        self.register_text_step("json_format", |in_s, _, _| {
            let v: Value =
                serde_json::from_str(in_s.trim()).map_err(|_| "invalid_json".to_string())?;
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
        });
        self.register_text_step("json_minify", |in_s, _, _| {
            let v: Value =
                serde_json::from_str(in_s.trim()).map_err(|_| "invalid_json".to_string())?;
            serde_json::to_string(&v).map_err(|e| e.to_string())
        });
        self.register_text_step("dedupe_lines", |in_s, _, _| Ok(dedupe_lines(in_s)));
        self.register_text_step("sort_lines", |in_s, _, _| Ok(sort_lines(in_s)));
        self.register_text_step("strip_markdown", |in_s, _, _| Ok(strip_markdown(in_s)));
        self.register_text_step("timestamp_convert", |in_s, _, _| {
            convert_timestamp_smart(in_s).map_err(str::to_string)
        });
        self.register_text_step("word_count", |in_s, _, _| {
            Ok(compute_word_count_summary(in_s))
        });
        self.register_text_step("regex_replace", |in_s, wf, vars| {
            if wf.step_pattern.is_empty() {
                return Err("regex_pattern_empty".to_string());
            }
            if wf.step_pattern.len() > MAX_REGEX_PATTERN_BYTES {
                return Err("regex_pattern_too_long".to_string());
            }
            let re = Regex::new(&wf.step_pattern).map_err(|e| format!("regex_error: {e}"))?;
            let repl = interpolate_variables(&wf.step_replacement, vars);
            Ok(re.replace_all(in_s, repl.as_str()).into_owned())
        });
        self.register_text_step("wrap_template", |in_s, wf, vars| {
            Ok(apply_wrap_template(in_s, &wf.step_replacement, vars))
        });
        self.register_text_step("interpolate_vars", |in_s, _, vars| {
            Ok(interpolate_variables(in_s, vars))
        });

        // 简繁转换默认离线兜底（宿主 t3k-app 会覆盖为完整 OpenCC 词库版）
        let register_zh_pair = |name: &str, to_trad: Option<bool>| {
            self.register_text_step(name, move |in_s, wf, _| {
                if in_s.is_empty() {
                    return Err("empty_input".to_string());
                }
                let dir_trad = match to_trad {
                    Some(t) => t,
                    None => {
                        if wf.target_lang.eq_ignore_ascii_case("zh-TW")
                            || wf.target_lang.eq_ignore_ascii_case("s2t")
                        {
                            true
                        } else if wf.target_lang.eq_ignore_ascii_case("zh-CN")
                            || wf.target_lang.eq_ignore_ascii_case("t2s")
                        {
                            false
                        } else {
                            let s2t = lcmap_chinese_convert_fallback(in_s, true);
                            return Ok(if s2t != in_s {
                                s2t
                            } else {
                                lcmap_chinese_convert_fallback(in_s, false)
                            });
                        }
                    }
                };
                Ok(lcmap_chinese_convert_fallback(in_s, dir_trad))
            });
        };
        register_zh_pair("zh_convert", None);
        register_zh_pair("zh_toggle", None);
        register_zh_pair("zh_to_traditional", Some(true));
        register_zh_pair("zh_s2t", Some(true));
        register_zh_pair("zh_to_simplified", Some(false));
        register_zh_pair("zh_t2s", Some(false));

        // 文件提取与哈希标准步骤
        self.register_text_step("file_extract_paths", |in_s, _, _| {
            let paths = parse_file_paths_input(in_s);
            if paths.is_empty() {
                return Err("no_file_paths".to_string());
            }
            let out: Vec<String> = paths
                .into_iter()
                .map(|raw| {
                    let p = Path::new(&raw);
                    p.to_string_lossy().into_owned()
                })
                .collect();
            Ok(out.join("\n"))
        });
        self.register_text_step("file_extract_names", |in_s, _, _| {
            let paths = parse_file_paths_input(in_s);
            if paths.is_empty() {
                return Err("no_file_paths".to_string());
            }
            let out: Vec<String> = paths
                .into_iter()
                .map(|raw| {
                    Path::new(&raw)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or(raw)
                })
                .collect();
            Ok(out.join("\n"))
        });
        self.register_text_step("file_sha256", |in_s, _, _| run_file_hash_step(in_s, false));
        self.register_text_step("file_md5", |in_s, _, _| run_file_hash_step(in_s, true));
        self.register_text_step("file_hash", |in_s, _, _| run_file_hash_step(in_s, false));

        // 外部解释器脚本标准步骤（内置复用 ActionScriptRunner 全功能安全管道）
        self.register_text_step("external_script", |in_s, wf, vars| {
            let mut spec = wf.external_script.clone();
            let top_interp = wf.external_interpreter_path.trim();
            if !top_interp.is_empty() {
                spec.external_interpreter_path = top_interp.to_string();
                if spec.interpreter_path.trim().is_empty() {
                    spec.interpreter_path = top_interp.to_string();
                }
            }
            if spec.script_code.trim().is_empty()
                && spec.script_path.trim().is_empty()
                && !wf.step_pattern.trim().is_empty()
            {
                spec.script_path = wf.step_pattern.trim().to_string();
            }
            let mut env_vars = HashMap::new();
            env_vars.insert("TOOLS3000_WORKFLOW_ID".to_string(), wf.id.clone());
            env_vars.insert("TOOLS3000_INPUT_SOURCE".to_string(), wf.input_source.clone());
            if let Some(proc_name) = vars.get("process") {
                env_vars.insert("TOOLS3000_FG_PROCESS".to_string(), proc_name.clone());
            }
            let run_res = run_external_script_with_pipe(&spec, in_s, &env_vars);
            if run_res.success {
                Ok(run_res.stdout_utf8)
            } else {
                Err(if run_res.error.is_empty() {
                    "external_script_failed".to_string()
                } else {
                    run_res.error
                })
            }
        });

        // 视觉/图像标准步骤占位（由宿主 t3k-app 覆写为真实 P3/P4 OCR/VLM/QR/剪贴板/存盘桥接）
        for img_step in [
            "ocr",
            "ocr_extract",
            "ocr_vlm",
            "image_translate",
            "qr_decode",
            "image_copy",
            "image_save",
        ] {
            let step_id = img_step.to_string();
            self.register_text_step(img_step, move |in_s, _, _| {
                if in_s.trim().is_empty() {
                    Err("ocr_requires_image".to_string())
                } else {
                    Err(format!("{step_id}_requires_host_bridge"))
                }
            });
        }
    }

    fn resolve_zh_convert_hotkey(&self) -> String {
        let primary = self
            .config
            .get_value(ZH_CONVERT_HOTKEY_PATH)
            .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        if let Some(hk) = primary {
            return hk;
        }
        self.config
            .get_value(ZH_CONVERT_HOTKEY_ALIAS_PATH)
            .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
            .unwrap_or_default()
    }

    /// 返回内置 6 项世界级预设动作流。
    pub fn get_builtin_presets(&self) -> Vec<WorkflowDefinition> {
        let translate_hk = self
            .config
            .get_value(TRANSLATE_IN_PLACE_HOTKEY_PATH)
            .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
            .unwrap_or_else(|| TRANSLATE_IN_PLACE_DEFAULT_HOTKEY.to_string());
        let zh_hk = self.resolve_zh_convert_hotkey();
        vec![
            WorkflowDefinition {
                id: TRANSLATE_IN_PLACE_PRESET_ID.to_string(),
                name: "无弹窗原位翻译替换".to_string(),
                description: "读取当前选中文本 -> 智能双向翻译 -> 5 护栏静默原位替换（只读自动降级浮窗）".to_string(),
                icon: "languages".to_string(),
                builtin_preset: true,
                input_source: "selected_text".to_string(),
                steps: vec!["trim_text".to_string(), "translate".to_string()],
                output_action: "replace_inplace".to_string(),
                hotkey: translate_hk,
                ..Default::default()
            },
            WorkflowDefinition {
                id: ZH_CONVERT_PRESET_ID.to_string(),
                name: "离线简繁互转替换".to_string(),
                description: "读取当前选中文本 -> OpenCC 离线简繁互转 -> 静默原位替换（只读自动降级浮窗）".to_string(),
                icon: "languages".to_string(),
                builtin_preset: true,
                input_source: "selected_text".to_string(),
                steps: vec!["zh_convert".to_string()],
                output_action: "replace_inplace".to_string(),
                hotkey: zh_hk,
                ..Default::default()
            },
            WorkflowDefinition {
                id: "preset.clean_copy".to_string(),
                name: "去除换行并净化复制".to_string(),
                description: "合并 PDF/文档硬折行与多余空格 -> 写入剪贴板".to_string(),
                icon: "sparkles".to_string(),
                builtin_preset: true,
                input_source: "selected_text".to_string(),
                steps: vec![
                    "clean_newlines".to_string(),
                    "normalize_spaces".to_string(),
                    "trim_text".to_string(),
                ],
                output_action: "copy_clipboard".to_string(),
                ..Default::default()
            },
            WorkflowDefinition {
                id: "preset.capture_ocr_copy".to_string(),
                name: "框选一步识字并复制".to_string(),
                description: "拉起截图选区 -> 离线 DeepOCR 识别 -> 自动复制文字".to_string(),
                icon: "scan-text".to_string(),
                builtin_preset: true,
                input_source: "region_capture".to_string(),
                steps: vec!["ocr".to_string()],
                output_action: "copy_clipboard".to_string(),
                ..Default::default()
            },
            WorkflowDefinition {
                id: "preset.capture_translate".to_string(),
                name: "框选一步原位译图".to_string(),
                description: "拉起截图选区 -> 离线 OCR + 自动翻译并原位覆盖译文".to_string(),
                icon: "camera".to_string(),
                builtin_preset: true,
                input_source: "region_capture".to_string(),
                steps: vec!["ocr".to_string(), "translate".to_string()],
                output_action: "popup_translate".to_string(),
                ..Default::default()
            },
            WorkflowDefinition {
                id: "preset.send_to_todo".to_string(),
                name: "选中内容一键转待办".to_string(),
                description: "提取当前选中文本或文件路径 -> 立即追加至 Tools3000 待办「我的一天」".to_string(),
                icon: "check-square".to_string(),
                builtin_preset: true,
                input_source: "smart_auto".to_string(),
                steps: vec!["trim_text".to_string()],
                output_action: "send_to_todo".to_string(),
                ..Default::default()
            },
        ]
    }

    /// 列出全部内置预设与用户自定义工作流（合并 `/workflows/items` 与 `/workflows/presetOverrides`）。
    pub fn list_all_workflows(&self) -> Vec<WorkflowDefinition> {
        let mut list = self.get_builtin_presets();
        let stored: Value = self
            .config
            .get_value(CFG_WORKFLOWS_ITEMS)
            .unwrap_or_else(|| Value::Array(Vec::new()));
        if let Some(arr) = stored.as_array() {
            for item in arr {
                let mut wf = workflow_from_json(item);
                if wf.id.trim().is_empty() || wf.name.trim().is_empty() {
                    continue;
                }
                let canon = canonical_preset_id(&wf.id);
                if let Some(existing) = list.iter_mut().find(|p| p.id == canon) {
                    existing.enabled = wf.enabled;
                    if !wf.hotkey.is_empty() {
                        existing.hotkey = wf.hotkey;
                    }
                    if !wf.mouse_drag_trigger.is_empty() {
                        existing.mouse_drag_trigger = wf.mouse_drag_trigger;
                    }
                    if !wf.app_blacklist.is_empty() {
                        existing.app_blacklist = normalize_app_name_list(&wf.app_blacklist);
                    }
                } else {
                    wf.builtin_preset = false;
                    wf.mouse_drag_trigger = normalize_mouse_drag_trigger(&wf.mouse_drag_trigger);
                    list.push(wf);
                }
            }
        }

        if let Some(overrides) = self
            .config
            .get_value(CFG_WORKFLOWS_PRESET_OVERRIDES)
            .and_then(|v| v.as_object().cloned())
        {
            let apply_ov = |target: &mut WorkflowDefinition, ov: &Value| {
                let Some(obj) = ov.as_object() else {
                    return;
                };
                if let Some(en) = obj.get("enabled").and_then(Value::as_bool) {
                    target.enabled = en;
                }
                if let Some(hk) = obj.get("hotkey").and_then(Value::as_str) {
                    target.hotkey = hk.trim().to_string();
                }
                if let Some(trig) = obj.get("mouseDragTrigger").and_then(Value::as_str) {
                    target.mouse_drag_trigger = normalize_mouse_drag_trigger(trig);
                }
                if let Some(cat) = obj.get("category").and_then(Value::as_str) {
                    target.category = normalize_category(cat);
                }
                if let Some(bl) = obj.get("appBlacklist") {
                    target.app_blacklist = parse_normalized_app_list_json(Some(bl));
                }
            };
            for wf in &mut list {
                if !wf.builtin_preset {
                    continue;
                }
                if wf.id == TRANSLATE_IN_PLACE_PRESET_ID
                    && let Some(alias_ov) = overrides.get(TRANSLATE_IN_PLACE_PRESET_ALIAS)
                {
                    apply_ov(wf, alias_ov);
                }
                if let Some(ov) = overrides.get(&wf.id) {
                    apply_ov(wf, ov);
                }
            }
        }

        // 原位翻译与简繁互转热键单一事实源对齐
        for wf in &mut list {
            if wf.builtin_preset && wf.id == TRANSLATE_IN_PLACE_PRESET_ID {
                wf.hotkey = self
                    .config
                    .get_value(TRANSLATE_IN_PLACE_HOTKEY_PATH)
                    .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
                    .unwrap_or_else(|| TRANSLATE_IN_PLACE_DEFAULT_HOTKEY.to_string());
            } else if wf.builtin_preset && wf.id == ZH_CONVERT_PRESET_ID {
                wf.hotkey = self.resolve_zh_convert_hotkey();
            }
        }
        list
    }

    pub fn find_workflow_by_id(&self, id: &str) -> Option<WorkflowDefinition> {
        let canon = canonical_preset_id(id.trim());
        self.list_all_workflows()
            .into_iter()
            .find(|wf| wf.id == canon)
    }

    fn clear_duplicate_mouse_drag_triggers(&self, owner_canon_id: &str, trigger: &str) {
        if trigger.is_empty() {
            return;
        }
        if let Some(mut items) = self
            .config
            .get_value(CFG_WORKFLOWS_ITEMS)
            .and_then(|v| v.as_array().cloned())
        {
            let mut mutated = false;
            for item in &mut items {
                if let Some(obj) = item.as_object_mut() {
                    let item_id = obj
                        .get("id")
                        .and_then(Value::as_str)
                        .map(canonical_preset_id)
                        .unwrap_or_default();
                    if item_id.is_empty() || item_id == owner_canon_id {
                        continue;
                    }
                    let item_trig = normalize_mouse_drag_trigger(
                        obj.get("mouseDragTrigger")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    );
                    if item_trig == trigger {
                        obj.insert("mouseDragTrigger".to_string(), json!(""));
                        mutated = true;
                    }
                }
            }
            if mutated {
                let _ = self
                    .config
                    .set_value(CFG_WORKFLOWS_ITEMS, Value::Array(items));
            }
        }

        if let Some(overrides) = self
            .config
            .get_value(CFG_WORKFLOWS_PRESET_OVERRIDES)
            .and_then(|v| v.as_object().cloned())
        {
            for (k, v) in overrides {
                if canonical_preset_id(&k) == owner_canon_id {
                    continue;
                }
                if let Some(mut ov_obj) = v.as_object().cloned() {
                    let ov_trig = normalize_mouse_drag_trigger(
                        ov_obj
                            .get("mouseDragTrigger")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    );
                    if ov_trig == trigger {
                        ov_obj.insert("mouseDragTrigger".to_string(), json!(""));
                        let _ = self
                            .config
                            .set_value(&preset_override_pointer(&k), Value::Object(ov_obj));
                    }
                }
            }
        }
    }

    /// 保存或更新用户自定义工作流（内置预设写入 `/workflows/presetOverrides` 单源节点）。
    pub fn save_user_workflow(&self, mut wf: WorkflowDefinition) -> Result<WorkflowDefinition, String> {
        wf.id = wf.id.trim().to_string();
        wf.name = wf.name.trim().to_string();
        wf.hotkey = wf.hotkey.trim().to_string();
        wf.mouse_drag_trigger = normalize_mouse_drag_trigger(&wf.mouse_drag_trigger);
        wf.category = normalize_category(&wf.category);
        wf.app_whitelist = normalize_app_name_list(&wf.app_whitelist);
        wf.app_blacklist = normalize_app_name_list(&wf.app_blacklist);
        wf.external_interpreter_path = wf.external_interpreter_path.trim().to_string();
        if wf.external_interpreter_path.is_empty() {
            wf.external_interpreter_path =
                effective_external_interpreter_path(&wf.external_script);
        }
        wf.external_script.external_interpreter_path = wf.external_interpreter_path.clone();
        wf.external_script.interpreter_path = wf.external_interpreter_path.clone();

        if wf.id.is_empty() {
            return Err("workflow_id_empty".to_string());
        }
        if wf.name.is_empty() {
            return Err("workflow_name_empty".to_string());
        }
        if !wf.id.starts_with("workflow.") && !wf.id.starts_with("preset.") {
            wf.id = format!("workflow.{}", wf.id);
        }

        if wf.id.starts_with("preset.") {
            let canon = canonical_preset_id(&wf.id);
            if !self.get_builtin_presets().iter().any(|p| p.id == canon) {
                return Err("workflow_not_found".to_string());
            }
            wf.id = canon.clone();
            wf.builtin_preset = true;
            self.config
                .set_value(&preset_override_pointer(&canon), build_preset_override_json(&wf))?;
            if canon == TRANSLATE_IN_PLACE_PRESET_ID {
                let _ = self
                    .config
                    .set_value(TRANSLATE_IN_PLACE_HOTKEY_PATH, json!(wf.hotkey));
            } else if canon == ZH_CONVERT_PRESET_ID {
                let _ = self
                    .config
                    .set_value(ZH_CONVERT_HOTKEY_PATH, json!(wf.hotkey));
                let _ = self
                    .config
                    .set_value(ZH_CONVERT_HOTKEY_ALIAS_PATH, json!(wf.hotkey));
            }
            // 清理遗留写入 `/workflows/items` 中的同 ID 预设条目
            if let Some(items) = self
                .config
                .get_value(CFG_WORKFLOWS_ITEMS)
                .and_then(|v| v.as_array().cloned())
            {
                let before = items.len();
                let cleaned: Vec<Value> = items
                    .into_iter()
                    .filter(|it| {
                        it.get("id")
                            .and_then(Value::as_str)
                            .map(canonical_preset_id)
                            .as_deref()
                            != Some(canon.as_str())
                    })
                    .collect();
                if cleaned.len() != before {
                    let _ = self
                        .config
                        .set_value(CFG_WORKFLOWS_ITEMS, Value::Array(cleaned));
                }
            }
            if wf.enabled && !wf.mouse_drag_trigger.is_empty() {
                self.clear_duplicate_mouse_drag_triggers(&canon, &wf.mouse_drag_trigger);
            }
            return Ok(wf);
        }

        wf.builtin_preset = false;
        let mut items: Vec<Value> = self
            .config
            .get_value(CFG_WORKFLOWS_ITEMS)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let serialized = workflow_to_json(&wf);
        let mut replaced = false;
        for slot in &mut items {
            if slot.get("id").and_then(Value::as_str) == Some(wf.id.as_str()) {
                *slot = serialized.clone();
                replaced = true;
                break;
            }
        }
        if !replaced {
            items.push(serialized);
        }
        self.config
            .set_value(CFG_WORKFLOWS_ITEMS, Value::Array(items))?;
        if wf.enabled && !wf.mouse_drag_trigger.is_empty() {
            self.clear_duplicate_mouse_drag_triggers(&wf.id, &wf.mouse_drag_trigger);
        }
        Ok(wf)
    }

    /// 删除指定用户自定义工作流（内置预设禁止删除）。
    pub fn delete_user_workflow(&self, id: &str) -> Result<bool, String> {
        let trimmed = id.trim();
        if trimmed.is_empty() || trimmed.starts_with("preset.") {
            return Ok(false);
        }
        let items: Vec<Value> = self
            .config
            .get_value(CFG_WORKFLOWS_ITEMS)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let before = items.len();
        let filtered: Vec<Value> = items
            .into_iter()
            .filter(|it| it.get("id").and_then(Value::as_str) != Some(trimmed))
            .collect();
        if filtered.len() == before {
            return Ok(false);
        }
        self.config
            .set_value(CFG_WORKFLOWS_ITEMS, Value::Array(filtered))?;
        Ok(true)
    }

    /// 完整执行 4 段式动作流状态机（条件 -> 输入采集 -> 步骤编排与变量插值/错误中止 -> 输出分发）。
    pub fn execute_four_stage_pipeline(
        &self,
        wf: &WorkflowDefinition,
        ctx: &DetectedContextSnapshot,
        explicit_input: Option<&str>,
    ) -> PipelineExecutionResult {
        self.execute_four_stage_pipeline_with_options(wf, ctx, explicit_input, false)
    }

    /// 支持 `dry_run` 控制的 4 段式动作流执行器（`dry_run = true` 时跳过段 4 副作用输出）。
    pub fn execute_four_stage_pipeline_with_options(
        &self,
        wf: &WorkflowDefinition,
        ctx: &DetectedContextSnapshot,
        explicit_input: Option<&str>,
        dry_run: bool,
    ) -> PipelineExecutionResult {
        let started = Instant::now();
        let mut res = PipelineExecutionResult {
            id: wf.id.clone(),
            output_action: wf.output_action.clone(),
            ..Default::default()
        };

        // ── 段 1：触发门禁（enabled + 进程白/黑名单） ─────────────────────────
        res.stage_reached = Some(PipelineStage::TriggerCondition);
        if !wf.enabled {
            res.skipped_by_condition = true;
            res.stage_reached = Some(PipelineStage::Aborted);
            res.error = "workflow_disabled".to_string();
            res.elapsed_ms = started.elapsed().as_millis() as u64;
            return res;
        }
        if !is_app_allowed_for_workflow(wf, &ctx.foreground_process) {
            res.skipped_by_condition = true;
            res.stage_reached = Some(PipelineStage::Aborted);
            res.error = "app_filtered".to_string();
            res.elapsed_ms = started.elapsed().as_millis() as u64;
            return res;
        }

        // ── 选区截屏动作流直通分支 (`input_source == "region_capture"`) ────────
        if !dry_run
            && explicit_input.is_none()
            && wf.input_source == "region_capture"
            && let Some(region_disp) = self
                .region_dispatcher
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        {
            res.stage_reached = Some(PipelineStage::InputAcquisition);
            match region_disp(wf, ctx) {
                Ok(note) => {
                    res.output = note;
                    res.success = true;
                    res.stage_reached = Some(PipelineStage::Completed);
                }
                Err(err) => {
                    res.aborted_on_error = true;
                    res.error = err;
                    res.stage_reached = Some(PipelineStage::Aborted);
                }
            }
            res.elapsed_ms = started.elapsed().as_millis() as u64;
            return res;
        }

        // ── 段 2：输入源采集与条件求值 ────────────────────────────────────────
        res.stage_reached = Some(PipelineStage::InputAcquisition);
        let mut initial_input = match explicit_input {
            Some(v) => v.to_string(),
            None => match wf.input_source.as_str() {
                "selected_files" => ctx.selected_files.join("\n"),
                "clipboard" => ctx.clipboard_text.clone(),
                "smart_auto" => {
                    if !ctx.selected_text.trim().is_empty() {
                        ctx.selected_text.clone()
                    } else if !ctx.selected_files.is_empty() {
                        ctx.selected_files.join("\n")
                    } else {
                        ctx.clipboard_text.clone()
                    }
                }
                _ => ctx.selected_text.clone(),
            },
        };
        if !dry_run
            && explicit_input.is_none()
            && initial_input.trim().is_empty()
            && let Some(collector) = self
                .input_collector
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
            && let Some(live_text) = collector(wf)
        {
            initial_input = live_text;
        }

        match wf.condition.evaluate(&initial_input) {
            Ok(true) => {}
            Ok(false) => {
                res.skipped_by_condition = true;
                res.stage_reached = Some(PipelineStage::Aborted);
                res.error = "condition_not_met".to_string();
                res.elapsed_ms = started.elapsed().as_millis() as u64;
                return res;
            }
            Err(err) => {
                res.aborted_on_error = true;
                res.stage_reached = Some(PipelineStage::Aborted);
                res.error = err;
                res.elapsed_ms = started.elapsed().as_millis() as u64;
                return res;
            }
        }

        // ── 段 3：有序步骤链执行（动态变量插值 + `lua:<name>` + 错误立即中止） ──
        res.stage_reached = Some(PipelineStage::StepExecution);
        if wf.steps.len() > MAX_PIPELINE_STEPS {
            res.aborted_on_error = true;
            res.stage_reached = Some(PipelineStage::Aborted);
            res.error = "too_many_steps".to_string();
            res.elapsed_ms = started.elapsed().as_millis() as u64;
            return res;
        }

        let mut vars = wf.variables.clone();
        vars.insert("input".to_string(), initial_input.clone());
        vars.insert("workflow_id".to_string(), wf.id.clone());
        vars.insert("workflow_name".to_string(), wf.name.clone());
        vars.insert("process".to_string(), ctx.foreground_process.clone());

        let mut current = initial_input;
        for step_name in &wf.steps {
            vars.insert("prev".to_string(), current.clone());
            vars.insert("text".to_string(), current.clone());
            let step_started = Instant::now();

            // dry_run 安全拦截：在查找 self.steps 与派发 lua:<name> 前阻断外部进程、脚本及图像/OCR 副作用步骤
            if dry_run && is_dry_run_side_effect_step(step_name) {
                res.step_traces.push(StepExecutionTrace {
                    step_name: step_name.clone(),
                    success: true,
                    error: String::new(),
                    elapsed_ms: 0,
                });
                current = format_dry_run_step_plan(step_name, wf, &current);
                continue;
            }

            // 支持 `lua:<name>` 命名脚本前缀步骤
            if let Some(script_fn_name) = step_name.strip_prefix("lua:") {
                let named_opt = self
                    .lua_named_handler
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let outcome = match named_opt {
                    Some(handler) => handler(script_fn_name, &current, wf, &vars),
                    None => Err("lua_not_initialized".to_string()),
                };
                match outcome {
                    Ok(next_out) => {
                        res.step_traces.push(StepExecutionTrace {
                            step_name: step_name.clone(),
                            success: true,
                            error: String::new(),
                            elapsed_ms: step_started.elapsed().as_millis() as u64,
                        });
                        current = next_out;
                        continue;
                    }
                    Err(err) => {
                        res.step_traces.push(StepExecutionTrace {
                            step_name: step_name.clone(),
                            success: false,
                            error: err.clone(),
                            elapsed_ms: step_started.elapsed().as_millis() as u64,
                        });
                        res.aborted_on_error = true;
                        res.failed_step = step_name.clone();
                        res.error = err;
                        res.stage_reached = Some(PipelineStage::Aborted);
                        res.elapsed_ms = started.elapsed().as_millis() as u64;
                        return res;
                    }
                }
            }

            let handler_opt = {
                let g = match self.steps.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                g.get(step_name).cloned()
            };
            let Some(handler) = handler_opt else {
                res.step_traces.push(StepExecutionTrace {
                    step_name: step_name.clone(),
                    success: false,
                    error: format!("unknown_step:{step_name}"),
                    elapsed_ms: step_started.elapsed().as_millis() as u64,
                });
                res.aborted_on_error = true;
                res.failed_step = step_name.clone();
                res.error = format!("unknown_step:{step_name}");
                res.stage_reached = Some(PipelineStage::Aborted);
                res.elapsed_ms = started.elapsed().as_millis() as u64;
                return res;
            };

            match handler(&current, wf, &vars) {
                Ok(next_out) => {
                    res.step_traces.push(StepExecutionTrace {
                        step_name: step_name.clone(),
                        success: true,
                        error: String::new(),
                        elapsed_ms: step_started.elapsed().as_millis() as u64,
                    });
                    current = next_out;
                }
                Err(err) => {
                    res.step_traces.push(StepExecutionTrace {
                        step_name: step_name.clone(),
                        success: false,
                        error: err.clone(),
                        elapsed_ms: step_started.elapsed().as_millis() as u64,
                    });
                    res.aborted_on_error = true;
                    res.failed_step = step_name.clone();
                    res.error = err;
                    res.stage_reached = Some(PipelineStage::Aborted);
                    res.elapsed_ms = started.elapsed().as_millis() as u64;
                    return res;
                }
            }
        }

        // ── 段 4：输出动作裁决与收口（dry_run 模式不执行副作用输出） ─────────
        res.stage_reached = Some(PipelineStage::OutputDispatch);
        if !dry_run
            && let Some(dispatcher) = self
                .output_dispatcher
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
            && let Err(err) = dispatcher(wf, ctx, &current)
        {
            res.output = current;
            res.aborted_on_error = true;
            res.error = err;
            res.stage_reached = Some(PipelineStage::Aborted);
            res.elapsed_ms = started.elapsed().as_millis() as u64;
            return res;
        }
        res.output = current;
        res.success = true;
        res.stage_reached = Some(PipelineStage::Completed);
        res.elapsed_ms = started.elapsed().as_millis() as u64;
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_from_json_maps_recognized_trigger_to_input_source_without_overriding_explicit_input() {
        let wf_trig_clip = workflow_from_json(&json!({
            "id": "wf_v1714_dedupe_sort",
            "name": "Dedupe Sort",
            "trigger": "clipboard",
            "steps": ["dedupe_lines", "sort_lines"],
            "output": "copy_clipboard",
        }));
        assert_eq!(wf_trig_clip.input_source, "clipboard");

        let wf_input_wins = workflow_from_json(&json!({
            "id": "wf_input_wins",
            "name": "Input Wins",
            "input": "selected_files",
            "trigger": "clipboard",
        }));
        assert_eq!(wf_input_wins.input_source, "selected_files");

        let wf_input_source_wins = workflow_from_json(&json!({
            "id": "wf_input_source_wins",
            "name": "InputSource Wins",
            "inputSource": "smart_auto",
            "trigger": "clipboard",
        }));
        assert_eq!(wf_input_source_wins.input_source, "smart_auto");

        let wf_trig_hotkey = workflow_from_json(&json!({
            "id": "wf_hotkey",
            "name": "Hotkey Trigger",
            "trigger": "hotkey",
        }));
        assert_eq!(wf_trig_hotkey.input_source, "selected_text");

        let wf_trig_manual = workflow_from_json(&json!({
            "id": "wf_manual",
            "name": "Manual Trigger",
            "trigger": "manual",
        }));
        assert_eq!(wf_trig_manual.input_source, "selected_text");
    }

    #[test]
    fn trigger_clipboard_workflow_chains_dedupe_lines_and_sort_lines_on_clipboard_context() {
        let cfg = Arc::new(ConfigStore::from_value(json!({})));
        let engine = ActionPipelineEngine::new(cfg);
        let wf = workflow_from_json(&json!({
            "id": "wf_v1714_dedupe_sort",
            "name": "Dedupe Sort",
            "trigger": "clipboard",
            "steps": ["dedupe_lines", "sort_lines"],
            "output": "copy_clipboard",
        }));
        let ctx = DetectedContextSnapshot {
            clipboard_text: "zeta\nalpha\nzeta\nbeta".to_string(),
            selected_text: "wrong_foreground_selection".to_string(),
            ..Default::default()
        };
        let res = engine.execute_four_stage_pipeline(&wf, &ctx, None);
        assert!(res.success, "pipeline should succeed: {:?}", res);
        assert_eq!(res.output, "alpha\nbeta\nzeta");
    }
}
