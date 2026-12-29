//! `ActionPipelineEngine` 4 段式动作流状态机（条件 / 变量插值 / 步骤编排 / 错误中止）与超级面板上下文推荐。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;

use crate::constants::{
    CFG_SUPER_PANEL_HIDDEN_BUILTINS, CFG_WORKFLOWS_ITEMS, MAX_PIPELINE_STEPS,
    MAX_REGEX_PATTERN_BYTES, RECOMMENDED_MOUSE_DRAG_TRIGGERS, TRANSLATE_IN_PLACE_DEFAULT_HOTKEY,
    TRANSLATE_IN_PLACE_HOTKEY_PATH, TRANSLATE_IN_PLACE_PRESET_ALIAS, TRANSLATE_IN_PLACE_PRESET_ID,
    ZH_CONVERT_HOTKEY_PATH, ZH_CONVERT_PRESET_ID,
};
use crate::text_transforms::{
    apply_wrap_template, base64_decode, base64_encode, clean_pdf_newlines,
    compute_word_count_summary, dedupe_lines, extract_urls, interpolate_variables,
    looks_like_code_or_json, looks_like_url, normalize_spaces, sort_lines, strip_markdown,
    to_camel_case, to_constant_case, to_kebab_case, to_pascal_case, to_snake_case, url_decode_utf8,
    url_encode_utf8,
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

/// 4 段式动作流定义模型。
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
            mouse_drag_trigger: String::new(),
            step_pattern: String::new(),
            step_replacement: String::new(),
            category: String::new(),
            variables: HashMap::new(),
        }
    }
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
    pub success: bool,
    pub stage_reached: Option<PipelineStage>,
    pub output: String,
    pub output_action: String,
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
}

/// 16 项纯净超级面板内置项单一事实源。
pub const SUPER_PANEL_BUILTIN_CATALOG: &[SuperPanelBuiltinSpec] = &[
    SuperPanelBuiltinSpec { id: "sp.tool.screenshot", action_id: "builtin.screenshot", group: "tools", icon: "camera", zh_title: "智能屏幕截图", en_title: "Smart Screenshot", zh_desc: "标注、贴图、长截图与录屏", en_desc: "Capture, annotate, scroll or pin", trigger_scene: "always" },
    SuperPanelBuiltinSpec { id: "sp.tool.search", action_id: "builtin.toggle_search", group: "tools", icon: "search", zh_title: "全局极速秒搜", en_title: "Instant Global Search", zh_desc: "全盘文件、应用与快捷计算", en_desc: "Files, apps, calculator & folders", trigger_scene: "always" },
    SuperPanelBuiltinSpec { id: "sp.tool.clipboard", action_id: "builtin.clipboard_history", group: "tools", icon: "clipboard-list", zh_title: "历史剪贴板", en_title: "Clipboard History", zh_desc: "极速检索最近 5000 条记录", en_desc: "Search recent 5000 clips", trigger_scene: "always" },
    SuperPanelBuiltinSpec { id: "sp.tool.todo", action_id: "builtin.open_todo", group: "tools", icon: "check-square", zh_title: "待办清单 To Do", en_title: "Open To Do", zh_desc: "纯 Rust 极速独立任务中心", en_desc: "Manage My Day & planned tasks", trigger_scene: "always" },
    SuperPanelBuiltinSpec { id: "sp.tool.window_switch", action_id: "builtin.window_quick_switch", group: "tools", icon: "layers", zh_title: "窗口极速切换器", en_title: "Window Quick Switch", zh_desc: "跨桌面直达任意活跃窗口", en_desc: "Jump across open windows", trigger_scene: "always" },
    SuperPanelBuiltinSpec { id: "sp.ctx.open_url", action_id: "builtin.open_url", group: "context", icon: "external-link", zh_title: "打开网页链接", en_title: "Open URL", zh_desc: "浏览器直达当前网址", en_desc: "Launch link in browser", trigger_scene: "url_text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.quick_translate", action_id: "builtin.quick_translate", group: "context", icon: "sparkles", zh_title: "划词翻译浮窗", en_title: "Quick Translate Popup", zh_desc: "光标旁即时译文与多引擎对照", en_desc: "Instant popup with multi-engine view", trigger_scene: "selected_text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.web_search", action_id: "builtin.web_search", group: "context", icon: "search", zh_title: "网页搜索选中词", en_title: "Web Search Selection", zh_desc: "使用默认搜索引擎直达", en_desc: "Search selected text on web", trigger_scene: "selected_text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.base64_encode", action_id: "builtin.base64_encode", group: "context", icon: "code", zh_title: "Base64 编码复制", en_title: "Base64 Encode", zh_desc: "编码选中文本并写入剪贴板", en_desc: "Encode selection to Base64", trigger_scene: "selected_text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.url_encode", action_id: "builtin.url_encode", group: "context", icon: "link", zh_title: "URL 百分号编码", en_title: "URL Encode", zh_desc: "RFC 3986 安全编码复制", en_desc: "Percent-encode selection", trigger_scene: "selected_text" },
    SuperPanelBuiltinSpec { id: "sp.ctx.quicklook", action_id: "builtin.quicklook", group: "context", icon: "eye", zh_title: "空格快速预览", en_title: "QuickLook Preview", zh_desc: "独立零连坐原生预览窗口", en_desc: "Open in isolated QuickLook sandbox", trigger_scene: "selected_files" },
    SuperPanelBuiltinSpec { id: "sp.ctx.pin_image_file", action_id: "builtin.pin_image_file", group: "context", icon: "pin", zh_title: "悬浮贴图置顶", en_title: "Pin Image On Top", zh_desc: "把选中图片直接贴在桌面", en_desc: "Pin selected image on screen", trigger_scene: "selected_image" },
    SuperPanelBuiltinSpec { id: "sp.ctx.picasa_viewer", action_id: "builtin.picasa_viewer", group: "context", icon: "image", zh_title: "极速看图打开", en_title: "Open in Picasa Viewer", zh_desc: "纯 Rust GPU 极速看图", en_desc: "View with native GPU image viewer", trigger_scene: "selected_image" },
    SuperPanelBuiltinSpec { id: "sp.ctx.file_locksmith", action_id: "builtin.file_locksmith", group: "context", icon: "lock-open", zh_title: "查看文件占用", en_title: "File Locksmith", zh_desc: "探测锁定进程并安全解除", en_desc: "Inspect processes locking this file", trigger_scene: "selected_files" },
    SuperPanelBuiltinSpec { id: "sp.ctx.copy_file_paths", action_id: "builtin.copy_file_paths", group: "context", icon: "copy", zh_title: "复制完整路径", en_title: "Copy Full Path", zh_desc: "写入纯文本路径到剪贴板", en_desc: "Copy absolute paths to clipboard", trigger_scene: "selected_files" },
    SuperPanelBuiltinSpec { id: "sp.ctx.paste_as_pin", action_id: "builtin.paste_as_pin", group: "context", icon: "pin", zh_title: "剪贴板图片贴图", en_title: "Pin Clipboard Image", zh_desc: "将截图悬浮置顶于屏幕", en_desc: "Pin clipboard image on screen", trigger_scene: "clipboard_image" },
];

/// OCP 可扩展步骤函数类型（输入当前文本、工作流定义、动态插值变量表）。
pub type StepHandlerFn = Arc<
    dyn Fn(&str, &WorkflowDefinition, &HashMap<String, String>) -> Result<String, String>
        + Send
        + Sync,
>;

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

fn is_image_file_path(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    [
        ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".ico", ".tif", ".tiff", ".avif",
        ".heic", ".svg",
    ]
    .iter()
    .any(|ext| low.ends_with(ext))
}

/// 4 段式动作流与超级面板上下文推荐核心引擎。
pub struct ActionPipelineEngine {
    config: Arc<ConfigStore>,
    steps: Mutex<HashMap<String, StepHandlerFn>>,
    input_collector: Mutex<Option<InputCollectorFn>>,
    output_dispatcher: Mutex<Option<OutputDispatcherFn>>,
}

impl ActionPipelineEngine {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        let engine = Self {
            config,
            steps: Mutex::new(HashMap::new()),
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
    }

    /// 返回内置 6 项世界级预设动作流。
    pub fn get_builtin_presets(&self) -> Vec<WorkflowDefinition> {
        let translate_hk = self.config.get_or(
            TRANSLATE_IN_PLACE_HOTKEY_PATH,
            TRANSLATE_IN_PLACE_DEFAULT_HOTKEY.to_string(),
        );
        let zh_hk = self.config.get_or(ZH_CONVERT_HOTKEY_PATH, String::new());
        vec![
            WorkflowDefinition {
                id: TRANSLATE_IN_PLACE_PRESET_ID.to_string(),
                name: "无弹窗原位翻译替换".to_string(),
                description: "读取选中文本 -> 智能双向翻译 -> 静默原位替换".to_string(),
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
                description: "读取选中文本 -> 离线简繁互转 -> 静默原位替换".to_string(),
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
                description: "拉起截图选区 -> 离线 OCR 识别 -> 自动复制文字".to_string(),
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
                description: "拉起截图选区 -> 离线 OCR + 自动翻译并原位覆盖".to_string(),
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
                description: "提取当前选中文本或文件路径 -> 追加至待办清单".to_string(),
                icon: "check-square".to_string(),
                builtin_preset: true,
                input_source: "smart_auto".to_string(),
                steps: vec!["trim_text".to_string()],
                output_action: "send_to_todo".to_string(),
                ..Default::default()
            },
        ]
    }

    /// 列出全部内置预设与用户自定义工作流。
    pub fn list_all_workflows(&self) -> Vec<WorkflowDefinition> {
        let mut list = self.get_builtin_presets();
        let stored: Value = self
            .config
            .get_value(CFG_WORKFLOWS_ITEMS)
            .unwrap_or_else(|| Value::Array(Vec::new()));
        if let Some(arr) = stored.as_array() {
            for item in arr {
                if let Ok(mut wf) = serde_json::from_value::<WorkflowDefinition>(item.clone())
                    && !wf.id.trim().is_empty()
                    && !wf.name.trim().is_empty()
                {
                    let canon = canonical_preset_id(&wf.id);
                    if let Some(existing) = list.iter_mut().find(|p| p.id == canon) {
                        existing.enabled = wf.enabled;
                        if !wf.hotkey.is_empty() {
                            existing.hotkey = wf.hotkey;
                        }
                    } else {
                        wf.builtin_preset = false;
                        wf.mouse_drag_trigger =
                            normalize_mouse_drag_trigger(&wf.mouse_drag_trigger);
                        list.push(wf);
                    }
                }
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

    /// 保存或更新用户自定义工作流。
    pub fn save_user_workflow(&self, mut wf: WorkflowDefinition) -> Result<WorkflowDefinition, String> {
        wf.id = wf.id.trim().to_string();
        wf.name = wf.name.trim().to_string();
        if wf.id.is_empty() {
            return Err("workflow_id_empty".to_string());
        }
        if wf.name.is_empty() {
            return Err("workflow_name_empty".to_string());
        }
        if !wf.id.starts_with("workflow.") && !wf.id.starts_with("preset.") {
            wf.id = format!("workflow.{}", wf.id);
        }
        wf.mouse_drag_trigger = normalize_mouse_drag_trigger(&wf.mouse_drag_trigger);
        wf.builtin_preset = wf.id.starts_with("preset.");

        let mut items: Vec<Value> = self
            .config
            .get_value(CFG_WORKFLOWS_ITEMS)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let serialized = serde_json::to_value(&wf).map_err(|e| e.to_string())?;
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

        // ── 段 3：有序步骤链执行（动态变量插值 + 错误立即中止） ────────────────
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

    pub fn get_super_panel_hidden_builtin_ids(&self) -> Vec<String> {
        let raw: Vec<String> = self
            .config
            .get_or(CFG_SUPER_PANEL_HIDDEN_BUILTINS, Vec::new());
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for item in raw {
            let trimmed = item.trim();
            if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
                .iter()
                .find(|s| s.id == trimmed || s.action_id == trimmed)
                && seen.insert(spec.id)
            {
                out.push(spec.id.to_string());
            }
        }
        out
    }

    pub fn set_super_panel_hidden_builtin_ids(&self, hidden_ids: &[String]) -> Result<bool, String> {
        let mut seen = HashSet::new();
        let mut cleaned = Vec::new();
        for item in hidden_ids {
            let trimmed = item.trim();
            if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
                .iter()
                .find(|s| s.id == trimmed || s.action_id == trimmed)
                && seen.insert(spec.id)
            {
                cleaned.push(Value::String(spec.id.to_string()));
            }
        }
        self.config
            .set_value(CFG_SUPER_PANEL_HIDDEN_BUILTINS, Value::Array(cleaned))
    }

    /// 按当前上下文生成排序后的超级面板推荐动作胶囊列表。
    pub fn build_recommended_actions(
        &self,
        ctx: &DetectedContextSnapshot,
        is_chinese_ui: bool,
        filter_query: &str,
    ) -> Vec<RecommendedActionChip> {
        let kind = classify_context(ctx);
        let hidden: HashSet<String> = self
            .get_super_panel_hidden_builtin_ids()
            .into_iter()
            .collect();
        let mut chips = Vec::with_capacity(20);

        let mut push_builtin = |builtin_id: &str, priority: i32| {
            if hidden.contains(builtin_id) {
                return;
            }
            if let Some(spec) = SUPER_PANEL_BUILTIN_CATALOG
                .iter()
                .find(|s| s.id == builtin_id)
            {
                chips.push(RecommendedActionChip {
                    action_id: spec.action_id.to_string(),
                    label: if is_chinese_ui {
                        spec.zh_title.to_string()
                    } else {
                        spec.en_title.to_string()
                    },
                    subtitle: if is_chinese_ui {
                        spec.zh_desc.to_string()
                    } else {
                        spec.en_desc.to_string()
                    },
                    icon: spec.icon.to_string(),
                    category: spec.group.to_string(),
                    priority,
                    builtin_id: spec.id.to_string(),
                    workflow_category: String::new(),
                });
            }
        };

        match kind {
            ActionContextKind::SelectedText
            | ActionContextKind::UrlText
            | ActionContextKind::CodeOrJsonText => {
                if kind == ActionContextKind::UrlText {
                    push_builtin("sp.ctx.open_url", 120);
                }
                push_builtin("sp.ctx.quick_translate", 105);
                push_builtin("sp.ctx.web_search", 94);
                push_builtin("sp.ctx.base64_encode", 86);
                push_builtin("sp.ctx.url_encode", 84);
            }
            ActionContextKind::SelectedFiles => {
                let first_is_img = ctx
                    .selected_files
                    .first()
                    .is_some_and(|p| is_image_file_path(p));
                push_builtin("sp.ctx.quicklook", 120);
                if first_is_img {
                    push_builtin("sp.ctx.pin_image_file", 112);
                    push_builtin("sp.ctx.picasa_viewer", 108);
                }
                push_builtin("sp.ctx.file_locksmith", 102);
                push_builtin("sp.ctx.copy_file_paths", 96);
            }
            ActionContextKind::ClipboardImage => {
                push_builtin("sp.ctx.paste_as_pin", 120);
            }
            ActionContextKind::General => {
                push_builtin("sp.tool.screenshot", 110);
                push_builtin("sp.tool.search", 96);
                push_builtin("sp.tool.clipboard", 92);
                push_builtin("sp.tool.todo", 88);
                push_builtin("sp.tool.window_switch", 84);
            }
        }

        // 纳入已启用且符合前台进程规则的用户动作流
        for wf in self.list_all_workflows() {
            if !wf.enabled || wf.builtin_preset {
                continue;
            }
            if !is_app_allowed_for_workflow(&wf, &ctx.foreground_process) {
                continue;
            }
            chips.push(RecommendedActionChip {
                action_id: wf.id.clone(),
                label: wf.name.clone(),
                subtitle: if wf.description.is_empty() {
                    if is_chinese_ui {
                        "自定义多模态动作流".to_string()
                    } else {
                        "Custom Action Flow".to_string()
                    }
                } else {
                    wf.description.clone()
                },
                icon: wf.icon.clone(),
                category: if wf.category.is_empty() {
                    "workflow".to_string()
                } else {
                    wf.category.clone()
                },
                priority: 75,
                builtin_id: String::new(),
                workflow_category: wf.category.clone(),
            });
        }

        let q = filter_query.trim().to_ascii_lowercase();
        let mut filtered: Vec<RecommendedActionChip> = chips
            .into_iter()
            .filter(|c| {
                q.is_empty()
                    || c.label.to_ascii_lowercase().contains(&q)
                    || c.subtitle.to_ascii_lowercase().contains(&q)
                    || c.action_id.to_ascii_lowercase().contains(&q)
                    || c.category.to_ascii_lowercase().contains(&q)
            })
            .collect();
        filtered.sort_by_key(|a| std::cmp::Reverse(a.priority));
        filtered
    }

    /// 构造超级面板渲染完整 JSON 载荷。
    pub fn build_super_panel_payload(
        &self,
        ctx: &DetectedContextSnapshot,
        is_chinese_ui: bool,
        filter_query: &str,
    ) -> Value {
        let kind = classify_context(ctx);
        let (kind_str, badge) = match kind {
            ActionContextKind::SelectedText => {
                ("selected_text", if is_chinese_ui { "已选中文本" } else { "Selected Text" })
            }
            ActionContextKind::UrlText => {
                ("url_text", if is_chinese_ui { "已识别网址" } else { "Detected URL" })
            }
            ActionContextKind::CodeOrJsonText => {
                ("code_text", if is_chinese_ui { "代码 / JSON 片段" } else { "Code / JSON" })
            }
            ActionContextKind::SelectedFiles => {
                ("selected_files", if is_chinese_ui { "已选文件" } else { "Selected Files" })
            }
            ActionContextKind::ClipboardImage => {
                ("clipboard_image", if is_chinese_ui { "剪贴板图片" } else { "Clipboard Image" })
            }
            ActionContextKind::General => {
                ("general", if is_chinese_ui { "快捷工具" } else { "Quick Tools" })
            }
        };
        let actions = self.build_recommended_actions(ctx, is_chinese_ui, filter_query);
        json!({
            "contextKind": kind_str,
            "contextBadge": badge,
            "foregroundProcess": ctx.foreground_process,
            "isEditable": ctx.is_editable_focus,
            "cursorX": ctx.cursor_x,
            "cursorY": ctx.cursor_y,
            "actionsAuthoritative": true,
            "actions": actions,
        })
    }

    pub fn build_catalog_json(&self) -> Value {
        json!({
            "items": self.list_all_workflows(),
            "mouseDragTriggers": RECOMMENDED_MOUSE_DRAG_TRIGGERS,
            "hiddenBuiltinIds": self.get_super_panel_hidden_builtin_ids(),
        })
    }
}
